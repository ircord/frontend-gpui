//! The engine with its renderer and its `<video>`: what the app is sent is
//! the page laid out and painted by Blitz from the engine's own document,
//! kept in step as script changes it, with stylesheets fetched by the
//! engine's network; input lands on what is drawn under the pointer; and a
//! `<video>`'s picture shows through the page where the video is, under
//! what the page draws over it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use std::sync::atomic::{AtomicUsize, Ordering};

use ircord_web::dom::{Dom, Mutation, NodeId};
use ircord_web::host::Wake;
use ircord_web::protocol::{Cursor, FromEngine, Pointer, PointerKind, ToEngine};
use ircord_web::render::blitz::BlitzRenderer;
use ircord_web::render::{self, Renderer};
use ircord_web::{Config, Page, video};
use ircord_web_media::mse::{CodecQuery, CodedFrame, Decoder, Decoders, Measure, TrackInfo};
use ircord_web_media::{Frame, Headers, Opener, State, Video};
use url::Url;

const WIDTH: u32 = 400;
const HEIGHT: u32 = 200;

fn page_with(video: Option<video::Openers>) -> Page {
    page_from(Config {
        allow: Box::new(|_| true),
        video,
        ..Config::default()
    })
}

fn page_from(config: Config) -> Page {
    let p = Page::new(config).expect("a page");
    send(
        &p,
        ToEngine::Viewport {
            width: WIDTH,
            height: HEIGHT,
            scale: 1.0,
        },
    );
    p
}

fn page() -> Page {
    page_with(None)
}

fn send(p: &Page, msg: ToEngine) {
    p.waker().send(Wake::Control(msg)).unwrap();
}

/// Run for `d` and return the newest picture sent and everything else.
/// A picture sent: width, height, BGRA.
type Sent = (u32, u32, Vec<u8>);

fn run(p: &mut Page, d: Duration) -> (Option<Sent>, Vec<FromEngine>) {
    p.run_until(Instant::now() + d);
    let mut picture = None;
    let mut other = Vec::new();
    for m in p.take_outbox() {
        match m {
            FromEngine::Picture {
                width,
                height,
                bgra,
            } => picture = Some((width, height, bgra)),
            m => other.push(m),
        }
    }
    (picture, other)
}

/// The BGRA of the pixel at (x, y).
fn pixel(picture: &Sent, x: u32, y: u32) -> [u8; 4] {
    let (w, _, bgra) = picture;
    let i = ((y * w + x) * 4) as usize;
    bgra[i..i + 4].try_into().unwrap()
}

const BLUE: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [0, 0, 255, 255];

fn pointer(kind: PointerKind, x: f32, y: f32) -> ToEngine {
    ToEngine::Pointer(Pointer {
        kind,
        x,
        y,
        button: 0,
        buttons: u8::from(kind == PointerKind::Down),
        modifiers: 0,
    })
}

#[test]
fn the_page_is_painted_and_follows_script() {
    let mut p = page();
    p.load_html(
        Url::parse("https://example.test/").unwrap(),
        r#"<body style="margin:0;background:#fff">
           <div id=a style="width:100px;height:50px;background:rgb(0,0,255)"></div>
           </body>"#,
    );
    let (picture, _) = run(&mut p, Duration::from_millis(500));
    let picture = picture.expect("a picture");
    assert_eq!((picture.0, picture.1), (WIDTH, HEIGHT));
    assert_eq!(pixel(&picture, 10, 10), BLUE);
    assert_eq!(pixel(&picture, 200, 10), WHITE);

    // An attribute changed, an element made and inserted by script, and
    // the change after it: each shows.
    p.eval(
        "document.getElementById('a').setAttribute('style', 'width:100px;height:50px;background:rgb(0,255,0)');
         const b = document.createElement('div');
         b.id = 'b';
         b.setAttribute('style', 'position:absolute;left:200px;top:0;width:50px;height:50px;background:rgb(0,0,255)');
         document.body.appendChild(b);",
    )
    .unwrap();
    let (picture, _) = run(&mut p, Duration::from_millis(300));
    let picture = picture.expect("a new picture");
    assert_eq!(pixel(&picture, 10, 10), GREEN);
    assert_eq!(pixel(&picture, 210, 10), BLUE);

    // Removed, and moved into an element made later: the copy follows.
    p.eval(
        "document.getElementById('a').remove();
         const c = document.createElement('div');
         c.setAttribute('style', 'position:absolute;left:0;top:100px');
         c.appendChild(document.getElementById('b'));
         document.body.appendChild(c);",
    )
    .unwrap();
    let (picture, _) = run(&mut p, Duration::from_millis(300));
    let picture = picture.expect("a new picture");
    assert_eq!(pixel(&picture, 10, 10), WHITE);
    assert_eq!(pixel(&picture, 210, 10), WHITE);
    assert_eq!(pixel(&picture, 210, 110), BLUE);
    // Nothing is painted again when nothing changed.
    assert!(run(&mut p, Duration::from_millis(200)).0.is_none());
}

