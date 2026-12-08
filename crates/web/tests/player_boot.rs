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
//! `IRCORD_WEB_MSE=count` gives the page the byte-counting `MediaSource`
//! (`ircord_web::media::MediaMode::Counting`), the attestation gate's
//! measurement; without it the player takes its plain media URL.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use ircord_web::media::MediaMode;
use ircord_web::protocol::FromEngine;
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
    let media = match std::env::var("IRCORD_WEB_MSE").as_deref() {
        Ok("count") => MediaMode::Counting,
        _ => MediaMode::Plain,
    };
    let mut page = Page::new(Config {
        media,
        ..Config::default()
    })
    .expect("a page");
    let started = Instant::now();
    page.load(url.clone());
    let mut outbox = Vec::new();
    let deadline = started + Duration::from_secs(seconds);
    while Instant::now() < deadline && !page.closed() {
        page.turn(deadline.min(Instant::now() + Duration::from_millis(100)));
        outbox.extend(page.take_outbox());
    }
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
