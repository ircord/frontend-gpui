//! The web engine's `<video>` (crates/web-media) on this helper, live: a
//! short MP4 made here, served by range from a server on 127.0.0.1 that
//! notes every request's headers, played, sought, sped up and run to its
//! end; redirected to another host; and sought twice at once.
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use ircord_web_media::{
    Event, Headers, MediaElement, Opener, ReadyState, Requests, State, System, Task, url::Url,
};

const AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) IRCordWeb/0.0.0-test";
const REFERER: &str = "https://www.youtube.com/";
const COOKIE: &str = "VISITOR=abc; PREF=f1";

/// A 320 by 180 QuickTime file of `seconds` with sound, made with what the
/// build image has: JPEG pictures (an H.264 encoder is not among
/// GStreamer's base, good and libav plugins) and AAC. Its index is at the
/// end, so playing it takes range requests.
fn make_video(path: &std::path::Path, seconds: u32) {
    let description = format!(
        "videotestsrc num-buffers={} ! video/x-raw,width=320,height=180,framerate=25/1 \
         ! jpegenc ! queue ! qtmux name=mux ! filesink location={} \
         audiotestsrc num-buffers={} ! audio/x-raw,rate=44100,channels=2 ! audioconvert \
         ! avenc_aac ! aacparse ! queue ! mux.",
        seconds * 25,
        path.display(),
        seconds * 44_100 / 1024,
    );
    let pipeline = gst::parse::launch(&description).expect("an encoding pipeline");
    pipeline.set_state(gst::State::Playing).unwrap();
    let bus = pipeline.bus().unwrap();
    for message in bus.iter_timed(gst::ClockTime::from_seconds(60)) {
        match message.view() {
            gst::MessageView::Eos(_) => break,
            gst::MessageView::Error(e) => panic!("encoding: {}", e.error()),
            _ => {}
        }
    }
    pipeline.set_state(gst::State::Null).unwrap();
}

type Seen = Arc<Mutex<Vec<Vec<(String, String)>>>>;

/// Serve `body` at any path, by range, noting each request's headers; or,
/// with `redirect`, answer every request with a 302 to it.
fn serve(body: Vec<u8>, redirect: Option<String>) -> (u16, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Seen::default();
    let (body, notes, redirect) = (Arc::new(body), seen.clone(), Arc::new(redirect));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (body, notes, redirect) = (body.clone(), notes.clone(), redirect.clone());
            std::thread::spawn(move || answer(stream, &body, &notes, redirect.as_deref()));
        }
    });
    (port, seen)
}