#[test]
fn input_lands_on_what_is_drawn_and_the_cursor_follows_style() {
    let mut p = page();
    p.load_html(
        Url::parse("https://example.test/").unwrap(),
        r#"<body style="margin:0">
           <div id=a style="width:100px;height:50px;cursor:pointer"></div>
           <div id=b style="width:100px;height:50px"><span>text</span></div>
           <script>
             window.hits = [];
             for (const id of ['a', 'b'])
               document.getElementById(id).addEventListener('click', () => hits.push(id));
             document.body.addEventListener('click', e => hits.push('body:' + e.target.localName));
           </script></body>"#,
    );
    run(&mut p, Duration::from_millis(300));
    send(&p, pointer(PointerKind::Move, 10.0, 10.0));
    send(&p, pointer(PointerKind::Down, 10.0, 10.0));
    send(&p, pointer(PointerKind::Up, 10.0, 10.0));
    let (_, msgs) = run(&mut p, Duration::from_millis(200));
    assert!(
        msgs.contains(&FromEngine::Cursor(Cursor::Pointer)),
        "{msgs:?}"
    );
    // The text is a box of its own; the click goes to its element, and
    // bubbles through #b.
    send(&p, pointer(PointerKind::Move, 5.0, 60.0));
    send(&p, pointer(PointerKind::Down, 5.0, 60.0));
    send(&p, pointer(PointerKind::Up, 5.0, 60.0));
    let (_, msgs) = run(&mut p, Duration::from_millis(200));
    assert!(
        msgs.contains(&FromEngine::Cursor(Cursor::Default)),
        "{msgs:?}"
    );
    assert_eq!(p.eval("hits.join()").unwrap(), "a,body:div,b,body:span");
}

/// The request headers a server saw, lower-case names, one map a request.
type Seen = Arc<Mutex<Vec<HashMap<String, String>>>>;

/// Serves `body` at `/style.css` and records the request headers.
fn serve_css(body: &'static str) -> (Url, Seen) {
    serve("text/css", "", body)
}

/// Answers every request with `body` (and `headers`, each line ending in
/// CRLF) and records the request headers.
fn serve(content_type: &'static str, extra: &'static str, body: &'static str) -> (Url, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut headers = HashMap::new();
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).is_err() || h.trim().is_empty() {
                    break;
                }
                if let Some((k, v)) = h.split_once(':') {
                    headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                }
            }
            log.lock().unwrap().push(headers);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (base, seen)
}

#[test]
fn stylesheets_come_through_the_engines_network() {
    let (base, seen) = serve_css("#a { width: 100px; height: 50px; background: rgb(0, 255, 0) }");
    let mut p = page();
    let page_url = base.join("/page").unwrap();
    p.load_html(
        page_url.clone(),
        &format!(
            r#"<link rel=stylesheet href="{}"><body style="margin:0"><div id=a></div></body>"#,
            base.join("/style.css").unwrap()
        ),
    );
    let mut picture = None;
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let (Some(pic), _) = run(&mut p, Duration::from_millis(100)) {
            let green = pixel(&pic, 10, 10) == GREEN;
            picture = Some(pic);
            if green {
                break;
            }
        }
    }
    assert_eq!(pixel(&picture.expect("a picture"), 10, 10), GREEN);
    let seen = seen.lock().unwrap();
    let headers = seen.first().expect("the stylesheet was fetched");
    assert!(
        headers["user-agent"].contains("IRCordWeb/"),
        "{:?}",
        headers["user-agent"]
    );
    assert_eq!(headers["referer"], page_url.as_str());
}

#[test]
fn a_second_document_is_shown_even_if_it_paints_once() {
    let mut p = page();
    p.load_html(
        Url::parse("https://example.test/a").unwrap(),
        r#"<body style="margin:0;background:rgb(0,0,255)"></body>"#,
    );
    let (picture, _) = run(&mut p, Duration::from_millis(300));
    assert_eq!(pixel(&picture.expect("a picture"), 10, 10), BLUE);
    p.load_html(
        Url::parse("https://example.test/b").unwrap(),
        r#"<body style="margin:0;background:rgb(0,255,0)"></body>"#,
    );
    let (picture, _) = run(&mut p, Duration::from_millis(300));
    assert_eq!(pixel(&picture.expect("the second document"), 10, 10), GREEN);
}

#[test]
fn text_changed_after_a_paint_is_painted_again() {
    let mut p = page();
    p.load_html(
        Url::parse("https://example.test/").unwrap(),
        r#"<body style="margin:0;background:#fff"><span id=t style="background:rgb(0,0,255)">a</span></body>"#,
    );
    let (before, _) = run(&mut p, Duration::from_millis(300));
    let before = before.expect("a picture");
    p.eval("document.getElementById('t').firstChild.data = 'a much longer text than before'")
        .unwrap();
    let (after, _) = run(&mut p, Duration::from_millis(300));
    let after = after.expect("a new picture");
    assert_ne!(before.2, after.2);
}

