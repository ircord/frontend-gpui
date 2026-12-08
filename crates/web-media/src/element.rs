//! `HTMLMediaElement` over an `ircord_platform::video::Video`: the
//! attributes the page reads, the methods it calls, and the events and
//! promise settlements a browser would queue, following the HTML
//! standard's media element algorithms for one source given by `src`.
use std::time::{Duration, Instant};

use ircord_platform::video::{Frame, Headers, State, Video};
use url::Url;

/// How often `timeupdate` fires while playing (the standard allows 15 to
/// 250 ms; browsers use 250).
const TIME_UPDATE: Duration = Duration::from_millis(250);
/// How often `progress` fires while the video is being fetched.
const PROGRESS: Duration = Duration::from_millis(350);
/// How long the player must have been fetching while playing before the
/// page hears `waiting`: going from paused to playing passes through a
/// moment of loading that is not a stall.
const STALL: Duration = Duration::from_millis(500);
/// Where the player does not count finished seeks: how long after a seek
/// the position must have settled near the target.
const SEEK_SETTLE: Duration = Duration::from_millis(200);
/// Where the player counts finished seeks but missed one: how long the
/// position must have settled near the target before the seek is taken as
/// finished.
const SEEK_SETTLE_COUNTED: Duration = Duration::from_secs(1);
/// When a seek is taken as finished anyway; also how long `currentTime`
/// keeps a finished seek's target while the player has not got there.
const SEEK_GIVE_UP: Duration = Duration::from_secs(15);
/// The player's unit is the millisecond in 64 bits: nothing lies further.
const FARTHEST: f64 = u64::MAX as f64 / 1000.0;
/// Redirects followed for one source, as browsers allow.
const REDIRECTS: u32 = 20;
/// The rates browsers accept besides 0 (Chrome's bounds).
const RATES: std::ops::RangeInclusive<f64> = 0.0625..=16.0;

/// Opens a video for the element: the system's player, or a fake in tests.
pub trait Opener {
    fn open(
        &self,
        url: &str,
        headers: &Headers,
        width: u32,
        height: u32,
    ) -> Result<Box<dyn Video>, String>;
}

/// The system's player, `ircord_platform::video::open_with`.
pub struct System;

impl Opener for System {
    fn open(
        &self,
        url: &str,
        headers: &Headers,
        width: u32,
        height: u32,
    ) -> Result<Box<dyn Video>, String> {
        ircord_platform::video::open_with(url, headers, width, height)
    }
}

/// What the page's engine sends with a request for `url` made by this
/// element: its own User-Agent, the referrer its policy gives, and the
/// cookies its jar holds for the address. Asked again for each address a
/// redirect leads to. Only the Linux player sends them; elsewhere a
/// request with any of them is refused (`ircord_platform::video::open_with`)
/// and the page falls back as for a source it cannot play.
pub trait Requests {
    fn media_headers(&self, url: &Url) -> Headers;
}

/// `HTMLMediaElement.networkState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NetworkState {
    Empty = 0,
    Idle = 1,
    Loading = 2,
    NoSource = 3,
}

/// `HTMLMediaElement.readyState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReadyState {
    HaveNothing = 0,
    HaveMetadata = 1,
    HaveCurrentData = 2,
    HaveFutureData = 3,
    HaveEnoughData = 4,
}

/// `MediaError.code`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaErrorCode {
    Aborted = 1,
    Network = 2,
    Decode = 3,
    SrcNotSupported = 4,
}

/// `HTMLMediaElement.error`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaError {
    pub code: MediaErrorCode,
    pub message: String,
}

/// An event to fire at the element: a plain `Event`, not bubbling, not
/// cancelable, named by [`Event::name`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    LoadStart,
    Progress,
    Suspend,
    Abort,
    Error,
    Emptied,
    LoadedMetadata,
    LoadedData,
    CanPlay,
    CanPlayThrough,
    Playing,
    Waiting,
    Seeking,
    Seeked,
    Ended,
    DurationChange,
    TimeUpdate,
    Play,
    Pause,
    RateChange,
    Resize,
    VolumeChange,
}

