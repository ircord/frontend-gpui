//! `ircord --web-engine`: the engine in its own process, so remote script
//! can never take the app down. It speaks [`crate::protocol`] on stdin and
//! stdout, loads only YouTube's embedded player, and asks the app to fall
//! back to the link card whenever it cannot play honestly: the page failed
//! to load or was redirected elsewhere, or YouTube's media answers carry a
//! protection status other than 1 (section 2 of the design: never work
//! around it). After asking, it stops.
//!
//! [`launch`] is the app's side: it starts that process and hands back the
//! page's [`Connection`].

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ircord_platform::web_engine::Connection;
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

/// Start the engine as a child of the running app (this executable with
/// `--web-engine`) and connect to it. The child ends when the connection
/// is dropped, as its input closes.
/// `adaptive`: let the player take its adaptive streams (Media Source
/// Extensions) where the engine can decode them (`--adaptive`).
pub fn launch(adaptive: bool) -> Result<Connection, String> {
    let exe = std::env::current_exe().map_err(|e| format!("the app cannot find itself: {e}"))?;
    let args: &[&str] = if adaptive {
        &["--web-engine", "--adaptive"]
    } else {
        &["--web-engine"]
    };
    launch_program(&exe, args)
}

/// [`launch`] with any program that speaks the protocol on its stdin and
/// stdout.
pub fn launch_program(
    program: &Path,
    args: impl IntoIterator<Item = impl AsRef<OsStr>>,
) -> Result<Connection, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("the engine did not start: {e}"))?;
    let (Some(to), Some(from)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return Err("the engine has no pipes".into());
    };
    // Reap it when it ends, so no finished engine lingers.
    std::thread::Builder::new()
        .name("web-engine-wait".into())
        .spawn(move || {
            let _ = child.wait();
        })
        .map_err(|e| format!("the engine could not be watched: {e}"))?;
    Ok(Connection::over(from, to))
}

/// The process's entry: stdin and stdout, exit code.
pub fn main() -> i32 {
    let adaptive = std::env::args_os().any(|a| a == "--adaptive");
    run_with(std::io::stdin(), std::io::stdout().lock(), adaptive)
}

pub fn run(input: impl Read + Send + 'static, output: impl Write) -> i32 {
    run_with(input, output, false)
}

/// `adaptive`: offer the page Media Source Extensions, so the player takes
/// its adaptive streams, when there are decoders for them
/// (`crate::media::system_decoders`); without, the player keeps its plain
/// media URL. Either way a protection status other than 1 ends in the card
/// ([`fallback_for`]), never in another stream.
pub fn run_with(
    mut input: impl Read + Send + 'static,
    mut output: impl Write,
    adaptive: bool,
) -> i32 {
    let decoders = if adaptive {
        crate::media::system_decoders()
    } else {
        None
    };
    if adaptive && decoders.is_none() {
        log::info!(
            "adaptive streaming asked for, but nothing here decodes it: the plain stream plays"
        );
    }
    let config = Config {
        jitless: std::env::var_os("IRCORD_WEB_JITLESS").is_some(),
        allow: Box::new(allowed),
        // Probed here, before `Ready`, not on the page's event loop.
        video: Some(crate::video::system()),
        media: if decoders.is_some() {
            crate::media::MediaMode::Adaptive
        } else {
            crate::media::MediaMode::Plain
        },
        decoders,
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

    #[cfg(unix)]
    #[test]
    fn a_launched_engine_that_ends_is_reported() {
        // The status a build without the engine exits with.
        let c = launch_program(Path::new("/bin/sh"), ["-c", "exit 2"]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while c.failed().is_none() {
            assert!(Instant::now() < deadline, "no failure reported");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(c.failed().as_deref(), Some("the engine stopped"));
        assert!(launch_program(Path::new("/nonexistent/ircord"), ["--web-engine"]).is_err());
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
