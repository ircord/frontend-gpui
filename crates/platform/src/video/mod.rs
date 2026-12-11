//! Video through each system's own player. The player fetches, decodes,
//! plays the sound and keeps picture and sound in step; this crate only
//! copies out the current picture as BGRA at the size asked for.
use std::time::Duration;

#[cfg(target_os = "linux")]
pub(crate) mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

/// One picture: `width * height * 4` bytes, B, G, R, A, rows top to bottom.
#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    /// Goes up by one with every new picture.
    pub serial: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Loading,
    Playing,
    Paused,
    Ended,
    Failed,
}

pub trait Video {
    fn play(&self);
    fn pause(&self);
    fn seek(&self, to: Duration);
    fn set_volume(&self, volume: f32);
    fn set_muted(&self, muted: bool);
    fn state(&self) -> State;
    fn position(&self) -> Duration;
    fn duration(&self) -> Option<Duration>;
    /// The newest picture if it is newer than `after`.
    fn frame(&self, after: u64) -> Option<Frame>;
    /// The video's own picture size, before it is scaled into the box asked
    /// for; `None` until it is known, or where the backend does not say.
    fn natural_size(&self) -> Option<(u32, u32)> {
        None
    }
    /// The stretch of the video the player holds, from and to; `None` where
    /// the backend does not say.
    fn buffered(&self) -> Option<(Duration, Duration)> {
        None
    }
    /// How many seeks have finished since the video opened; `None` where the
    /// backend does not say. A seek is finished once this reaches what
    /// [`Video::seeks_asked`] said right after asking for it (a seek asked
    /// for while another runs replaces it, so both finish together).
    fn seeks_done(&self) -> Option<u64> {
        None
    }
    /// How many seeks have been asked for since the video opened, the last
    /// one included; `None` where the backend does not count them.
    fn seeks_asked(&self) -> Option<u64> {
        None
    }
    /// Where the server sent the request instead: the address of an HTTP
    /// redirect the player did not follow, because the request carries the
    /// page's cookies, which are chosen for each address. Once this is set
    /// the video has stopped; the caller opens the new address with the
    /// headers for it.
    fn redirect(&self) -> Option<String> {
        None
    }
    /// Play at `rate` times normal speed, keeping the pitch. False where the
    /// backend cannot, and for a rate it refuses (zero or less).
    fn set_rate(&self, rate: f64) -> bool {
        let _ = rate;
        false
    }
}

/// What a web page's request for a video carries besides its address, as a
/// browser sends it: the page engine's own name, the page it comes from and
/// the cookies the page's engine holds for the address. Sent with every
/// request the player makes for that video.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Headers {
    pub user_agent: Option<String>,
    pub referer: Option<String>,
    pub cookie: Option<String>,
}

impl Headers {
    /// No header at all: the player's own defaults.
    pub fn is_empty(&self) -> bool {
        self.user_agent.is_none() && self.referer.is_none() && self.cookie.is_none()
    }

    /// Refuses a value that would end its header line (a page must not be
    /// able to add headers of its own).
    pub fn check(&self) -> Result<(), String> {
        for (name, value) in [
            ("User-Agent", &self.user_agent),
            ("Referer", &self.referer),
            ("Cookie", &self.cookie),
        ] {
            if let Some(value) = value
                && value.chars().any(|c| c.is_control())
            {
                return Err(format!("the {name} header holds a control character"));
            }
        }
        Ok(())
    }
}

/// What this machine has for playing video.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Probe {
    /// Video plays.
    Ready,
    /// No video here, and nothing for the person to install: turned off
    /// with `IRCORD_VIDEO=0`, or this build has no working video backend
    /// (Linux: no helper beside the app, or one that crashed or did not
    /// start; other systems: none).
    Off,
    /// Linux: the helper is here, but the system's GStreamer lacks these.
    Missing(Vec<Part>),
}

