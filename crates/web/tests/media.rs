//! The media element shell and Media Source Extensions: a `<video>`
//! fetches a fast-start MP4 in ranges, learns its duration and size, keeps
//! time while it plays; with `MediaMode::Adaptive` a `MediaSource` takes
//! fragmented MP4 and WebM to the specification, and plays through
//! decoders that decode nothing (`Measure`).

mod support;

use std::time::Duration;

use ircord_web::Config;
use ircord_web::media::MediaMode;
use ircord_web_media::mse::testdata::mp4::{self, S};
use ircord_web_media::mse::testdata::webm::{self, B};
use support::{Reply, page, page_with, serve, settle};

fn mp4_box(ty: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    v.extend_from_slice(ty);
    v.extend_from_slice(body);
    v
}

fn full(flags: u32, rest: &[u8]) -> Vec<u8> {
    let mut v = flags.to_be_bytes().to_vec();
    v.extend_from_slice(rest);
    v
}

/// `ftyp` and `moov`: one 640×360 track at `timescale`, a movie of
/// `seconds` (0: unknown, as fragmented files say).
fn header(timescale: u32, seconds: u32) -> Vec<u8> {
    let mut mvhd = vec![0u8; 8];
    mvhd.extend_from_slice(&1000u32.to_be_bytes());
    mvhd.extend_from_slice(&(seconds * 1000).to_be_bytes());
    mvhd.extend_from_slice(&[0; 80]);
    let mut tkhd = vec![0u8; 8];
    tkhd.extend_from_slice(&1u32.to_be_bytes());
    tkhd.extend_from_slice(&[0; 60]);
    tkhd.extend_from_slice(&(640u32 << 16).to_be_bytes());
    tkhd.extend_from_slice(&(360u32 << 16).to_be_bytes());
    let mut mdhd = vec![0u8; 8];
    mdhd.extend_from_slice(&timescale.to_be_bytes());
    mdhd.extend_from_slice(&[0; 8]);
    let trak = mp4_box(
        b"trak",
        &[
            mp4_box(b"tkhd", &full(3, &tkhd)),
            mp4_box(b"mdia", &mp4_box(b"mdhd", &full(0, &mdhd))),
        ]
        .concat(),
    );
    let moov = mp4_box(b"moov", &[mp4_box(b"mvhd", &full(0, &mvhd)), trak].concat());
    [mp4_box(b"ftyp", b"isom\0\0\0\0isomavc1"), moov].concat()
}

#[test]
fn without_adaptive_there_is_no_media_source() {
    let mut p = page();
    let out = p
        .eval(
            "const v = document.createElement('video');
             [typeof MediaSource, typeof SourceBuffer, v instanceof HTMLVideoElement, v instanceof HTMLMediaElement,
              v.canPlayType('video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"'), v.canPlayType('video/webm; codecs=\"vp9\"'),
              v.paused, v.readyState, v.networkState, isNaN(v.duration), v.buffered.length,
              document.createElement('audio') instanceof HTMLAudioElement, HTMLMediaElement.HAVE_ENOUGH_DATA].join()",
        )
        .unwrap();
    assert_eq!(
        out,
        "undefined,undefined,true,true,probably,,true,0,0,true,0,true,4"
    );
}

