//! Linux: `ircord-video --camera` (crates/video-gst), GStreamer's `v4l2src`
//! in the helper's process, so the app links no GStreamer. The helper opens
//! the lowest `/dev/videoN` that is a camera, and says when the only ones
//! there may not be opened. It sends
//! pictures and states as it does for a video; states 5 (no camera) and 6
//! (not allowed) are the camera's own.
use std::path::Path;

use super::{Camera, Frame, State};
use crate::video::Video;
use crate::video::linux::{HelperVideo, spawn};

pub enum HelperCamera {
    Running(HelperVideo),
    /// No `/dev/video*`: nothing to start the helper for.
    None,
}

/// Whether the system has a video device (`videoN`) at all.
fn any_device(dev: &Path) -> bool {
    std::fs::read_dir(dev).is_ok_and(|entries| {
        entries.flatten().any(|e| {
            e.file_name()
                .to_string_lossy()
                .strip_prefix("video")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
    })
}

pub fn open(width: u32, height: u32) -> Result<HelperCamera, String> {
    if !any_device(Path::new("/dev")) {
        return Ok(HelperCamera::None);
    }
    spawn(&["--camera", &width.to_string(), &height.to_string()]).map(HelperCamera::Running)
}

/// The camera state for the helper's state byte.
fn state(raw: u8, pictures: bool) -> State {
    match raw {
        5 => State::NoCamera,
        6 => State::Denied,
        3 | 4 => State::Failed,
        _ if pictures => State::Running,
        _ => State::Starting,
    }
}

impl Camera for HelperCamera {
    fn state(&self) -> State {
        match self {
            HelperCamera::None => State::NoCamera,
            HelperCamera::Running(helper) => state(helper.raw_state(), helper.has_picture()),
        }
    }

    fn frame(&self, after: u64) -> Option<Frame> {
        match self {
            HelperCamera::None => None,
            HelperCamera::Running(helper) => helper.frame(after),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_helpers_states_are_the_cameras() {
        assert_eq!(state(0, false), State::Starting);
        assert_eq!(state(1, false), State::Starting);
        assert_eq!(state(1, true), State::Running);
        assert_eq!(state(4, true), State::Failed);
        assert_eq!(state(3, true), State::Failed);
        assert_eq!(state(5, false), State::NoCamera);
        assert_eq!(state(6, false), State::Denied);
    }

    #[test]
    fn a_folder_without_video_devices_has_no_camera() {
        let dir = std::env::temp_dir().join(format!("ircord-cam-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!any_device(&dir));
        // Other devices, and names that only start like one, are none.
        for other in ["null", "videos", "video-codec"] {
            std::fs::write(dir.join(other), b"").unwrap();
        }
        assert!(!any_device(&dir));
        std::fs::write(dir.join("video0"), b"").unwrap();
        assert!(any_device(&dir));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!any_device(&dir.join("gone")));
    }
}
