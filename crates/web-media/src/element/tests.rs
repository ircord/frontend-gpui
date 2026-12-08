use std::sync::{Arc, Mutex};

use super::*;

/// A player the test drives by hand.
struct Inner {
    state: State,
    position: Duration,
    duration: Option<Duration>,
    natural: Option<(u32, u32)>,
    buffered: Option<(Duration, Duration)>,
    /// Finished seeks; `None` for a player that does not count them.
    seeks: Option<u64>,
    /// Seeks asked for, counted where `seeks` is.
    asked: u64,
    redirect: Option<String>,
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
        let mut inner = self.0.lock().unwrap();
        inner.asked += 1;
        inner.calls.push(format!("seek {}", to.as_millis()));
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
    fn seeks_asked(&self) -> Option<u64> {
        let inner = self.0.lock().unwrap();
        inner.seeks.map(|_| inner.asked)
    }
    fn redirect(&self) -> Option<String> {
        self.0.lock().unwrap().redirect.clone()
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
        // A new player: no redirect yet, and its own count of seeks.
        let mut inner = self.player.lock().unwrap();
        inner.redirect = None;
        inner.asked = 0;
        if inner.seeks.is_some() {
            inner.seeks = Some(0);
        }
        drop(inner);
        Ok(Box::new(Fake(self.player.clone())))
    }
}

/// The page's engine: its own name, the embed page as referrer, a cookie
/// only for `media.example`.
struct Page;

