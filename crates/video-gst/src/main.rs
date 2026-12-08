//! `ircord-video <url> <width> <height>`: play `url` with GStreamer and
//! write what the app draws to stdout; take commands on stdin.
//!
//! `ircord-video --request <width> <height>`: the same, with the address and
//! the headers to send read from the first lines of stdin, so that neither
//! shows on the command line: `url <url>`, then any of `user-agent <value>`,
//! `referer <value>` and `cookie <value>`, then an empty line. Every request
//! for the video carries them: when the element GStreamer would fetch the
//! address with cannot take one, the helper exits 1 before fetching. With a
//! cookie it does not follow redirects, which would take the cookie to
//! another address: it reports the new address (`R`) and stops, and the app
//! asks again with the cookies for that one.
//!
//! `playbin` fetches, decodes and plays the sound. Its pictures are
//! converted to BGRA, scaled down into the box asked for and written out.
//!
//! Out (binary, little endian):
//!   `F` u32 width, u32 height, width*height*4 bytes   a picture
//!   `S` u8 state, u64 position ms, u64 duration ms     ten times a second
//!       state: 0 loading, 1 playing, 2 paused, 3 ended, 4 failed;
//!       duration `u64::MAX` when unknown
//!   `D` u32 width, u32 height                          the video's own size,
//!       before scaling; when it becomes known or changes
//!   `B` u64 from ms, u64 to ms                         the stretch held, with
//!       each `S` once known
//!   `K` u64 count                                      seeks finished so far,
//!       counting the `seek` lines read; a seek that replaced earlier ones
//!       finishes them too
//!   `R` u32 length, that many bytes                    the `Location` of a
//!       redirect not followed (as sent: it may be relative); state 4 follows
//! In (text lines): `play`, `pause`, `seek <ms>`, `volume <0..1>`,
//! `mute <0|1>`, `rate <speed>` (above 0; the pitch is kept where GStreamer
//! has `scaletempo`, which is why a rate change is a seek to the same place:
//! `scaletempo` takes no instant rate change). End of input ends the program.
//!
//! `ircord-video --camera <width> <height>` turns on the first camera
//! (`v4l2src` on the lowest `/dev/videoN` that opens as one) and writes its pictures the same way, with the same `S`
//! messages (position and duration 0) and two states of its own: 5, there
//! is no camera; 6, there is one this user may not open. It stops at
//! the end of its input, or after a failure.
//!
//! `ircord-video --probe` exits 0 when GStreamer has what this needs, and
//! otherwise 1 after naming each missing part on its own line of stdout:
//! `gstreamer` (it does not start), `base`, `good` or `libav` (its plugins
//! of those names).

#[cfg(not(target_os = "linux"))]
fn main() {
    std::process::exit(2);
}

#[cfg(target_os = "linux")]
fn main() {
    std::process::exit(linux::run());
}

#[cfg(target_os = "linux")]
mod linux {
    use std::io::{BufRead, Write};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use gstreamer as gst;
    use gstreamer::prelude::*;
    use gstreamer_app as gst_app;
    use gstreamer_video as gst_video;

    /// The plugin sets playing needs, each with elements that prove it is
    /// there: `playbin`'s own path (base), fetching over HTTP and the MP4
    /// and WebM containers (good), and the decoders (libav).
    const PARTS: [(&str, &[&str]); 3] = [
        (
            "base",
            &["playbin", "appsink", "videoconvert", "videoscale"],
        ),
        ("good", &["souphttpsrc", "qtdemux", "matroskademux"]),
        ("libav", &["avdec_h264"]),
    ];

