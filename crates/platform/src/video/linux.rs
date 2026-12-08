//! Linux: the `ircord-video` helper beside the app (crates/video-gst),
//! which plays through the system's GStreamer. The app itself links no
//! GStreamer, so it starts on a machine without it and shows the card.
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{Frame, Headers, Part, Probe, State, Video};

struct Shared {
    frame: Option<Frame>,
    state: State,
    /// The helper's last state byte, as sent (the camera has states of its
    /// own).
    raw: u8,
    position: Duration,
    duration: Option<Duration>,
    natural: Option<(u32, u32)>,
    buffered: Option<(Duration, Duration)>,
    seeks: u64,
    /// The `seek` lines written, which the helper counts the same way.
    asked: u64,
    redirect: Option<String>,
}

pub struct HelperVideo {
    child: Child,
    stdin: Mutex<ChildStdin>,
    shared: Arc<Mutex<Shared>>,
}

/// `IRCORD_VIDEO_HELPER`, or `ircord-video` in the app's own folder.
pub(crate) fn helper() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("IRCORD_VIDEO_HELPER") {
        return Some(PathBuf::from(path));
    }
    let beside = std::env::current_exe().ok()?.parent()?.join("ircord-video");
    beside.is_file().then_some(beside)
}

/// What the helper says of this machine's GStreamer. Runs it: call it off
/// the interface thread.
pub fn probe() -> Probe {
    let Some(path) = helper() else {
        return Probe::Off;
    };
    let mut command = Command::new(path);
    command
        .arg("--probe")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::appimage::system_env(&mut command);
    match command.output() {
        Ok(out) if out.status.success() => Probe::Ready,
        Ok(out) if out.status.code() == Some(1) => {
            Probe::Missing(parts(&String::from_utf8_lossy(&out.stdout)))
        }
        // The loader found no GStreamer library to start the helper with.
        Ok(out) if out.status.code() == Some(127) => Probe::Missing(vec![Part::Gstreamer]),
        // A crash is not something to install: no video, and the log says why.
        Ok(out) => {
            log::warn!("the video helper's probe failed: {}", out.status);
            Probe::Off
        }
        Err(e) => {
            log::warn!("the video helper did not start: {e}");
            Probe::Off
        }
    }
}

/// The parts `ircord-video --probe` named, one per line; GStreamer itself
/// when it named none it knows.
pub(super) fn parts(out: &str) -> Vec<Part> {
    let parts: Vec<Part> = out
        .lines()
        .filter_map(|line| match line.trim() {
            "gstreamer" => Some(Part::Gstreamer),
            "base" => Some(Part::Base),
            "good" => Some(Part::Good),
            "libav" => Some(Part::Libav),
            _ => None,
        })
        .collect();
    if parts.is_empty() {
        vec![Part::Gstreamer]
    } else {
        parts
    }
}

