//! HTML's `btoa` and `atob`: base64 over strings of bytes (each character
//! one byte), with the forgiving decoder of the Infra standard.

use crate::js::glue::{Error, Result};

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn invalid(what: &str) -> Error {
    Error::Dom("InvalidCharacterError", what.into())
}

pub fn btoa(data: &str) -> Result<String> {
    let mut bytes = Vec::with_capacity(data.len());
    for c in data.chars() {
        let c = c as u32;
        if c > 0xff {
            return Err(invalid(
                "Failed to execute 'btoa' on 'Window': The string to be encoded contains characters outside of the Latin1 range.",
            ));
        }
        bytes.push(c as u8);
    }
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.len();
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let v = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            if i <= n {
                out.push(ALPHABET[((v >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    Ok(out)
}

pub fn atob(data: &str) -> Result<String> {
    let bad = || {
        invalid(
            "Failed to execute 'atob' on 'Window': The string to be decoded is not correctly encoded.",
        )
    };
    let mut s: Vec<char> = data
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\u{c}' | '\r' | ' '))
        .collect();
    if s.len().is_multiple_of(4) {
        for _ in 0..2 {
            if s.last() == Some(&'=') {
                s.pop();
            }
        }
    }
    if s.len() % 4 == 1 {
        return Err(bad());
    }
    let mut out = String::with_capacity(s.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits = 0;
    for c in s {
        let v = match c {
            'A'..='Z' => c as u32 - 'A' as u32,
            'a'..='z' => c as u32 - 'a' as u32 + 26,
            '0'..='9' => c as u32 - '0' as u32 + 52,
            '+' => 62,
            '/' => 63,
            _ => return Err(bad()),
        };
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(char::from(((acc >> bits) & 0xff) as u8));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        for s in [
            "",
            "f",
            "fo",
            "foo",
            "foob",
            "fooba",
            "foobar",
            "\u{ff}\u{0}\u{80}",
        ] {
            assert_eq!(atob(&btoa(s).unwrap()).unwrap(), s);
        }
        assert_eq!(btoa("foobar").unwrap(), "Zm9vYmFy");
        assert_eq!(btoa("fo").unwrap(), "Zm8=");
    }

    #[test]
    fn forgiving_decode() {
        assert_eq!(atob(" Zm8 ").unwrap(), "fo");
        assert_eq!(atob("Zm8").unwrap(), "fo");
        assert!(atob("Zm8==").is_err());
        assert!(atob("Z").is_err());
        assert!(atob("Zm*=").is_err());
        assert!(btoa("\u{100}").is_err());
    }
}