#[test]
fn a_progressive_video_loads_in_ranges_and_keeps_time() {
    // A fast-start MP4 of 8 s: the header, then 600 kB of samples.
    let mut file = header(1000, 8);
    file.extend(mp4_box(b"mdat", &vec![1u8; 600_000]));
    let len = file.len();
    let server = serve(vec![Reply::ok("/v.mp4", "video/mp4", file).ranged()]);
    let mut p = support::at(server.url("page"));
    let out = settle(
        &mut p,
        "window.log = [];
         const v = document.createElement('video');
         document.body.appendChild(v);
         for (const t of ['loadstart', 'durationchange', 'resize', 'loadedmetadata', 'loadeddata', 'canplay', 'canplaythrough', 'play', 'playing', 'pause'])
           v.addEventListener(t, () => log.push(t));
         v.src = '/v.mp4';
         window.v = v;",
        "log.includes('canplaythrough')",
        "[log.join(' '), v.duration, v.videoWidth + 'x' + v.videoHeight, v.readyState, v.buffered.length, v.buffered.end(0), v.currentSrc.endsWith('/v.mp4')].join(' | ')",
    );
    assert_eq!(
        out,
        "loadstart durationchange resize loadedmetadata loadeddata canplay canplaythrough | 8 | 640x360 | 4 | 1 | 8 | true"
    );
    let first = server.request("/v.mp4");
    assert_eq!(first.headers["range"], "bytes=0-2097151");
    assert!(first.headers["user-agent"].contains("IRCordWeb/"));
    assert!(p.diagnostics().media_bytes >= len as u64);

    let out = settle(
        &mut p,
        "window.played = null; v.play().then(() => window.played = 'resolved');",
        "v.currentTime > 0.6",
        "[window.played, v.paused, log.slice(-2).join(' ')].join()",
    );
    assert_eq!(out, "resolved,false,play playing");
    let out = settle(
        &mut p,
        "v.pause(); v.currentTime = 7.9;",
        "log.includes('pause') && !v.seeking",
        "[v.paused, v.currentTime, v.ended].join()",
    );
    assert_eq!(out, "true,7.9,false");
    let out = settle(
        &mut p,
        "window.ended = 0; v.onended = () => window.ended++; v.play();",
        "window.ended > 0",
        "[v.ended, v.paused, v.currentTime].join()",
    );
    assert_eq!(out, "true,true,8");
}

/// The `Range` headers of the requests for `path`, in the order sent.
fn ranges(server: &support::Server, path: &str) -> Vec<String> {
    server
        .requests(path)
        .into_iter()
        .map(|r| r.headers["range"].clone())
        .collect()
}

#[test]
fn a_long_video_is_fetched_in_ranges_and_a_far_seek_starts_over_there() {
    // 10 s in 5 MB: within the 30 s fetched ahead, so all of it, in three
    // contiguous ranges.
    let mut short = header(1000, 10);
    short.extend(mp4_box(b"mdat", &vec![1u8; 5_000_000]));
    let short_len = short.len();
    // 100 s in 5 MB, `preload=metadata`: one range, then a far seek while
    // paused fetches from its byte estimate.
    let mut long = header(1000, 100);
    long.extend(mp4_box(b"mdat", &vec![1u8; 5_000_000]));
    let long_len = long.len();
    let server = serve(vec![
        Reply::ok("/short.mp4", "video/mp4", short).ranged(),
        Reply::ok("/long.mp4", "video/mp4", long).ranged(),
    ]);
    let mut p = support::at(server.url("page"));
    let out = settle(
        &mut p,
        "const s = document.createElement('video'); s.src = '/short.mp4'; window.s = s;",
        "s.buffered.length === 1 && s.buffered.end(0) === 10",
        "[s.buffered.start(0), s.buffered.end(0), s.readyState].join()",
    );
    assert_eq!(out, "0,10,4");
    assert_eq!(
        ranges(&server, "/short.mp4"),
        [
            "bytes=0-2097151".to_string(),
            "bytes=2097152-4194303".into(),
            format!("bytes=4194304-{}", short_len - 1),
        ]
    );

    let out = settle(
        &mut p,
        "const l = document.createElement('video'); l.preload = 'metadata'; l.src = '/long.mp4'; window.l = l;",
        "l.readyState >= 1",
        "[l.duration, l.paused].join()",
    );
    assert_eq!(out, "100,true");
    p.run_until(std::time::Instant::now() + Duration::from_millis(500));
    assert_eq!(ranges(&server, "/long.mp4"), ["bytes=0-2097151"]);
    let out = settle(
        &mut p,
        "window.sought = 0; l.onseeked = () => sought++; l.currentTime = 90;",
        "window.sought > 0",
        "[l.seeking, l.readyState >= 2, l.currentTime, l.paused].join()",
    );
    assert_eq!(out, "false,true,90,true");
    let at = (90.0 / 100.0 * long_len as f64) as usize;
    assert_eq!(
        ranges(&server, "/long.mp4")[1],
        format!("bytes={at}-{}", (at + (2 << 20) - 1).min(long_len - 1))
    );
}