#[test]
fn hover_restyles_and_the_cursor_follows_it() {
    let mut p = page();
    p.load_html(
        Url::parse("https://example.test/").unwrap(),
        r#"<style>
             #h { width: 100px; height: 50px; background: rgb(0, 0, 255) }
             #h:hover { background: rgb(0, 255, 0); cursor: pointer }
           </style>
           <body style="margin:0;background:#fff"><div id=h></div></body>"#,
    );
    let (picture, _) = run(&mut p, Duration::from_millis(300));
    assert_eq!(pixel(&picture.expect("a picture"), 10, 10), BLUE);
    send(&p, pointer(PointerKind::Move, 10.0, 10.0));
    let (picture, msgs) = run(&mut p, Duration::from_millis(300));
    assert_eq!(pixel(&picture.expect("a hovered picture"), 10, 10), GREEN);
    assert!(
        msgs.contains(&FromEngine::Cursor(Cursor::Pointer)),
        "{msgs:?}"
    );
}

/// A system player stand-in: plays a picture of `colour` and `size`, notes
/// what it was asked for.
struct Fake {
    opened: Vec<(String, Headers)>,
    playing: bool,
    seeks: Vec<Duration>,
    position: Duration,
    size: (u32, u32),
    colour: [u8; 4],
    fail: bool,
    /// Players let go of.
    closed: usize,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            opened: Vec::new(),
            playing: false,
            seeks: Vec::new(),
            position: Duration::ZERO,
            size: (32, 18),
            colour: GREEN,
            fail: false,
            closed: 0,
        }
    }
}

type Shared = Arc<Mutex<Fake>>;

struct FakeOpener(Shared);
struct FakeVideo(Shared, Instant);

impl Opener for FakeOpener {
    fn open(
        &self,
        url: &str,
        headers: &Headers,
        _width: u32,
        _height: u32,
    ) -> Result<Box<dyn Video>, String> {
        self.0
            .lock()
            .unwrap()
            .opened
            .push((url.to_string(), headers.clone()));
        Ok(Box::new(FakeVideo(self.0.clone(), Instant::now())))
    }
}

impl Drop for FakeVideo {
    fn drop(&mut self) {
        // Not while a failed test unwinds with the lock.
        if let Ok(mut f) = self.0.lock() {
            f.closed += 1;
        }
    }
}

impl Video for FakeVideo {
    fn play(&self) {
        self.0.lock().unwrap().playing = true;
    }
    fn pause(&self) {
        self.0.lock().unwrap().playing = false;
    }
    fn seek(&self, to: Duration) {
        let mut f = self.0.lock().unwrap();
        f.seeks.push(to);
        f.position = to;
    }
    fn set_volume(&self, _volume: f32) {}
    fn set_muted(&self, _muted: bool) {}
    fn state(&self) -> State {
        let f = self.0.lock().unwrap();
        if f.fail {
            State::Failed
        } else if f.playing {
            State::Playing
        } else {
            State::Paused
        }
    }
    fn position(&self) -> Duration {
        self.0.lock().unwrap().position
    }
    fn duration(&self) -> Option<Duration> {
        Some(Duration::from_secs(10))
    }
    fn frame(&self, after: u64) -> Option<Frame> {
        // A new picture every 100 ms.
        let serial = self.1.elapsed().as_millis() as u64 / 100 + 1;
        let f = self.0.lock().unwrap();
        let (w, h) = f.size;
        (serial > after).then(|| Frame {
            width: w,
            height: h,
            bgra: f.colour.repeat((w * h) as usize),
            serial,
        })
    }
    fn natural_size(&self) -> Option<(u32, u32)> {
        Some((320, 180))
    }
}

fn player(fake: &Shared) -> Option<video::Openers> {
    let shared = fake.clone();
    Some(Rc::new(move || {
        Ok(Box::new(FakeOpener(shared.clone())) as Box<dyn Opener>)
    }))
}

fn fallbacks(msgs: &[FromEngine]) -> usize {
    msgs.iter()
        .filter(|m| matches!(m, FromEngine::Fallback(_)))
        .count()
}

/// Run until `condition` (script) holds, for at most 5 s.
fn run_until(p: &mut Page, condition: &str) -> Vec<FromEngine> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut msgs = Vec::new();
    while Instant::now() < deadline {
        msgs.extend(run(p, Duration::from_millis(50)).1);
        if p.eval(condition).unwrap() == "true" {
            return msgs;
        }
    }
    panic!("never: {condition}: {:?}", p.eval("String(window.log)"));
}

const LOG: &str = "<script>
  window.log = [];
  const v = document.getElementById('v');
  for (const t of ['loadstart', 'loadedmetadata', 'canplay', 'play', 'playing', 'pause', 'seeking', 'seeked', 'error'])
    v.addEventListener(t, e => log.push(e.type));
</script>";

