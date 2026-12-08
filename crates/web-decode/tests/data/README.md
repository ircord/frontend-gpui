# Test streams

Small, and each made or chosen for one check in `src/`:

| File | What | From |
| --- | --- | --- |
| `av1-1-b8-01-size-226x226.ivf`, `av1-1-b8-23-film_grain-50.ivf` and their `.md5` | AV1 conformance streams with the MD5 of every decoded I420 picture (`aomdec --i420 --md5`), the second with film grain | The Alliance for Open Media's libaom test data, `https://storage.googleapis.com/aom-test-data/<name>`, under libaom's BSD 2-Clause licence (`libaom-LICENSE`) and the Alliance for Open Media Patent License 1.0 (`libaom-PATENTS`), both copied here from libaom |
| `vp9-176x144.ivf` | 12 frames of VP9 from libvpx, key frames every six | `gst-launch-1.0 videotestsrc num-buffers=12 pattern=ball ! video/x-raw,format=I420,width=176,height=144,framerate=30/1 ! vp9enc keyframe-max-dist=6 deadline=1 target-bitrate=200000 ! avmux_ivf ! filesink location=vp9-176x144.ivf` in the build container |
| `sine-440.aac` | A 440 Hz tone in stereo, AAC-LC at 44.1 kHz, in ADTS | `gst-launch-1.0 audiotestsrc num-buffers=10 freq=440 volume=0.5 ! audio/x-raw,rate=44100,channels=2 ! avenc_aac ! aacparse ! audio/mpeg,stream-format=adts ! filesink location=sine-440.aac` in the build container |

Opus is encoded in the tests themselves, with `opus-pure`'s encoder.
