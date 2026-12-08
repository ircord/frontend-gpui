//! MIME types and codecs, as `MediaSource.isTypeSupported`,
//! `addSourceBuffer` and `changeType` read them, and the codec strings
//! (RFC 6381) a container's own configuration gives.

use super::Kind;

/// The byte stream formats this engine parses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Container {
    /// ISO BMFF, fragmented: `video/mp4`, `audio/mp4`.
    Mp4,
    /// `video/webm`, `audio/webm`.
    WebM,
}

/// A codec family: what a decoder is chosen by.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Codec {
    H264,
    H265,
    Vp8,
    Vp9,
    Av1,
    Aac,
    Mp3,
    Opus,
    Vorbis,
    Flac,
    Ac3,
    Eac3,
    /// One this engine has no name for (its RFC 6381 string or the
    /// container's code).
    Other(String),
}

impl Codec {
    pub fn kind(&self) -> Option<Kind> {
        Some(match self {
            Codec::H264 | Codec::H265 | Codec::Vp8 | Codec::Vp9 | Codec::Av1 => Kind::Video,
            Codec::Aac
            | Codec::Mp3
            | Codec::Opus
            | Codec::Vorbis
            | Codec::Flac
            | Codec::Ac3
            | Codec::Eac3 => Kind::Audio,
            Codec::Other(_) => return None,
        })
    }

    /// Whether `container` can carry it (in the MSE byte stream formats).
    pub fn in_container(&self, container: Container) -> bool {
        match container {
            Container::Mp4 => matches!(
                self,
                Codec::H264
                    | Codec::H265
                    | Codec::Vp9
                    | Codec::Av1
                    | Codec::Aac
                    | Codec::Mp3
                    | Codec::Opus
                    | Codec::Flac
                    | Codec::Ac3
                    | Codec::Eac3
            ),
            Container::WebM => matches!(
                self,
                Codec::Vp8 | Codec::Vp9 | Codec::Av1 | Codec::Opus | Codec::Vorbis
            ),
        }
    }
}

/// A parsed MIME type: the container, whether it is the `audio/` one,
/// the codecs named and the other parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct Mime {
    pub container: Container,
    /// `audio/mp4` or `audio/webm`: no video allowed.
    pub audio_only: bool,
    /// The `codecs` parameter, as written, each with its family; `None`
    /// for a string this engine does not recognise.
    pub codecs: Vec<(String, Option<Codec>)>,
    /// The other parameters, lower-cased names.
    pub params: Vec<(String, String)>,
}

impl Mime {
    /// Read `t`; `None` when it is no MIME type, or names a container this
    /// engine does not parse.
    pub fn parse(t: &str) -> Option<Mime> {
        let mut parts = split_params(t)?.into_iter();
        let essence = parts.next()?.1.to_ascii_lowercase();
        let (container, audio_only) = match essence.as_str() {
            "video/mp4" => (Container::Mp4, false),
            "audio/mp4" | "audio/x-m4a" => (Container::Mp4, true),
            "video/webm" => (Container::WebM, false),
            "audio/webm" => (Container::WebM, true),
            _ => return None,
        };
        let mut codecs = Vec::new();
        let mut params = Vec::new();
        for (k, v) in parts {
            if k == "codecs" {
                codecs = v
                    .split(',')
                    .map(str::trim)
                    .filter(|c| !c.is_empty())
                    .map(|c| (c.to_string(), parse_codec(c)))
                    .collect();
            } else {
                params.push((k, v));
            }
        }
        Some(Mime {
            container,
            audio_only,
            codecs,
            params,
        })
    }

    /// A numeric parameter (`width`, `height`, `framerate`, `bitrate`,
    /// `channels`…), if given and a number.
    pub fn number(&self, name: &str) -> Option<f64> {
        self.params
            .iter()
            .find(|(k, _)| k == name)
            .and_then(|(_, v)| v.parse().ok())
    }

    /// Whether every codec named is one this container carries and the
    /// type allows (no video in an `audio/` type).
    pub fn codecs_fit(&self) -> bool {
        self.codecs.iter().all(|(_, c)| {
            c.as_ref().is_some_and(|c| {
                c.in_container(self.container)
                    && !(self.audio_only && c.kind() == Some(Kind::Video))
            })
        })
    }
}