#[test]
fn a_video_plays_pauses_and_seeks_under_the_page() {
    let fake = Shared::default();
    let mut p = page_with(player(&fake));
    p.load_html(
        Url::parse("https://example.test/embed").unwrap(),
        &format!(
            r#"<body style="margin:0;background:#fff">
           <video id=v style="display:block;width:320px;height:180px"></video>
           <div style="position:absolute;left:0;top:160px;width:320px;height:20px;background:rgb(0,0,255)"></div>
           {LOG}</body>"#
        ),
    );
    run(&mut p, Duration::from_millis(300));
    // What the player does: the binding takes it to the system's player.
    p.eval(
        "v.src = 'https://media.test/v.mp4';
         v.play().then(() => log.push('resolved'));",
    )
    .unwrap();
    let msgs = run_until(&mut p, "log.includes('resolved')");
    assert_eq!(fallbacks(&msgs), 0, "{msgs:?}");
    // `play` comes as play() is called, before the metadata, as in a browser.
    assert_eq!(
        p.eval("log.join()").unwrap(),
        "loadstart,play,loadedmetadata,canplay,playing,resolved"
    );
    assert_eq!(
        p.eval(
            "[v.paused, v.duration, v.videoWidth, v.videoHeight, v.readyState, v.currentSrc].join()"
        )
        .unwrap(),
        "false,10,320,180,4,https://media.test/v.mp4"
    );
    let (picture, _) = run(&mut p, Duration::from_millis(300));
    let picture = picture.expect("a picture");
    // The video's picture where the video is, the page's bar over it, the
    // page elsewhere.
    assert_eq!(pixel(&picture, 100, 50), GREEN);
    assert_eq!(pixel(&picture, 100, 170), BLUE);
    assert_eq!(pixel(&picture, 360, 50), WHITE);
    {
        let fake = fake.lock().unwrap();
        let (url, headers) = fake.opened.first().expect("the player was opened");
        assert_eq!(url, "https://media.test/v.mp4");
        assert!(
            headers
                .user_agent
                .as_deref()
                .unwrap()
                .contains("IRCordWeb/"),
            "{headers:?}"
        );
        // Another origin hears only where the page is from.
        assert_eq!(headers.referer.as_deref(), Some("https://example.test/"));
        assert!(fake.playing);
    }

    p.eval("v.pause()").unwrap();
    run_until(&mut p, "log.includes('pause')");
    assert!(!fake.lock().unwrap().playing);
    assert_eq!(p.eval("v.paused").unwrap(), "true");

    p.eval("v.currentTime = 5").unwrap();
    run_until(&mut p, "log.includes('seeked')");
    assert_eq!(fake.lock().unwrap().seeks, [Duration::from_secs(5)]);
    assert_eq!(
        p.eval("[v.currentTime, v.seeking].join()").unwrap(),
        "5,false"
    );

    // Playing again, then the app stops showing the page: the video
    // pauses, and the page hears it.
    p.eval("log.length = 0; v.play()").unwrap();
    run_until(&mut p, "log.includes('playing')");
    assert!(fake.lock().unwrap().playing);
    send(&p, ToEngine::Shown(false));
    run_until(&mut p, "log.includes('pause')");
    assert!(!fake.lock().unwrap().playing);
}

#[test]
fn a_video_taken_out_of_the_document_pauses() {
    let fake = Shared::default();
    let mut p = page_with(player(&fake));
    p.load_html(
        Url::parse("https://example.test/").unwrap(),
        &format!("<video id=v src='https://media.test/v.mp4'></video>{LOG}"),
    );
    run(&mut p, Duration::from_millis(200));
    p.eval("v.play()").unwrap();
    run_until(&mut p, "log.includes('playing')");
    p.eval("v.remove()").unwrap();
    run_until(&mut p, "log.includes('pause')");
    assert!(!fake.lock().unwrap().playing);
}

#[test]
fn a_video_is_sized_fitted_clipped_and_letterboxed_as_styled() {
    let fake = Shared::default();
    let mut p = page_with(player(&fake));
    // #n has no size of its own: the player's natural size (320x180).
    // #c letterboxes a 16:9 picture in a wide box, on its own background;
    // #f fills the same box; #k (16:9) is cut by its parent at 80 px.
    p.load_html(
        Url::parse("https://example.test/").unwrap(),
        r#"<body style="margin:0;background:#fff">
           <video id=n style="position:absolute;left:0;top:0"></video>
           <video id=c style="position:absolute;left:0;top:190px;width:300px;height:50px;background:rgb(255,0,0)"></video>
           <div style="position:absolute;left:0;top:250px;width:80px;height:45px;overflow:hidden">
             <video id=k style="display:block;width:160px;height:90px"></video></div>
           <video id=f style="position:absolute;left:0;top:310px;width:300px;height:50px;object-fit:fill"></video>
           <script>
             window.started = 0;
             for (const id of ['n', 'c', 'k', 'f']) {
               const v = document.getElementById(id);
               v.src = 'https://media.test/v.mp4';
               v.play().then(() => started++);
             }
           </script></body>"#,
    );
    send(
        &p,
        ToEngine::Viewport {
            width: WIDTH,
            height: 400,
            scale: 1.0,
        },
    );
    run_until(&mut p, "started === 4");
    let (picture, _) = run(&mut p, Duration::from_millis(300));
    let picture = picture.expect("a picture");
    assert_eq!(pixel(&picture, 310, 170), GREEN, "natural size");
    assert_eq!(pixel(&picture, 5, 215), RED, "letterbox");
    assert_eq!(pixel(&picture, 150, 215), GREEN, "contained");
    assert_eq!(pixel(&picture, 5, 335), GREEN, "filled");
    assert_eq!(pixel(&picture, 40, 270), GREEN, "inside the clip");
    assert_eq!(pixel(&picture, 120, 270), WHITE, "outside the clip");
}

