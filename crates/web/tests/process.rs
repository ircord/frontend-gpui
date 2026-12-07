//! The engine as its own process, started and spoken to the way the app
//! does it: `child::launch_program` and the app's `Connection` from
//! `ircord_platform::web_engine`.

use std::path::Path;
use std::time::{Duration, Instant};

use ircord_web::child::launch_program;
use ircord_web::protocol::ToEngine;

fn until(what: &str, f: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !f() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_app_starts_the_engine_and_hears_why_a_page_cannot_be_shown() {
    let engine = Path::new(env!("CARGO_BIN_EXE_ircord-web-engine"));
    let page = launch_program(engine, std::iter::empty::<&str>()).expect("the engine starts");
    until("the engine to be ready", || page.engine().is_some());
    assert!(page.engine().unwrap().contains("V8/"));
    assert_eq!(page.failed(), None);
    page.send(ToEngine::Load("https://evil.example/".into()));
    until("the fallback", || page.failed().is_some());
    let why = page.failed().unwrap();
    assert!(why.contains("evil.example"), "{why}");
}
