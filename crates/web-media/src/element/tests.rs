use std::sync::{Arc, Mutex};

use super::*;

/// A player the test drives by hand.
struct Inner {
    state: State,
    position: Duration,
    duration: Option<Duration>,
    natural: Option<(u32, u32)>,
    buffered: Option<(Duration, Duration)>,
    seeks: Option<u64>,
    rates: bool,
    calls: Vec<String>,
}

type Player = Arc<Mutex<Inner>>;

struct Fake(Player);

impl Video for Fake {
    fn play(&self) {
        self.0.lock().unwrap().calls.push("play".into());
    }
    fn pause(&self) {
        self.0.lock().unwrap().calls.push("pause".into());
    }
    fn seek(&self, to: Duration) {
        self.0
            .lock()
            .unwrap()
            .calls
            .push(format!("seek {}", to.as_millis()));
    }
    fn set_volume(&self, volume: f32) {
        self.0
            .lock()
            .unwrap()
            .calls
            .push(format!("volume {volume}"));
    }
    fn set_muted(&self, muted: bool) {
        self.0.lock().unwrap().calls.push(format!("mute {muted}"));
    }
    fn state(&self) -> State {
        self.0.lock().unwrap().state
    }
    fn position(&self) -> Duration {
        self.0.lock().unwrap().position
    }
    fn duration(&self) -> Option<Duration> {
        self.0.lock().unwrap().duration
    }
    fn frame(&self, _after: u64) -> Option<Frame> {
        None
    }
    fn natural_size(&self) -> Option<(u32, u32)> {
        self.0.lock().unwrap().natural
    }
    fn buffered(&self) -> Option<(Duration, Duration)> {
        self.0.lock().unwrap().buffered
    }
    fn seeks_done(&self) -> Option<u64> {
        self.0.lock().unwrap().seeks
    }
    fn set_rate(&self, rate: f64) -> bool {
        let mut inner = self.0.lock().unwrap();
        inner.calls.push(format!("rate {rate}"));
        inner.rates
    }
}

type Opened = Arc<Mutex<Vec<(String, Headers, u32, u32)>>>;

struct FakeOpener {
    player: Player,
    opened: Opened,
    fails: bool,
}

impl Opener for FakeOpener {
    fn open(
        &self,
        url: &str,
        headers: &Headers,
        width: u32,
        height: u32,
    ) -> Result<Box<dyn Video>, String> {
        self.opened
            .lock()
            .unwrap()
            .push((url.into(), headers.clone(), width, height));
        if self.fails {
            return Err("no".into());
        }
        Ok(Box::new(Fake(self.player.clone())))
    }
}

/// The page's engine: its own name, the embed page as referrer, a cookie
/// only for `media.example`.
struct Page;

impl Requests for Page {
    fn media_headers(&self, url: &Url) -> Headers {
        Headers {
            user_agent: Some("IRCord/0.16 (web engine)".into()),
            referer: Some("https://www.youtube.com/".into()),
            cookie: (url.host_str() == Some("media.example")).then(|| "k=v".into()),
        }
    }
}

struct Test {
    element: MediaElement,
    player: Player,
    opened: Opened,
    now: Instant,
}

const SRC: &str = "https://media.example/videoplayback?itag=18";

fn test_with(fails: bool, seeks: Option<u64>) -> Test {
    let player = Arc::new(Mutex::new(Inner {
        state: State::Loading,
        position: Duration::ZERO,
        duration: None,
        natural: None,
        buffered: None,
        seeks,
        rates: true,
        calls: Vec::new(),
    }));
    let opened = Opened::default();
    let element = MediaElement::new(
        Box::new(FakeOpener {
            player: player.clone(),
            opened: opened.clone(),
            fails,
        }),
        Box::new(Page),
        (640, 360),
    );
    Test {
        element,
        player,
        opened,
        now: Instant::now(),
    }
}

fn test() -> Test {
    test_with(false, Some(0))
}

impl Test {
    /// The tasks of one turn of the event loop, `ms` after the last one.
    fn tick(&mut self, ms: u64) -> Vec<String> {
        self.now += Duration::from_millis(ms);
        names(&self.element.tick(self.now))
    }

