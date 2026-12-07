//! The web engine's `<video>` (crates/web-media) on this helper, live: a
//! short MP4 made here, served by range from a server on 127.0.0.1 that
//! notes every request's headers, played, sought and run to its end.
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use ircord_web_media::{
    Event, Headers, MediaElement, ReadyState, Requests, System, Task, url::Url,
};

const AGENT: &str = "IRCord-test/1 (web engine)";
const REFERER: &str = "https://www.youtube.com/";
const COOKIE: &str = "VISITOR=abc; PREF=f1";

/// A 4 s, 320 by 180 QuickTime file with sound, made with what the build
/// image has: JPEG pictures (an H.264 encoder is not among GStreamer's base,
/// good and libav plugins) and AAC. Its index is at the end, so playing it
/// takes range requests.
fn make_video(path: &std::path::Path) {
    let description = format!(
        "videotestsrc num-buffers=100 ! video/x-raw,width=320,height=180,framerate=25/1 \
         ! jpegenc ! queue ! qtmux name=mux ! filesink location={} \
         audiotestsrc num-buffers=172 ! audio/x-raw,rate=44100,channels=2 ! audioconvert \
         ! avenc_aac ! aacparse ! queue ! mux.",
        path.display()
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

/// Serve `body` at any path, by range, noting each request's headers.
fn serve(body: Vec<u8>) -> (u16, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Seen::default();
    let (body, notes) = (Arc::new(body), seen.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (body, notes) = (body.clone(), notes.clone());
            std::thread::spawn(move || answer(stream, &body, &notes));
        }
    });
    (port, seen)
}

fn answer(stream: TcpStream, body: &[u8], seen: &Seen) {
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

#[test]
fn the_page_video_plays_seeks_and_ends_through_the_helper() {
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
        return;
    }
    // SAFETY: the only test in this binary; nothing else reads the environment yet.
    unsafe { std::env::set_var("IRCORD_VIDEO_HELPER", helper) };
    gst::init().unwrap();
    let dir = std::env::temp_dir().join(format!("ircord-web-media-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("v.mov");
    make_video(&file);
    let body = std::fs::read(&file).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    let (port, seen) = serve(body);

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
        (element.duration() - 4.0).abs() < 0.2,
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

    // Faster, the rest of the way.
    assert_eq!(element.set_playback_rate(2.0), Ok(()));
    assert_eq!(element.playback_rate(), 2.0);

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