#[test]
fn a_missing_video_is_a_media_error() {
    let server = serve(vec![Reply::ok("/page.html", "text/html", "<p>")]);
    let mut p = support::at(server.url("page"));
    let out = settle(
        &mut p,
        "window.err = null; window.rejected = null;
         const v = document.createElement('video');
         v.onerror = () => window.err = v.error.code;
         v.src = '/missing.mp4';
         v.play().catch(e => window.rejected = e.name);",
        "window.err !== null && window.rejected !== null",
        "[window.err, window.rejected, v.networkState].join()",
    );
    assert_eq!(out, "4,NotSupportedError,3");
}

#[test]
fn a_src_it_cannot_take_starts_loading_then_fails() {
    let mut p = page();
    let out = settle(
        &mut p,
        "window.log = [];
         const v = document.createElement('video');
         for (const t of ['loadstart', 'error']) v.addEventListener(t, () => log.push(t));
         v.src = 'data:video/mp4,x';",
        "log.includes('error')",
        "[log.join(' '), v.error.code, v.networkState].join()",
    );
    assert_eq!(out, "loadstart error,4,3");
}

/// A page in `MediaMode::Adaptive`, its media sources on the decoders
/// that decode nothing (`Measure`), at a server with `replies`.
fn adaptive(replies: Vec<Reply>) -> (support::Server, ircord_web::Page) {
    let server = serve(replies);
    let mut p = page_with(Config {
        media: MediaMode::Adaptive,
        ..Config::default()
    });
    p.load_html(server.url("page"), "<body></body>");
    p.run_until_idle(Duration::from_secs(5));
    (server, p)
}

/// Thirty frames a second at 90 kHz, a key frame each second.
fn second(start: u64) -> Vec<u8> {
    let samples: Vec<S> = (0..30)
        .map(|i| {
            if i == 0 {
                S::key(3000, 400)
            } else {
                S::delta(3000, 100)
            }
        })
        .collect();
    mp4::segment(1, start * 90_000, &samples)
}

const APPEND: &str = "const append = (sb, part) => new Promise(r => {
       const seen = [];
       for (const t of ['updatestart', 'update', 'updateend', 'error', 'abort'])
         sb.addEventListener(t, () => seen.push(t));
       sb.addEventListener('updateend', () => r(seen.join(' ')), { once: true });
       sb.appendBuffer(part);
     });
     const get = async path => new Uint8Array(await (await fetch(path)).arrayBuffer());";

#[test]
fn types_are_answered_for_what_the_decoders_decode() {
    let (_server, mut p) = adaptive(Vec::new());
    let out = p
        .eval(
            "['video/mp4; codecs=\"avc1.4d401f\"', 'video/webm; codecs=\"vp9\"', 'video/webm; codecs=\"vp09.00.40.08\"',
              'audio/webm; codecs=\"opus\"', 'audio/mp4; codecs=\"mp4a.40.2\"', 'video/mp4; codecs=\"av01.0.05M.08\"',
              'video/mp4', 'audio/webm; codecs=\"vorbis\"', 'video/mp4; codecs=\"av99.0.05M.08\"', 'audio/webm; codecs=\"vp9\"',
              'video/mp4; codecs=\"avc1.4d401f\"; width=99999', 'video/mp4; codecs=\"avc1.4d401f\"; framerate=60',
              'video/mp4; codecs=\"avc1.4d401f\"; eotf=catavision', 'video/ogg', '']
             .map(t => MediaSource.isTypeSupported(t) ? 1 : 0).join('')",
        )
        .unwrap();
    assert_eq!(out, "111111100000100");
}