fn answer(stream: TcpStream, body: &[u8], seen: &Seen, redirect: Option<&str>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut headers = Vec::new();
    let mut line = String::new();
    // The request line, then headers up to the empty line.
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    loop {
        line.clear();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
    }
    let range = headers
        .iter()
        .find(|(name, _)| name == "range")
        .and_then(|(_, value)| value.strip_prefix("bytes="))
        .and_then(|range| {
            let (from, to) = range.split_once('-')?;
            let from: usize = from.parse().ok()?;
            let to = to.parse::<usize>().unwrap_or(body.len() - 1);
            Some((from, to.min(body.len() - 1)))
        });
    seen.lock().unwrap().push(headers);
    let mut out = stream;
    if let Some(to) = redirect {
        let _ = out.write_all(
            format!(
                "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        );
        return;
    }
    let head = match range {
        Some((from, to)) => format!(
            "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\n\
             Content-Range: bytes {from}-{to}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len(),
            to + 1 - from
        ),
        None => format!(
            "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        ),
    };
    let (from, to) = range.unwrap_or((0, body.len() - 1));
    // A seek drops the connection mid-way: that is fine.
    let _ = out
        .write_all(head.as_bytes())
        .and_then(|()| out.write_all(&body[from..=to]));
}

struct Page;

impl Requests for Page {
    fn media_headers(&self, _url: &Url) -> Headers {
        Headers {
            user_agent: Some(AGENT.into()),
            referer: Some(REFERER.into()),
            cookie: Some(COOKIE.into()),
        }
    }
}

/// Run the element's event loop until `until` holds or `limit` passes;
/// every event and settlement seen, in order.
fn run(
    element: &mut MediaElement,
    log: &mut Vec<Task>,
    limit: Duration,
    until: impl Fn(&MediaElement, &[Task]) -> bool,
) -> bool {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        log.extend(element.tick(Instant::now()));
        if until(element, log) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    false
}

fn fired(log: &[Task], event: Event) -> bool {
    log.contains(&Task::Fire(event))
}

/// The helper ready to run and a video of `seconds` to serve; `None` (the
/// test is skipped) where GStreamer lacks parts.
fn setup(seconds: u32) -> Option<Vec<u8>> {
    static HELPER: std::sync::Once = std::sync::Once::new();
    let helper = env!("CARGO_BIN_EXE_ircord-video");
    let probe = std::process::Command::new(helper)
        .arg("--probe")
        .output()
        .unwrap();
    if !probe.status.success() {
        eprintln!(
            "skipped: this GStreamer lacks {}",
            String::from_utf8_lossy(&probe.stdout)
        );
        return None;
    }
    // SAFETY: set once, before any test of this binary starts a helper, and
    // to the same value by each.
    HELPER.call_once(|| unsafe { std::env::set_var("IRCORD_VIDEO_HELPER", helper) });
    gst::init().unwrap();
    // One folder a call: tests run at once and each removes its own.
    static CALLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "ircord-web-media-{}-{seconds}-{call}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("v.mov");
    make_video(&file, seconds);
    let body = std::fs::read(&file).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    Some(body)
}

#[test]
fn the_page_video_plays_seeks_and_ends_through_the_helper() {
    let Some(body) = setup(8) else { return };
    let (port, seen) = serve(body, None);

    let mut element = MediaElement::new(Box::new(System), Box::new(Page), (640, 360));
    element.set_src(Some(&format!(
        "http://127.0.0.1:{port}/videoplayback?itag=18"
    )));
    element.play(1);
    let mut log = Vec::new();

    // Plays.
    assert!(
        run(&mut element, &mut log, Duration::from_secs(20), |e, log| {
            log.contains(&Task::Resolve(1)) && e.current_time() > 0.5
        }),
        "did not play: {log:?}"
    );
    for event in [
        Event::LoadStart,
        Event::Play,
        Event::DurationChange,
        Event::LoadedMetadata,
        Event::LoadedData,
        Event::CanPlay,
        Event::Playing,
        Event::TimeUpdate,
    ] {
        assert!(fired(&log, event), "no {} in {log:?}", event.name());
    }
    assert_eq!(element.ready_state(), ReadyState::HaveEnoughData);
    assert!(
        (element.duration() - 8.0).abs() < 0.2,
        "{}",
        element.duration()
    );
    assert_eq!((element.video_width(), element.video_height()), (320, 180));
    let picture = element.picture(0).expect("a picture");
    assert_eq!((picture.width, picture.height), (320, 180));
    assert!(!element.buffered().is_empty(), "nothing held");

    // Seeks.
    log.clear();
    element.set_current_time(2.5);
    assert!(
        run(&mut element, &mut log, Duration::from_secs(10), |_, log| {
            fired(log, Event::Seeked)
        }),
        "did not seek: {log:?}"
    );
    assert!(fired(&log, Event::Seeking));
    assert!(
        (element.current_time() - 2.5).abs() < 0.3,
        "{}",
        element.current_time()
    );

    // Faster, the rest of the way: twice as much video goes by as time.
    assert_eq!(element.set_playback_rate(2.0), Ok(()));
    assert_eq!(element.playback_rate(), 2.0);
    run(
        &mut element,
        &mut log,
        Duration::from_millis(600),
        |_, _| false,
    );
    let (from, started) = (element.current_time(), Instant::now());
    run(&mut element, &mut log, Duration::from_secs(1), |_, _| false);
    let gone = element.current_time() - from;
    let took = started.elapsed().as_secs_f64();
    assert!(
        gone > 1.5 * took,
        "{gone:.2} s of video in {took:.2} s at rate 2"
    );

    // Ends.
    assert!(
        run(&mut element, &mut log, Duration::from_secs(10), |_, log| {
            fired(log, Event::Ended)
        }),
        "did not end: {log:?}"
    );
    assert!(element.paused());
    assert!(element.ended());

    // Every request for the video carried the page engine's headers.
    let seen = seen.lock().unwrap();
    assert!(!seen.is_empty());
    for headers in seen.iter() {
        let get = |name: &str| {
            headers
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("user-agent"), Some(AGENT), "{headers:?}");
        assert_eq!(get("referer"), Some(REFERER), "{headers:?}");
        assert_eq!(get("cookie"), Some(COOKIE), "{headers:?}");
    }
}

/// The page's engine for the redirect: a cookie for each host of its own.
struct Hosts;

impl Requests for Hosts {
    fn media_headers(&self, url: &Url) -> Headers {
        Headers {
            user_agent: Some(AGENT.into()),
            referer: Some(REFERER.into()),
            cookie: Some(format!("HOST={}", url.host_str().unwrap_or_default())),
        }
    }
}

#[test]
fn a_redirect_to_another_host_takes_that_hosts_cookie() {
    let Some(body) = setup(2) else { return };
    let (b, seen_b) = serve(body, None);
    let (a, seen_a) = serve(
        Vec::new(),
        Some(format!("http://localhost:{b}/videoplayback?itag=18")),
    );
    let mut element = MediaElement::new(Box::new(System), Box::new(Hosts), (640, 360));
    element.set_src(Some(&format!("http://127.0.0.1:{a}/videoplayback")));
    let mut log = Vec::new();
    assert!(
        run(&mut element, &mut log, Duration::from_secs(20), |e, _| {
            e.ready_state() >= ReadyState::HaveMetadata
        }),
        "did not load: {log:?} {:?}",
        element.error()
    );
    let cookies = |seen: &Seen| -> Vec<Option<String>> {
        seen.lock()
            .unwrap()
            .iter()
            .map(|headers| {
                headers
                    .iter()
                    .find(|(n, _)| n == "cookie")
                    .map(|(_, v)| v.clone())
            })
            .collect()
    };
    let (at_a, at_b) = (cookies(&seen_a), cookies(&seen_b));
    assert!(!at_a.is_empty() && !at_b.is_empty());
    assert!(
        at_a.iter().all(|c| c.as_deref() == Some("HOST=127.0.0.1")),
        "{at_a:?}"
    );
    assert!(
        at_b.iter().all(|c| c.as_deref() == Some("HOST=localhost")),
        "the first host's cookie went on: {at_b:?}"
    );
    // No browser asks for radio metadata.
    for headers in seen_a
        .lock()
        .unwrap()
        .iter()
        .chain(seen_b.lock().unwrap().iter())
    {
        assert!(
            !headers.iter().any(|(n, _)| n == "icy-metadata"),
            "{headers:?}"
        );
    }
    assert_eq!(
        element.current_src(),
        format!("http://127.0.0.1:{a}/videoplayback")
    );
}

#[test]
fn the_helper_finishes_each_seek_by_its_own_end() {
    let Some(body) = setup(4) else { return };
    let (port, _) = serve(body, None);
    let headers = Headers {
        user_agent: Some(AGENT.into()),
        ..Headers::default()
    };
    let video = System
        .open(
            &format!("http://127.0.0.1:{port}/videoplayback"),
            &headers,
            320,
            180,
        )
        .unwrap();
    let wait = |until: &dyn Fn() -> bool| {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if until() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    };
    assert!(
        wait(&|| video.state() == State::Paused),
        "{:?}",
        video.state()
    );
    // Two seeks at once: the count reaches the second only when it ends,
    // and the player is then where the second went.
    video.seek(Duration::from_secs(1));
    video.seek(Duration::from_secs(3));
    assert_eq!(video.seeks_asked(), Some(2));
    assert!(
        wait(&|| video.seeks_done() == Some(2)),
        "{:?} of 2 seeks finished",
        video.seeks_done()
    );
    let at = video.position().as_secs_f64();
    assert!((at - 3.0).abs() < 0.3, "at {at}");
}

#[test]
fn a_seek_while_paused_shows_the_picture_there() {
    let Some(body) = setup(8) else { return };
    let (port, _) = serve(body, None);
    let mut element = MediaElement::new(Box::new(System), Box::new(Page), (640, 360));
    element.set_src(Some(&format!(
        "http://127.0.0.1:{port}/videoplayback?itag=18"
    )));
    element.play(1);
    let mut log = Vec::new();
    assert!(
        run(&mut element, &mut log, Duration::from_secs(20), |e, _| {
            e.current_time() > 0.5
        }),
        "did not play: {log:?}"
    );

    // Paused, and quiet: no picture comes after the last.
    element.pause();
    run(&mut element, &mut log, Duration::from_secs(1), |_, _| false);
    let last = element.picture(0).expect("a picture").serial;
    run(
        &mut element,
        &mut log,
        Duration::from_millis(500),
        |_, _| false,
    );
    assert!(element.picture(last).is_none(), "a picture while paused");

    // A seek brings the picture there, still paused.
    log.clear();
    element.set_current_time(5.0);
    assert!(
        run(&mut element, &mut log, Duration::from_secs(10), |e, log| {
            fired(log, Event::Seeked) && e.picture(last).is_some()
        }),
        "no picture after the seek: {log:?}"
    );
    assert!(element.paused());
}