/// `type/subtype; a=b; c="d, e"` into its essence and parameters. `None`
/// for something that is not a MIME type.
fn split_params(t: &str) -> Option<Vec<(String, String)>> {
    let mut out = Vec::new();
    let mut rest = t.trim();
    let end = rest.find(';').unwrap_or(rest.len());
    let essence = rest[..end].trim();
    let (ty, sub) = essence.split_once('/')?;
    let token = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "!#$&-^_.+".contains(c))
    };
    if !token(ty) || !token(sub) {
        return None;
    }
    out.push((String::new(), essence.to_string()));
    rest = &rest[end..];
    while let Some(r) = rest.strip_prefix(';') {
        let r = r.trim_start();
        let eq = r.find(['=', ';']).unwrap_or(r.len());
        let name = r[..eq].trim().to_ascii_lowercase();
        let mut r = &r[eq..];
        let mut value = String::new();
        if let Some(v) = r.strip_prefix('=') {
            if let Some(q) = v.strip_prefix('"') {
                let close = q.find('"').unwrap_or(q.len());
                value = q[..close].to_string();
                r = &q[(close + 1).min(q.len())..];
                let semi = r.find(';').unwrap_or(r.len());
                r = &r[semi..];
            } else {
                let semi = v.find(';').unwrap_or(v.len());
                value = v[..semi].trim().to_string();
                r = &v[semi..];
            }
        }
        if !name.is_empty() {
            out.push((name, value));
        }
        rest = r;
    }
    Some(out)
}

fn hex(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_hexdigit())
}

fn digits(s: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&s.len()) && s.chars().all(|c| c.is_ascii_digit())
}

/// The family of an RFC 6381 codec string, when it is well formed.
pub fn parse_codec(c: &str) -> Option<Codec> {
    let l = c.to_ascii_lowercase();
    let mut parts = l.split('.');
    let head = parts.next()?;
    let rest: Vec<&str> = parts.collect();
    match head {
        // avc1.PPCCLL
        "avc1" | "avc3" => {
            (rest.len() == 1 && rest[0].len() == 6 && hex(rest[0])).then_some(Codec::H264)
        }
        // hev1.P.C.TL.B…: profile space and number, compatibility,
        // tier and level, constraints.
        "hev1" | "hvc1" => (rest.len() >= 3).then_some(Codec::H265),
        "vp8" if rest.is_empty() => Some(Codec::Vp8),
        "vp9" if rest.is_empty() => Some(Codec::Vp9),
        // vp09.PP.LL.DD with up to five more fields.
        "vp09" => {
            if !(3..=8).contains(&rest.len()) || !rest.iter().all(|p| digits(p, 2, 2)) {
                return None;
            }
            let profile: u8 = rest[0].parse().ok()?;
            let level: u8 = rest[1].parse().ok()?;
            let depth: u8 = rest[2].parse().ok()?;
            let levels = [10, 11, 20, 21, 30, 31, 40, 41, 50, 51, 52, 60, 61, 62];
            (profile <= 3 && levels.contains(&level) && matches!(depth, 8 | 10 | 12))
                .then_some(Codec::Vp9)
        }
        // av01.P.LLT.DD with optional colour fields.
        "av01" => {
            if rest.len() < 3 {
                return None;
            }
            let profile_ok = matches!(rest[0], "0" | "1" | "2");
            let lt = rest[1];
            let level_ok = lt.len() == 3
                && digits(&lt[..2], 2, 2)
                && lt[..2].parse::<u8>().is_ok_and(|l| l <= 23 || l == 31)
                && matches!(&lt[2..], "m" | "h");
            let depth_ok = matches!(rest[2], "08" | "10" | "12");
            (profile_ok && level_ok && depth_ok).then_some(Codec::Av1)
        }
        "mp4a" => match rest.as_slice() {
            ["40", aot] => match aot.trim_start_matches('0') {
                "2" | "5" | "29" => Some(Codec::Aac),
                "34" => Some(Codec::Mp3),
                _ => None,
            },
            ["67"] | ["66"] | ["68"] => Some(Codec::Aac),
            ["69"] | ["6b"] => Some(Codec::Mp3),
            ["a5"] => Some(Codec::Ac3),
            ["a6"] => Some(Codec::Eac3),
            _ => None,
        },
        "opus" | "flac" | "vorbis" | "ac-3" | "ec-3" if rest.is_empty() => Some(match head {
            "opus" => Codec::Opus,
            "flac" => Codec::Flac,
            "vorbis" => Codec::Vorbis,
            "ac-3" => Codec::Ac3,
            _ => Codec::Eac3,
        }),
        _ => None,
    }
}

/// `avc1.PPCCLL` from an `avcC` record.
pub fn avc_string(prefix: &str, avcc: &[u8]) -> String {
    match avcc {
        [1, p, c, l, ..] => format!("{prefix}.{p:02x}{c:02x}{l:02x}"),
        _ => prefix.to_string(),
    }
}

/// `vp09.PP.LL.DD` from a `vpcC` box's contents (version and flags
/// first).
pub fn vp9_string(vpcc: &[u8]) -> String {
    match vpcc {
        [_, _, _, _, profile, level, bits, ..] => {
            format!("vp09.{:02}.{:02}.{:02}", profile, level, bits >> 4)
        }
        _ => "vp09".into(),
    }
}