#[test]
fn a_media_source_plays_fragmented_mp4_as_the_specification_says() {
    let (_server, mut p) = adaptive(vec![
        Reply::ok(
            "/init",
            "video/mp4",
            mp4::init(&[mp4::video(1, 90_000)], None),
        ),
        Reply::ok("/s0", "video/mp4", second(0)),
        Reply::ok("/s1", "video/mp4", second(1)),
    ]);
    let script = format!(
        "window.log = []; window.ready = false;
         {APPEND}
         const ms = new MediaSource();
         const v = document.createElement('video');
         document.body.appendChild(v);
         window.v = v; window.ms = ms;
         for (const t of ['loadedmetadata', 'canplay', 'ended', 'resize'])
           v.addEventListener(t, () => log.push(t));
         ms.addEventListener('sourceopen', async () => {{
           log.push('open ' + ms.readyState);
           const sb = ms.addSourceBuffer('video/mp4; codecs=\"avc1.4d401f\"');
           window.sb = sb;
           ms.activeSourceBuffers.onaddsourcebuffer = () => log.push('active');
           const events = await append(sb, await get('/init'));
           log.push('init: ' + events + ' | ' + ms.duration + ' ' + v.readyState + ' ' + v.videoWidth + 'x' + v.videoHeight);
           const s0 = await get('/s0');
           sb.appendBuffer(s0);
           let busy = 'none';
           try {{ sb.appendBuffer(s0) }} catch (e) {{ busy = e.name }}
           log.push('busy: ' + busy);
           await new Promise(r => sb.addEventListener('updateend', r, {{ once: true }}));
           await append(sb, await get('/s1'));
           log.push('ranges ' + sb.buffered.length + ' ' + sb.buffered.start(0) + '-' + sb.buffered.end(0));
           let shorter = 'none';
           try {{ ms.duration = 1 }} catch (e) {{ shorter = e.name }}
           log.push('shorter: ' + shorter);
           ms.endOfStream();
           window.ready = true;
         }}, {{ once: true }});
         v.src = URL.createObjectURL(ms);",
    );
    let out = settle(
        &mut p,
        &script,
        "window.ready",
        "log.join(' | ') + ' | ' + [ms.readyState, ms.duration, v.duration, v.readyState, ms.sourceBuffers.length, ms.activeSourceBuffers.length].join()",
    );
    assert_eq!(
        out,
        "open open | resize | loadedmetadata | active | init: updatestart update updateend | Infinity 1 1280x720 | busy: InvalidStateError \
         | canplay | ranges 1 0-2 | shorter: InvalidStateError | ended,2,2,4,1,1"
    );
    assert!(p.diagnostics().media_bytes > 8_000);
    let out = settle(
        &mut p,
        "v.play();",
        "log.includes('ended')",
        "[v.currentTime, v.ended, v.buffered.end(0)].join()",
    );
    assert_eq!(out, "2,true,2");
    // Seeking back and removing what was played.
    let out = settle(
        &mut p,
        "window.removed = false; v.currentTime = 0.5;
         try { sb.remove(0, 1) } catch (e) { window.removed = e.name + ': ' + e.message }
         sb.onupdateend = () => window.removed = true;
         ms.onsourceopen = () => log.push('reopened');",
        "window.removed !== false",
        "(() => { try { return [window.removed, log.at(-1), ms.readyState, sb.buffered.length, sb.buffered.start(0), v.readyState].join() } catch (e) { return e.name + ': ' + e.message } })()",
    );
    assert_eq!(out, "true,reopened,open,1,1,1");
}

#[test]
fn an_append_the_format_refuses_is_a_decode_error() {
    let (_server, mut p) = adaptive(Vec::new());
    let out = settle(
        &mut p,
        &format!(
            "window.log = []; window.done = false;
             {APPEND}
             const ms = new MediaSource();
             const v = document.createElement('video');
             window.v = v; window.ms = ms;
             v.addEventListener('error', () => log.push('element error ' + v.error.code));
             ms.addEventListener('sourceended', () => log.push('sourceended'));
             ms.addEventListener('sourceclose', () => log.push('sourceclose'));
             ms.addEventListener('sourceopen', async () => {{
               const sb = ms.addSourceBuffer('video/mp4');
               // A box shorter than its own header.
               log.push(await append(sb, new Uint8Array([0, 0, 0, 4, 109, 111, 111, 102])));
               window.done = true;
             }}, {{ once: true }});
             v.src = URL.createObjectURL(ms);"
        ),
        "window.done && log.includes('element error 4')",
        "log.join(' | ') + ' | ' + ms.readyState",
    );
    assert_eq!(
        out,
        "updatestart error updateend | sourceended | element error 4 | ended"
    );
}