    fn set(&self, change: impl FnOnce(&mut Inner)) {
        change(&mut self.player.lock().unwrap());
    }

    fn calls(&self) -> Vec<String> {
        std::mem::take(&mut self.player.lock().unwrap().calls)
    }

    /// Loaded, paused, ready to play a 60 s video at 0.
    fn ready(&mut self) {
        self.element.set_src(Some(SRC));
        self.set(|p| {
            p.state = State::Paused;
            p.duration = Some(Duration::from_secs(60));
            p.natural = Some((640, 360));
        });
        self.tick(0);
        self.calls();
    }

    /// Ready and playing.
    fn playing(&mut self) {
        self.ready();
        self.element.play(1);
        self.set(|p| p.state = State::Playing);
        self.tick(0);
        self.calls();
    }
}

fn names(tasks: &[Task]) -> Vec<String> {
    tasks
        .iter()
        .map(|task| match task {
            Task::Fire(event) => event.name().to_string(),
            Task::Resolve(n) => format!("resolve {n}"),
            Task::Reject(n, why) => format!("reject {n} {}", why.name()),
        })
        .collect()
}

#[test]
fn a_source_loads_as_a_browser_reports_it() {
    let mut t = test();
    t.element.set_src(Some(SRC));
    assert_eq!(t.element.network_state(), NetworkState::Loading);
    assert_eq!(t.tick(0), ["loadstart"]);
    assert_eq!(t.element.ready_state(), ReadyState::HaveNothing);
    assert!(t.element.duration().is_nan());

    // Still loading: nothing new.
    assert!(t.tick(100).is_empty());

    t.set(|p| {
        p.state = State::Paused;
        p.duration = Some(Duration::from_millis(212_500));
        p.natural = Some((640, 360));
    });
    assert_eq!(
        t.tick(100),
        [
            "durationchange",
            "loadedmetadata",
            "resize",
            "loadeddata",
            "canplay",
            "canplaythrough"
        ]
    );
    assert_eq!(t.element.ready_state(), ReadyState::HaveEnoughData);
    assert_eq!(t.element.duration(), 212.5);
    assert_eq!(
        (t.element.video_width(), t.element.video_height()),
        (640, 360)
    );
    assert_eq!(t.element.current_src(), SRC);
    assert!(t.element.paused());
    assert_eq!(t.element.seekable(), [(0.0, 212.5)]);
}

#[test]
fn the_request_carries_the_page_engines_headers_and_the_picture_box() {
    let mut t = test();
    t.element.set_src(Some(SRC));
    let opened = t.opened.lock().unwrap().clone();
    assert_eq!(
        opened,
        [(
            SRC.to_string(),
            Headers {
                user_agent: Some("IRCord/0.16 (web engine)".into()),
                referer: Some("https://www.youtube.com/".into()),
                cookie: Some("k=v".into()),
            },
            640,
            360
        )]
    );
    // Volume and mute are the element's from the start.
    assert_eq!(t.calls(), ["volume 1", "mute false"]);
}

#[test]
fn play_before_the_data_waits_then_plays_and_resolves() {
    let mut t = test();
    t.element.set_src(Some(SRC));
    t.calls();
    t.element.play(7);
    assert!(!t.element.paused());
    assert_eq!(t.tick(0), ["loadstart", "play", "waiting"]);
    assert_eq!(t.calls(), ["play"]);
    t.set(|p| {
        p.state = State::Playing;
        p.duration = Some(Duration::from_secs(60));
    });
    assert_eq!(
        t.tick(100),
        [
            "durationchange",
            "loadedmetadata",
            "loadeddata",
            "canplay",
            "playing",
            "resolve 7",
            "canplaythrough",
            "timeupdate"
        ]
    );
}

#[test]
fn play_when_ready_resolves_at_once() {
    let mut t = test();
    t.ready();
    t.element.play(1);
    assert_eq!(t.tick(0), ["play", "playing", "resolve 1"]);
    assert_eq!(t.calls(), ["play"]);
    // A second play() while playing resolves too.
    t.element.play(2);
    t.set(|p| p.state = State::Playing);
    assert_eq!(t.tick(0), ["resolve 2", "timeupdate"]);
}