/// `av01.P.LLT.DD` from an `av1C` record.
pub fn av1_string(av1c: &[u8]) -> String {
    match av1c {
        [_, b1, b2, ..] => {
            let profile = b1 >> 5;
            let level = b1 & 0x1f;
            let tier = if b2 & 0x80 != 0 { 'H' } else { 'M' };
            let high = b2 & 0x40 != 0;
            let twelve = b2 & 0x20 != 0;
            let depth = match (high, twelve) {
                (true, true) => 12,
                (true, false) => 10,
                _ => 8,
            };
            format!("av01.{profile}.{level:02}{tier}.{depth:02}")
        }
        _ => "av01".into(),
    }
}

/// `mp4a.40.N` from an AAC `AudioSpecificConfig`.
pub fn aac_string(asc: &[u8]) -> String {
    let aot = asc.first().map_or(2, |b| b >> 3);
    let aot = if aot == 31 {
        // An escape: six more bits.
        match asc {
            [a, b, ..] => 32 + (((a & 0x7) << 3) | (b >> 5)),
            _ => 2,
        }
    } else {
        aot
    };
    format!("mp4a.40.{aot}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime_types_are_read_as_browsers_read_them() {
        let m = Mime::parse("video/mp4; codecs=\"avc1.4d401f, mp4a.40.2\"; width=1280").unwrap();
        assert_eq!(m.container, Container::Mp4);
        assert_eq!(
            m.codecs,
            [
                ("avc1.4d401f".to_string(), Some(Codec::H264)),
                ("mp4a.40.2".to_string(), Some(Codec::Aac))
            ]
        );
        assert_eq!(m.number("width"), Some(1280.0));
        assert!(m.codecs_fit());
        let w = Mime::parse("audio/webm;codecs=opus").unwrap();
        assert!(w.audio_only && w.codecs_fit());
        assert!(
            !Mime::parse("audio/webm; codecs=\"vp9\"")
                .unwrap()
                .codecs_fit()
        );
        assert!(
            !Mime::parse("video/webm; codecs=\"avc1.4d401f\"")
                .unwrap()
                .codecs_fit()
        );
        assert!(Mime::parse("video/ogg").is_none());
        assert!(Mime::parse("not a type").is_none());
        assert!(Mime::parse("").is_none());
    }

    #[test]
    fn codec_strings_are_checked() {
        assert_eq!(parse_codec("avc1.64001F"), Some(Codec::H264));
        assert_eq!(parse_codec("avc1.64001"), None);
        assert_eq!(
            parse_codec("vp09.00.51.08.01.01.01.01.00"),
            Some(Codec::Vp9)
        );
        assert_eq!(parse_codec("vp09.00.99.08"), None);
        assert_eq!(parse_codec("vp9"), Some(Codec::Vp9));
        assert_eq!(parse_codec("av01.0.05M.08"), Some(Codec::Av1));
        assert_eq!(
            parse_codec("av01.0.12H.10.0.110.09.16.09.0"),
            Some(Codec::Av1)
        );
        // What a page probes with to see how strict the engine is.
        assert_eq!(parse_codec("av99.0.05M.08"), None);
        assert_eq!(parse_codec("av01.3.05M.08"), None);
        assert_eq!(parse_codec("mp4a.40.2"), Some(Codec::Aac));
        assert_eq!(parse_codec("mp4a.40.02"), Some(Codec::Aac));
        assert_eq!(parse_codec("mp4a.40.7"), None);
        assert_eq!(parse_codec("opus"), Some(Codec::Opus));
        assert_eq!(parse_codec("Opus"), Some(Codec::Opus));
    }

    #[test]
    fn codec_strings_come_from_configurations() {
        assert_eq!(
            avc_string("avc1", &[1, 0x4d, 0x40, 0x1f, 0xff]),
            "avc1.4d401f"
        );
        assert_eq!(vp9_string(&[1, 0, 0, 0, 0, 40, 0x80, 0]), "vp09.00.40.08");
        assert_eq!(av1_string(&[0x81, 0x05, 0x0c, 0]), "av01.0.05M.08");
        assert_eq!(av1_string(&[0x81, 0x2c, 0xc0, 0]), "av01.1.12H.10");
        assert_eq!(aac_string(&[0x12, 0x10]), "mp4a.40.2");
        assert_eq!(aac_string(&[0x2b, 0x92]), "mp4a.40.5");
        for s in [
            "avc1.4d401f",
            "vp09.00.40.08",
            "av01.0.05M.08",
            "av01.1.12H.10",
            "mp4a.40.5",
        ] {
            assert!(parse_codec(s).is_some(), "{s}");
        }
    }
}
