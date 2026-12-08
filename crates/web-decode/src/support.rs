//! What this crate says it plays, for `MediaSource.isTypeSupported` and
//! `HTMLMediaElement.canPlayType` on a media source: only what it decodes
//! in time on the processor alone. That is
//!
//! - AV1 Main profile, 8-bit 4:2:0, up to level 4.0, in MP4 or WebM;
//! - VP9 profile 0, 8-bit 4:2:0, up to level 4.0, in WebM or MP4;
//! - Opus in WebM or MP4, and AAC-LC in MP4, mono or stereo;
//!
//! with pictures up to 1920 × 1080 (either way round) at up to 30 frames a
//! second, in the standard dynamic range (no PQ or HLG, no BT.2020 colours,
//! which would need converting this crate does not do). A page that asks
//! about a larger picture, a higher frame rate, more channels or another
//! codec is told no, and YouTube's player then picks a stream this can play.
//! Parameters besides `codecs`, `width`, `height`, `framerate` and
//! `channels` are ignored, as browsers ignore them; one of those four that
//! is not a number (or a fraction) is a no.

use crate::track::Codec;

/// The largest picture: 1080p, landscape or portrait.
pub const LONG_SIDE: u32 = 1920;
pub const SHORT_SIDE: u32 = 1080;
/// The highest frame rate.
pub const FRAME_RATE: f64 = 30.0;
/// The most audio channels.
pub const CHANNELS: u32 = 2;

/// `MediaSource.isTypeSupported(mime)`.
pub fn supports(mime: &str) -> bool {
    let Some(t) = parse(mime) else {
        return false;
    };
    let (video, mp4) = match t.essence.as_str() {
        "video/mp4" => (true, true),
        "audio/mp4" => (false, true),
        "video/webm" => (true, false),
        "audio/webm" => (false, false),
        _ => return false,
    };
    for c in &t.codecs {
        match codec(c, mp4) {
            Some(codec) if codec.is_video() && !video => return false,
            Some(_) => {}
            None => return false,
        }
    }
    // A value given but not a number is not a size this plays.
    let number = |k: &str| match t.params.iter().find(|(n, _)| n == k) {
        None => Some(None),
        Some((_, v)) => number(v).map(Some),
    };
    let (Some(w), Some(h), Some(framerate), Some(channels)) = (
        number("width"),
        number("height"),
        number("framerate"),
        number("channels"),
    ) else {
        return false;
    };
    let long = w.unwrap_or(0.0).max(h.unwrap_or(0.0));
    let short = match (w, h) {
        (Some(w), Some(h)) => w.min(h),
        _ => 0.0,
    };
    if long > LONG_SIDE as f64 || short > SHORT_SIDE as f64 {
        return false;
    }
    if framerate.is_some_and(|f| f > FRAME_RATE) {
        return false;
    }
    if channels.is_some_and(|c| c > CHANNELS as f64) {
        return false;
    }
    true
}

/// A parameter's number: decimal, or a fraction such as `framerate=30000/1001`
/// (RFC 6381 allows both).
fn number(v: &str) -> Option<f64> {
    let n = match v.split_once('/') {
        Some((a, b)) => a.trim().parse::<f64>().ok()? / b.trim().parse::<f64>().ok()?,
        None => v.parse::<f64>().ok()?,
    };
    (n.is_finite() && n >= 0.0).then_some(n)
}

/// The codec a `codecs` entry names, if this crate plays that form of it
/// in this container.
pub fn codec(entry: &str, mp4: bool) -> Option<Codec> {
    let lower = entry.trim().to_ascii_lowercase();
    let mut parts = lower.split('.');
    match parts.next()? {
        "av01" => av1(&mut parts).then_some(Codec::Av1),
        "vp09" => vp9(&mut parts).then_some(Codec::Vp9),
        // The short form, WebM's.
        "vp9" if !mp4 && parts.next().is_none() => Some(Codec::Vp9),
        "opus" if parts.next().is_none() => Some(Codec::Opus),
        "mp4a" if mp4 => {
            let object = parts.next()?;
            let audio = parts.next()?;
            (object == "40" && audio.parse::<u32>().ok() == Some(2) && parts.next().is_none())
                .then_some(Codec::Aac)
        }
        _ => None,
    }
}