impl Event {
    pub fn name(self) -> &'static str {
        match self {
            Event::LoadStart => "loadstart",
            Event::Progress => "progress",
            Event::Suspend => "suspend",
            Event::Abort => "abort",
            Event::Error => "error",
            Event::Emptied => "emptied",
            Event::LoadedMetadata => "loadedmetadata",
            Event::LoadedData => "loadeddata",
            Event::CanPlay => "canplay",
            Event::CanPlayThrough => "canplaythrough",
            Event::Playing => "playing",
            Event::Waiting => "waiting",
            Event::Seeking => "seeking",
            Event::Seeked => "seeked",
            Event::Ended => "ended",
            Event::DurationChange => "durationchange",
            Event::TimeUpdate => "timeupdate",
            Event::Play => "play",
            Event::Pause => "pause",
            Event::RateChange => "ratechange",
            Event::Resize => "resize",
            Event::VolumeChange => "volumechange",
        }
    }
}

/// The `DOMException` a `play()` promise is rejected with, or a setter
/// throws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    /// "AbortError": `pause()` or a new load came first.
    Abort,
    /// "NotSupportedError": the source cannot play, or the rate cannot be
    /// played.
    NotSupported,
    /// "IndexSizeError": a volume outside 0 to 1.
    IndexSize,
}

impl Rejection {
    pub fn name(self) -> &'static str {
        match self {
            Rejection::Abort => "AbortError",
            Rejection::NotSupported => "NotSupportedError",
            Rejection::IndexSize => "IndexSizeError",
        }
    }
}

/// What the page's event loop does next for this element, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    Fire(Event),
    /// Resolve the `play()` promise the binding numbered so.
    Resolve(u64),
    Reject(u64, Rejection),
}

struct Seek {
    target: f64,
    /// The player's count of seeks asked for right after this one: it is
    /// finished once the count of finished ones gets there.
    ticket: Option<u64>,
    /// When the first tick saw it.
    seen: Option<Instant>,
}

/// One `<video>` element's media state.
pub struct MediaElement {
    opener: Box<dyn Opener>,
    requests: Box<dyn Requests>,
    picture_box: (u32, u32),
    src: Option<String>,
    current_src: String,
    /// The address the player fetches: `current_src`, or where redirects
    /// led from it.
    fetching: Option<Url>,
    redirects: u32,
    video: Option<Box<dyn Video>>,
    network: NetworkState,
    ready: ReadyState,
    paused: bool,
    seek: Option<Seek>,
    /// `currentTime` kept while the player has not reached it (a finished
    /// seek's target, the place a redirected player starts again from),
    /// and when the first tick saw it.
    hold: Option<(f64, Option<Instant>)>,
    /// The default playback start position: `currentTime` set before the
    /// length was known.
    start_at: f64,
    time: f64,
    duration: f64,
    volume: f64,
    muted: bool,
    rate: f64,
    default_rate: f64,
    looping: bool,
    autoplay: bool,
    /// The standard's "can autoplay" flag: set by a load, cleared by
    /// `play()`, `pause()` and autoplaying.
    can_autoplay: bool,
    error: Option<MediaError>,
    natural: (u32, u32),
    buffered: Option<(f64, f64)>,
    pending: Vec<u64>,
    tasks: Vec<Task>,
    loaded_data: bool,
    ended: bool,
    loading_since: Option<Instant>,
    last_time_update: Option<Instant>,
    last_progress: Option<Instant>,
    progressed_to: f64,
}

impl MediaElement {
    /// An element with no source, whose pictures are asked for at most
    /// `picture_box` (width, height) pixels.
    pub fn new(
        opener: Box<dyn Opener>,
        requests: Box<dyn Requests>,
        picture_box: (u32, u32),
    ) -> Self {
        Self {
            opener,
            requests,
            picture_box,
            src: None,
            current_src: String::new(),
            fetching: None,
            redirects: 0,
            video: None,
            network: NetworkState::Empty,
            ready: ReadyState::HaveNothing,
            paused: true,
            seek: None,
            hold: None,
            start_at: 0.0,
            time: 0.0,
            duration: f64::NAN,
            volume: 1.0,
            muted: false,
            rate: 1.0,
            default_rate: 1.0,
            looping: false,
            autoplay: false,
            can_autoplay: true,
            error: None,
            natural: (0, 0),
            buffered: None,
            pending: Vec::new(),
            tasks: Vec::new(),
            loaded_data: false,
            ended: false,
            loading_since: None,
            last_time_update: None,
            last_progress: None,
            progressed_to: 0.0,
        }
    }

