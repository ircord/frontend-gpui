//! Reading the stream-protection status YouTube puts in its media answers.
//!
//! A `videoplayback` answer of the `application/vnd.yt-ump` type is a run of
//! parts, each a type and a length in UMP's variable-length integers, then
//! that many bytes. Part 58 holds a protobuf message whose field 1 is the
//! status: 1 fine, 2 attestation pending, 3 attestation required. The
//! engine only reads it, to fall back to the link card when it is not 1;
//! it never acts on the media itself here.

/// Reads parts as the bytes arrive, keeping only the status parts.
#[derive(Default)]
pub struct Scanner {
    header: Vec<u8>,
    /// The part being skipped or kept: its type and the bytes left.
    part: Option<(u64, u64)>,
    kept: Vec<u8>,
    statuses: Vec<u64>,
}

const STATUS_PART: u64 = 58;
/// Larger status parts are not believed.
const MAX_STATUS_PART: u64 = 1024;

impl Scanner {
    pub fn push(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            match self.part {
                Some((ty, left)) => {
                    let n = (left as usize).min(data.len());
                    if ty == STATUS_PART {
                        self.kept.extend_from_slice(&data[..n]);
                    }
                    data = &data[n..];
                    let left = left - n as u64;
                    if left == 0 {
                        self.part = None;
                        if ty == STATUS_PART {
                            if let Some(s) = protobuf_field1(&self.kept) {
                                self.statuses.push(s);
                            }
                            self.kept.clear();
                        }
                    } else {
                        self.part = Some((ty, left));
                    }
                }
                None => {
                    self.header.push(data[0]);
                    data = &data[1..];
                    if let Some((ty, used)) = varint(&self.header)
                        && let Some((len, used2)) = varint(&self.header[used..])
                    {
                        debug_assert_eq!(used + used2, self.header.len());
                        self.header.clear();
                        if ty == STATUS_PART && len > MAX_STATUS_PART {
                            self.part = Some((u64::MAX, len));
                        } else if len > 0 {
                            self.part = Some((ty, len));
                        }
                    }
                }
            }
        }
    }

    /// Statuses read since the last call.
    pub fn take_statuses(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.statuses)
    }
}

/// One UMP variable-length integer: its value and its length in bytes, or
/// `None` when `b` does not hold all of it yet.
fn varint(b: &[u8]) -> Option<(u64, usize)> {
    let first = *b.first()?;
    let n = match first {
        0..=127 => 1,
        128..=191 => 2,
        192..=223 => 3,
        224..=239 => 4,
        _ => 5,
    };
    if b.len() < n {
        return None;
    }
    let v = match n {
        1 => first as u64,
        2 => (first as u64 & 0x3f) + 64 * b[1] as u64,
        3 => (first as u64 & 0x1f) + 32 * (b[1] as u64 + 256 * b[2] as u64),
        4 => (first as u64 & 0x0f) + 16 * (b[1] as u64 + 256 * (b[2] as u64 + 256 * b[3] as u64)),
        _ => u32::from_le_bytes([b[1], b[2], b[3], b[4]]) as u64,
    };
    Some((v, n))
}

/// Field 1 of a protobuf message when it is a varint.
fn protobuf_field1(msg: &[u8]) -> Option<u64> {
    let mut i = 0;
    while i < msg.len() {
        let (key, n) = pb_varint(&msg[i..])?;
        i += n;
        let field = key >> 3;
        match key & 7 {
            0 => {
                let (v, n) = pb_varint(&msg[i..])?;
                i += n;
                if field == 1 {
                    return Some(v);
                }
            }
            // Lengths come from the network: a bogus one ends the read.
            1 => i = i.checked_add(8)?,
            2 => {
                let (len, n) = pb_varint(&msg[i..])?;
                i = i.checked_add(n)?.checked_add(usize::try_from(len).ok()?)?;
            }
            5 => i = i.checked_add(4)?,
            _ => return None,
        }
    }
    None
}

fn pb_varint(b: &[u8]) -> Option<(u64, usize)> {
    let mut v = 0u64;
    for (i, byte) in b.iter().enumerate().take(10) {
        v |= ((byte & 0x7f) as u64) << (7 * i);
        if byte & 0x80 == 0 {
            return Some((v, i + 1));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_malformed_status_part_reads_as_nothing() {
        let mut s = Scanner::default();
        // Part 58: field 2, length-delimited, claiming u64::MAX bytes.
        let mut part = vec![58u8, 12, 0x12];
        part.extend([0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01]);
        part.push(0x08);
        s.push(&part);
        assert!(s.take_statuses().is_empty());
    }

    fn part(ty: u8, payload: &[u8]) -> Vec<u8> {
        let mut v = vec![ty, payload.len() as u8];
        v.extend_from_slice(payload);
        v
    }

    #[test]
    fn reads_the_status_across_chunks_and_skips_media() {
        let mut stream = part(20, &[0xAA; 100]);
        stream.extend(part(58, &[0x08, 0x02, 0x10, 0x05]));
        stream.extend(part(21, &[0xBB; 50]));
        stream.extend(part(58, &[0x08, 0x01]));
        let mut s = Scanner::default();
        for chunk in stream.chunks(3) {
            s.push(chunk);
        }
        assert_eq!(s.take_statuses(), vec![2, 1]);
        assert!(s.take_statuses().is_empty());
    }

    #[test]
    fn two_byte_lengths() {
        // A 200-byte part: 200 = (0x80 | 8) & 0x3f + 64 * 3.
        let mut stream = vec![20, 0x80 | 8, 3];
        stream.extend(std::iter::repeat_n(0u8, 200));
        stream.extend(part(58, &[0x08, 0x03]));
        let mut s = Scanner::default();
        s.push(&stream);
        assert_eq!(s.take_statuses(), vec![3]);
    }
}