/// A part of GStreamer video needs (Linux).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// GStreamer itself.
    Gstreamer,
    /// Its base plugins.
    Base,
    /// Its good plugins.
    Good,
    /// Its libav plugin (the FFmpeg decoders).
    Libav,
}

/// Whether this build can play video on this machine, and if not whether
/// something can be installed. Runs the helper on Linux (GStreamer can take
/// seconds the first time): call it off the interface thread.
///
/// Windows: always on, with no switch (the project owner's decision); a video that
/// fails shows its card and logs why. Elsewhere `IRCORD_VIDEO=0` turns video
/// off.
pub fn probe() -> Probe {
    #[cfg(windows)]
    {
        Probe::Ready
    }
    #[cfg(not(windows))]
    {
        let choice = std::env::var("IRCORD_VIDEO").ok();
        if choice.as_deref() == Some("0") {
            return Probe::Off;
        }
        #[cfg(target_os = "macos")]
        return Probe::Ready;
        #[cfg(target_os = "linux")]
        return linux::probe();
        #[allow(unreachable_code)]
        Probe::Off
    }
}

/// A family of Linux distributions that install GStreamer the same way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// Debian, Ubuntu and their derivatives: apt.
    Debian,
    /// Fedora and its relatives: dnf.
    Fedora,
    /// Arch and its derivatives: pacman.
    Arch,
    /// Anything else.
    Other,
}

/// The family `os_release` (the text of `/etc/os-release`) belongs to, by its
/// `ID` and then its `ID_LIKE`.
pub fn family(os_release: &str) -> Family {
    let value = |key: &str| {
        os_release
            .lines()
            .find_map(|line| line.trim().strip_prefix(key)?.strip_prefix('='))
            .map(|v| {
                v.trim()
                    .trim_matches(|c| c == '"' || c == '\'')
                    .to_lowercase()
            })
            .unwrap_or_default()
    };
    let (id, like) = (value("ID"), value("ID_LIKE"));
    std::iter::once(id.as_str())
        .chain(like.split_whitespace())
        .find_map(|name| match name {
            "debian" | "ubuntu" => Some(Family::Debian),
            "fedora" | "rhel" | "centos" => Some(Family::Fedora),
            "arch" | "archlinux" => Some(Family::Arch),
            _ => None,
        })
        .unwrap_or(Family::Other)
}

/// This system's family, from `/etc/os-release` (or `/usr/lib/os-release`).
/// Read once.
pub fn this_family() -> Family {
    static FAMILY: std::sync::OnceLock<Family> = std::sync::OnceLock::new();
    *FAMILY.get_or_init(|| {
        ["/etc/os-release", "/usr/lib/os-release"]
            .iter()
            .find_map(|path| std::fs::read_to_string(path).ok())
            .map_or(Family::Other, |text| family(&text))
    })
}

/// The command that installs GStreamer with the base, good and libav
/// plugins on `family`, as the `.deb` depends on them; `None` where the
/// packages have no names known here.
pub fn install_command(family: Family) -> Option<&'static str> {
    match family {
        Family::Debian => Some(
            "sudo apt install gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-libav",
        ),
        Family::Fedora => Some(
            "sudo dnf install gstreamer1-plugins-base gstreamer1-plugins-good gstreamer1-plugin-libav",
        ),
        Family::Arch => Some("sudo pacman -S --needed gst-plugins-base gst-plugins-good gst-libav"),
        Family::Other => None,
    }
}

/// Open `url` (http or https), paused, with pictures at most `width` by
/// `height` pixels.
pub fn open(url: &str, width: u32, height: u32) -> Result<Box<dyn Video>, String> {
    open_with(url, &Headers::default(), width, height)
}

