//! `HTMLMediaElement.canPlayType`: honest answers for what every system
//! player behind `ircord_platform::video` decodes, MP4 with H.264 and AAC.
//! Anything else is "": a format one system could play and another could
//! not would make the page pick something that fails there.
//!
//! On Linux that holds only where GStreamer has the parts the helper needs
//! (`ircord_platform::video::probe()` is `Ready`; the libav plugins are the
//! H.264 and AAC decoders). The engine gives a page a `<video>` only then;
//! elsewhere the link stays today's card.

/// The three answers `canPlayType` gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanPlay {
    /// "": it cannot.
    No,
    /// "maybe": the container, with no codecs named.
    Maybe,
    /// "probably": the container and every codec named.
    Probably,
}

impl CanPlay {
    /// The string the page sees.
    pub fn as_str(self) -> &'static str {
        match self {
            CanPlay::No => "",
            CanPlay::Maybe => "maybe",
            CanPlay::Probably => "probably",
        }
    }
}

/// Whether `mime` (a MIME type, perhaps with a `codecs` parameter) plays.
pub fn can_play_type(mime: &str) -> CanPlay {
    let mut parts = mime.split(';');
    let essence = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    if essence != "video/mp4" && essence != "audio/mp4" {
        return CanPlay::No;
    }
    let mut codecs = None;
    for parameter in parts {
        let Some((name, value)) = parameter.split_once('=') else {
            return CanPlay::No;
        };
        if name.trim().eq_ignore_ascii_case("codecs") {
            codecs = Some(value.trim().trim_matches('"').to_string());
        }
    }
    let Some(codecs) = codecs else {
        return CanPlay::Maybe;
    };
    let mut any = false;
    for codec in codecs.split(',').map(str::trim) {
        any = true;
        let video = essence == "video/mp4" && avc1(codec);
        if !(video || aac(codec)) {
            return CanPlay::No;
        }
    }
    if any { CanPlay::Probably } else { CanPlay::No }
}

/// H.264 as `avc1.PPCCLL`: Baseline, Main or High profile, any level up to
/// 5.2.
fn avc1(codec: &str) -> bool {
    let Some(hex) = codec.strip_prefix("avc1.") else {
        return false;
    };
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0);
    let (profile, level) = (byte(0), byte(4));
    matches!(profile, 0x42 | 0x4d | 0x64) && (1..=52).contains(&level)
}

/// AAC-LC or HE-AAC.
fn aac(codec: &str) -> bool {
    matches!(
        codec,
        "mp4a.40.2" | "mp4a.40.5" | "mp4a.40.02" | "mp4a.40.05"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_progressive_youtube_file_plays() {
        assert_eq!(
            can_play_type(r#"video/mp4; codecs="avc1.42001E, mp4a.40.2""#),
            CanPlay::Probably
        );
        assert_eq!(
            can_play_type("video/mp4; codecs=\"avc1.4D401F\""),
            CanPlay::Probably
        );
        assert_eq!(
            can_play_type("audio/mp4; codecs=mp4a.40.5"),
            CanPlay::Probably
        );
        assert_eq!(can_play_type("VIDEO/MP4"), CanPlay::Maybe);
    }

    #[test]
    fn everything_else_is_no() {
        for mime in [
            "",
            "video/webm",
            r#"video/webm; codecs="vp9""#,
            r#"video/mp4; codecs="av01.0.05M.08""#,
            r#"video/mp4; codecs="avc1.42001E, opus""#,
            r#"video/mp4; codecs="av99.0.05M.08""#,
            // H.264 in audio/mp4 is no audio.
            r#"audio/mp4; codecs="avc1.42001E""#,
            // An unknown profile, and a level past what anyone decodes.
            r#"video/mp4; codecs="avc1.F4001E""#,
            r#"video/mp4; codecs="avc1.6400FF""#,
            r#"video/mp4; codecs="""#,
            "video/mp4; nonsense",
            "application/vnd.apple.mpegurl",
        ] {
            assert_eq!(can_play_type(mime), CanPlay::No, "{mime}");
        }
    }

    #[test]
    fn the_answers_read_as_the_web_spells_them() {
        assert_eq!(CanPlay::No.as_str(), "");
        assert_eq!(CanPlay::Maybe.as_str(), "maybe");
        assert_eq!(CanPlay::Probably.as_str(), "probably");
    }
}
