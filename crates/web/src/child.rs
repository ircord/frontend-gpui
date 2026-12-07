//! `ircord --web-engine`: the engine in its own process, so remote script
//! can never take the app down. It speaks [`crate::protocol`] on stdin and
//! stdout, loads only YouTube's embedded player, and asks the app to fall
//! back to the link card whenever it cannot play honestly: the page failed
//! to load or was redirected elsewhere, or YouTube's media answers carry a
//! protection status other than 1 (section 2 of the design: never work
//! around it). After asking, it stops.

use std::io::{Read, Write};
use std::time::{Duration, Instant};

use url::Url;

use crate::host::Wake;
use crate::page::{Config, Page};
use crate::protocol::{FromEngine, ToEngine};

/// The embed URLs the engine loads; anything else opens in the browser.
pub fn allowed(url: &Url) -> bool {
    url.scheme() == "https"
        && matches!(
            url.host_str(),
            Some("www.youtube.com") | Some("www.youtube-nocookie.com")
        )
        && url.path().starts_with("/embed/")
}

/// The process's entry: stdin and stdout, exit code.
pub fn main() -> i32 {
    run(std::io::stdin(), std::io::stdout().lock())
}

pub fn run(mut input: impl Read + Send + 'static, mut output: impl Write) -> i32 {
    let config = Config {
        jitless: std::env::var_os("IRCORD_WEB_JITLESS").is_some(),
        allow: Box::new(allowed),
        ..Config::default()
    };
    let mut page = match Page::new(config) {
        Ok(p) => p,
        Err(e) => {
            let _ =
                FromEngine::Fallback(format!("the engine did not start: {e}")).write(&mut output);
            return 1;
        }
    };
    let wake = page.waker();
    std::thread::Builder::new()
        .name("ircord-web-input".into())
        .spawn(move || {
            loop {
                match ToEngine::read(&mut input) {
                    Ok(Some(m)) => {
                        if wake.send(Wake::Control(m)).is_err() {
                            break;
                        }
                    }
                    _ => {
                        let _ = wake.send(Wake::Closed);
                        break;
                    }
                }
            }
        })
        .expect("start the input thread");
    let ready = format!("{} V8/{}", env!("CARGO_PKG_VERSION"), crate::js::version());
    if FromEngine::Ready(ready).write(&mut output).is_err() {
        return 0;
    }
    while !page.closed() {
        page.turn(Instant::now() + Duration::from_millis(50));
        for msg in page.take_outbox() {
            let fallback = fallback_for(&msg);
            if msg.write(&mut output).is_err() {
                return 0;
            }
            if let Some(reason) = fallback {
                if !matches!(msg, FromEngine::Fallback(_)) {
                    let _ = FromEngine::Fallback(reason).write(&mut output);
                }
                // The app shows the card instead now: nothing of the page
                // goes on talking to YouTube behind it. A new try is a new
                // engine.
                let _ = output.flush();
                return 0;
            }
        }
    }
    0
}

/// Whether `msg` ends playing: the page itself gave up (a `Fallback`), or
/// a media answer carried a stream-protection status other than 1, which
/// the engine never tries to get past (section 2 of the design). The
/// reason, when it does.
pub fn fallback_for(msg: &FromEngine) -> Option<String> {
    match msg {
        FromEngine::Fallback(reason) => Some(reason.clone()),
        FromEngine::Protection(s) if *s != 1 => Some(format!("stream protection status {s}")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_embed_urls_load() {
        let ok = |s: &str| allowed(&Url::parse(s).unwrap());
        assert!(ok("https://www.youtube.com/embed/M7lc1UVf-VE"));
        assert!(ok("https://www.youtube-nocookie.com/embed/x?autoplay=1"));
        assert!(!ok("http://www.youtube.com/embed/x"));
        assert!(!ok("https://www.youtube.com/watch?v=x"));
        assert!(!ok("https://evil.example/embed/x"));
    }

    #[test]
    fn only_protection_status_1_plays_on() {
        assert_eq!(fallback_for(&FromEngine::Protection(1)), None);
        for s in [0, 2, 3, 4] {
            let reason = fallback_for(&FromEngine::Protection(s)).expect("a fallback");
            assert!(reason.contains(&s.to_string()), "{reason}");
        }
        assert_eq!(
            fallback_for(&FromEngine::Fallback("gone".into())).as_deref(),
            Some("gone")
        );
        assert_eq!(fallback_for(&FromEngine::Ready("x".into())), None);
    }

    #[test]
    fn says_ready_and_refuses_other_pages() {
        let mut input = Vec::new();
        ToEngine::Load("https://evil.example/".into())
            .write(&mut input)
            .unwrap();
        let mut output = Vec::new();
        assert_eq!(run(std::io::Cursor::new(input), &mut output), 0);
        let mut read = output.as_slice();
        let Some(FromEngine::Ready(version)) = FromEngine::read(&mut read).unwrap() else {
            panic!("expected Ready first")
        };
        assert!(version.contains("V8/"), "{version}");
        let Some(FromEngine::Fallback(reason)) = FromEngine::read(&mut read).unwrap() else {
            panic!("expected a fallback")
        };
        assert!(reason.contains("evil.example"), "{reason}");
    }
}
