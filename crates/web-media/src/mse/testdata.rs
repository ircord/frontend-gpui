//! Byte streams for the tests: fragmented MP4 and WebM built box by box
//! and element by element, with payloads that decode to nothing.

pub mod mp4 {
    pub fn mp4_box(ty: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(ty);
        v.extend_from_slice(body);
        v
    }

    fn full(version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
        let mut v = ((u32::from(version) << 24) | flags).to_be_bytes().to_vec();
        v.extend_from_slice(body);
        v
    }

    /// A track of an initialization segment.
    #[derive(Clone)]
    pub struct T {
        pub id: u32,
        pub handler: [u8; 4],
        pub timescale: u32,
        pub fourcc: [u8; 4],
        pub entry: Vec<u8>,
        pub edit: Option<u32>,
        pub encrypted: bool,
    }

    fn visual(w: u16, h: u16) -> Vec<u8> {
        let mut e = vec![0u8; 6];
        e.extend_from_slice(&1u16.to_be_bytes());
        e.extend_from_slice(&[0; 16]);
        e.extend_from_slice(&w.to_be_bytes());
        e.extend_from_slice(&h.to_be_bytes());
        e.extend_from_slice(&0x0048_0000u32.to_be_bytes());
        e.extend_from_slice(&0x0048_0000u32.to_be_bytes());
        e.extend_from_slice(&[0; 4]);
        e.extend_from_slice(&1u16.to_be_bytes());
        e.extend_from_slice(&[0; 32]);
        e.extend_from_slice(&0x18u16.to_be_bytes());
        e.extend_from_slice(&0xffffu16.to_be_bytes());
        e
    }

    fn sound(channels: u16, rate: u32) -> Vec<u8> {
        let mut e = vec![0u8; 6];
        e.extend_from_slice(&1u16.to_be_bytes());
        e.extend_from_slice(&[0; 8]);
        e.extend_from_slice(&channels.to_be_bytes());
        e.extend_from_slice(&16u16.to_be_bytes());
        e.extend_from_slice(&[0; 4]);
        e.extend_from_slice(&(rate << 16).to_be_bytes());
        e
    }

    /// H.264 Main 3.1, 1280×720.
    pub fn video(id: u32, timescale: u32) -> T {
        let mut entry = visual(1280, 720);
        entry.extend(mp4_box(b"avcC", &[1, 0x4d, 0x40, 0x1f, 0xff, 0xe0, 0]));
        T {
            id,
            handler: *b"vide",
            timescale,
            fourcc: *b"avc1",
            entry,
            edit: None,
            encrypted: false,
        }
    }

    /// VP9 profile 0 level 4, 8 bits, 1920×1080.
    pub fn vp9(id: u32, timescale: u32) -> T {
        let mut entry = visual(1920, 1080);
        entry.extend(mp4_box(b"vpcC", &full(1, 0, &[0, 40, 0x80, 1, 1, 1, 0, 0])));
        T {
            id,
            handler: *b"vide",
            timescale,
            fourcc: *b"vp09",
            entry,
            edit: None,
            encrypted: false,
        }
    }

