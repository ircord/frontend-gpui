//! A connection to one web engine page: messages out on a writer thread,
//! messages in on a reader thread that keeps only what the view needs
//! (the newest picture, the state, why it failed). The view polls it each
//! frame, as `media::video_view` polls a video, so neither thread ever wakes
//! the UI (the headless tests' scheduler aborts on a wake from outside).
//!
//! [`Connection::over`] runs on any pair of streams: a stand-in engine in
//! the tests, the child process in [`Connection::child`].

use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::wire::{self, Cursor, FromEngine, PageState, Picture, ToEngine};

/// The command-line switch that starts the app as its web engine.
pub const SWITCH: &str = "--web-engine";

/// A page that has not said it is ready by then has failed.
pub const READY_WITHIN: Duration = Duration::from_secs(20);

/// What the engine said, as the reader thread leaves it for the view.
#[derive(Default)]
struct Inbox {
    picture: Option<Picture>,
    state: PageState,
    cursor: Cursor,
    /// The engine's name, once it is ready.
    engine: Option<String>,
    /// Why the page cannot be shown here, the first reason only.
    failed: Option<String>,
    /// Links the page asked to open, not yet opened.
    open: Vec<String>,
}

impl Inbox {
    fn fail(&mut self, why: impl Into<String>) {
        self.failed.get_or_insert_with(|| why.into());
    }
}

/// One page in the engine. Dropping it closes the page.
pub struct Connection {
    out: Option<mpsc::Sender<ToEngine>>,
    inbox: Arc<Mutex<Inbox>>,
    started: Instant,
    child: Option<Child>,
}

impl Connection {
    /// A page over `from` (what the engine writes) and `to` (what it reads).
    pub fn over(from: impl Read + Send + 'static, to: impl Write + Send + 'static) -> Self {
        let inbox = Arc::new(Mutex::new(Inbox::default()));
        let (out, queue) = mpsc::channel::<ToEngine>();
        let failed = inbox.clone();
        std::thread::Builder::new()
            .name("web-engine-out".into())
            .spawn(move || {
                let mut to = BufWriter::new(to);
                for message in queue {
                    let close = message == ToEngine::Close;
                    if let Err(e) = wire::write(&mut to, &message) {
                        lock(&failed).fail(format!("the engine stopped reading: {e}"));
                        return;
                    }
                    if close {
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
                    match wire::read::<FromEngine>(&mut from) {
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
            child: None,
        }
    }

    /// Start `exe --web-engine` and talk to it over its standard streams.
    pub fn child(exe: &Path) -> std::io::Result<Self> {
        let mut child = Command::new(exe)
            .arg(SWITCH)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let (Some(to), Some(from)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            return Err(std::io::Error::other("no pipes to the web engine"));
        };
        let mut connection = Self::over(from, to);
        connection.child = Some(child);
        Ok(connection)
    }

    /// Send `message`; a page that is gone already ignores it.
    pub fn send(&self, message: ToEngine) {
        if let Some(out) = &self.out {
            let _ = out.send(message);
        }
    }

    /// The newest picture if it is newer than `after`. The picture moves
    /// out: the next call has nothing until another arrives.
    pub fn picture(&self, after: u64) -> Option<Picture> {
        let mut inbox = lock(&self.inbox);
        if inbox.picture.as_ref().is_some_and(|p| p.serial > after) {
            inbox.picture.take()
        } else {
            None
        }
    }

    pub fn state(&self) -> PageState {
        lock(&self.inbox).state
    }

    pub fn cursor(&self) -> Cursor {
        lock(&self.inbox).cursor
    }

    /// The engine's name once it said it is ready.
    pub fn engine(&self) -> Option<String> {
        lock(&self.inbox).engine.clone()
    }

    /// Why this page cannot be shown here, if it cannot: the engine said so,
    /// the provider does not trust it, it stopped, or it never got ready.
    pub fn failed(&self) -> Option<String> {
        let mut inbox = lock(&self.inbox);
        if inbox.engine.is_none() && self.started.elapsed() > READY_WITHIN {
            inbox.fail("the engine did not start in time");
        }
        inbox.failed.clone()
    }

    /// Links the page asked to open since the last call.
    pub fn take_links(&self) -> Vec<String> {
        std::mem::take(&mut lock(&self.inbox).open)
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.send(ToEngine::Close);
        // Closing the queue ends the writer thread, which closes the pipe.
        self.out = None;
        if let Some(mut child) = self.child.take() {
            // Give the engine a moment to leave on its own, then end it; off
            // the UI thread either way.
            std::thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(2);
                while Instant::now() < deadline {
                    if let Ok(Some(_)) = child.try_wait() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                let _ = child.kill();
                let _ = child.wait();
            });
        }
    }
}

fn lock(inbox: &Mutex<Inbox>) -> std::sync::MutexGuard<'_, Inbox> {
    inbox.lock().unwrap_or_else(|e| e.into_inner())
}

fn receive(inbox: &Mutex<Inbox>, message: FromEngine) {
    let mut inbox = lock(inbox);
    match message {
        FromEngine::Ready { version, engine } => {
            if version != wire::VERSION {
                inbox.fail(format!(
                    "the engine speaks protocol {version}, not {}",
                    wire::VERSION
                ));
            }
            inbox.engine = Some(engine);
        }
        FromEngine::Picture(p) => {
            let (w, h) = (p.width as usize, p.height as usize);
            if w > 0 && h > 0 && p.bgra.len() == w * h * 4 {
                inbox.picture = Some(p);
            }
        }
        FromEngine::State(s) => inbox.state = s,
        FromEngine::Protection(1) => {}
        FromEngine::Protection(status) => inbox.fail(format!(
            "the provider withheld the stream (protection status {status})"
        )),
        FromEngine::Failed(why) => inbox.fail(why),
        FromEngine::OpenUrl(url) => inbox.open.push(url),
        FromEngine::Cursor(c) => inbox.cursor = c,
    }
}