#[test]
fn webm_sound_and_picture_in_two_buffers() {
    let blocks = |track: u8, n: i16, step: i16| -> Vec<B> {
        (0..n)
            .map(|i| B::simple(track, i * step, i == 0 || track == 2, 60))
            .collect()
    };
    let video = [
        webm::header(&[webm::vp9(1)], None, false),
        webm::cluster(0, &blocks(1, 30, 33), true),
    ]
    .concat();
    let audio = [
        webm::header(&[webm::opus(2)], None, false),
        webm::cluster(0, &blocks(2, 40, 20), true),
    ]
    .concat();
    let (_server, mut p) = adaptive(vec![
        Reply::ok("/v", "video/webm", video),
        Reply::ok("/a", "audio/webm", audio),
    ]);
    let out = settle(
        &mut p,
        &format!(
            "window.log = []; window.done = false;
             {APPEND}
             const ms = new MediaSource();
             const v = document.createElement('video');
             window.v = v; window.ms = ms;
             ms.addEventListener('sourceopen', async () => {{
               const vb = ms.addSourceBuffer('video/webm; codecs=\"vp9\"');
               const ab = ms.addSourceBuffer('audio/webm; codecs=\"opus\"');
               await append(vb, await get('/v'));
               log.push('video only: ' + v.readyState + ' ' + ms.activeSourceBuffers.length);
               await append(ab, await get('/a'));
               log.push('both: ' + v.readyState + ' ' + ms.activeSourceBuffers.length);
               log.push([vb.buffered.end(0).toFixed(3), ab.buffered.end(0).toFixed(3), v.buffered.end(0).toFixed(3)].join(' '));
               ms.endOfStream();
               log.push(v.buffered.end(0).toFixed(3) + ' ' + ms.duration.toFixed(3));
               window.done = true;
             }}, {{ once: true }});
             v.src = URL.createObjectURL(ms);"
        ),
        "window.done",
        "log.join(' | ')",
    );
    // Picture to 0.990 s (the last frame as long as the others), sound to
    // 0.8 s: together to 0.8 s, and to the end of both once ended.
    assert_eq!(
        out,
        "video only: 0 1 | both: 3 2 | 0.990 0.800 0.800 | 0.990 0.990"
    );
}

/// A page playing two seconds of fragmented MP4 from a media source
/// (`window.v`, `window.ms`, `window.sb`); `log` has the element's
/// `pause` and `error`.
fn playing_media_source() -> (support::Server, ircord_web::Page) {
    let (server, mut p) = adaptive(vec![
        Reply::ok(
            "/init",
            "video/mp4",
            mp4::init(&[mp4::video(1, 90_000)], None),
        ),
        Reply::ok("/s0", "video/mp4", second(0)),
        Reply::ok("/s1", "video/mp4", second(1)),
    ]);
    let out = settle(
        &mut p,
        &format!(
            "window.log = [];
             {APPEND}
             const ms = new MediaSource();
             const v = document.createElement('video');
             document.body.appendChild(v);
             window.v = v; window.ms = ms;
             for (const t of ['pause', 'error']) v.addEventListener(t, () => log.push(t));
             ms.addEventListener('sourceopen', async () => {{
               const sb = ms.addSourceBuffer('video/mp4; codecs=\"avc1.4d401f\"');
               window.sb = sb;
               await append(sb, await get('/init'));
               await append(sb, await get('/s0'));
               await append(sb, await get('/s1'));
               v.play();
             }}, {{ once: true }});
             v.src = URL.createObjectURL(ms);"
        ),
        "v.currentTime > 0.3",
        "[v.paused, v.currentTime > 0.3].join()",
    );
    assert_eq!(out, "false,true");
    (server, p)
}