#[test]
fn pause_rejects_a_play_still_waiting() {
    let mut t = test();
    t.element.set_src(Some(SRC));
    t.element.play(1);
    t.element.pause();
    assert_eq!(
        t.tick(0),
        [
            "loadstart",
            "play",
            "waiting",
            "timeupdate",
            "pause",
            "reject 1 AbortError"
        ]
    );
    assert!(t.element.paused());
    assert_eq!(t.calls(), ["volume 1", "mute false", "play", "pause"]);
}

#[test]
fn time_updates_four_times_a_second_while_playing() {
    let mut t = test();
    t.playing();
    let mut updates = 0;
    for step in 1..=20 {
        t.set(|p| p.position = Duration::from_millis(step * 50));
        updates += t.tick(50).iter().filter(|e| *e == "timeupdate").count();
    }
    // One second of playing.
    assert_eq!(updates, 4);
    assert_eq!(t.element.current_time(), 1.0);
    // Paused: the time holds and no updates come.
    t.element.pause();
    t.set(|p| p.state = State::Paused);
    assert_eq!(t.tick(50), ["timeupdate", "pause"]);
    assert!(t.tick(1000).is_empty());
}

#[test]
fn a_seek_ends_when_the_player_counts_it_done() {
    let mut t = test();
    t.ready();
    t.element.set_current_time(30.0);
    assert!(t.element.seeking());
    assert_eq!(t.element.current_time(), 30.0);
    assert_eq!(t.calls(), ["seek 30000"]);
    assert_eq!(t.tick(0), ["seeking"]);
    // The player is still at 0 while seeking: the page sees the target.
    t.set(|p| p.state = State::Loading);
    assert!(t.tick(500).is_empty());
    assert_eq!(t.element.current_time(), 30.0);
    t.set(|p| {
        p.seeks = Some(1);
        p.state = State::Paused;
        p.position = Duration::from_secs(30);
    });
    assert_eq!(t.tick(100), ["timeupdate", "seeked"]);
    assert!(!t.element.seeking());
    assert_eq!(t.element.current_time(), 30.0);
}

#[test]
fn a_seek_past_the_end_goes_to_the_end() {
    let mut t = test();
    t.ready();
    t.element.set_current_time(500.0);
    assert_eq!(t.element.current_time(), 60.0);
    assert_eq!(t.calls(), ["seek 60000"]);
}

#[test]
fn where_the_player_does_not_count_seeks_the_position_settling_ends_one() {
    let mut t = test_with(false, None);
    t.ready();
    t.element.set_current_time(10.0);
    assert_eq!(t.tick(0), ["seeking"]);
    t.set(|p| p.position = Duration::from_millis(10_020));
    // Settled at the target, but not long enough yet.
    assert!(t.tick(100).is_empty());
    assert_eq!(t.tick(150), ["timeupdate", "seeked"]);
}

#[test]
fn a_seek_the_player_never_settles_ends_after_a_while() {
    let mut t = test_with(false, None);
    t.ready();
    t.element.set_current_time(10.0);
    t.set(|p| p.state = State::Loading);
    assert_eq!(t.tick(0), ["seeking"]);
    assert!(t.tick(14_000).is_empty());
    assert_eq!(t.tick(1_000), ["timeupdate", "seeked"]);
}

#[test]
fn current_time_before_the_metadata_is_where_playing_starts() {
    let mut t = test();
    t.element.set_src(Some(SRC));
    t.element.set_current_time(12.0);
    assert_eq!(t.element.current_time(), 12.0);
    t.set(|p| {
        p.state = State::Paused;
        p.duration = Some(Duration::from_secs(60));
    });
    assert_eq!(
        t.tick(0),
        ["loadstart", "durationchange", "loadedmetadata", "seeking"]
    );
    assert!(t.calls().contains(&"seek 12000".to_string()));
    t.set(|p| {
        p.seeks = Some(1);
        p.position = Duration::from_secs(12);
    });
    assert_eq!(
        t.tick(100),
        [
            "timeupdate",
            "seeked",
            "loadeddata",
            "canplay",
            "canplaythrough"
        ]
    );
}