    // --- Attributes the page sets -------------------------------------

    /// The `src` attribute (an absolute URL: the binding resolves it against
    /// the document). Setting it runs the load algorithm; removing it does
    /// not.
    pub fn set_src(&mut self, src: Option<&str>) {
        self.src = src.map(str::to_string);
        if self.src.is_some() {
            self.load();
        }
    }

    pub fn src(&self) -> Option<&str> {
        self.src.as_deref()
    }

    pub fn current_src(&self) -> &str {
        &self.current_src
    }

    pub fn set_loop(&mut self, looping: bool) {
        self.looping = looping;
    }

    pub fn looping(&self) -> bool {
        self.looping
    }

    pub fn set_autoplay(&mut self, autoplay: bool) {
        self.autoplay = autoplay;
    }

    pub fn autoplay(&self) -> bool {
        self.autoplay
    }

    /// The largest picture the player is asked for, from the next load on.
    pub fn set_picture_box(&mut self, width: u32, height: u32) {
        self.picture_box = (width.max(2), height.max(2));
    }

    // --- Attributes the page reads ------------------------------------

    pub fn network_state(&self) -> NetworkState {
        self.network
    }

    pub fn ready_state(&self) -> ReadyState {
        self.ready
    }

    pub fn error(&self) -> Option<&MediaError> {
        self.error.as_ref()
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn seeking(&self) -> bool {
        self.seek.is_some()
    }

    /// Whether playback has ended: at the end, going forwards, not looping.
    pub fn ended(&self) -> bool {
        !self.looping && self.at_end()
    }

    fn at_end(&self) -> bool {
        self.ready >= ReadyState::HaveMetadata
            && self.seek.is_none()
            && (self.ended || (self.duration.is_finite() && self.time >= self.duration))
    }

    /// `currentTime`, in seconds.
    pub fn current_time(&self) -> f64 {
        if self.ready == ReadyState::HaveNothing {
            self.start_at
        } else {
            self.time
        }
    }

    /// `duration`, in seconds: NaN before it is known, infinite for a
    /// stream without an end.
    pub fn duration(&self) -> f64 {
        self.duration
    }

    pub fn video_width(&self) -> u32 {
        self.natural.0
    }

    pub fn video_height(&self) -> u32 {
        self.natural.1
    }

    /// `buffered`, as (start, end) seconds. Empty where the system's player
    /// does not say what it holds.
    pub fn buffered(&self) -> Vec<(f64, f64)> {
        self.buffered
            .filter(|(from, to)| to > from)
            .into_iter()
            .collect()
    }

    /// `seekable`: all of a file with a known length (progressive files are
    /// fetched by range).
    pub fn seekable(&self) -> Vec<(f64, f64)> {
        if self.duration.is_finite() && self.duration > 0.0 {
            vec![(0.0, self.duration)]
        } else {
            Vec::new()
        }
    }

    pub fn volume(&self) -> f64 {
        self.volume
    }

    pub fn muted(&self) -> bool {
        self.muted
    }

    pub fn playback_rate(&self) -> f64 {
        self.rate
    }

    pub fn default_playback_rate(&self) -> f64 {
        self.default_rate
    }

    /// The newest picture if it is newer than `after` (a frame's `serial`).
    pub fn picture(&self, after: u64) -> Option<Frame> {
        self.video.as_ref()?.frame(after)
    }

    // --- Methods ------------------------------------------------------

    /// `load()`: forget the current video and start over from `src`.
    pub fn load(&mut self) {
        if matches!(self.network, NetworkState::Loading | NetworkState::Idle) {
            self.fire(Event::Abort);
        }
        if self.network != NetworkState::Empty {
            self.fire(Event::Emptied);
            self.video = None;
            self.network = NetworkState::Empty;
            self.ready = ReadyState::HaveNothing;
            if !self.paused {
                self.paused = true;
                self.reject_pending(Rejection::Abort);
            }
            self.seek = None;
            self.hold = None;
            if self.time != 0.0 {
                self.time = 0.0;
                self.fire(Event::TimeUpdate);
            }
            if !self.duration.is_nan() {
                self.duration = f64::NAN;
                self.fire(Event::DurationChange);
            }
        }
        self.rate = self.default_rate;
        self.can_autoplay = true;
        self.error = None;
        self.start_at = 0.0;
        self.natural = (0, 0);
        self.buffered = None;
        self.loaded_data = false;
        self.ended = false;
        self.loading_since = None;
        self.last_progress = None;
        self.progressed_to = 0.0;
        self.select_resource();
    }

    /// `play()`; `promise` is the binding's number for the promise it
    /// returned, settled through [`Task::Resolve`] or [`Task::Reject`].
    pub fn play(&mut self, promise: u64) {
        if self
            .error
            .as_ref()
            .is_some_and(|e| e.code == MediaErrorCode::SrcNotSupported)
        {
            self.tasks
                .push(Task::Reject(promise, Rejection::NotSupported));
            return;
        }
        self.pending.push(promise);
        self.can_autoplay = false;
        if self.network == NetworkState::Empty {
            self.select_resource();
            if self.error.is_some() {
                return;
            }
        }
        if self.ended() {
            self.seek_to(0.0);
        }
        if self.paused {
            self.paused = false;
            self.fire(Event::Play);
            if self.ready <= ReadyState::HaveCurrentData {
                self.fire(Event::Waiting);
            } else {
                self.notify_playing();
            }
            self.run();
        } else if self.ready >= ReadyState::HaveFutureData {
            self.resolve_pending();
        }
    }

    /// `pause()`.
    pub fn pause(&mut self) {
        if self.network == NetworkState::Empty {
            self.select_resource();
        }
        self.can_autoplay = false;
        if !self.paused {
            self.paused = true;
            self.fire(Event::TimeUpdate);
            self.fire(Event::Pause);
            self.reject_pending(Rejection::Abort);
            if let Some(video) = &self.video {
                video.pause();
            }
        }
    }

    /// Setting `currentTime` (and `fastSeek`, which seeks exactly here).
    pub fn set_current_time(&mut self, to: f64) {
        if !to.is_finite() {
            return;
        }
        if self.ready == ReadyState::HaveNothing {
            self.start_at = to.max(0.0);
        } else {
            self.seek_to(to);
        }
    }

    /// Setting `volume`: 0 to 1, or "IndexSizeError".
    pub fn set_volume(&mut self, volume: f64) -> Result<(), Rejection> {
        if !(0.0..=1.0).contains(&volume) {
            return Err(Rejection::IndexSize);
        }
        if volume != self.volume {
            self.volume = volume;
            if let Some(video) = &self.video {
                video.set_volume(volume as f32);
            }
            self.fire(Event::VolumeChange);
        }
        Ok(())
    }

    pub fn set_muted(&mut self, muted: bool) {
        if muted != self.muted {
            self.muted = muted;
            if let Some(video) = &self.video {
                video.set_muted(muted);
            }
            self.fire(Event::VolumeChange);
        }
    }

    /// Setting `playbackRate`. "NotSupportedError" for a rate browsers
    /// refuse, and for one the system's player cannot play: the page then
    /// knows the speed did not change.
    pub fn set_playback_rate(&mut self, rate: f64) -> Result<(), Rejection> {
        if !(rate == 0.0 || RATES.contains(&rate)) {
            return Err(Rejection::NotSupported);
        }
        if rate == self.rate {
            return Ok(());
        }
        if let Some(video) = &self.video {
            if rate == 0.0 {
                video.pause();
            } else if !video.set_rate(rate) {
                return Err(Rejection::NotSupported);
            }
        }
        let was_held = self.rate == 0.0;
        self.rate = rate;
        self.fire(Event::RateChange);
        if was_held && !self.paused {
            self.run();
        }
        Ok(())
    }

    pub fn set_default_playback_rate(&mut self, rate: f64) -> Result<(), Rejection> {
        if !(rate == 0.0 || RATES.contains(&rate)) {
            return Err(Rejection::NotSupported);
        }
        if rate != self.default_rate {
            self.default_rate = rate;
            self.fire(Event::RateChange);
        }
        Ok(())
    }

    // --- The event loop's turn ----------------------------------------

    /// Look at the player and return what the page must do, in order: the
    /// events queued since the last turn and the promises to settle. Call
    /// it from the page's event loop several times a second.
    pub fn tick(&mut self, now: Instant) -> Vec<Task> {
        self.poll(now);
        std::mem::take(&mut self.tasks)
    }

    fn poll(&mut self, now: Instant) {
        let Some(video) = &self.video else {
            return;
        };
        let state = video.state();
        let (duration, position) = (video.duration(), video.position());
        let (natural, buffered, seeks) =
            (video.natural_size(), video.buffered(), video.seeks_done());
        if let Some(location) = video.redirect() {
            return self.follow(&location);
        }
        if state == State::Failed {
            return self.failed("the system's player stopped");
        }
        let settled = matches!(state, State::Paused | State::Playing | State::Ended);

        // The length and the picture size, and with them the metadata
        // (which a page reads `videoWidth` in). A player that never names a
        // size has its metadata once it has settled.
        if self.ready == ReadyState::HaveNothing
            && ((duration.is_some() && natural.is_some()) || settled)
        {
            self.duration = duration.map_or(f64::INFINITY, |d| d.as_secs_f64());
            self.fire(Event::DurationChange);
            self.ready = ReadyState::HaveMetadata;
            self.fire(Event::LoadedMetadata);
            if let Some(size) = natural {
                self.natural = size;
                self.fire(Event::Resize);
            }
            if self.start_at > 0.0 {
                let to = self.start_at;
                self.start_at = 0.0;
                self.seek_to(to);
            }
        } else if self.ready >= ReadyState::HaveMetadata {
            if let Some(d) = duration.map(|d| d.as_secs_f64())
                && (d - self.duration).abs() > 0.001
            {
                self.duration = d;
                self.fire(Event::DurationChange);
            }
            if let Some(size) = natural
                && size != self.natural
            {
                self.natural = size;
                self.fire(Event::Resize);
            }
        }
        if self.ready == ReadyState::HaveNothing {
            return;
        }
        self.buffered = buffered.map(|(a, b)| (a.as_secs_f64(), b.as_secs_f64()));

        // A seek finishes.
        if let Some(seek) = &mut self.seek {
            let seen = *seek.seen.get_or_insert(now);
            let waited = now.duration_since(seen);
            let near = reached(
                position.as_secs_f64(),
                seek.target,
                moved(state, waited, self.rate),
            );
            let done = match (seek.ticket, seeks) {
                (Some(ticket), Some(done)) => {
                    done >= ticket || (settled && near && waited >= SEEK_SETTLE_COUNTED)
                }
                _ => settled && near && waited >= SEEK_SETTLE,
            } || waited >= SEEK_GIVE_UP;
            if done {
                // The target, unless the player is already near it; the
                // page keeps hearing the target until the player gets
                // there (or never does, as when the seek was given up).
                let at = position.as_secs_f64();
                let target = seek.target.min(self.duration);
                self.seek = None;
                if near {
                    self.time = at.min(self.duration);
                } else {
                    self.time = target;
                    self.hold = Some((target, Some(now)));
                }
                self.fire(Event::TimeUpdate);
                self.fire(Event::Seeked);
                self.last_time_update = Some(now);
            }
        }
        let seeking = self.seek.is_some();
        if !seeking {
            let at = position.as_secs_f64().min(self.duration);
            self.time = match &mut self.hold {
                Some((kept, since)) => {
                    let held = now.duration_since(*since.get_or_insert(now));
                    if reached(at, *kept, moved(state, held, self.rate)) || held >= SEEK_GIVE_UP {
                        self.hold = None;
                        at
                    } else {
                        *kept
                    }
                }
                None => at,
            };
        }

        // Enough to play, at first or again after a stall.
        if self.ready < ReadyState::HaveEnoughData && settled && !seeking {
            if !self.loaded_data {
                self.loaded_data = true;
                self.ready = ReadyState::HaveCurrentData;
                self.fire(Event::LoadedData);
            }
            self.ready = ReadyState::HaveEnoughData;
            self.loading_since = None;
            self.fire(Event::CanPlay);
            if !self.paused {
                self.notify_playing();
            }
            self.fire(Event::CanPlayThrough);
            if self.paused && self.autoplay && self.can_autoplay {
                self.can_autoplay = false;
                self.paused = false;
                self.fire(Event::Play);
                self.notify_playing();
                self.run();
            }
        }

        // A stall while playing.
        if state == State::Loading && !self.paused && !seeking && self.rate != 0.0 {
            let since = *self.loading_since.get_or_insert(now);
            if self.ready == ReadyState::HaveEnoughData && now.duration_since(since) >= STALL {
                self.ready = ReadyState::HaveCurrentData;
                self.fire(Event::Waiting);
            }
        } else {
            self.loading_since = None;
        }

        // Fetching. A stretch that ends before the last one did is a new
        // one, from a seek past what was held: fetching again.
        if let Some((_, to)) = self.buffered
            && to + 0.001 < self.progressed_to
        {
            self.progressed_to = 0.0;
            if self.network == NetworkState::Idle {
                self.network = NetworkState::Loading;
            }
        }
        if self.network == NetworkState::Loading
            && let Some((_, to)) = self.buffered
        {
            if to > self.progressed_to
                && self
                    .last_progress
                    .is_none_or(|at| now.duration_since(at) >= PROGRESS)
            {
                self.progressed_to = to;
                self.last_progress = Some(now);
                self.fire(Event::Progress);
            }
            if self.duration.is_finite() && to + 0.05 >= self.duration {
                self.network = NetworkState::Idle;
                self.progressed_to = self.progressed_to.max(to);
                self.fire(Event::Suspend);
            }
        }

        // The end.
        if state == State::Ended && !self.ended && !seeking {
            self.ended = true;
            if self.looping {
                self.seek_to(0.0);
                if !self.paused {
                    self.run();
                }
            } else {
                if self.duration.is_finite() {
                    self.time = self.duration;
                }
                self.fire(Event::TimeUpdate);
                self.last_time_update = Some(now);
                if !self.paused {
                    self.paused = true;
                    self.fire(Event::Pause);
                    self.reject_pending(Rejection::Abort);
                }
                self.fire(Event::Ended);
            }
        }

        // Time goes on.
        if state == State::Playing
            && !self.paused
            && !seeking
            && self
                .last_time_update
                .is_none_or(|at| now.duration_since(at) >= TIME_UPDATE)
        {
            self.last_time_update = Some(now);
            self.fire(Event::TimeUpdate);
        }
    }

    // --- The standard's steps -----------------------------------------

    fn fire(&mut self, event: Event) {
        self.tasks.push(Task::Fire(event));
    }

    fn resolve_pending(&mut self) {
        for promise in std::mem::take(&mut self.pending) {
            self.tasks.push(Task::Resolve(promise));
        }
    }

    fn reject_pending(&mut self, why: Rejection) {
        for promise in std::mem::take(&mut self.pending) {
            self.tasks.push(Task::Reject(promise, why));
        }
    }

    fn notify_playing(&mut self) {
        self.fire(Event::Playing);
        self.resolve_pending();
    }

    /// Have the player play, unless the rate holds it.
    fn run(&mut self) {
        self.ended = false;
        if self.rate != 0.0
            && let Some(video) = &self.video
        {
            video.play();
        }
    }

    fn select_resource(&mut self) {
        let Some(src) = self.src.clone() else {
            self.network = NetworkState::Empty;
            return;
        };
        self.network = NetworkState::Loading;
        self.fire(Event::LoadStart);
        let url = match Url::parse(&src) {
            Ok(url) if matches!(url.scheme(), "http" | "https") => url,
            _ => return self.source_failed("only http and https addresses play"),
        };
        self.current_src = url.to_string();
        self.redirects = 0;
        self.open(url);
    }

    /// Have the player fetch `url`, with the headers the page's engine
    /// gives for it.
    fn open(&mut self, url: Url) {
        let headers = self.requests.media_headers(&url);
        let (width, height) = self.picture_box;
        let opened = self.opener.open(url.as_str(), &headers, width, height);
        self.fetching = Some(url);
        match opened {
            Ok(video) => {
                video.set_volume(self.volume as f32);
                video.set_muted(self.muted);
                if self.rate != 1.0 && self.rate != 0.0 && !video.set_rate(self.rate) {
                    self.rate = 1.0;
                    self.fire(Event::RateChange);
                }
                self.video = Some(video);
            }
            Err(why) => self.failed(&why),
        }
    }

    /// The server sent the request on to `location`, which the player did
    /// not follow because the cookies were chosen for the first address.
    /// Follow it as a browser does: the headers for the new address, http
    /// and https only, never from https down to http, and not for ever.
    /// After the metadata, the new player picks up where the page is.
    fn follow(&mut self, location: &str) {
        self.video = None;
        self.redirects += 1;
        let from = self.fetching.clone();
        let to = match from.as_ref().map(|from| (from, from.join(location))) {
            Some((from, Ok(to)))
                if matches!(to.scheme(), "http" | "https")
                    && !(from.scheme() == "https" && to.scheme() == "http") =>
            {
                to
            }
            _ => return self.failed("a redirect to an address that does not play"),
        };
        if self.redirects > REDIRECTS {
            return self.failed("too many redirects");
        }
        log::info!("video redirected");
        self.open(to);
        if self.ready == ReadyState::HaveNothing {
            return;
        }
        let Some(video) = &self.video else { return };
        let at = self.seek.as_ref().map_or(self.time, |seek| seek.target);
        if at > 0.0 {
            video.seek(Duration::try_from_secs_f64(at).unwrap_or(Duration::MAX));
            match &mut self.seek {
                Some(seek) => {
                    seek.ticket = video.seeks_asked();
                    seek.seen = None;
                }
                None => self.hold = Some((at, None)),
            }
        }
        if !self.paused && self.rate != 0.0 {
            video.play();
        }
    }

    /// The source cannot be played: MEDIA_ERR_SRC_NOT_SUPPORTED.
    fn source_failed(&mut self, why: &str) {
        log::info!("video source failed: {why}");
        self.video = None;
        self.error = Some(MediaError {
            code: MediaErrorCode::SrcNotSupported,
            message: why.to_string(),
        });
        self.network = NetworkState::NoSource;
        self.fire(Event::Error);
        self.reject_pending(Rejection::NotSupported);
    }

    /// The player failed: before the metadata the source is unusable;
    /// after it, fetching failed (the system players do not tell a broken
    /// network from a broken file).
    fn failed(&mut self, why: &str) {
        if self.ready == ReadyState::HaveNothing {
            return self.source_failed(why);
        }
        log::info!("video failed while playing: {why}");
        self.video = None;
        self.seek = None;
        self.hold = None;
        self.error = Some(MediaError {
            code: MediaErrorCode::Network,
            message: why.to_string(),
        });
        self.network = NetworkState::Idle;
        self.fire(Event::Error);
    }

    fn seek_to(&mut self, to: f64) {
        if self.ready == ReadyState::HaveNothing {
            return;
        }
        let end = if self.duration.is_finite() {
            self.duration.min(FARTHEST)
        } else {
            FARTHEST
        };
        let to = to.clamp(0.0, end);
        self.ended = false;
        self.time = to;
        self.hold = None;
        self.fire(Event::Seeking);
        let ticket = self.video.as_ref().and_then(|video| {
            video.seek(Duration::try_from_secs_f64(to).unwrap_or(Duration::MAX));
            video.seeks_asked()
        });
        self.seek = Some(Seek {
            target: to,
            ticket,
            seen: None,
        });
    }
}

/// Whether a player at `at` has got to `target`: near it, or gone on from
/// it by no more than it can have `moved` since.
fn reached(at: f64, target: f64, moved: f64) -> bool {
    at > target - 0.5 && at < target + 0.5 + moved
}

/// How far a player in `state` can have played in `time` at `rate`.
fn moved(state: State, time: Duration, rate: f64) -> f64 {
    if state == State::Playing {
        time.as_secs_f64() * rate.max(0.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests;