/// Play `url`, sending `headers`. The address and the headers go to the
/// helper on its input, not on its command line, which every user of the
/// machine can read.
pub fn open(url: &str, headers: &Headers, width: u32, height: u32) -> Result<HelperVideo, String> {
    let request = request(url, headers)?;
    let video = spawn(&["--request", &width.to_string(), &height.to_string()])?;
    {
        let mut stdin = video.stdin.lock().unwrap();
        stdin
            .write_all(request.as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(|e| e.to_string())?;
    }
    Ok(video)
}

/// What `ircord-video --request` reads before it starts: one `name value`
/// line for the address and each header, then an empty line.
pub(super) fn request(url: &str, headers: &Headers) -> Result<String, String> {
    if url.chars().any(|c| c.is_control()) {
        return Err("the address holds a control character".into());
    }
    headers.check()?;
    let mut text = format!("url {url}\n");
    for (name, value) in [
        ("user-agent", &headers.user_agent),
        ("referer", &headers.referer),
        ("cookie", &headers.cookie),
    ] {
        if let Some(value) = value {
            text.push_str(&format!("{name} {value}\n"));
        }
    }
    text.push('\n');
    Ok(text)
}

/// Start the helper with `args` and read what it sends.
pub(crate) fn spawn(args: &[&str]) -> Result<HelperVideo, String> {
    let path = helper().ok_or("the video helper is not installed")?;
    let mut command = Command::new(path);
    crate::appimage::system_env(&mut command);
    let mut child = command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| e.to_string())?;
    let stdin = child.stdin.take().ok_or("no pipe to the video helper")?;
    let mut stdout = child.stdout.take().ok_or("no pipe from the video helper")?;
    let shared = Arc::new(Mutex::new(Shared {
        frame: None,
        state: State::Loading,
        raw: 0,
        position: Duration::ZERO,
        duration: None,
        natural: None,
        buffered: None,
        seeks: 0,
        asked: 0,
        redirect: None,
    }));
    let slot = shared.clone();
    std::thread::Builder::new()
        .name("video".into())
        .spawn(move || {
            let mut serial = 0u64;
            loop {
                let mut kind = [0u8; 1];
                if stdout.read_exact(&mut kind).is_err() {
                    break;
                }
                match kind[0] {
                    b'F' => {
                        let mut head = [0u8; 8];
                        if stdout.read_exact(&mut head).is_err() {
                            break;
                        }
                        let width = u32::from_le_bytes(head[..4].try_into().unwrap());
                        let height = u32::from_le_bytes(head[4..].try_into().unwrap());
                        // A picture is never larger than the box asked for.
                        if width > 8192 || height > 8192 {
                            break;
                        }
                        let mut bgra = vec![0u8; (width * height * 4) as usize];
                        if stdout.read_exact(&mut bgra).is_err() {
                            break;
                        }
                        serial += 1;
                        slot.lock().unwrap().frame = Some(Frame {
                            width,
                            height,
                            bgra,
                            serial,
                        });
                    }
                    b'S' => {
                        let mut body = [0u8; 17];
                        if stdout.read_exact(&mut body).is_err() {
                            break;
                        }
                        let position = u64::from_le_bytes(body[1..9].try_into().unwrap());
                        let duration = u64::from_le_bytes(body[9..].try_into().unwrap());
                        let mut shared = slot.lock().unwrap();
                        shared.raw = body[0];
                        shared.state = match body[0] {
                            1 => State::Playing,
                            2 => State::Paused,
                            3 => State::Ended,
                            4..=6 => State::Failed,
                            _ => State::Loading,
                        };
                        shared.position = Duration::from_millis(position);
                        shared.duration =
                            (duration != u64::MAX).then(|| Duration::from_millis(duration));
                    }
                    b'D' => {
                        let mut body = [0u8; 8];
                        if stdout.read_exact(&mut body).is_err() {
                            break;
                        }
                        let width = u32::from_le_bytes(body[..4].try_into().unwrap());
                        let height = u32::from_le_bytes(body[4..].try_into().unwrap());
                        slot.lock().unwrap().natural = Some((width, height));
                    }
                    b'B' => {
                        let mut body = [0u8; 16];
                        if stdout.read_exact(&mut body).is_err() {
                            break;
                        }
                        let from = u64::from_le_bytes(body[..8].try_into().unwrap());
                        let to = u64::from_le_bytes(body[8..].try_into().unwrap());
                        slot.lock().unwrap().buffered = Some((
                            Duration::from_millis(from),
                            Duration::from_millis(to.max(from)),
                        ));
                    }
                    b'K' => {
                        let mut body = [0u8; 8];
                        if stdout.read_exact(&mut body).is_err() {
                            break;
                        }
                        slot.lock().unwrap().seeks = u64::from_le_bytes(body);
                    }
                    b'R' => {
                        let mut head = [0u8; 4];
                        if stdout.read_exact(&mut head).is_err() {
                            break;
                        }
                        let length = u32::from_le_bytes(head) as usize;
                        if length > 16 * 1024 {
                            break;
                        }
                        let mut url = vec![0u8; length];
                        if stdout.read_exact(&mut url).is_err() {
                            break;
                        }
                        slot.lock().unwrap().redirect =
                            Some(String::from_utf8_lossy(&url).into_owned());
                    }
                    _ => break,
                }
            }
            // The helper went away: a video that had not ended has failed.
            let mut shared = slot.lock().unwrap();
            if shared.state != State::Ended {
                shared.state = State::Failed;
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(HelperVideo {
        child,
        stdin: Mutex::new(stdin),
        shared,
    })
}

impl HelperVideo {
    /// The helper's last state byte; 0 before it sent one, 4 once it has
    /// gone away.
    pub(crate) fn raw_state(&self) -> u8 {
        let shared = self.shared.lock().unwrap();
        if shared.state == State::Failed && shared.raw < 4 {
            4
        } else {
            shared.raw
        }
    }

    /// Whether a picture has arrived.
    pub(crate) fn has_picture(&self) -> bool {
        self.shared.lock().unwrap().frame.is_some()
    }

    fn send(&self, command: &str) {
        let mut stdin = self.stdin.lock().unwrap();
        let _ = writeln!(stdin, "{command}").and_then(|()| stdin.flush());
    }
}

impl Video for HelperVideo {
    fn play(&self) {
        self.send("play")
    }
    fn pause(&self) {
        self.send("pause")
    }
    fn seek(&self, to: Duration) {
        // Counted before it is sent: the helper's count of finished seeks
        // can then never pass this one.
        self.shared.lock().unwrap().asked += 1;
        let ms = u64::try_from(to.as_millis()).unwrap_or(u64::MAX);
        self.send(&format!("seek {ms}"))
    }
    fn set_volume(&self, volume: f32) {
        self.send(&format!("volume {}", volume.clamp(0.0, 1.0)))
    }
    fn set_muted(&self, muted: bool) {
        self.send(&format!("mute {}", u8::from(muted)))
    }
    fn state(&self) -> State {
        self.shared.lock().unwrap().state
    }
    fn position(&self) -> Duration {
        self.shared.lock().unwrap().position
    }
    fn duration(&self) -> Option<Duration> {
        self.shared.lock().unwrap().duration
    }
    fn frame(&self, after: u64) -> Option<Frame> {
        let shared = self.shared.lock().unwrap();
        shared.frame.as_ref().filter(|f| f.serial > after).cloned()
    }
    fn natural_size(&self) -> Option<(u32, u32)> {
        self.shared.lock().unwrap().natural
    }
    fn buffered(&self) -> Option<(Duration, Duration)> {
        self.shared.lock().unwrap().buffered
    }
    fn seeks_done(&self) -> Option<u64> {
        Some(self.shared.lock().unwrap().seeks)
    }
    fn seeks_asked(&self) -> Option<u64> {
        Some(self.shared.lock().unwrap().asked)
    }
    fn redirect(&self) -> Option<String> {
        self.shared.lock().unwrap().redirect.clone()
    }
    fn set_rate(&self, rate: f64) -> bool {
        if !(rate.is_finite() && rate > 0.0) {
            return false;
        }
        self.send(&format!("rate {rate}"));
        true
    }
}

impl Drop for HelperVideo {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_is_one_line_each_then_an_empty_line() {
        let headers = Headers {
            user_agent: Some("IRCord/0.16 (web engine)".into()),
            referer: Some("https://www.youtube.com/".into()),
            cookie: None,
        };
        assert_eq!(
            request("https://example.com/v.mp4?a=1&b=2", &headers).unwrap(),
            "url https://example.com/v.mp4?a=1&b=2\n\
             user-agent IRCord/0.16 (web engine)\n\
             referer https://www.youtube.com/\n\n"
        );
        assert_eq!(
            request("https://example.com/v.mp4", &Headers::default()).unwrap(),
            "url https://example.com/v.mp4\n\n"
        );
        assert!(request("https://example.com/\ncookie x=1", &Headers::default()).is_err());
        let sneaky = Headers {
            referer: Some("https://a/\ncookie x=1".into()),
            ..Headers::default()
        };
        assert!(request("https://example.com/v.mp4", &sneaky).is_err());
    }

    #[test]
    fn the_probe_names_the_missing_parts() {
        assert_eq!(parts("good\nlibav\n"), vec![Part::Good, Part::Libav]);
        assert_eq!(parts("base\n"), vec![Part::Base]);
        assert_eq!(parts("gstreamer\n"), vec![Part::Gstreamer]);
        // An answer it cannot read: GStreamer as a whole.
        assert_eq!(parts(""), vec![Part::Gstreamer]);
        assert_eq!(parts("something else\n"), vec![Part::Gstreamer]);
    }
}