#[test]
fn the_end_pauses_and_fires_ended() {
    let mut t = test();
    t.playing();
    t.set(|p| {
        p.state = State::Ended;
        p.position = Duration::from_millis(59_980);
    });
    assert_eq!(t.tick(100), ["timeupdate", "pause", "ended"]);
    assert!(t.element.paused());
    assert!(t.element.ended());
    assert_eq!(t.element.current_time(), 60.0);
    assert!(t.tick(1000).is_empty());

    // Playing again starts over.
    t.element.play(2);
    assert_eq!(t.tick(0), ["seeking", "play", "playing", "resolve 2"]);
    assert_eq!(t.calls(), ["seek 0", "play"]);
    assert!(!t.element.ended());
}

#[test]
fn a_looping_video_starts_over_instead_of_ending() {
    let mut t = test();
    t.element.set_loop(true);
    t.playing();
    t.set(|p| p.state = State::Ended);
    assert_eq!(t.tick(100), ["seeking"]);
    assert_eq!(t.calls(), ["seek 0", "play"]);
    assert!(!t.element.paused());
}

#[test]
fn a_source_that_does_not_open_is_not_supported() {
    let mut t = test_with(true, Some(0));
    t.element.set_src(Some(SRC));
    assert_eq!(t.tick(0), ["loadstart", "error"]);
    let error = t.element.error().unwrap();
    assert_eq!(error.code, MediaErrorCode::SrcNotSupported);
    assert_eq!(t.element.network_state(), NetworkState::NoSource);
    t.element.play(3);
    assert_eq!(t.tick(0), ["reject 3 NotSupportedError"]);
}

#[test]
fn only_http_addresses_are_opened() {
    for src in ["file:///etc/passwd", "data:video/mp4,AAAA", "not a url"] {
        let mut t = test();
        t.element.set_src(Some(src));
        assert_eq!(t.tick(0), ["loadstart", "error"], "{src}");
        assert!(t.opened.lock().unwrap().is_empty(), "{src}");
    }
}

#[test]
fn a_player_that_fails_before_the_metadata_is_not_supported() {
    let mut t = test();
    t.element.set_src(Some(SRC));
    t.element.play(1);
    t.set(|p| p.state = State::Failed);
    assert_eq!(
        t.tick(0),
        [
            "loadstart",
            "play",
            "waiting",
            "error",
            "reject 1 NotSupportedError"
        ]
    );
    assert_eq!(
        t.element.error().unwrap().code,
        MediaErrorCode::SrcNotSupported
    );
}

#[test]
fn a_player_that_fails_while_playing_is_a_network_error() {
    let mut t = test();
    t.playing();
    t.set(|p| p.state = State::Failed);
    assert_eq!(t.tick(100), ["error"]);
    assert_eq!(t.element.error().unwrap().code, MediaErrorCode::Network);
    assert_eq!(t.element.network_state(), NetworkState::Idle);
    // Nothing more comes from a player that has gone.
    assert!(t.tick(1000).is_empty());
}

#[test]
fn a_stall_while_playing_is_waiting_and_then_playing_again() {
    let mut t = test();
    t.playing();
    t.set(|p| p.state = State::Loading);
    // A moment of loading is not a stall.
    assert!(t.tick(100).is_empty());
    assert!(t.tick(300).is_empty());
    assert_eq!(t.tick(300), ["waiting"]);
    assert_eq!(t.element.ready_state(), ReadyState::HaveCurrentData);
    t.set(|p| p.state = State::Playing);
    assert_eq!(
        t.tick(100),
        ["canplay", "playing", "canplaythrough", "timeupdate"]
    );
}

#[test]
fn volume_mute_and_their_limits() {
    let mut t = test();
    t.ready();
    assert_eq!(t.element.set_volume(1.5), Err(Rejection::IndexSize));
    assert_eq!(t.element.set_volume(-0.1), Err(Rejection::IndexSize));
    assert_eq!(t.element.set_volume(0.5), Ok(()));
    assert_eq!(t.element.set_volume(0.5), Ok(()));
    t.element.set_muted(true);
    t.element.set_muted(true);
    assert_eq!(t.tick(0), ["volumechange", "volumechange"]);
    assert_eq!(t.calls(), ["volume 0.5", "mute true"]);
    assert_eq!((t.element.volume(), t.element.muted()), (0.5, true));
}