    /// AAC-LC, stereo.
    pub fn aac(id: u32, rate: u32) -> T {
        let asc = [0x12u8, 0x10];
        let mut dsi = vec![5, asc.len() as u8];
        dsi.extend_from_slice(&asc);
        let mut dcd = vec![0x40, 0x15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        dcd.extend(dsi);
        let mut es = vec![0, 1, 0];
        es.push(4);
        es.push(dcd.len() as u8);
        es.extend(dcd);
        let mut esd = vec![3, es.len() as u8];
        esd.extend(es);
        let mut entry = sound(2, rate);
        entry.extend(mp4_box(b"esds", &full(0, 0, &esd)));
        T {
            id,
            handler: *b"soun",
            timescale: rate,
            fourcc: *b"mp4a",
            entry,
            edit: None,
            encrypted: false,
        }
    }

    /// Opus, stereo, 312 samples of pre-skip.
    pub fn opus(id: u32) -> T {
        let mut entry = sound(2, 48_000);
        let mut dops = vec![0, 2];
        dops.extend_from_slice(&312u16.to_be_bytes());
        dops.extend_from_slice(&48_000u32.to_be_bytes());
        dops.extend_from_slice(&[0, 0, 0]);
        entry.extend(mp4_box(b"dOps", &dops));
        T {
            id,
            handler: *b"soun",
            timescale: 48_000,
            fourcc: *b"Opus",
            entry,
            edit: None,
            encrypted: false,
        }
    }

    fn trak(t: &T) -> Vec<u8> {
        let mut tkhd = vec![0u8; 8];
        tkhd.extend_from_slice(&t.id.to_be_bytes());
        tkhd.extend_from_slice(&[0; 72]);
        let mut mdhd = vec![0u8; 8];
        mdhd.extend_from_slice(&t.timescale.to_be_bytes());
        mdhd.extend_from_slice(&[0; 4]);
        mdhd.extend_from_slice(&0x55c4u16.to_be_bytes());
        mdhd.extend_from_slice(&[0; 2]);
        let mut hdlr = vec![0u8; 4];
        hdlr.extend_from_slice(&t.handler);
        hdlr.extend_from_slice(&[0; 13]);
        let (fourcc, mut entry) = (t.fourcc, t.entry.clone());
        let fourcc = if t.encrypted {
            let sinf = mp4_box(b"sinf", &mp4_box(b"frma", &fourcc));
            entry.extend(sinf);
            if &t.handler == b"vide" {
                *b"encv"
            } else {
                *b"enca"
            }
        } else {
            fourcc
        };
        let mut stsd = 1u32.to_be_bytes().to_vec();
        stsd.extend(mp4_box(&fourcc, &entry));
        let stbl = mp4_box(b"stbl", &mp4_box(b"stsd", &full(0, 0, &stsd)));
        let minf = mp4_box(b"minf", &stbl);
        let mdia = mp4_box(
            b"mdia",
            &[
                mp4_box(b"mdhd", &full(0, 0, &mdhd)),
                mp4_box(b"hdlr", &full(0, 0, &hdlr)),
                minf,
            ]
            .concat(),
        );
        let mut parts = vec![mp4_box(b"tkhd", &full(0, 3, &tkhd))];
        if let Some(e) = t.edit {
            let mut elst = 1u32.to_be_bytes().to_vec();
            elst.extend_from_slice(&0u32.to_be_bytes());
            elst.extend_from_slice(&e.to_be_bytes());
            elst.extend_from_slice(&0x0001_0000u32.to_be_bytes());
            parts.push(mp4_box(b"edts", &mp4_box(b"elst", &full(0, 0, &elst))));
        }
        parts.push(mdia);
        mp4_box(b"trak", &parts.concat())
    }

    /// `ftyp` and `moov`.
    pub fn init(tracks: &[T], duration: Option<f64>) -> Vec<u8> {
        let mut mvhd = vec![0u8; 8];
        mvhd.extend_from_slice(&1000u32.to_be_bytes());
        mvhd.extend_from_slice(&(duration.map_or(0, |d| (d * 1000.0) as u32)).to_be_bytes());
        mvhd.extend_from_slice(&[0; 80]);
        let mut moov = mp4_box(b"mvhd", &full(0, 0, &mvhd));
        for t in tracks {
            moov.extend(trak(t));
        }
        let mut mvex = Vec::new();
        for t in tracks {
            let mut trex = t.id.to_be_bytes().to_vec();
            trex.extend_from_slice(&1u32.to_be_bytes());
            trex.extend_from_slice(&[0; 12]);
            mvex.extend(mp4_box(b"trex", &full(0, 0, &trex)));
        }
        moov.extend(mp4_box(b"mvex", &mvex));
        [
            mp4_box(b"ftyp", b"iso6\0\0\0\0iso6mp41"),
            mp4_box(b"moov", &moov),
        ]
        .concat()
    }

    /// One sample of a media segment.
    #[derive(Clone, Copy)]
    pub struct S {
        pub duration: u32,
        pub size: u32,
        pub flags: u32,
        pub cto: i32,
    }

    impl S {
        pub fn key(duration: u32, size: u32) -> S {
            S {
                duration,
                size,
                flags: 0x0200_0000,
                cto: 0,
            }
        }
        pub fn delta(duration: u32, size: u32) -> S {
            S {
                duration,
                size,
                flags: 0x0101_0000,
                cto: 0,
            }
        }
        pub fn cto(mut self, cto: i32) -> S {
            self.cto = cto;
            self
        }
    }

    fn fragment(track: u32, base: Option<u64>, samples: &[S], cut: usize) -> Vec<u8> {
        let size: u32 = samples.iter().map(|s| s.size).sum();
        let payload = vec![0xA5u8; (size as usize).saturating_sub(cut)];
        fragment_of(track, base, samples, &payload)
    }

    fn fragment_of(track: u32, base: Option<u64>, samples: &[S], payload: &[u8]) -> Vec<u8> {
        let tfhd = mp4_box(b"tfhd", &full(0, 0x2_0000, &track.to_be_bytes()));
        let tfdt = base.map(|b| mp4_box(b"tfdt", &full(1, 0, &b.to_be_bytes())));
        let trun = |offset: u32| {
            let mut d = (samples.len() as u32).to_be_bytes().to_vec();
            d.extend_from_slice(&offset.to_be_bytes());
            for s in samples {
                d.extend_from_slice(&s.duration.to_be_bytes());
                d.extend_from_slice(&s.size.to_be_bytes());
                d.extend_from_slice(&s.flags.to_be_bytes());
                d.extend_from_slice(&s.cto.to_be_bytes());
            }
            mp4_box(b"trun", &full(1, 0xF01, &d))
        };
        let moof = |offset: u32| {
            let mut traf = tfhd.clone();
            if let Some(t) = &tfdt {
                traf.extend_from_slice(t);
            }
            traf.extend(trun(offset));
            mp4_box(
                b"moof",
                &[
                    mp4_box(b"mfhd", &full(0, 0, &1u32.to_be_bytes())),
                    mp4_box(b"traf", &traf),
                ]
                .concat(),
            )
        };
        let len = moof(0).len() as u32;
        [
            mp4_box(b"styp", b"msdh\0\0\0\0msdhmsix"),
            moof(len + 8),
            mp4_box(b"mdat", payload),
        ]
        .concat()
    }

    /// A segment of real samples: each of `samples` (its size included)
    /// takes its bytes from `data`, in order.
    pub fn segment_of(track: u32, base: u64, samples: &[S], data: &[u8]) -> Vec<u8> {
        fragment_of(track, Some(base), samples, data)
    }

    /// `styp`, `moof` and `mdat`: `samples` of `track` from `base` (in
    /// the track's timescale).
    pub fn segment(track: u32, base: u64, samples: &[S]) -> Vec<u8> {
        fragment(track, Some(base), samples, 0)
    }

    pub fn segment_without_tfdt(track: u32, samples: &[S]) -> Vec<u8> {
        fragment(track, None, samples, 0)
    }

    /// A segment whose `mdat` lacks its last `cut` bytes.
    pub fn segment_short_mdat(track: u32, samples: &[S], cut: usize) -> Vec<u8> {
        fragment(track, Some(0), samples, cut)
    }
}

pub mod webm {
    pub const SEGMENT: u32 = 0x1853_8067;
    pub const CLUSTER: u32 = 0x1F43_B675;

