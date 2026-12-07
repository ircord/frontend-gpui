//! The app's side of one web engine page: messages out on a writer thread,
//! messages in on a reader thread that keeps only what a view needs (the
//! newest picture, the cursor, why the page cannot be shown). A view polls
//! it as it draws, so neither thread wakes the UI.
//!
//! [`Connection::over`] runs on any pair of streams: the engine process's
//! stdout and stdin, or a stand-in in tests. Starting the process is the
//! engine's business (`ircord --web-engine`), not this module's.

use std::io::{BufReader, BufWriter, Read, Write};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub mod protocol;

use protocol::{Cursor, FromEngine, ToEngine};

/// A page that has not said it is ready by then cannot be shown.
pub const READY_WITHIN: Duration = Duration::from_secs(20);

/// A picture of the whole page, numbered in arrival order.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// Goes up by one with every new picture, from 1.
    pub serial: u64,
    /// Device pixels.
    pub width: u32,
    pub height: u32,
    /// `width × height × 4` bytes, B, G, R, A.
    pub bgra: Vec<u8>,
}

/// What the engine said, as the reader thread leaves it.
#[derive(Default)]
struct Inbox {
    /// The newest picture not taken yet, and when it first had one waiting.
    picture: Option<Picture>,
    waiting_since: Option<Instant>,
    serial: u64,
    /// When the last picture arrived.
    last_picture: Option<Instant>,
    cursor: Option<Cursor>,
    /// The engine's version, once it is ready.
    engine: Option<String>,
    /// Why the page cannot be shown here, the first reason only.
    failed: Option<String>,
    /// Links the page asked to open, not taken yet.
    links: Vec<String>,
}

impl Inbox {
    fn fail(&mut self, why: impl Into<String>) {
        self.failed.get_or_insert_with(|| why.into());
    }
}

/// One page in the engine. Dropping it sends `Quit` and closes the pipe.
pub struct Connection {
    out: Option<mpsc::Sender<ToEngine>>,
    inbox: Arc<Mutex<Inbox>>,
    started: Instant,
}

impl Connection {
    /// A page over `from` (what the engine writes) and `to` (what it reads).
    pub fn over(from: impl Read + Send + 'static, to: impl Write + Send + 'static) -> Self {
        let inbox = Arc::new(Mutex::new(Inbox::default()));
        let (out, queue) = mpsc::channel::<ToEngine>();
        let writer = inbox.clone();
        std::thread::Builder::new()
            .name("web-engine-out".into())
            .spawn(move || {
                let mut to = BufWriter::new(to);
                for message in queue {
                    let quit = message == ToEngine::Quit;
                    if let Err(e) = message.write(&mut to) {
                        lock(&writer).fail(format!("the engine stopped reading: {e}"));
                        return;
                    }
                    if quit {
                        return;
                    }
                }
            })
            .expect("a thread for the web engine");
        let reader = inbox.clone();
        std::thread::Builder::new()
            .name("web-engine-in".into())
            .spawn(move || {
                let mut from = BufReader::new(from);
                loop {
                    match FromEngine::read(&mut from) {
                        Ok(Some(message)) => receive(&reader, message),
                        Ok(None) => {
                            lock(&reader).fail("the engine stopped");
                            return;
                        }
                        Err(e) => {
                            lock(&reader)
                                .fail(format!("the engine's answer was not understood: {e}"));
                            return;
                        }
                    }
                }
            })
            .expect("a thread for the web engine");
        Self {
            out: Some(out),
            inbox,
            started: Instant::now(),
        }
    }

    /// Send `message`; a page that is gone ignores it.
    pub fn send(&self, message: ToEngine) {
        if let Some(out) = &self.out {
            let _ = out.send(message);
        }
    }

    /// The newest picture if it is newer than `after`. It moves out: the
    /// next call has nothing until another arrives.
    pub fn picture(&self, after: u64) -> Option<Picture> {
        let mut inbox = lock(&self.inbox);
        if inbox.picture.as_ref().is_some_and(|p| p.serial > after) {
            inbox.waiting_since = None;
            inbox.picture.take()
        } else {
            None
        }
    }

    /// How long a picture has waited untaken, if one is waiting.
    pub fn waiting(&self) -> Option<Duration> {
        lock(&self.inbox).waiting_since.map(|t| t.elapsed())
    }

    /// Whether a picture arrived within `within`: the page is changing.
    pub fn changed_within(&self, within: Duration) -> bool {
        lock(&self.inbox)
            .last_picture
            .is_some_and(|t| t.elapsed() <= within)
    }

    pub fn cursor(&self) -> Cursor {
        lock(&self.inbox).cursor.unwrap_or(Cursor::Default)
    }