#[test]
fn a_failing_video_shows_the_card_once() {
    let fake = Shared::default();
    let mut p = page_with(player(&fake));
    p.load_html(
        Url::parse("https://example.test/").unwrap(),
        &format!(
            "<video id=v src='https://media.test/a.mp4'></video>
             <video id=w src='https://media.test/b.mp4'></video>{LOG}"
        ),
    );
    run(&mut p, Duration::from_millis(200));
    p.eval("v.play(); document.getElementById('w').play()")
        .unwrap();
    run_until(&mut p, "log.includes('playing')");
    fake.lock().unwrap().fail = true;
    let msgs = run_until(&mut p, "log.includes('error')");
    let mut all = msgs;
    all.extend(run(&mut p, Duration::from_millis(300)).1);
    assert_eq!(fallbacks(&all), 1, "{all:?}");
}

#[test]
fn a_system_without_video_shows_the_card_once() {
    let mut p = page_with(Some(Rc::new(|| {
        Err("this system plays no video here".into())
    })));
    p.load_html(
        Url::parse("https://example.test/").unwrap(),
        "<video id=v></video><video id=w></video>
         <script>
           window.rejected = [];
           for (const id of ['v', 'w']) {
             const e = document.getElementById(id);
             e.src = 'https://media.test/v.mp4';
             e.play().catch(x => rejected.push(x.name));
           }
         </script>",
    );
    let (_, msgs) = run(&mut p, Duration::from_millis(300));
    assert_eq!(
        msgs,
        vec![FromEngine::Fallback(
            "this system plays no video here".into()
        )]
    );
    assert_eq!(
        p.eval("rejected.join()").unwrap(),
        "NotSupportedError,NotSupportedError"
    );
}

#[test]
fn the_player_gets_the_pages_cookies() {
    let (base, _) = serve("text/plain", "Set-Cookie: s=1; HttpOnly; Path=/\r\n", "ok");
    let fake = Shared::default();
    let mut p = page_with(player(&fake));
    p.load_html(base.join("/page").unwrap(), "<video id=v></video><script>window.got = false; fetch('/c').then(r => r.text()).then(() => got = true);</script>");
    let deadline = Instant::now() + Duration::from_secs(5);
    run(&mut p, Duration::from_millis(50));
    while p.eval("got").unwrap() != "true" && Instant::now() < deadline {
        run(&mut p, Duration::from_millis(50));
    }
    p.eval(&format!(
        "document.getElementById('v').src = '{}'; document.getElementById('v').play()",
        base.join("/v.mp4").unwrap()
    ))
    .unwrap();
    run(&mut p, Duration::from_millis(300));
    let fake = fake.lock().unwrap();
    let (_, headers) = fake.opened.first().expect("the player was opened");
    assert_eq!(headers.cookie.as_deref(), Some("s=1"));
}

/// Counts the renderer's updates: each is a rendering opportunity.
struct Counting(BlitzRenderer, Arc<AtomicUsize>);

impl Renderer for Counting {
    fn set_viewport(&mut self, v: render::Viewport) {
        self.0.set_viewport(v)
    }
    fn update(&mut self, dom: &Dom, document: NodeId, mutations: &[Mutation]) {
        self.1.fetch_add(1, Ordering::Relaxed);
        self.0.update(dom, document, mutations)
    }
    fn paint(&mut self, dom: &Dom) -> Option<render::Picture> {
        self.0.paint(dom)
    }
    fn hit_test(&self, dom: &Dom, x: f32, y: f32) -> Option<NodeId> {
        self.0.hit_test(dom, x, y)
    }
    fn border_box(&self, dom: &Dom, node: NodeId) -> Option<render::Rect> {
        self.0.border_box(dom, node)
    }
    fn needs_frame(&self) -> bool {
        self.0.needs_frame()
    }
    fn take_resource_requests(&mut self) -> Vec<render::ResourceRequest> {
        self.0.take_resource_requests()
    }
    fn finish_resource(&mut self, id: u64, result: Result<render::Resource, String>) {
        self.0.finish_resource(id, result)
    }
    fn set_pointer(&mut self, at: Option<(f32, f32)>) {
        self.0.set_pointer(at)
    }
    fn cursor_at(&self, x: f32, y: f32) -> Cursor {
        self.0.cursor_at(x, y)
    }
    fn set_media_size(&mut self, node: NodeId, width: u32, height: u32) {
        self.0.set_media_size(node, width, height)
    }
    fn media_layers(&self) -> Vec<render::MediaLayer> {
        self.0.media_layers()
    }
}