#[test]
fn a_rate_the_player_cannot_play_is_refused() {
    let mut t = test();
    t.ready();
    assert_eq!(t.element.set_playback_rate(2.0), Ok(()));
    assert_eq!(t.tick(0), ["ratechange"]);
    assert_eq!(t.calls(), ["rate 2"]);
    assert_eq!(t.element.playback_rate(), 2.0);

    t.set(|p| p.rates = false);
    assert_eq!(
        t.element.set_playback_rate(1.5),
        Err(Rejection::NotSupported)
    );
    assert_eq!(t.element.playback_rate(), 2.0);
    assert!(t.tick(0).is_empty());

    assert_eq!(
        t.element.set_playback_rate(100.0),
        Err(Rejection::NotSupported)
    );
    assert_eq!(
        t.element.set_playback_rate(-1.0),
        Err(Rejection::NotSupported)
    );
}

#[test]
fn rate_zero_holds_the_player_and_a_rate_lets_it_go() {
    let mut t = test();
    t.playing();
    assert_eq!(t.element.set_playback_rate(0.0), Ok(()));
    assert_eq!(t.calls(), ["pause"]);
    assert!(!t.element.paused());
    t.set(|p| p.rates = true);
    assert_eq!(t.element.set_playback_rate(1.0), Ok(()));
    assert_eq!(t.calls(), ["rate 1", "play"]);
}

#[test]
fn a_new_source_empties_the_element_first() {
    let mut t = test();
    t.playing();
    t.set(|p| p.position = Duration::from_secs(5));
    t.tick(300);
    // The new video has not loaded yet.
    t.set(|p| {
        p.state = State::Loading;
        p.duration = None;
    });
    t.element.set_src(Some("https://other.example/v.mp4"));
    assert_eq!(
        t.tick(0),
        [
            "abort",
            "emptied",
            "timeupdate",
            "durationchange",
            "loadstart"
        ]
    );
    assert!(t.element.paused());
    assert!(t.element.duration().is_nan());
    assert_eq!(t.element.current_time(), 0.0);
    assert_eq!(t.element.ready_state(), ReadyState::HaveNothing);
    // No cookie for another host.
    let opened = t.opened.lock().unwrap();
    assert_eq!(opened.last().unwrap().1.cookie, None);
}

#[test]
fn fetching_reports_progress_then_suspends_when_all_is_held() {
    let mut t = test();
    t.ready();
    t.set(|p| p.buffered = Some((Duration::ZERO, Duration::from_secs(10))));
    assert_eq!(t.tick(0), ["progress"]);
    assert_eq!(t.element.buffered(), [(0.0, 10.0)]);
    t.set(|p| p.buffered = Some((Duration::ZERO, Duration::from_secs(20))));
    // Not again so soon.
    assert!(t.tick(100).is_empty());
    assert_eq!(t.tick(300), ["progress"]);
    t.set(|p| p.buffered = Some((Duration::ZERO, Duration::from_secs(60))));
    assert_eq!(t.tick(400), ["progress", "suspend"]);
    assert_eq!(t.element.network_state(), NetworkState::Idle);
    assert!(t.tick(400).is_empty());
}

#[test]
fn autoplay_plays_once_there_is_enough() {
    let mut t = test();
    t.element.set_autoplay(true);
    t.element.set_src(Some(SRC));
    t.set(|p| {
        p.state = State::Paused;
        p.duration = Some(Duration::from_secs(60));
    });
    assert_eq!(
        t.tick(0),
        [
            "loadstart",
            "durationchange",
            "loadedmetadata",
            "loadeddata",
            "canplay",
            "canplaythrough",
            "play",
            "playing"
        ]
    );
    assert!(!t.element.paused());
    assert!(t.calls().contains(&"play".to_string()));
}

#[test]
fn a_rate_set_before_the_source_reaches_the_player() {
    let mut t = test();
    assert_eq!(t.element.set_default_playback_rate(1.5), Ok(()));
    t.element.set_src(Some(SRC));
    assert_eq!(t.element.playback_rate(), 1.5);
    assert_eq!(t.calls(), ["volume 1", "mute false", "rate 1.5"]);
    assert_eq!(t.tick(0), ["ratechange", "loadstart"]);
}