impl Requests for Page {
    fn media_headers(&self, url: &Url) -> Headers {
        Headers {
            user_agent: Some("Mozilla/5.0 (X11; Linux x86_64) IRCordWeb/0.16.0".into()),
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
        asked: 0,
        redirect: None,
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
                user_agent: Some("Mozilla/5.0 (X11; Linux x86_64) IRCordWeb/0.16.0".into()),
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
    // The page's seeked handler reads the target, not where the player
    // was left.
    assert_eq!(t.element.current_time(), 10.0);
    t.tick(100);
    assert_eq!(t.element.current_time(), 10.0);
    // Once the player gets there, its position counts again.
    t.set(|p| p.position = Duration::from_millis(10_100));
    t.tick(100);
    assert_eq!(t.element.current_time(), 10.1);
}

#[test]
fn a_second_seek_is_not_finished_by_the_first() {
    let mut t = test();
    t.ready();
    t.element.set_current_time(10.0);
    assert_eq!(t.tick(0), ["seeking"]);
    t.element.set_current_time(20.0);
    assert_eq!(t.tick(0), ["seeking"]);
    // The first seek finishes; the second has not.
    t.set(|p| {
        p.seeks = Some(1);
        p.position = Duration::from_secs(10);
    });
    let tasks = t.tick(100);
    assert!(
        tasks.is_empty(),
        "the second seek finished early: {tasks:?}"
    );
    assert!(t.element.seeking());
    assert_eq!(t.element.current_time(), 20.0);
    t.set(|p| {
        p.seeks = Some(2);
        p.position = Duration::from_secs(20);
    });
    assert_eq!(t.tick(100), ["timeupdate", "seeked"]);
    assert_eq!(t.element.current_time(), 20.0);
}

#[test]
fn a_counted_seek_whose_count_never_comes_settles_by_the_position() {
    let mut t = test();
    t.ready();
    t.element.set_current_time(10.0);
    assert_eq!(t.tick(0), ["seeking"]);
    t.set(|p| p.position = Duration::from_secs(10));
    assert!(t.tick(500).is_empty());
    assert_eq!(t.tick(600), ["timeupdate", "seeked"]);
}

#[test]
fn a_missed_count_while_playing_settles_as_the_player_goes_on() {
    let mut t = test();
    t.playing();
    t.element.set_current_time(10.0);
    assert_eq!(t.tick(0), ["seeking"]);
    t.set(|p| p.position = Duration::from_millis(10_500));
    assert!(t.tick(500).is_empty());
    t.set(|p| p.position = Duration::from_millis(11_100));
    assert_eq!(t.tick(600), ["timeupdate", "seeked"]);
    assert_eq!(t.element.current_time(), 11.1);
}

#[test]
fn a_huge_seek_on_an_endless_video_does_not_panic() {
    let mut t = test();
    t.element.set_src(Some(SRC));
    // Settled with no length: endless.
    t.set(|p| p.state = State::Paused);
    t.tick(0);
    assert!(t.element.duration().is_infinite());
    t.calls();
    t.element.set_current_time(1e300);
    // As far as the player's milliseconds go.
    let calls = t.calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].starts_with("seek 18446744073709"), "{calls:?}");
    assert!(t.element.current_time() >= 1.8e16);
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
fn autoplaying_keeps_the_autoplay_attribute_and_the_next_load_autoplays_too() {
    let mut t = test();
    t.element.set_autoplay(true);
    t.element.set_src(Some(SRC));
    t.set(|p| {
        p.state = State::Paused;
        p.duration = Some(Duration::from_secs(60));
    });
    t.tick(0);
    assert!(!t.element.paused());
    assert!(t.element.autoplay());
    t.element.set_src(Some("https://media.example/next"));
    assert!(t.element.paused());
    t.tick(0);
    assert!(!t.element.paused(), "the next video did not autoplay");
}

#[test]
fn pause_before_the_data_cancels_autoplay() {
    let mut t = test();
    t.element.set_autoplay(true);
    t.element.set_src(Some(SRC));
    t.element.pause();
    t.set(|p| {
        p.state = State::Paused;
        p.duration = Some(Duration::from_secs(60));
    });
    t.tick(0);
    assert!(t.element.paused(), "autoplay ran after pause()");
}

#[test]
fn the_metadata_waits_for_the_picture_size() {
    let mut t = test();
    t.element.set_src(Some(SRC));
    t.set(|p| p.duration = Some(Duration::from_secs(60)));
    // A length but no size yet, still loading.
    assert_eq!(t.tick(0), ["loadstart"]);
    assert_eq!(t.element.ready_state(), ReadyState::HaveNothing);
    t.set(|p| p.natural = Some((640, 360)));
    assert_eq!(t.tick(0), ["durationchange", "loadedmetadata", "resize"]);
    assert_eq!(t.element.video_width(), 640);
}

#[test]
fn fetching_again_after_a_seek_past_what_was_held_is_loading() {
    let mut t = test();
    t.ready();
    t.set(|p| p.buffered = Some((Duration::ZERO, Duration::from_secs(60))));
    assert_eq!(t.tick(0), ["progress", "suspend"]);
    assert_eq!(t.element.network_state(), NetworkState::Idle);
    assert!(t.tick(400).is_empty());
    // The player fetches again from 30 s.
    t.set(|p| p.buffered = Some((Duration::from_secs(30), Duration::from_secs(31))));
    assert_eq!(t.tick(400), ["progress"]);
    assert_eq!(t.element.network_state(), NetworkState::Loading);
    t.set(|p| p.buffered = Some((Duration::from_secs(30), Duration::from_secs(40))));
    assert_eq!(t.tick(400), ["progress"]);
}

#[test]
fn a_failure_while_seeking_ends_the_seek() {
    let mut t = test();
    t.ready();
    t.element.set_current_time(30.0);
    assert_eq!(t.tick(0), ["seeking"]);
    t.set(|p| p.state = State::Failed);
    assert_eq!(t.tick(100), ["error"]);
    assert!(!t.element.seeking());
}

#[test]
fn a_redirect_is_followed_with_the_headers_for_the_new_address() {
    let mut t = test();
    t.element
        .set_src(Some("https://first.example/videoplayback?itag=18"));
    t.tick(0);
    t.set(|p| p.redirect = Some("https://media.example/videoplayback?itag=18&r=1".into()));
    assert!(t.tick(100).is_empty());
    {
        let opened = t.opened.lock().unwrap();
        assert_eq!(opened.len(), 2);
        // No cookie for the first host, the second's own for the second.
        assert_eq!(opened[0].1.cookie, None);
        assert_eq!(
            opened[1].0,
            "https://media.example/videoplayback?itag=18&r=1"
        );
        assert_eq!(opened[1].1.cookie.as_deref(), Some("k=v"));
    }
    // currentSrc stays the address the page gave.
    assert_eq!(
        t.element.current_src(),
        "https://first.example/videoplayback?itag=18"
    );
    t.set(|p| {
        p.state = State::Paused;
        p.duration = Some(Duration::from_secs(60));
    });
    assert_eq!(
        t.tick(0),
        [
            "durationchange",
            "loadedmetadata",
            "loadeddata",
            "canplay",
            "canplaythrough"
        ]
    );
}

#[test]
fn a_cookie_leaves_with_a_redirect_only_to_where_the_jar_gives_it() {
    // From the cookie's host to another: the other host's (none).
    let mut t = test();
    t.element.set_src(Some(SRC));
    t.set(|p| p.redirect = Some("//elsewhere.example/v".into()));
    t.tick(0);
    let opened = t.opened.lock().unwrap();
    assert_eq!(opened[1].0, "https://elsewhere.example/v");
    assert_eq!(opened[1].1.cookie, None);
}

#[test]
fn a_redirect_down_to_http_or_without_end_fails() {
    let mut t = test();
    t.element.set_src(Some(SRC));
    t.set(|p| p.redirect = Some("http://media.example/v".into()));
    assert_eq!(t.tick(0), ["loadstart", "error"]);
    assert_eq!(
        t.element.error().unwrap().code,
        MediaErrorCode::SrcNotSupported
    );
    assert_eq!(t.opened.lock().unwrap().len(), 1);

    let mut t = test();
    t.element.set_src(Some(SRC));
    t.tick(0);
    for _ in 0..REDIRECTS {
        t.set(|p| p.redirect = Some("/again".into()));
        assert!(t.tick(0).is_empty());
    }
    t.set(|p| p.redirect = Some("/again".into()));
    assert_eq!(t.tick(0), ["error"]);
    assert_eq!(t.opened.lock().unwrap().len(), 1 + REDIRECTS as usize);
}

#[test]
fn a_redirect_while_playing_picks_up_where_the_page_is() {
    let mut t = test();
    t.playing();
    t.set(|p| p.position = Duration::from_secs(12));
    t.tick(300);
    t.set(|p| {
        p.redirect = Some("https://media.example/r2".into());
        p.state = State::Loading;
        p.position = Duration::ZERO;
    });
    assert!(t.tick(100).is_empty());
    assert_eq!(t.calls(), ["volume 1", "mute false", "seek 12000", "play"]);
    // The page's time holds while the new player gets there.
    assert_eq!(t.element.current_time(), 12.0);
    assert!(!t.element.paused());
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