    fn id_bytes(id: u32) -> Vec<u8> {
        let b = id.to_be_bytes();
        let skip = b.iter().position(|x| *x != 0).unwrap_or(3);
        b[skip..].to_vec()
    }

    /// An element with an eight-byte size.
    pub fn el(id: u32, body: &[u8]) -> Vec<u8> {
        let mut v = id_bytes(id);
        let mut size = (body.len() as u64).to_be_bytes();
        size[0] = 0x01;
        v.extend_from_slice(&size);
        v.extend_from_slice(body);
        v
    }

    /// The header of an element of unknown size.
    pub fn open(id: u32) -> Vec<u8> {
        let mut v = id_bytes(id);
        v.extend_from_slice(&[0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
        v
    }

    pub fn uint(id: u32, v: u64) -> Vec<u8> {
        let b = v.to_be_bytes();
        let skip = b.iter().position(|x| *x != 0).unwrap_or(7);
        el(id, &b[skip..])
    }

    pub fn float(id: u32, v: f64) -> Vec<u8> {
        el(id, &v.to_be_bytes())
    }

    pub struct T {
        pub entry: Vec<u8>,
    }

    /// VP9 profile 0 level 4, 8 bits, 1920×1080.
    pub fn vp9(number: u64) -> T {
        T {
            entry: [
                uint(0xD7, number),
                uint(0x73C5, number),
                uint(0x83, 1),
                el(0x86, b"V_VP9"),
                el(0x63A2, &[1, 1, 0, 2, 1, 40, 3, 1, 8]),
                el(0xE0, &[uint(0xB0, 1920), uint(0xBA, 1080)].concat()),
            ]
            .concat(),
        }
    }

    /// Opus, stereo, 6.5 ms of codec delay.
    pub fn opus(number: u64) -> T {
        let mut head = b"OpusHead".to_vec();
        head.extend_from_slice(&[1, 2]);
        head.extend_from_slice(&312u16.to_le_bytes());
        head.extend_from_slice(&48_000u32.to_le_bytes());
        head.extend_from_slice(&[0, 0, 0]);
        T {
            entry: [
                uint(0xD7, number),
                uint(0x83, 2),
                el(0x86, b"A_OPUS"),
                el(0x63A2, &head),
                uint(0x56AA, 6_500_000),
                uint(0x56BB, 80_000_000),
                el(0xE1, &[float(0xB5, 48_000.0), uint(0x9F, 2)].concat()),
            ]
            .concat(),
        }
    }

    /// The EBML header and the start of a segment of unknown size: its
    /// `Info` (milliseconds) and `Tracks`. With `junk`, a `SeekHead` and a
    /// `Void` come first, to be skipped.
    pub fn header(tracks: &[T], duration: Option<f64>, junk: bool) -> Vec<u8> {
        let ebml = el(
            0x1A45_DFA3,
            &[
                uint(0x4286, 1),
                uint(0x42F7, 1),
                uint(0x42F2, 4),
                uint(0x42F3, 8),
                el(0x4282, b"webm"),
                uint(0x4287, 4),
                uint(0x4285, 2),
            ]
            .concat(),
        );
        let mut info = uint(0x2A_D7B1, 1_000_000);
        if let Some(d) = duration {
            info.extend(float(0x4489, d * 1000.0));
        }
        let mut out = ebml;
        out.extend(open(SEGMENT));
        if junk {
            out.extend(el(
                0x114D_9B74,
                &el(0x4DBB, &[uint(0x53AB, 1), uint(0x53AC, 0)].concat()),
            ));
            out.extend(el(0xEC, &[0; 20]));
        }
        out.extend(el(0x1549_A966, &info));
        let entries: Vec<u8> = tracks.iter().flat_map(|t| el(0xAE, &t.entry)).collect();
        out.extend(el(0x1654_AE6B, &entries));
        out
    }

    /// A block of a cluster.
    pub struct B {
        pub track: u8,
        pub time: i16,
        pub key: bool,
        pub sizes: Vec<usize>,
        /// `Some` for a `BlockGroup`: its duration and whether it refers to
        /// another block.
        pub group: Option<(Option<u64>, bool)>,
    }

    impl B {
        pub fn simple(track: u8, time: i16, key: bool, size: usize) -> B {
            B {
                track,
                time,
                key,
                sizes: vec![size],
                group: None,
            }
        }
        pub fn group(
            track: u8,
            time: i16,
            duration: Option<u64>,
            referenced: bool,
            size: usize,
        ) -> B {
            B {
                track,
                time,
                key: false,
                sizes: vec![size],
                group: Some((duration, referenced)),
            }
        }
        /// Xiph-laced frames.
        pub fn xiph(track: u8, time: i16, sizes: &[usize]) -> B {
            B {
                track,
                time,
                key: true,
                sizes: sizes.to_vec(),
                group: None,
            }
        }

        fn bytes(&self) -> Vec<u8> {
            let mut b = vec![0x80 | self.track];
            b.extend_from_slice(&self.time.to_be_bytes());
            let laced = self.sizes.len() > 1;
            let mut flags = if self.key && self.group.is_none() {
                0x80
            } else {
                0
            };
            if laced {
                flags |= 0x02;
            }
            b.push(flags);
            if laced {
                b.push((self.sizes.len() - 1) as u8);
                for s in &self.sizes[..self.sizes.len() - 1] {
                    let mut s = *s;
                    while s >= 255 {
                        b.push(255);
                        s -= 255;
                    }
                    b.push(s as u8);
                }
            }
            // An Opus packet of 20 ms, as far as its first byte says.
            b.extend(std::iter::repeat_n(0xFC, self.sizes.iter().sum()));
            match self.group {
                None => el(0xA3, &b),
                Some((duration, referenced)) => {
                    let mut g = el(0xA1, &b);
                    if let Some(d) = duration {
                        g.extend(uint(0x9B, d));
                    }
                    if referenced {
                        g.extend(el(0xFB, &[0xDF]));
                    }
                    el(0xA0, &g)
                }
            }
        }
    }

    /// A cluster at `time` (milliseconds), of known size or not.
    pub fn cluster(time: u64, blocks: &[B], known: bool) -> Vec<u8> {
        let mut body = uint(0xE7, time);
        for b in blocks {
            body.extend(b.bytes());
        }
        if known {
            el(CLUSTER, &body)
        } else {
            [open(CLUSTER), body].concat()
        }
    }
}