#[test]
fn a_hidden_playing_video_does_not_keep_the_page_painting() {
    let fake = Shared::default();
    let updates = Arc::new(AtomicUsize::new(0));
    let mut p = page_from(Config {
        allow: Box::new(|_| true),
        video: player(&fake),
        renderer: Box::new(Counting(BlitzRenderer::new(), updates.clone())),
        ..Config::default()
    });
    p.load_html(
        Url::parse("https://example.test/").unwrap(),
        &format!("<video id=v style='display:none' src='https://media.test/v.mp4'></video>{LOG}"),
    );
    run(&mut p, Duration::from_millis(200));
    p.eval("v.play()").unwrap();
    run_until(&mut p, "log.includes('playing')");
    let before = updates.load(Ordering::Relaxed);
    let (picture, _) = run(&mut p, Duration::from_secs(1));
    let frames = updates.load(Ordering::Relaxed) - before;
    assert!(picture.is_none());
    // Script's own changes and the player's events make a few; not one
    // every 16 ms.
    assert!(frames < 20, "{frames} rendering opportunities in 1 s");
}

/// `bytes` as a script array.
fn js_bytes(bytes: &[u8]) -> String {
    let list: Vec<String> = bytes.iter().map(u8::to_string).collect();
    format!("new Uint8Array([{}])", list.join(","))
}

#[test]
fn a_media_source_plays_here_beside_the_system_player() {
    use ircord_web_media::mse::testdata::mp4::{self, S};
    let fake = Shared::default();
    let mut p = page_from(Config {
        allow: Box::new(|_| true),
        video: player(&fake),
        media: ircord_web::media::MediaMode::Adaptive,
        ..Config::default()
    });
    p.load_html(
        Url::parse("https://example.test/embed").unwrap(),
        &format!(
            r#"<body style="margin:0"><video id=v style="display:block;width:320px;height:180px"></video>{LOG}</body>"#
        ),
    );
    run(&mut p, Duration::from_millis(300));
    let init = mp4::init(&[mp4::video(1, 90_000)], None);
    let samples: Vec<S> = (0..30)
        .map(|i| {
            if i == 0 {
                S::key(3000, 400)
            } else {
                S::delta(3000, 100)
            }
        })
        .collect();
    let segment = mp4::segment(1, 0, &samples);
    // play() at once, before the media source is even open: the element
    // stays off the system's player.
    p.eval(&format!(
        "const ms = new MediaSource();
         ms.addEventListener('sourceopen', () => {{
           const sb = ms.addSourceBuffer('video/mp4; codecs=\"avc1.4d401f\"');
           sb.appendBuffer({});
           sb.addEventListener('updateend', () => sb.appendBuffer({}), {{ once: true }});
         }}, {{ once: true }});
         v.src = URL.createObjectURL(ms);
         v.play().then(() => log.push('resolved'));",
        js_bytes(&init),
        js_bytes(&segment),
    ))
    .unwrap();
    let msgs = run_until(&mut p, "log.includes('resolved') && v.currentTime > 0.2");
    assert_eq!(fallbacks(&msgs), 0, "{msgs:?}");
    assert!(
        fake.lock().unwrap().opened.is_empty(),
        "the system's player opened"
    );
    assert_eq!(
        p.eval("[v.videoWidth, v.videoHeight, v.readyState >= 3].join()")
            .unwrap(),
        "1280,720,true"
    );
    // A plain URL afterwards goes to the system's player again.
    p.eval("v.src = 'https://media.test/v.mp4'; v.play();")
        .unwrap();
    run_until(&mut p, "v.videoWidth == 320");
    assert_eq!(fake.lock().unwrap().opened.len(), 1);
}

/// What [`Painting`] decoders did.
#[derive(Default)]
struct Painted {
    playing: bool,
}

/// Decoders that decode nothing (a [`Measure`] clock) but show a red
/// picture, a new one each time they are asked.
#[derive(Clone, Default)]
struct Painting(Rc<RefCell<Painted>>);

struct PaintingDecoder(Rc<RefCell<Painted>>, Box<dyn Decoder>, u64);

impl Decoders for Painting {
    fn supports(&self, query: &CodecQuery) -> bool {
        Measure::default().supports(query)
    }
    fn open(&self) -> Result<Box<dyn Decoder>, String> {
        Ok(Box::new(PaintingDecoder(
            self.0.clone(),
            Measure::default().open()?,
            0,
        )))
    }
}

