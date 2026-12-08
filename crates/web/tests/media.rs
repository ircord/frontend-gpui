//! The media element shell and the byte-counting media source: a `<video>`
//! fetches a fast-start MP4 in ranges, learns its duration and size, keeps
//! time while it plays; with `MediaMode::Counting` a `MediaSource` takes
//! fragmented MP4 and reports what it covers. Nothing is decoded.

mod support;

use std::time::Duration;

use ircord_web::Config;
use ircord_web::media::MediaMode;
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

/// A fragment of track 1 from `start` for `samples` × `each` ticks.
fn fragment(start: u64, samples: u32, each: u32) -> Vec<u8> {
    let tfhd = mp4_box(
        b"tfhd",
        &full(0x8, &[1u32.to_be_bytes(), each.to_be_bytes()].concat()),
    );
    let tfdt = mp4_box(b"tfdt", &full(1 << 24, &start.to_be_bytes()));
    let mut trun = samples.to_be_bytes().to_vec();
    trun.extend(std::iter::repeat_n(0u8, samples as usize * 4));
    let trun = mp4_box(b"trun", &full(0x200, &trun));
    let moof = mp4_box(b"moof", &mp4_box(b"traf", &[tfhd, tfdt, trun].concat()));
    [moof, mp4_box(b"mdat", &vec![7u8; 20_000])].concat()
}

#[test]
fn without_counting_there_is_no_media_source() {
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
         for (const t of ['loadstart', 'durationchange', 'loadedmetadata', 'loadeddata', 'canplay', 'canplaythrough', 'play', 'playing', 'pause'])
           v.addEventListener(t, () => log.push(t));
         v.src = '/v.mp4';
         window.v = v;",
        "log.includes('canplaythrough')",
        "[log.join(' '), v.duration, v.videoWidth + 'x' + v.videoHeight, v.readyState, v.buffered.length, v.buffered.end(0), v.currentSrc.endsWith('/v.mp4')].join(' | ')",
    );
    assert_eq!(
        out,
        "loadstart durationchange loadedmetadata loadeddata canplay canplaythrough | 8 | 640x360 | 4 | 1 | 8 | true"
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
        "window.ended = 0; v.addEventListener('ended', () => window.ended++); v.play();",
        "window.ended > 0",
        "[v.ended, v.paused, v.currentTime].join()",
    );
    assert_eq!(out, "true,true,8");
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

#[test]
fn the_counting_media_source_takes_fragments_and_plays_them_out() {
    let mut stream = header(1000, 0);
    let init_len = stream.len();
    // Two seconds in two fragments.
    stream.extend(fragment(0, 25, 40));
    stream.extend(fragment(1000, 25, 40));
    let server = serve(vec![Reply::ok("/seg", "application/octet-stream", stream)]);
    let mut p = page_with(Config {
        media: MediaMode::Counting,
        ..Config::default()
    });
    p.load_html(server.url("page"), "<body></body>");
    p.run_until_idle(Duration::from_secs(5));
    let script = format!(
        "window.log = []; window.ready = false;
         const ms = new MediaSource();
         const v = document.createElement('video');
         window.v = v; window.ms = ms;
         v.addEventListener('ended', () => log.push('ended'));
         ms.addEventListener('sourceopen', async () => {{
           log.push('open');
           const sb = ms.addSourceBuffer('video/mp4; codecs=\"avc1.4d401f\"');
           window.sb = sb;
           const bytes = new Uint8Array(await (await fetch('/seg')).arrayBuffer());
           const append = part => new Promise(r => {{ sb.addEventListener('updateend', r, {{ once: true }}); sb.appendBuffer(part); }});
           await append(bytes.subarray(0, {init_len}));
           log.push('init ' + ms.duration + ' ' + v.readyState);
           await append(bytes.subarray({init_len}, {init_len} + 7000));
           await append(bytes.subarray({init_len} + 7000));
           log.push('ranges ' + sb.buffered.length + ' ' + sb.buffered.start(0) + '-' + sb.buffered.end(0));
           ms.endOfStream();
           window.ready = true;
         }});
         v.src = URL.createObjectURL(ms);
         log.push([MediaSource.isTypeSupported('video/mp4; codecs=\"avc1.4d401f\"'), MediaSource.isTypeSupported('video/webm; codecs=\"vp9\"')].join('/'));",
    );
    let out = settle(
        &mut p,
        &script,
        "window.ready",
        "log.join(' | ') + ' | ' + [ms.readyState, ms.duration, v.duration, v.readyState].join()",
    );
    assert_eq!(
        out,
        "true/false | open | init Infinity 1 | ranges 1 0-2 | ended,2,2,4"
    );
    assert!(p.diagnostics().media_bytes > 40_000);
    let out = settle(
        &mut p,
        "v.play();",
        "log.includes('ended')",
        "[v.currentTime, v.ended].join()",
    );
    assert_eq!(out, "2,true");
    let out = p
        .eval("let e = 'none'; try { ms.addSourceBuffer('audio/webm; codecs=\"opus\"') } catch (x) { e = x.name } e")
        .unwrap();
    assert_eq!(out, "NotSupportedError");
}