/// `av01.P.LLT.DD[.M.CCC.cp.tc.mc.F]` (AV1 Codec ISO Media File Format
/// Binding, "Codecs Parameter String").
fn av1<'a>(parts: &mut impl Iterator<Item = &'a str>) -> bool {
    let Some(profile) = parts.next() else {
        return false;
    };
    let Some(level_tier) = parts.next() else {
        return false;
    };
    let Some(depth) = parts.next() else {
        return false;
    };
    if profile != "0" || depth != "08" || level_tier.len() != 3 {
        return false;
    }
    let (level, tier) = level_tier.split_at(2);
    let Ok(level) = level.parse::<u32>() else {
        return false;
    };
    // seq_level_idx 8 is level 4.0, 1080p at 30 frames.
    if level > 8 || !matches!(tier, "m" | "h") {
        return false;
    }
    let rest: Vec<&str> = parts.collect();
    if rest.is_empty() {
        return true;
    }
    // Monochrome, then the chroma subsampling: 4:2:0 only.
    if rest.len() != 6 || rest[0] != "0" || !rest[1].starts_with("11") || rest[1].len() != 3 {
        return false;
    }
    sdr(rest[2], rest[3], rest[4]) && matches!(rest[5], "0" | "1")
}

/// `vp09.PP.LL.DD[.CC.cp.tc.mc.FF]` (VP Codec ISO Media File Format Binding,
/// "Codecs Parameter String").
fn vp9<'a>(parts: &mut impl Iterator<Item = &'a str>) -> bool {
    let fields: Vec<&str> = parts.collect();
    if fields.len() != 3 && fields.len() != 8 {
        return false;
    }
    let Ok(level) = fields[1].parse::<u32>() else {
        return false;
    };
    // Level 4.0: 1080p at 30 frames.
    if fields[0] != "00" || level > 40 || fields[2] != "08" {
        return false;
    }
    if fields.len() == 3 {
        return true;
    }
    // 4:2:0, either siting.
    matches!(fields[3], "00" | "01")
        && sdr(fields[4], fields[5], fields[6])
        && matches!(fields[7], "00" | "01")
}

/// Whether colour primaries, transfer characteristics and matrix
/// coefficients (ISO/IEC 23091-2 code points) are the standard dynamic
/// range and colours this crate converts: BT.709 (1), BT.601 (5 and 6 for
/// primaries and matrix, 6 for the transfer), sRGB's transfer (13) and
/// unspecified (2). BT.2020's are refused, its transfer codes (14, 15)
/// too.
fn sdr(primaries: &str, transfer: &str, matrix: &str) -> bool {
    let n = |s: &str| s.parse::<u32>().ok();
    matches!(n(primaries), Some(1 | 2 | 5 | 6))
        && matches!(n(transfer), Some(1 | 2 | 6 | 13))
        && matches!(n(matrix), Some(1 | 2 | 5 | 6))
}

struct Type {
    essence: String,
    codecs: Vec<String>,
    params: Vec<(String, String)>,
}

