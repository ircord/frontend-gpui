//! The live check: load YouTube's embedded player headless and report how
//! far it gets: which members of the platform it asked for that the engine
//! lacks, its errors, its requests, and the stream-protection status in
//! its media answers (1 fine, 2 pending, 3 required).
//!
//! It reaches the internet, so it is ignored by default:
//!
//! ```text
//! cargo xtask shell -- cargo test -p ircord-web --test player_boot -- --ignored --nocapture
//! ```
//!
//! `IRCORD_WEB_VIDEO` picks the video (default: YouTube's own developer
//! sample), `IRCORD_WEB_SECONDS` how long to run (default 60),
//! `IRCORD_WEB_REPORT` a file to write the report to as well.
//! `IRCORD_WEB_MSE=1` gives the page Media Source Extensions
//! (`ircord_web::media::MediaMode::Adaptive`) on decoders that decode
//! nothing (`ircord_web_media::mse::Measure`): the player takes its
//! adaptive streams, which are parsed into the source buffers and timed.
//! `IRCORD_WEB_MSE=decode` does the same on the engine's own decoders
//! (`ircord_web::media::decode`, sound to no device), as the app does;
//! without either the player takes its plain media URL.
//!
//! The player asks for media only once played: 12 s after the load the
//! test presses the middle of a 640×360 viewport, YouTube's play button,
//! through the app's input path, as a person would (`IRCORD_WEB_PLAY=0`
//! leaves it alone). Only media answers carry a protection status.
//! `IRCORD_WEB_SCALE` is the viewport's pixel scale (default 1; at 2 the
//! player picks the quality of a 1280×720 picture).

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use ircord_web::host::Wake;
use ircord_web::media::MediaMode;
use ircord_web::protocol::{FromEngine, Pointer, PointerKind, ToEngine};
use ircord_web::{Config, Page};
use url::Url;

#[test]
#[ignore = "reaches www.youtube.com"]
fn player_boot() {
    let video = std::env::var("IRCORD_WEB_VIDEO").unwrap_or_else(|_| "M7lc1UVf-VE".into());
    let seconds: u64 = std::env::var("IRCORD_WEB_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let url = Url::parse(&format!("https://www.youtube.com/embed/{video}")).unwrap();
    let mse = std::env::var("IRCORD_WEB_MSE").ok();
    let media = match mse.as_deref() {
        Some("1" | "count" | "adaptive" | "decode") => MediaMode::Adaptive,
        _ => MediaMode::Plain,
    };
    let decoders = (mse.as_deref() == Some("decode")).then(|| {
        std::rc::Rc::new(ircord_web::media::decode::Engine::silent())
            as std::rc::Rc<dyn ircord_web_media::mse::Decoders>
    });
    let mut page = Page::new(Config {
        media,
        decoders,
        ..Config::default()
    })
    .expect("a page");
    let scale: f32 = std::env::var("IRCORD_WEB_SCALE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1.0);
    let send = |page: &Page, m| page.waker().send(Wake::Control(m)).unwrap();
    send(
        &page,
        ToEngine::Viewport {
            width: 640,
            height: 360,
            scale,
        },
    );
    let play = std::env::var("IRCORD_WEB_PLAY").as_deref() != Ok("0");
    let mut pressed = !play;
    let started = Instant::now();
    page.load(url.clone());
    let mut outbox = Vec::new();
    let deadline = started + Duration::from_secs(seconds);
    while Instant::now() < deadline && !page.closed() {
        page.turn(deadline.min(Instant::now() + Duration::from_millis(100)));
        outbox.extend(page.take_outbox());
        if !pressed && started.elapsed() > Duration::from_secs(12) {
            pressed = true;
            for kind in [PointerKind::Move, PointerKind::Down, PointerKind::Up] {
                send(
                    &page,
                    ToEngine::Pointer(Pointer {
                        kind,
                        x: 320.0,
                        y: 180.0,
                        button: 0,
                        buttons: u8::from(kind == PointerKind::Down),
                        modifiers: 0,
                    }),
                );
                page.run_until(Instant::now() + Duration::from_millis(100));
            }
        }
    }
    // The media element as the engine sees it (read by the test, not by
    // anything the player can see).
    let element = page
        .eval(
            "(() => { const v = document.querySelector('video'); if (!v) return 'no video element';
               const r = []; for (let i = 0; i < v.buffered.length; i++) r.push(v.buffered.start(i).toFixed(2) + '-' + v.buffered.end(i).toFixed(2));
               return ['time ' + v.currentTime.toFixed(2), 'ready ' + v.readyState, 'paused ' + v.paused,
                       'size ' + v.videoWidth + 'x' + v.videoHeight, 'buffered [' + r.join(', ') + ']',
                       'error ' + (v.error ? v.error.code + ' ' + v.error.message : 'none')].join(', ') })()",
        )
        .unwrap_or_else(|e| format!("not readable: {e}"));
    let d = page.diagnostics();

    let mut r = String::new();
    let _ = writeln!(r, "# Player boot: {url}");
    let _ = writeln!(r, "ran {:?}", started.elapsed());
    let _ = writeln!(r, "user agent: {}", ircord_web::net::user_agent());
    let _ = writeln!(
        r,
        "scripts run {}, failed {}",
        d.scripts_run, d.scripts_failed
    );
    let _ = writeln!(
        r,
        "media mode {media:?}: {} media bytes fetched or appended",
        d.media_bytes
    );
    let _ = writeln!(r, "media element: {element}");
    let statuses: Vec<String> = d.protection.iter().map(u64::to_string).collect();
    let _ = writeln!(
        r,
        "stream protection statuses: [{}]{}",
        statuses.join(", "),
        if statuses.is_empty() {
            " (no media request was made)"
        } else {
            ""
        }
    );
    let _ = writeln!(r, "\n## Messages to the app");
    for m in &outbox {
        let line = match m {
            FromEngine::Picture { width, height, .. } => format!("Picture {width}x{height}"),
            other => format!("{other:?}"),
        };
        let _ = writeln!(r, "- {line}");
    }
    let mut missing: Vec<_> = d.unimplemented.iter().collect();
    missing.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let _ = writeln!(r, "\n## Not implemented ({} members)", missing.len());
    for (what, n) in missing {
        let _ = writeln!(r, "- {what} ×{n}");
    }
    let _ = writeln!(r, "\n## Uncaught errors ({})", d.errors.len());
    for e in d.errors.iter().take(40) {
        let _ = writeln!(r, "- {e}");
    }
    let _ = writeln!(r, "\n## Unhandled rejections ({})", d.rejections.len());
    for e in d.rejections.iter().take(20) {
        let _ = writeln!(r, "- {e}");
    }
    let _ = writeln!(r, "\n## Left out ({})", d.skipped.len());
    for s in d.skipped.iter().take(40) {
        let _ = writeln!(r, "- {s}");
    }
    let _ = writeln!(r, "\n## Requests ({})", d.requests.len());
    for q in &d.requests {
        let mut u = q.url.clone();
        if u.len() > 160 {
            u.truncate(160);
            u.push('…');
        }
        let _ = writeln!(r, "- {} {} {}", q.status, q.method, u);
    }
    let _ = writeln!(r, "\n## Console ({})", d.console.len());
    for c in d.console.iter().take(40) {
        let _ = writeln!(r, "- {c}");
    }
    println!("{r}");
    if let Ok(path) = std::env::var("IRCORD_WEB_REPORT") {
        std::fs::write(path, &r).expect("write the report");
    }
    assert!(
        d.requests.first().is_some_and(|q| q.status == 200),
        "the embed page did not load"
    );
}