impl Decoder for PaintingDecoder {
    fn configure(&mut self, track: &TrackInfo) -> Result<(), String> {
        self.1.configure(track)
    }
    fn push(&mut self, frame: &CodedFrame) {
        self.1.push(frame)
    }
    fn flush(&mut self, at: f64) {
        self.1.flush(at)
    }
    fn end_of_stream(&mut self) {
        self.1.end_of_stream()
    }
    fn set_playing(&mut self, playing: bool) {
        self.0.borrow_mut().playing = playing;
        self.1.set_playing(playing)
    }
    fn set_rate(&mut self, rate: f64) {
        self.1.set_rate(rate)
    }
    fn set_volume(&mut self, volume: f64, muted: bool) {
        self.1.set_volume(volume, muted)
    }
    fn position(&mut self) -> f64 {
        self.1.position()
    }
    fn picture(&mut self, after: u64) -> Option<Frame> {
        self.2 += 1;
        (self.2 > after).then(|| Frame {
            width: 32,
            height: 18,
            bgra: RED.repeat(32 * 18),
            serial: self.2,
        })
    }
    fn error(&self) -> Option<String> {
        self.1.error()
    }
}

/// A page in `MediaMode::Adaptive` beside the system's player `fake`,
/// its media sources on `decoders` (else `Measure`), a 320×180 `<video
/// id=v>` at the top left logging its events.
fn adaptive_page(fake: &Shared, decoders: Option<Painting>) -> Page {
    let mut p = page_from(Config {
        allow: Box::new(|_| true),
        video: player(fake),
        media: ircord_web::media::MediaMode::Adaptive,
        decoders: decoders.map(|d| Rc::new(d) as Rc<dyn Decoders>),
        ..Config::default()
    });
    p.load_html(
        Url::parse("https://example.test/embed").unwrap(),
        &format!(
            r#"<body style="margin:0;background:#fff"><video id=v style="display:block;width:320px;height:180px"></video>{LOG}</body>"#
        ),
    );
    run(&mut p, Duration::from_millis(300));
    p
}

/// Script that gives `v` a media source `ms` with one second of H.264
/// (through `how`: `src` or `srcObject`), plays it, and logs `resolved`.
fn play_media_source(how: &str) -> String {
    use ircord_web_media::mse::testdata::mp4::{self, S};
    let init = mp4::init(&[mp4::video(1, 90_000)], None);
    let samples: Vec<S> = (0..30)
        .map(|i| {
            if i == 0 {
                S::key(3000, 400)
            } else {
                S::delta(3000, 100)
            }
        })
        .collect();
    let segment = mp4::segment(1, 0, &samples);
    let attach = if how == "srcObject" {
        "v.srcObject = ms;"
    } else {
        "v.src = URL.createObjectURL(ms);"
    };
    format!(
        "window.ms = new MediaSource();
         ms.addEventListener('sourceclose', () => log.push('sourceclose'));
         ms.addEventListener('sourceopen', () => {{
           const sb = ms.addSourceBuffer('video/mp4; codecs=\"avc1.4d401f\"');
           window.sb = sb;
           sb.appendBuffer({});
           sb.addEventListener('updateend', () => sb.appendBuffer({}), {{ once: true }});
         }}, {{ once: true }});
         {attach}
         v.play().then(() => log.push('resolved'));",
        js_bytes(&init),
        js_bytes(&segment),
    )
}

#[test]
fn a_media_source_shows_its_decoders_pictures_and_pauses_when_hidden() {
    let fake = Shared::default();
    let painting = Painting::default();
    let mut p = adaptive_page(&fake, Some(painting.clone()));
    p.eval(&play_media_source("src")).unwrap();
    let msgs = run_until(&mut p, "log.includes('resolved') && v.currentTime > 0.2");
    assert_eq!(fallbacks(&msgs), 0, "{msgs:?}");
    assert!(painting.0.borrow().playing);
    // The decoder's picture where the video is, the page elsewhere.
    let (picture, _) = run(&mut p, Duration::from_millis(300));
    let picture = picture.expect("a picture");
    assert_eq!(pixel(&picture, 100, 50), RED);
    assert_eq!(pixel(&picture, 360, 50), WHITE);
    assert!(fake.lock().unwrap().opened.is_empty());
    // The app stops showing the page: it pauses, and its decoder stops.
    send(&p, ToEngine::Shown(false));
    run_until(&mut p, "log.includes('pause')");
    assert_eq!(p.eval("v.paused").unwrap(), "true");
    assert!(!painting.0.borrow().playing);
}

#[test]
fn a_failing_media_source_shows_the_card_once() {
    let fake = Shared::default();
    let mut p = adaptive_page(&fake, None);
    p.eval(&play_media_source("src")).unwrap();
    let mut msgs = run_until(&mut p, "log.includes('resolved')");
    // A box shorter than its own header.
    p.eval("sb.appendBuffer(new Uint8Array([0, 0, 0, 4, 109, 111, 111, 102]))")
        .unwrap();
    msgs.extend(run_until(&mut p, "log.includes('error')"));
    msgs.extend(run(&mut p, Duration::from_millis(300)).1);
    assert_eq!(fallbacks(&msgs), 1, "{msgs:?}");
}