/// [`open`], sending `headers` with every request for the video.
///
/// Only Linux sends them. With a cookie it does not follow redirects
/// either: it reports them through [`Video::redirect`], so that the cookies
/// for the new address can be chosen. Windows and macOS cannot send them
/// yet (their players make their requests under their own names), so a
/// request with any header is refused there rather than sent without it.
pub fn open_with(
    url: &str,
    headers: &Headers,
    width: u32,
    height: u32,
) -> Result<Box<dyn Video>, String> {
    headers.check()?;
    #[cfg(not(target_os = "linux"))]
    if !headers.is_empty() {
        return Err("this system's player cannot send the page's headers".into());
    }
    #[cfg(windows)]
    return windows::open(url, width, height).map(|v| Box::new(v) as Box<dyn Video>);
    #[cfg(target_os = "macos")]
    return macos::open(url, width, height).map(|v| Box::new(v) as Box<dyn Video>);
    #[cfg(target_os = "linux")]
    return linux::open(url, headers, width, height).map(|v| Box::new(v) as Box<dyn Video>);
    #[allow(unreachable_code)]
    {
        let _ = (url, width, height);
        Err("no video backend in this build".into())
    }
}

#[cfg(test)]
mod tests {
    /// Fails in a shell that has `IRCORD_VIDEO=0` exported, rightly.
    #[cfg(target_os = "macos")]
    #[test]
    fn video_is_on_unless_turned_off() {
        assert_eq!(super::probe(), super::Probe::Ready);
    }

    use super::*;

    #[test]
    fn a_header_cannot_add_a_line() {
        let fine = Headers {
            user_agent: Some("IRCord/0.16 (web engine)".into()),
            referer: Some("https://com.ircord.gpui".into()),
            cookie: Some("a=1; b=2".into()),
        };
        assert_eq!(fine.check(), Ok(()));
        for bad in ["a\r\nX-Evil: 1", "a\nb", "a\0b"] {
            let headers = Headers {
                cookie: Some(bad.into()),
                ..Headers::default()
            };
            assert!(headers.check().is_err(), "{bad:?}");
        }
        assert!(Headers::default().is_empty());
        assert!(!fine.is_empty());
    }

    #[test]
    fn each_distribution_finds_its_family() {
        let cases = [
            ("ID=debian\nVERSION_ID=\"12\"\n", Family::Debian),
            ("ID=ubuntu\nID_LIKE=debian\n", Family::Debian),
            ("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n", Family::Debian),
            ("ID=pop\nID_LIKE=\"ubuntu debian\"\n", Family::Debian),
            ("ID=fedora\nVERSION_ID=41\n", Family::Fedora),
            (
                "ID=\"rocky\"\nID_LIKE=\"rhel centos fedora\"\n",
                Family::Fedora,
            ),
            (
                "ID=nobara\nID_LIKE=\"rhel centos fedora\"\n",
                Family::Fedora,
            ),
            ("ID=arch\n", Family::Arch),
            ("ID=manjaro\nID_LIKE=arch\n", Family::Arch),
            ("ID=endeavouros\nID_LIKE=arch\n", Family::Arch),
            (
                "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n",
                Family::Other,
            ),
            ("ID=nixos\n", Family::Other),
            ("", Family::Other),
        ];
        for (text, want) in cases {
            assert_eq!(family(text), want, "{text:?}");
        }
    }

    #[test]
    fn id_like_does_not_match_other_keys() {
        // `VERSION_ID` and `ID_LIKE` start with letters `ID` also starts
        // with; only the key itself counts.
        assert_eq!(family("VERSION_ID=arch\nID=nixos\n"), Family::Other);
    }

    #[test]
    fn each_family_installs_base_good_and_libav() {
        for (family, manager) in [
            (Family::Debian, "sudo apt install "),
            (Family::Fedora, "sudo dnf install "),
            (Family::Arch, "sudo pacman -S "),
        ] {
            let command = install_command(family).unwrap();
            assert!(command.starts_with(manager), "{command}");
            for part in ["base", "good", "libav"] {
                assert!(command.contains(part), "{command} lacks {part}");
            }
        }
        assert_eq!(install_command(Family::Other), None);
    }
}