    /// The engine's version once it said it is ready.
    pub fn engine(&self) -> Option<String> {
        lock(&self.inbox).engine.clone()
    }

    /// Why this page cannot be shown here, if it cannot: the engine fell
    /// back, the provider does not trust it, it stopped, or it never got
    /// ready.
    pub fn failed(&self) -> Option<String> {
        let mut inbox = lock(&self.inbox);
        if inbox.engine.is_none() && self.started.elapsed() > READY_WITHIN {
            inbox.fail("the engine did not start in time");
        }
        inbox.failed.clone()
    }

    /// Links the page asked to open since the last call.
    pub fn take_links(&self) -> Vec<String> {
        std::mem::take(&mut lock(&self.inbox).links)
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.send(ToEngine::Quit);
        // Closing the queue ends the writer thread, which closes the pipe.
        self.out = None;
    }
}

fn lock(inbox: &Mutex<Inbox>) -> MutexGuard<'_, Inbox> {
    inbox.lock().unwrap_or_else(|e| e.into_inner())
}

fn receive(inbox: &Mutex<Inbox>, message: FromEngine) {
    let mut inbox = lock(inbox);
    match message {
        FromEngine::Ready(version) => inbox.engine = Some(version),
        FromEngine::Picture {
            width,
            height,
            bgra,
        } => {
            if width == 0 || height == 0 {
                return;
            }
            inbox.serial += 1;
            let now = Instant::now();
            inbox.last_picture = Some(now);
            inbox.waiting_since.get_or_insert(now);
            inbox.picture = Some(Picture {
                serial: inbox.serial,
                width,
                height,
                bgra,
            });
        }
        FromEngine::Protection(1) => {}
        FromEngine::Protection(status) => inbox.fail(format!(
            "the provider withheld the stream (protection status {status})"
        )),
        FromEngine::Fallback(why) => inbox.fail(why),
        FromEngine::Open(url) => inbox.links.push(url),
        FromEngine::Cursor(c) => inbox.cursor = Some(c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::PipeWriter;

    /// A connection and the engine's ends of its pipes.
    fn pair() -> (Connection, PipeWriter, std::io::PipeReader) {
        let (app_in, engine_out) = std::io::pipe().unwrap();
        let (engine_in, app_out) = std::io::pipe().unwrap();
        (Connection::over(app_in, app_out), engine_out, engine_in)
    }

    fn until(what: &str, f: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !f() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn pictures_are_numbered_and_taken_once() {
        let (c, mut out, _in) = pair();
        for n in 1..=2u8 {
            FromEngine::Picture {
                width: 1,
                height: 1,
                bgra: vec![n; 4],
            }
            .write(&mut out)
            .unwrap();
        }
        until("two pictures", || c.changed_within(Duration::from_secs(5)));
        until("the second", || {
            lock(&c.inbox).picture.as_ref().map(|p| p.serial) == Some(2)
        });
        assert!(c.waiting().is_some());
        let p = c.picture(0).unwrap();
        assert_eq!((p.serial, p.bgra), (2, vec![2; 4]), "only the newest");
        assert_eq!(c.picture(0), None);
        assert_eq!(c.waiting(), None);
    }

    #[test]
    fn what_cannot_be_shown_says_why() {
        let (c, mut out, _in) = pair();
        FromEngine::Ready("1 V8/158".into())
            .write(&mut out)
            .unwrap();
        FromEngine::Protection(1).write(&mut out).unwrap();
        FromEngine::Cursor(Cursor::Pointer).write(&mut out).unwrap();
        until("ready", || c.engine().is_some());
        until("the cursor", || c.cursor() == Cursor::Pointer);
        assert_eq!(c.failed(), None, "status 1 is fine");
        FromEngine::Protection(2).write(&mut out).unwrap();
        FromEngine::Fallback("later".into())
            .write(&mut out)
            .unwrap();
        until("the failure", || c.failed().is_some());
        assert!(
            c.failed().unwrap().contains("protection status 2"),
            "the first reason stays"
        );

        let (c, out, _in) = pair();
        drop(out);
        until("the end", || {
            c.failed().as_deref() == Some("the engine stopped")
        });
    }

    #[test]
    fn dropping_the_page_says_quit_and_closes_the_pipe() {
        let (c, _out, mut from) = pair();
        c.send(ToEngine::Shown(false));
        drop(c);
        let mut r = BufReader::new(&mut from);
        assert_eq!(
            ToEngine::read(&mut r).unwrap(),
            Some(ToEngine::Shown(false))
        );
        assert_eq!(ToEngine::read(&mut r).unwrap(), Some(ToEngine::Quit));
        assert_eq!(ToEngine::read(&mut r).unwrap(), None, "the pipe closed");
    }
}