#[test]
fn a_video_given_a_media_source_lets_go_of_the_system_player() {
    let fake = Shared::default();
    let mut p = adaptive_page(&fake, None);
    p.eval("v.src = 'https://media.test/v.mp4'; v.play();")
        .unwrap();
    run_until(&mut p, "log.includes('playing')");
    assert!(fake.lock().unwrap().playing);
    p.eval(&play_media_source("src")).unwrap();
    let msgs = run_until(&mut p, "log.includes('resolved') && v.currentTime > 0.2");
    assert_eq!(fallbacks(&msgs), 0, "{msgs:?}");
    let (opened, closed) = {
        let f = fake.lock().unwrap();
        (f.opened.len(), f.closed)
    };
    assert_eq!((opened, closed), (1, 1), "players opened and let go of");
}

#[test]
fn clearing_src_object_detaches_the_media_source() {
    let fake = Shared::default();
    let mut p = adaptive_page(&fake, None);
    p.eval(&play_media_source("srcObject")).unwrap();
    run_until(&mut p, "log.includes('resolved') && v.currentTime > 0.2");
    p.eval("v.srcObject = null").unwrap();
    let msgs = run_until(&mut p, "log.includes('sourceclose')");
    assert_eq!(fallbacks(&msgs), 0, "{msgs:?}");
    assert_eq!(
        p.eval("[ms.readyState, v.paused, v.networkState, v.srcObject].join()")
            .unwrap(),
        "closed,true,0,"
    );
    // Nothing played on, in the shell or on the system's player.
    let t = p.eval("v.currentTime").unwrap();
    run(&mut p, Duration::from_millis(500));
    assert_eq!(p.eval("v.currentTime").unwrap(), t);
    assert!(fake.lock().unwrap().opened.is_empty());
}

/// The frames of an IVF file.
fn ivf(bytes: &[u8]) -> Vec<&[u8]> {
    let header = u16::from_le_bytes([bytes[6], bytes[7]]) as usize;
    let mut at = header;
    let mut frames = Vec::new();
    while at + 12 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        frames.push(&bytes[at + 12..at + 12 + size]);
        at += 12 + size;
    }
    frames
}

#[test]
fn a_media_source_plays_vp9_through_the_engines_own_decoders() {
    use ircord_web_media::mse::testdata::mp4::{self, S};
    // libvpx's ball: a white ball on black, 176×144, a key frame every six.
    let stream = include_bytes!("../../web-decode/tests/data/vp9-176x144.ivf");
    let frames = ivf(stream);
    assert_eq!(frames.len(), 12);
    let samples: Vec<S> = frames
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let size = f.len() as u32;
            if i % 6 == 0 {
                S::key(3000, size)
            } else {
                S::delta(3000, size)
            }
        })
        .collect();
    let data = frames.concat();
    let init = mp4::init(&[mp4::vp9(1, 90_000)], None);
    // The twelve frames five times over: two seconds.
    let segments: Vec<String> = (0..5)
        .map(|i| js_bytes(&mp4::segment_of(1, i * 12 * 3000, &samples, &data)))
        .collect();
    let fake = Shared::default();
    let mut p = page_from(Config {
        allow: Box::new(|_| true),
        video: player(&fake),
        media: ircord_web::media::MediaMode::Adaptive,
        decoders: Some(Rc::new(ircord_web::media::decode::Engine::silent())),
        ..Config::default()
    });
    p.load_html(
        Url::parse("https://example.test/embed").unwrap(),
        &format!(
            r#"<body style="margin:0;background:rgb(255,0,0)"><video id=v style="display:block;width:320px;height:180px"></video>{LOG}</body>"#
        ),
    );
    run(&mut p, Duration::from_millis(300));
    p.eval(&format!(
        "const ms = new MediaSource();
         ms.addEventListener('sourceopen', () => {{
           const sb = ms.addSourceBuffer('video/mp4; codecs=\"vp09.00.40.08\"');
           const parts = [{}, {}];
           const next = () => parts.length ? sb.appendBuffer(parts.shift()) : ms.endOfStream();
           sb.addEventListener('updateend', next);
           next();
         }}, {{ once: true }});
         v.src = URL.createObjectURL(ms);
         v.play().then(() => log.push('resolved'));",
        js_bytes(&init),
        segments.join(", "),
    ))
    .unwrap();
    let msgs = run_until(&mut p, "log.includes('resolved') && v.currentTime > 0.3");
    assert_eq!(fallbacks(&msgs), 0, "{msgs:?}");
    assert!(fake.lock().unwrap().opened.is_empty());
    let (picture, _) = run(&mut p, Duration::from_millis(300));
    let picture = picture.expect("a picture");
    // The decoded picture's black where the video is; the page's red
    // (which shows through the video's box without a picture) beside it.
    let dark = (0..180)
        .flat_map(|y| (0..320).map(move |x| (x, y)))
        .filter(|&(x, y)| pixel(&picture, x, y)[..3].iter().all(|c| *c < 64))
        .count();
    assert!(
        dark > 320 * 180 / 2,
        "{dark} dark pixels in the video's box"
    );
    assert_eq!(pixel(&picture, 360, 50), RED);
    // It plays on to the end.
    run_until(&mut p, "v.ended");
    assert_eq!(p.eval("v.error").unwrap(), "null");
}