fn parse(mime: &str) -> Option<Type> {
    let mut parts = mime.split(';');
    let essence = parts.next()?.trim().to_ascii_lowercase();
    let mut codecs = Vec::new();
    let mut params = Vec::new();
    for p in parts {
        let (k, v) = p.split_once('=')?;
        let k = k.trim().to_ascii_lowercase();
        let v = v.trim().trim_matches('"').to_string();
        if k == "codecs" {
            codecs = v
                .split(',')
                .map(|c| c.trim().to_string())
                .filter(|c| !c.is_empty())
                .collect();
            if codecs.is_empty() {
                return None;
            }
        } else {
            params.push((k, v));
        }
    }
    Some(Type {
        essence,
        codecs,
        params,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What YouTube's player asked this engine, and what it should hear.
    #[test]
    fn answers_the_player_honestly() {
        let yes = [
            r#"video/mp4; codecs="av01.0.01M.08""#,
            r#"video/mp4; codecs="av01.0.08M.08""#,
            "video/mp4; codecs=av01.0.05M.08",
            r#"video/mp4; codecs="av01.0.05M.08"; width=1280; height=720; framerate=30"#,
            r#"video/mp4; codecs="av01.0.00M.08.0.110.05.01.06.0""#,
            r#"video/mp4; codecs="av01.0.04M.08.0.110.01.01.01.0""#,
            r#"video/webm; codecs="vp9""#,
            r#"video/webm; codecs="vp9"; width=640; height=360; framerate=30"#,
            r#"video/webm; codecs="vp9"; framerate=30000/1001"#,
            r#"video/webm; codecs="vp09.00.31.08.01.01.13.01.00""#,
            r#"video/webm; codecs="vp9"; eotf=bt709"#,
            r#"video/webm; codecs="vp09.00.40.08""#,
            r#"video/webm; codecs="vp09.00.31.08.01.01.01.01.00""#,
            r#"audio/webm; codecs="opus""#,
            r#"audio/webm; codecs="opus"; channels=2"#,
            r#"audio/mp4; codecs="mp4a.40.2""#,
            r#"audio/mp4; codecs="mp4a.40.02""#,
            "video/webm",
            "video/mp4; width=1080; height=1920",
        ];
        for t in yes {
            assert!(supports(t), "{t}");
        }
        let no = [
            r#"video/mp4; codecs="avc1.4D401F""#,
            r#"video/mp4; codecs="avc1.42001E""#,
            "video/mp4; codecs=av99.0.05M.08",
            r#"video/mp4; codecs="av01.0.09M.08""#,
            r#"video/mp4; codecs="av01.0.12M.08""#,
            r#"video/mp4; codecs="av01.0.08M.10""#,
            r#"video/mp4; codecs="av01.1.05M.08""#,
            // HDR: BT.2020 colours, PQ.
            r#"video/mp4; codecs="av01.0.08M.10.0.110.09.16.09.0""#,
            r#"video/mp4; codecs="av01.0.05M.08.0.110.09.16.09.0""#,
            r#"video/webm; codecs="vp09.02.51.10.01.09.16.09.00""#,
            r#"video/webm; codecs="vp09.02.51.10.01.09.99.99.00""#,
            r#"video/webm; codecs="vp09.00.41.08""#,
            r#"video/webm; codecs="vp9"; width=99999"#,
            r#"video/webm; codecs="vp9"; height=99999"#,
            r#"video/webm; codecs="vp9"; framerate=9999"#,
            r#"video/webm; codecs="vp9"; framerate=60"#,
            r#"video/webm; codecs="vp9"; framerate=60000/1001"#,
            r#"video/webm; codecs="vp9"; framerate=60/0"#,
            r#"video/webm; codecs="vp9"; framerate=fast"#,
            r#"video/webm; codecs="vp09.00.31.08.01.01.14.01.00""#,
            r#"video/webm; codecs="vp9"; width=3840; height=2160; bitrate=2000000"#,
            r#"video/webm; codecs="vp9"; width=1920; height=1440"#,
            r#"audio/webm; codecs="opus"; channels=99"#,
            r#"audio/webm; codecs="vp9""#,
            r#"audio/webm; codecs="mp4a.40.2""#,
            r#"audio/mp4; codecs="mp4a.40.5""#,
            r#"audio/mp4; codecs="ec-3""#,
            r#"video/mp4; codecs="vp9""#,
            r#"video/webm; codecs="vp8""#,
            r#"video/x-matroska; codecs="vp9""#,
            r#"video/webm; codecs="""#,
            "",
        ];
        for t in no {
            assert!(!supports(t), "{t}");
        }
    }
}