    /// The parts GStreamer lacks; empty when it has all of them.
    fn missing() -> Vec<&'static str> {
        if gst::init().is_err() {
            return vec!["gstreamer"];
        }
        PARTS
            .iter()
            .filter(|(_, elements)| {
                !elements
                    .iter()
                    .all(|name| gst::ElementFactory::find(name).is_some())
            })
            .map(|(part, _)| *part)
            .collect()
    }

    fn ready() -> bool {
        missing().is_empty()
    }

    pub fn run() -> i32 {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if args.first().map(String::as_str) == Some("--probe") {
            let missing = missing();
            for part in &missing {
                println!("{part}");
            }
            return if missing.is_empty() { 0 } else { 1 };
        }
        if args.first().map(String::as_str) == Some("--camera") {
            let (Some(width), Some(height)) = (
                args.get(1).and_then(|a| a.parse::<u32>().ok()),
                args.get(2).and_then(|a| a.parse::<u32>().ok()),
            ) else {
                eprintln!("usage: ircord-video --camera <width> <height>");
                return 2;
            };
            return match camera(width.max(2), height.max(2)) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("ircord-video: {e}");
                    1
                }
            };
        }
        let (request, size) = if args.first().map(String::as_str) == Some("--request") {
            let Some(request) = read_request(&mut std::io::stdin().lock()) else {
                eprintln!("ircord-video: no request on input");
                return 2;
            };
            (request, &args[1..])
        } else {
            let request = args.first().map(|url| Request {
                url: url.clone(),
                ..Request::default()
            });
            (
                request.unwrap_or_default(),
                args.get(1..).unwrap_or_default(),
            )
        };
        let (false, Some(width), Some(height)) = (
            request.url.is_empty(),
            size.first().and_then(|a| a.parse::<u32>().ok()),
            size.get(1).and_then(|a| a.parse::<u32>().ok()),
        ) else {
            eprintln!("usage: ircord-video <url> <width> <height>, or --request <width> <height>");
            return 2;
        };
        if !ready() {
            return 1;
        }
        match play(&request, width.max(2), height.max(2)) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("ircord-video: {e}");
                1
            }
        }
    }

    /// The address to play and the headers to send with it.
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub(crate) struct Request {
        pub url: String,
        pub user_agent: Option<String>,
        pub referer: Option<String>,
        pub cookie: Option<String>,
    }

    /// The request's lines, up to the first empty one; `None` when the
    /// input ends first or names no address.
    pub(crate) fn read_request(input: &mut impl BufRead) -> Option<Request> {
        let mut request = Request::default();
        loop {
            let mut line = String::new();
            if input.read_line(&mut line).ok()? == 0 {
                return None;
            }
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                break;
            }
            let (name, value) = line.split_once(' ').unwrap_or((line, ""));
            let value = value.to_string();
            match name {
                "url" => request.url = value,
                "user-agent" => request.user_agent = Some(value),
                "referer" => request.referer = Some(value),
                "cookie" => request.cookie = Some(value),
                _ => {}
            }
        }
        (!request.url.is_empty()).then_some(request)
    }

    /// Give `source`, the element playbin made to fetch the video, the
    /// request's headers. False when it has nowhere to put one; [`play`]
    /// checks that before it starts, so that a request is never sent
    /// without the headers it asked for.
    fn set_headers(source: &gst::Element, request: &Request) -> bool {
        // No browser asks for internet radio metadata (`Icy-MetaData: 1`).
        if source.find_property("iradio-mode").is_some() {
            source.set_property("iradio-mode", false);
        }
        if let Some(agent) = &request.user_agent {
            if source.find_property("user-agent").is_none() {
                return false;
            }
            source.set_property("user-agent", agent);
        }
        // souphttpsrc drops a Cookie among its extra headers; its `cookies`
        // sends each entry as a Cookie header, so the whole value goes as
        // one entry.
        if let Some(cookie) = &request.cookie {
            if source.find_property("cookies").is_none() {
                return false;
            }
            source.set_property("cookies", gst::glib::StrV::from(vec![cookie.as_str()]));
            // The cookie was chosen for this address: a redirect is reported
            // (see `redirect_to`), not followed with it.
            if source.find_property("automatic-redirect").is_none() {
                return false;
            }
            source.set_property("automatic-redirect", false);
        }
        let mut extra = gst::Structure::new_empty("extra-headers");
        if let Some(referer) = &request.referer {
            extra.set("Referer", referer);
        }
        if extra.n_fields() > 0 {
            if source.find_property("extra-headers").is_none() {
                return false;
            }
            source.set_property("extra-headers", extra);
        }
        true
    }

    /// Write each picture `appsink` takes to stdout (`writer`); note in
    /// `closed` when the app stopped reading. The preroll is a picture
    /// too: the one a seek while paused shows.
    fn send_pictures(
        appsink: &gst_app::AppSink,
        writer: Arc<Mutex<std::io::Stdout>>,
        closed: Arc<AtomicBool>,
    ) {
        let send = move |sample: gst::Sample| {
            let (Some(buffer), Some(caps)) = (sample.buffer(), sample.caps()) else {
                return;
            };
            let Ok(info) = gst_video::VideoInfo::from_caps(caps) else {
                return;
            };
            let Ok(map) = buffer.map_readable() else {
                return;
            };
            let (w, h) = (info.width() as usize, info.height() as usize);
            let stride = info.stride()[0] as usize;
            let mut message = Vec::with_capacity(9 + w * h * 4);
            message.push(b'F');
            message.extend_from_slice(&(w as u32).to_le_bytes());
            message.extend_from_slice(&(h as u32).to_le_bytes());
            for y in 0..h {
                message.extend_from_slice(&map[y * stride..y * stride + w * 4]);
            }
            let mut out = writer.lock().unwrap();
            if out.write_all(&message).and_then(|()| out.flush()).is_err() {
                closed.store(true, Ordering::Relaxed);
            }
        };
        let send = Arc::new(send);
        let preroll = send.clone();
        appsink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    send(sample);
                    Ok(gst::FlowSuccess::Ok)
                })
                .new_preroll(move |sink| {
                    let sample = sink.pull_preroll().map_err(|_| gst::FlowError::Eos)?;
                    preroll(sample);
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
    }

    /// An `S` message: `state`, position and duration.
    fn status(out: &Mutex<std::io::Stdout>, state: u8, position: u64, duration: u64) -> bool {
        let mut message = vec![b'S', state];
        message.extend_from_slice(&position.to_le_bytes());
        message.extend_from_slice(&duration.to_le_bytes());
        let mut out = out.lock().unwrap();
        out.write_all(&message).and_then(|()| out.flush()).is_ok()
    }

    /// The camera's state for an error from it once it opened: 5, it went
    /// away; 4, anything else. (Not being allowed to open it is found
    /// before, in [`choose_camera`]: v4l2src names that only in its debug
    /// text.)
    fn camera_failure(error: &gst::glib::Error) -> u8 {
        if error.matches(gst::ResourceError::NotFound) {
            5
        } else {
            4
        }
    }

    /// The `/dev/videoN` nodes, lowest N first.
    fn video_nodes() -> Vec<std::path::PathBuf> {
        let mut nodes: Vec<(u32, std::path::PathBuf)> = std::fs::read_dir("/dev")
            .map(|entries| {
                entries
                    .flatten()
                    .filter_map(|e| {
                        let name = e.file_name().to_string_lossy().into_owned();
                        let n = name.strip_prefix("video")?.parse::<u32>().ok()?;
                        Some((n, e.path()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        nodes.sort();
        nodes.into_iter().map(|(_, path)| path).collect()
    }

    /// The first node v4l2src opens as a camera (a capture device), or the
    /// state to report: 6 when a node exists that this user may not open,
    /// 5 when there is none to open. Opening it read-write first is what
    /// tells a refusal from a node that is no camera (a codec, a loopback
    /// with no picture), in any language.
    fn choose_camera() -> Result<std::path::PathBuf, u8> {
        let mut refused = false;
        for node in video_nodes() {
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&node)
            {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    refused = true;
                    continue;
                }
                Err(_) => continue,
            }
            let Ok(source) = gst::ElementFactory::make("v4l2src")
                .property("device", node.to_string_lossy().as_ref())
                .build()
            else {
                continue;
            };
            // READY opens the device and checks that it captures video.
            let opens = source.set_state(gst::State::Ready).is_ok();
            let _ = source.set_state(gst::State::Null);
            if opens {
                return Ok(node);
            }
        }
        Err(if refused { 6 } else { 5 })
    }

    fn camera(width: u32, height: u32) -> Result<(), String> {
        let out = Arc::new(Mutex::new(std::io::stdout()));
        if gst::init().is_err() {
            status(&out, 4, 0, 0);
            return Err("GStreamer did not start".into());
        }
        for name in ["v4l2src", "videoconvert", "videoscale", "appsink"] {
            if gst::ElementFactory::find(name).is_none() {
                status(&out, 4, 0, 0);
                return Err(format!("GStreamer has no {name}"));
            }
        }
        let device = match choose_camera() {
            Ok(device) => device,
            Err(state) => {
                status(&out, state, 0, 0);
                return Ok(());
            }
        };
        let description = format!(
            "v4l2src device=\"{}\" ! videoconvert ! videoscale ! appsink name=pictures max-buffers=2 drop=true sync=false \
             caps=video/x-raw,format=BGRA,width=[1,{width}],height=[1,{height}],pixel-aspect-ratio=1/1",
            device.display()
        );
        let pipeline = gst::parse::launch(&description)
            .map_err(|e| e.to_string())?
            .downcast::<gst::Pipeline>()
            .map_err(|_| "not a pipeline")?;
        let appsink = pipeline
            .by_name("pictures")
            .and_then(|e| e.downcast::<gst_app::AppSink>().ok())
            .ok_or("no appsink")?;
        let gone = Arc::new(AtomicBool::new(false));
        send_pictures(&appsink, out.clone(), gone.clone());
        // The app closing its end of stdin turns the camera off.
        let closed = gone.clone();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines() {
                if line.is_err() {
                    break;
                }
            }
            closed.store(true, Ordering::Relaxed);
        });
        let started = pipeline.set_state(gst::State::Playing);
        let bus = pipeline.bus().ok_or("no bus")?;
        let mut failed = None;
        while !gone.load(Ordering::Relaxed) && failed.is_none() {
            round(&bus, |message| match message.view() {
                gst::MessageView::Error(e) => {
                    eprintln!("ircord-video: {}", e.error());
                    failed = Some(camera_failure(&e.error()));
                }
                gst::MessageView::Eos(_) => failed = Some(4),
                _ => {}
            });
            if failed.is_none() && started.is_err() {
                failed = Some(4);
            }
            let (_, current, _) = pipeline.state(gst::ClockTime::ZERO);
            let state = failed.unwrap_or(u8::from(current == gst::State::Playing));
            if !status(&out, state, 0, 0) {
                break;
            }
        }
        let _ = pipeline.set_state(gst::State::Null);
        Ok(())
    }

    /// Handle the bus's messages for one round of status, at most 100 ms
    /// however busy it is: while playing it is never quiet for long, and
    /// status goes out ten times a second.
    fn round(bus: &gst::Bus, mut handle: impl FnMut(&gst::Message)) {
        let end = std::time::Instant::now() + Duration::from_millis(100);
        loop {
            let left = end.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                break;
            }
            let Some(message) = bus.timed_pop(gst::ClockTime::from_nseconds(
                u64::try_from(left.as_nanos()).unwrap_or(u64::MAX),
            )) else {
                break;
            };
            handle(&message);
        }
    }

    /// The seeks asked for and not yet finished, and how many have finished.
    #[derive(Default)]
    struct Seeks {
        /// `seek` lines read: the app counts the ones it writes.
        asked: u64,
        done: u64,
        /// The seek events sent, oldest first: seqnum, the count it finishes
        /// at, and where it goes.
        running: Vec<(gst::Seqnum, u64, gst::ClockTime)>,
        /// The seqnum of the newest segment to reach the picture or the
        /// sound: a seek's own, once the seek has got that far.
        segment: Option<gst::Seqnum>,
    }

    impl Seeks {
        /// The seek whose segment reached the sinks has finished once the
        /// pipeline is done changing state (AsyncDone, which in GStreamer
        /// 1.22 carries a seqnum of its own), and so has every seek before
        /// it, which it replaced.
        fn finished(&mut self) {
            let Some(seqnum) = self.segment else { return };
            if let Some(at) = self.running.iter().position(|(s, _, _)| *s == seqnum) {
                self.done = self.done.max(self.running[at].1);
                self.running.drain(..=at);
            }
        }

        /// A seek that will never finish (it could not be sent, or named no
        /// place) counts as finished at once.
        fn dropped(&mut self, ticket: u64) {
            self.running.retain(|(_, t, _)| *t != ticket);
            self.done = self.done.max(ticket);
        }
    }

    /// The `Location` of a redirect `message` reports: souphttpsrc's
    /// `http-headers` message for a 3xx answer it did not follow.
    fn redirect_to(message: &gst::Message) -> Option<String> {
        let gst::MessageView::Element(element) = message.view() else {
            return None;
        };
        let headers = element.structure()?;
        if headers.name() != "http-headers" {
            return None;
        }
        let status = headers.get::<u32>("http-status-code").ok()?;
        if !(300..400).contains(&status) {
            return None;
        }
        let response = headers.get::<gst::Structure>("response-headers").ok()?;
        response
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("location"))
            .and_then(|(_, value)| value.get::<String>().ok())
    }

    fn play(request: &Request, width: u32, height: u32) -> Result<(), String> {
        // The element GStreamer picks to fetch the address must take every
        // header asked for, or nothing is fetched at all.
        let wanted =
            request.user_agent.is_some() || request.referer.is_some() || request.cookie.is_some();
        if wanted {
            let probe = gst::Element::make_from_uri(gst::URIType::Src, &request.url, None)
                .map_err(|e| e.to_string())?;
            if !set_headers(&probe, request) {
                return Err(format!(
                    "{} cannot send the request's headers",
                    probe
                        .factory()
                        .map(|f| f.name().to_string())
                        .unwrap_or_default()
                ));
            }
        }
        let description = format!(
            "videoconvert name=convert ! videoscale ! appsink name=pictures max-buffers=2 drop=true \
             caps=video/x-raw,format=BGRA,width=[1,{width}],height=[1,{height}],pixel-aspect-ratio=1/1"
        );
        let bin =
            gst::parse::bin_from_description(&description, true).map_err(|e| e.to_string())?;
        let appsink = bin
            .by_name("pictures")
            .and_then(|e| e.downcast::<gst_app::AppSink>().ok())
            .ok_or("no appsink")?;
        let out = Arc::new(Mutex::new(std::io::stdout()));
        let gone = Arc::new(AtomicBool::new(false));
        send_pictures(&appsink, out.clone(), gone.clone());

        let playbin = gst::ElementFactory::make("playbin")
            .property("uri", &request.url)
            .property("video-sink", &bin)
            .build()
            .map_err(|e| e.to_string())?;
        // A rate other than 1 keeps the pitch, as a browser does.
        if let Ok(tempo) = gst::ElementFactory::make("scaletempo").build() {
            playbin.set_property("audio-filter", &tempo);
        }
        let unsent = Arc::new(AtomicBool::new(false));
        let fetched = Arc::new(Mutex::new(Fetched::default()));
        let (headers, refused, watched) = (request.clone(), unsent.clone(), fetched.clone());
        playbin.connect("source-setup", false, move |values| {
            let source = values.get(1).and_then(|v| v.get::<gst::Element>().ok())?;
            if !set_headers(&source, &headers) {
                // Not the element checked above: it never starts, so it
                // fetches nothing, and the video fails.
                eprintln!(
                    "ircord-video: {} cannot send the request's headers",
                    source
                        .factory()
                        .map(|f| f.name().to_string())
                        .unwrap_or_default()
                );
                source.set_locked_state(true);
                refused.store(true, Ordering::Relaxed);
            }
            watch_fetching(&source, &watched);
            None
        });
        playbin
            .set_state(gst::State::Paused)
            .map_err(|e| e.to_string())?;

        // Commands. A seek keeps the rate; a rate keeps the place.
        let (commands, closed) = (playbin.clone(), gone.clone());
        let seeks = Arc::new(Mutex::new(Seeks::default()));
        // A seek's segment carries its seqnum down to the sinks.
        let audio = playbin.property::<Option<gst::Element>>("audio-filter");
        for pad in [
            bin.static_pad("sink"),
            audio.and_then(|a| a.static_pad("sink")),
        ]
        .into_iter()
        .flatten()
        {
            let noted = seeks.clone();
            pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
                if let Some(event) = info.event()
                    && event.type_() == gst::EventType::Segment
                {
                    noted.lock().unwrap().segment = Some(event.seqnum());
                }
                gst::PadProbeReturn::Ok
            });
        }
        let asked = seeks.clone();
        std::thread::spawn(move || {
            let mut rate = 1.0f64;
            // Send a flushing seek finishing at `ticket`; false when it
            // was not sent.
            let seek = |rate: f64, to: gst::ClockTime, ticket: u64| {
                let event = gst::event::Seek::builder(
                    rate,
                    gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE,
                    gst::SeekType::Set,
                    to,
                    gst::SeekType::None,
                    gst::ClockTime::NONE,
                )
                .seqnum(gst::Seqnum::next())
                .build();
                asked
                    .lock()
                    .unwrap()
                    .running
                    .push((event.seqnum(), ticket, to));
                let sent = commands.send_event(event);
                if !sent {
                    asked.lock().unwrap().dropped(ticket);
                }
                sent
            };
            for line in std::io::stdin().lock().lines() {
                let Ok(line) = line else { break };
                let mut words = line.split_whitespace();
                match (words.next(), words.next()) {
                    (Some("play"), _) => drop(commands.set_state(gst::State::Playing)),
                    (Some("pause"), _) => drop(commands.set_state(gst::State::Paused)),
                    (Some("seek"), ms) => {
                        let ticket = {
                            let mut seeks = asked.lock().unwrap();
                            seeks.asked += 1;
                            seeks.asked
                        };
                        match ms.and_then(|ms| ms.parse::<u64>().ok()) {
                            Some(ms) => drop(seek(rate, gst::ClockTime::from_mseconds(ms), ticket)),
                            None => asked.lock().unwrap().dropped(ticket),
                        }
                    }
                    (Some("rate"), Some(r)) => {
                        if let Ok(r) = r.parse::<f64>()
                            && r.is_finite()
                            && r > 0.0
                        {
                            // Where the page is: a seek still running goes
                            // on at the new rate and finishes as itself;
                            // otherwise the position, which before the
                            // first picture is the start.
                            let running = asked.lock().unwrap().running.last().copied();
                            let sent = match running {
                                Some((_, ticket, to)) => seek(r, to, ticket),
                                None => {
                                    let at = commands
                                        .query_position::<gst::ClockTime>()
                                        .unwrap_or(gst::ClockTime::ZERO);
                                    // Finishes no seek of the app's.
                                    seek(r, at, 0)
                                }
                            };
                            if sent {
                                rate = r;
                            }
                        }
                    }
                    (Some("volume"), Some(v)) => {
                        if let Ok(v) = v.parse::<f64>() {
                            commands.set_property("volume", v.clamp(0.0, 1.0));
                        }
                    }
                    (Some("mute"), Some(v)) => commands.set_property("mute", v == "1"),
                    _ => {}
                }
            }
            closed.store(true, Ordering::Relaxed);
        });

        // Status, until the app goes away.
        let bus = playbin.bus().ok_or("no bus")?;
        let (mut ended, mut failed) = (false, false);
        let mut natural = None;
        let mut reported = 0u64;
        let (mut redirect, mut redirected) = (None, false);
        let following = request.cookie.is_none();
        while !gone.load(Ordering::Relaxed) {
            round(&bus, |message| match message.view() {
                gst::MessageView::Eos(_) => ended = true,
                gst::MessageView::Error(e) => {
                    eprintln!("ircord-video: {}", e.error());
                    failed = true;
                }
                gst::MessageView::AsyncDone(_) => {
                    ended = false;
                    seeks.lock().unwrap().finished();
                }
                _ => {
                    if !following
                        && !redirected
                        && let Some(to) = redirect_to(message)
                    {
                        (redirect, redirected) = (Some(to), true);
                        failed = true;
                    }
                }
            });
            failed |= unsent.load(Ordering::Relaxed);
            let mut message = Vec::new();
            if let Some(to) = redirect.take() {
                message.push(b'R');
                message.extend_from_slice(&(to.len() as u32).to_le_bytes());
                message.extend_from_slice(to.as_bytes());
            }
            let done = seeks.lock().unwrap().done;
            if done > reported {
                reported = done;
                message.push(b'K');
                message.extend_from_slice(&done.to_le_bytes());
            }
            let size = own_size(&bin);
            if size.is_some() && size != natural {
                natural = size;
                let (w, h) = size.unwrap_or_default();
                message.push(b'D');
                message.extend_from_slice(&w.to_le_bytes());
                message.extend_from_slice(&h.to_le_bytes());
            }
            let (_, current, pending) = playbin.state(gst::ClockTime::ZERO);
            let state: u8 = if failed {
                4
            } else if ended {
                3
            } else {
                match (current, pending) {
                    (gst::State::Playing, _) => 1,
                    (gst::State::Paused, gst::State::VoidPending) => 2,
                    _ => 0,
                }
            };
            let position = playbin
                .query_position::<gst::ClockTime>()
                .map_or(0, |t| t.mseconds());
            let duration = playbin
                .query_duration::<gst::ClockTime>()
                .map_or(u64::MAX, |t| t.mseconds());
            message.push(b'S');
            message.push(state);
            message.extend_from_slice(&position.to_le_bytes());
            message.extend_from_slice(&duration.to_le_bytes());
            if let Some((from, to)) = held(&fetched, duration) {
                message.push(b'B');
                message.extend_from_slice(&from.to_le_bytes());
                message.extend_from_slice(&to.to_le_bytes());
            }
            let mut out = out.lock().unwrap();
            if out.write_all(&message).and_then(|()| out.flush()).is_err() {
                break;
            }
        }
        let _ = playbin.set_state(gst::State::Null);
        Ok(())
    }

    /// The video's own size, from the decoded pictures entering `bin`
    /// before they are scaled, with non-square pixels made square.
    fn own_size(bin: &gst::Bin) -> Option<(u32, u32)> {
        let caps = bin.by_name("convert")?.static_pad("sink")?.current_caps()?;
        let info = gst_video::VideoInfo::from_caps(&caps).ok()?;
        let par = info.par();
        let width = if par.numer() > 0 && par.denom() > 0 {
            (u64::from(info.width()) * par.numer() as u64 / par.denom() as u64) as u32
        } else {
            info.width()
        };
        (width > 0 && info.height() > 0).then_some((width, info.height()))
    }

    /// The byte range fetched without a gap up to the newest bytes, and
    /// the source that fetches them.
    #[derive(Default)]
    struct Fetched {
        source: Option<gst::Element>,
        range: Option<(u64, u64)>,
    }

    /// Note the bytes `source` hands on in `fetched`: a buffer that does
    /// not follow the last one (a seek's new range request) starts over.
    fn watch_fetching(source: &gst::Element, fetched: &Arc<Mutex<Fetched>>) {
        fetched.lock().unwrap().source = Some(source.clone());
        let Some(pad) = source.static_pad("src") else {
            return;
        };
        let fetched = fetched.clone();
        pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            if let Some(buffer) = info.buffer()
                && buffer.offset() != u64::MAX
            {
                let (from, to) = (buffer.offset(), buffer.offset() + buffer.size() as u64);
                let mut fetched = fetched.lock().unwrap();
                fetched.range = match fetched.range {
                    Some((start, end)) if from == end => Some((start, to)),
                    _ => Some((from, to)),
                };
            }
            gst::PadProbeReturn::Ok
        });
    }

    /// The stretch of the video held, in ms: the bytes fetched without a
    /// gap, as a share of the file, times its length. An estimate (a
    /// progressive file's bytes are not spread evenly over its time), and
    /// `None` when the file's size or length is unknown. GStreamer's own
    /// buffering query names no range for a stream played as it arrives.
    fn held(fetched: &Mutex<Fetched>, duration: u64) -> Option<(u64, u64)> {
        if duration == u64::MAX {
            return None;
        }
        // Copied out: the streaming thread takes the lock for every buffer,
        // and is not held up while the source is asked its size.
        let (range, source) = {
            let fetched = fetched.lock().unwrap();
            (fetched.range, fetched.source.clone())
        };
        let (from, to) = range?;
        let total = *source?.query_duration::<gst::format::Bytes>()?;
        if total == 0 {
            return None;
        }
        let at = |bytes: u64| (bytes.min(total) as f64 / total as f64 * duration as f64) as u64;
        Some((at(from), at(to)))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_request_is_read_up_to_the_empty_line() {
            let mut input = std::io::Cursor::new(
                "url https://example.com/v.mp4?a=1\n\
                 user-agent IRCord/0.16 (web engine)\n\
                 referer https://www.youtube.com/\n\
                 cookie a=1; b=2\n\
                 \n\
                 play\n",
            );
            let request = read_request(&mut input).unwrap();
            assert_eq!(
                request,
                Request {
                    url: "https://example.com/v.mp4?a=1".into(),
                    user_agent: Some("IRCord/0.16 (web engine)".into()),
                    referer: Some("https://www.youtube.com/".into()),
                    cookie: Some("a=1; b=2".into()),
                }
            );
            // The commands after it stay unread.
            let mut rest = String::new();
            input.read_line(&mut rest).unwrap();
            assert_eq!(rest, "play\n");
        }

        #[test]
        fn a_request_without_an_address_or_its_end_is_none() {
            assert_eq!(read_request(&mut "referer x\n\n".as_bytes()), None);
            assert_eq!(read_request(&mut "url https://a/\n".as_bytes()), None);
            assert_eq!(read_request(&mut "".as_bytes()), None);
        }
    }
}