#[test]
fn a_seek_before_the_metadata_plays_from_there() {
    let (_server, mut p) = adaptive(vec![
        Reply::ok(
            "/init",
            "video/mp4",
            mp4::init(&[mp4::video(1, 90_000)], None),
        ),
        Reply::ok("/s0", "video/mp4", second(0)),
        Reply::ok("/s1", "video/mp4", second(1)),
    ]);
    let out = settle(
        &mut p,
        &format!(
            "{APPEND}
             const ms = new MediaSource();
             const v = document.createElement('video');
             document.body.appendChild(v);
             window.v = v;
             v.src = URL.createObjectURL(ms);
             v.currentTime = 5;
             ms.addEventListener('sourceopen', async () => {{
               const sb = ms.addSourceBuffer('video/mp4; codecs=\"avc1.4d401f\"');
               await append(sb, await get('/init'));
               sb.timestampOffset = 5;
               await append(sb, await get('/s0'));
               await append(sb, await get('/s1'));
               window.started = Date.now();
               v.play();
             }}, {{ once: true }});"
        ),
        "v.currentTime > 5.3",
        // Playing from 5 s at once, not once a clock from 0 got there.
        "[v.paused, v.currentTime > 5.3, v.currentTime <= 7, Date.now() - window.started < 3000].join()",
    );
    assert_eq!(out, "false,true,true,true");
}

#[test]
fn a_media_source_element_taken_out_of_its_document_pauses() {
    let (_server, mut p) = playing_media_source();
    let out = settle(
        &mut p,
        "v.remove()",
        "log.includes('pause')",
        "[log.join(' '), v.paused].join()",
    );
    assert_eq!(out, "pause,true");
}

#[test]
fn after_a_decode_error_the_clock_stops() {
    let (_server, mut p) = playing_media_source();
    let out = settle(
        &mut p,
        "v.addEventListener('error', () => {
           window.at = v.currentTime;
           setTimeout(() => window.later = v.currentTime, 700);
         });
         sb.appendBuffer(new Uint8Array([0, 0, 0, 4, 109, 111, 111, 102]));",
        "window.later !== undefined",
        "[v.error.code, window.at < 1.5, window.later === window.at].join()",
    );
    assert_eq!(out, "3,true,true");
}

#[test]
fn source_buffers_leave_their_lists_on_removal_and_detach() {
    let (_server, mut p) = adaptive(vec![Reply::ok(
        "/init",
        "video/mp4",
        mp4::init(&[mp4::video(1, 90_000)], None),
    )]);
    let out = settle(
        &mut p,
        &format!(
            "window.log = []; window.done = false;
             {APPEND}
             const ms = new MediaSource();
             const v = document.createElement('video');
             ms.addEventListener('sourceopen', async () => {{
               const a = ms.addSourceBuffer('video/mp4; codecs=\"avc1.4d401f\"');
               ms.addSourceBuffer('audio/mp4; codecs=\"mp4a.40.2\"');
               await append(a, await get('/init'));
               ms.sourceBuffers.onremovesourcebuffer = () => log.push('removed ' + ms.sourceBuffers.length);
               ms.activeSourceBuffers.onremovesourcebuffer = () => log.push('inactive ' + ms.activeSourceBuffers.length);
               ms.removeSourceBuffer(a);
               log.push('now ' + ms.sourceBuffers.length + ' ' + ms.activeSourceBuffers.length);
               let again = 'none';
               try {{ ms.removeSourceBuffer(a) }} catch (e) {{ again = e.name }}
               log.push('again ' + again);
               ms.onsourceclose = () => {{
                 log.push('close ' + ms.readyState + ' ' + ms.sourceBuffers.length);
                 window.done = true;
               }};
               v.removeAttribute('src');
               v.load();
             }}, {{ once: true }});
             v.src = URL.createObjectURL(ms);"
        ),
        "window.done",
        "log.join(' | ')",
    );
    assert_eq!(
        out,
        // The events are tasks: by the time they come, load() has
        // detached the source and emptied the list.
        "now 1 0 | again NotFoundError | inactive 0 | removed 0 | removed 0 | close closed 0"
    );
}
