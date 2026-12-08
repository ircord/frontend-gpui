//! Players in the app (experimental): a YouTube link played by the app's
//! web engine inside the message. A stand-in engine on a thread speaks the
//! engine's protocol (`ircord_platform::web_engine::protocol`) over real
//! pipes, so the app's side runs exactly as it does against the engine
//! process.

use std::io::{PipeReader, PipeWriter};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    Bounds, Entity, Point, ScrollDelta, TestAppContext, WindowBounds, WindowOptions, point, px,
    size,
};
use ircord_app::features::link_cards::protocol::{
    FromEngine, Key, Pointer, PointerKind, ToEngine, Wheel,
};
use ircord_app::features::link_cards::{self, Connection, Engine, PageView};
use ircord_app::features::shortcuts::MarkRead;
use ircord_app::media;
use ircord_client::contract::{ChannelSettings, MessagePage};
use ircord_client::store::link_media::Preview;
use ircord_client::testing::Reply;
use serde_json::json;

use crate::fixture::{Fixture, message, open_with, wait};

const LINK: &str = "https://www.youtube.com/watch?v=etDRmrB9Css";
const PLAYER: &str = "https://www.youtube.com/embed/etDRmrB9Css";
const KEY: &str = "link-y1-0";

/// What the stand-in engine saw and holds.
#[derive(Default)]
struct Seen {
    got: Vec<ToEngine>,
    /// Its end of the pipe the app reads; `None` once it left.
    out: Option<PipeWriter>,
    pictures: u32,
    launches: usize,
    /// Whether each launch asked for adaptive streams.
    adaptive: Vec<bool>,
    /// The next launch fails.
    refuse: bool,
}

#[derive(Clone, Default)]
struct StandIn(Arc<Mutex<Seen>>);

impl StandIn {
    fn seen(&self) -> std::sync::MutexGuard<'_, Seen> {
        self.0.lock().unwrap()
    }

    /// Everything the app sent so far.
    fn got(&self) -> Vec<ToEngine> {
        self.seen().got.clone()
    }

    /// The keys the app sent, as `key:down`.
    fn keys(&self) -> Vec<String> {
        self.got()
            .into_iter()
            .filter_map(|m| match m {
                ToEngine::Key(k) => Some(format!("{}:{}", k.key, k.down)),
                _ => None,
            })
            .collect()
    }

    /// Say `message` to the app, as the engine.
    fn say(&self, message: FromEngine) {
        let mut seen = self.seen();
        if let Some(out) = seen.out.as_mut() {
            let _ = message.write(out);
        }
    }

    /// A new picture `w` by `h`, one colour.
    fn picture(&self, w: u32, h: u32) {
        let n = {
            let mut seen = self.seen();
            seen.pictures += 1;
            seen.pictures
        };
        self.say(FromEngine::Picture {
            width: w,
            height: h,
            bgra: vec![n as u8; (w * h * 4) as usize],
        });
    }

    /// A connection to a fresh stand-in page.
    fn connect(&self) -> Connection {
        let (app_in, engine_out) = std::io::pipe().unwrap();
        let (engine_in, app_out) = std::io::pipe().unwrap();
        {
            let mut seen = self.seen();
            seen.launches += 1;
            seen.out = Some(engine_out);
        }
        let me = self.clone();
        std::thread::spawn(move || me.run(engine_in));
        Connection::over(app_in, app_out)
    }

    /// The engine's side: ready at once, a picture at each viewport and
    /// each press; it leaves on Quit or a closed pipe.
    fn run(self, from: PipeReader) {
        let mut from = std::io::BufReader::new(from);
        self.say(FromEngine::Ready("StandIn/1".into()));
        while let Ok(Some(message)) = ToEngine::read(&mut from) {
            self.seen().got.push(message.clone());
            match message {
                ToEngine::Viewport { width, height, .. } => self.picture(width, height),
                ToEngine::Pointer(Pointer {
                    kind: PointerKind::Down,
                    ..
                }) => self.picture(4, 2),
                ToEngine::Quit => break,
                _ => {}
            }
        }
        self.seen().out = None;
    }

    fn install(&self, cx: &mut TestAppContext) {
        let me = self.clone();
        cx.update(|cx| {
            link_cards::install(
                std::rc::Rc::new(move |adaptive| {
                    me.seen().adaptive.push(adaptive);
                    if std::mem::take(&mut me.seen().refuse) {
                        return Err("no engine today".into());
                    }
                    Ok(me.connect())
                }),
                cx,
            )
        });
    }
}

/// #general holds one message with a YouTube link; the server answers it
/// as the backend does, a provider widget. `engine` installs the stand-in.
fn fixture(cx: &mut TestAppContext, engine: bool, on: bool) -> (Fixture, StandIn) {
    let f = open_with(cx, true, |server| {
        let mut s = crate::fixture::snapshot();
        s.conversations[0].channel_settings = Some(ChannelSettings {
            nsfw: false,
            ..Default::default()
        });
        server.snapshot(&s);
        server.route_fn("GET", "/api/v1/conversations/*/messages", |request| {
            let items = if request.path.ends_with("/c-general/messages") {
                vec![message("y1", "c-general", &format!("watch {LINK}"))]
            } else {
                Vec::new()
            };
            Reply::json(
                200,
                serde_json::to_value(MessagePage {
                    items,
                    ..Default::default()
                })
                .unwrap(),
            )
        });
        server.route_fn(
            "POST",
            "/api/v1/conversations/*/messages/*/link-media",
            |_| {
                Reply::json(
                    200,
                    json!({
                        "kind": "widget", "provider": "oembed", "url": LINK,
                        "title": "Rick Astley - Never Gonna Give You Up", "assets": [],
                        "card": {"site": "youtube.com", "title": "Never Gonna Give You Up"},
                        "widget": {"external": true, "height": 270, "token": "t", "url": PLAYER,
                                   "aspectRatio": 1.7777778, "thumbnail": "https://cdn.test/thumb.jpg"}
                    }),
                )
            },
        );
    });
    let engine_side = StandIn::default();
    cx.update(media::sound::use_null);
    if engine {
        engine_side.install(cx);
    }
    if on {
        let session = f.session.clone();
        cx.update(|cx| link_cards::set_enabled(&session, true, cx));
    }
    let window = f.window;
    let session = f.session.clone();
    wait(cx, "the link's preview", move |cx| {
        let _ = window.update(cx, |_, window, cx| window.render_frame(cx));
        session.read(cx).client().is_some_and(|c| {
            matches!(
                c.read().link_preview("y1", LINK),
                Some(Preview::Ready { .. })
            )
        })
    });
    draw(&f, cx);
    (f, engine_side)
}

fn draw(f: &Fixture, cx: &mut TestAppContext) {
    cx.update_window(f.window, |_, window, cx| {
        window.refresh();
        window.render_frame(cx);
    })
    .unwrap();
}

fn shown(f: &Fixture, cx: &mut TestAppContext, id: &str) -> bool {
    draw(f, cx);
    let id = id.to_string();
    cx.update_window(f.window, move |_, window, _| {
        window
            .try_find(gpui_kit::ElementId::Name(id.into()))
            .is_some_and(|e| e.visible())
    })
    .unwrap()
}

fn label(f: &Fixture, cx: &mut TestAppContext, id: &str) -> Option<String> {
    draw(f, cx);
    let id = id.to_string();
    cx.update_window(f.window, move |_, window, _| {
        window
            .try_find(gpui_kit::ElementId::Name(id.into()))
            .and_then(|e| e.label().map(str::to_string))
    })
    .unwrap()
}

fn click(f: &Fixture, cx: &mut TestAppContext, id: &str) {
    draw(f, cx);
    let id = id.to_string();
    cx.update_window(f.window, move |_, window, cx| {
        window.click(gpui_kit::ElementId::Name(id.into()), cx)
    })
    .unwrap();
    cx.run_until_parked();
    draw(f, cx);
}

/// Play the link and wait for its first picture.
fn play(f: &Fixture, cx: &mut TestAppContext, engine: &StandIn) {
    click(f, cx, &format!("{KEY}-web-poster"));
    let window = f.window;
    wait(cx, "the first picture", move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            window.refresh();
            window.render_frame(cx)
        });
        link_cards::page(cx).is_some_and(|p| p.read(cx).shown() > 0)
    });
    let _ = engine;
}

/// Until the stand-in got a message `matching`.
fn got(
    cx: &mut TestAppContext,
    engine: &StandIn,
    what: &str,
    matching: impl Fn(&ToEngine) -> bool + 'static,
) {
    let e = engine.clone();
    wait(cx, what, move |_| e.got().iter().any(&matching));
}

/// Click in the page at `x`, `y`.
fn press_at(f: &Fixture, cx: &mut TestAppContext, engine: &StandIn, x: f32, y: f32) {
    let at = format!("{KEY}-web");
    let ups = |e: &StandIn| {
        e.got()
            .iter()
            .filter(|m| matches!(m, ToEngine::Pointer(p) if p.kind == PointerKind::Up))
            .count()
    };
    let before = ups(engine);
    cx.update_window(f.window, move |_, window, cx| {
        window.click_at(
            gpui_kit::ElementId::Name(at.into()),
            point(px(x), px(y)),
            cx,
        )
    })
    .unwrap();
    let e = engine.clone();
    wait(cx, "the press", move |_| ups(&e) > before);
}

fn press(f: &Fixture, cx: &mut TestAppContext, key: &'static str) {
    cx.update_window(f.window, |_, window, cx| window.press(key, cx))
        .unwrap();
}

/// Draw and park for a while: the view picks up what the engine said.
fn settle(f: &Fixture, cx: &mut TestAppContext) {
    let until = Instant::now() + Duration::from_millis(150);
    while Instant::now() < until {
        draw(f, cx);
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn the_card_stays_until_the_setting_is_on_and_an_engine_is_here(cx: &mut TestAppContext) {
    let (f, engine) = fixture(cx, true, false);
    assert!(shown(&f, cx, &format!("{KEY}-player")), "today's card");
    assert!(!shown(&f, cx, &format!("{KEY}-web-poster")));
    let session = f.session.clone();
    cx.update(|cx| link_cards::set_enabled(&session, true, cx));
    assert!(shown(&f, cx, &format!("{KEY}-web-poster")));
    assert!(!shown(&f, cx, &format!("{KEY}-player")));
    assert_eq!(
        label(&f, cx, &format!("{KEY}-web-poster")).as_deref(),
        Some("Play Rick Astley - Never Gonna Give You Up here")
    );
    assert_eq!(engine.seen().launches, 0, "nothing starts before a press");
    // The setting is kept in the state file.
    let saved: std::collections::BTreeMap<String, bool> =
        cx.update(|cx| f.session.read(cx).config.section("inlinePlayer"));
    assert_eq!(saved.get("on"), Some(&true));
    // A build without the engine shows the card, setting or not.
    cx.update(|cx| cx.remove_global::<Engine>());
    assert!(shown(&f, cx, &format!("{KEY}-player")));
    assert!(!shown(&f, cx, &format!("{KEY}-web-poster")));
}

#[gpui_kit::test]
fn settings_offers_the_player_only_with_an_engine(cx: &mut TestAppContext) {
    let (f, engine) = fixture(cx, false, false);
    let experimental = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            ircord_app::registry::get(cx)
                .settings_sections
                .get("experimental")
                .is_some()
        })
    };
    assert!(!experimental(cx), "no engine: no Experimental section");
    engine.install(cx);
    assert!(experimental(cx));
    let session = f.session.clone();
    cx.update(|cx| ircord_app::settings::open(&session, Some("link-cards-inline-player"), cx));
    assert!(shown(&f, cx, "link-cards-inline-player-switch"));
    click(&f, cx, "link-cards-inline-player-switch");
    assert!(cx.update(|cx| link_cards::enabled(&session, cx)));
    // Higher quality: off until turned on, and asked of the next page.
    assert!(!cx.update(|cx| link_cards::adaptive(&session, cx)));
    assert!(shown(&f, cx, "link-cards-adaptive-switch"));
    click(&f, cx, "link-cards-adaptive-switch");
    assert!(cx.update(|cx| link_cards::adaptive(&session, cx)));
}

#[gpui_kit::test]
fn the_player_asks_for_adaptive_streams_only_when_set(cx: &mut TestAppContext) {
    let (f, engine) = fixture(cx, true, true);
    play(&f, cx, &engine);
    click(&f, cx, &format!("{KEY}-web-stop"));
    got(cx, &engine, "Quit", |m| *m == ToEngine::Quit);
    let session = f.session.clone();
    cx.update(|cx| link_cards::set_adaptive(&session, true, cx));
    play(&f, cx, &engine);
    assert_eq!(engine.seen().adaptive, [false, true]);
}

#[gpui_kit::test]
fn only_youtube_embeds_over_https_are_played_here(cx: &mut TestAppContext) {
    let _ = cx;
    assert!(link_cards::supported(PLAYER));
    assert!(link_cards::supported(
        "https://www.youtube-nocookie.com/embed/x?start=3"
    ));
    assert!(!link_cards::supported("http://www.youtube.com/embed/x"));
    assert!(!link_cards::supported("https://www.youtube.com/watch?v=x"));
    assert!(!link_cards::supported("https://player.vimeo.com/video/1"));
    assert!(!link_cards::supported(
        "https://youtube.com.evil.test/embed/x"
    ));
    assert_eq!(link_cards::box_size(None), (480., 270.));
    assert_eq!(link_cards::box_size(Some(4. / 3.)), (480., 360.));
    assert_eq!(
        link_cards::box_size(Some(9. / 16.)),
        (480., 360.),
        "tall is capped"
    );
    assert_eq!(
        link_cards::box_size(Some(4.)),
        (480., 200.),
        "wide has a floor"
    );
}

#[gpui_kit::test]
fn playing_loads_the_player_and_draws_its_pictures(cx: &mut TestAppContext) {
    let (f, engine) = fixture(cx, true, true);
    play(&f, cx, &engine);
    assert_eq!(
        cx.update(|cx| link_cards::playing(cx)).as_deref(),
        Some(KEY)
    );
    assert_eq!(cx.update(|cx| media::holder(cx)).as_deref(), Some(KEY));
    let scale = cx
        .update_window(f.window, |_, window, _| window.scale_factor())
        .unwrap();
    let sent = engine.got();
    assert_eq!(
        sent[..2],
        [
            ToEngine::Load(PLAYER.into()),
            ToEngine::Viewport {
                width: (480. * scale) as u32,
                height: (270. * scale) as u32,
                scale,
            }
        ],
        "the server's player URL, then the box in device pixels"
    );
    assert!(shown(&f, cx, &format!("{KEY}-web")));
    assert!(!shown(&f, cx, &format!("{KEY}-web-poster")));
    assert_eq!(
        label(&f, cx, &format!("{KEY}-web")).as_deref(),
        Some("Rick Astley - Never Gonna Give You Up, playing in the message")
    );
    // A new picture is drawn, also when the page is not changing otherwise:
    // the ticker notices it.
    let page = cx.update(|cx| link_cards::page(cx)).unwrap().downgrade();
    let before = cx.update(|cx| page.upgrade().unwrap().read(cx).shown());
    engine.picture(8, 4);
    let window = f.window;
    let p = page.clone();
    wait(cx, "the next picture", move |cx| {
        let _ = window.update(cx, |_, window, cx| window.render_frame(cx));
        p.upgrade().unwrap().read(cx).shown() > before
    });
    assert_eq!(
        cx.update(|cx| page.upgrade().unwrap().read(cx).connection().engine())
            .as_deref(),
        Some("StandIn/1")
    );
    // Stop closes the page and brings the still back.
    click(&f, cx, &format!("{KEY}-web-stop"));
    assert_eq!(cx.update(|cx| link_cards::playing(cx)), None);
    assert_eq!(cx.update(|cx| media::holder(cx)), None);
    got(cx, &engine, "Quit", |m| *m == ToEngine::Quit);
    assert!(shown(&f, cx, &format!("{KEY}-web-poster")));
}

#[gpui_kit::test]
fn the_pointer_wheel_and_keys_reach_the_page_in_its_own_pixels(cx: &mut TestAppContext) {
    let (f, engine) = fixture(cx, true, true);
    play(&f, cx, &engine);
    press_at(&f, cx, &engine, 100., 50.);
    let pointer: Vec<Pointer> = engine
        .got()
        .into_iter()
        .filter_map(|m| match m {
            ToEngine::Pointer(p) => Some(p),
            _ => None,
        })
        .collect();
    let at = |kind, button, buttons| Pointer {
        kind,
        x: 100.,
        y: 50.,
        button,
        buttons,
        modifiers: 0,
    };
    assert_eq!(
        pointer[pointer.len() - 3..],
        [
            at(PointerKind::Move, 0, 0),
            at(PointerKind::Down, 0, 1),
            at(PointerKind::Up, 0, 0)
        ],
        "{pointer:?}"
    );
    // The press gave the page the keyboard.
    got(cx, &engine, "focus", |m| *m == ToEngine::Focus(true));
    // The wheel scrolls the page, at the page's centre.
    let id = format!("{KEY}-web");
    cx.update_window(f.window, move |_, window, cx| {
        window.scroll(
            gpui_kit::ElementId::Name(id.into()),
            ScrollDelta::Pixels(point(px(0.), px(-30.))),
            cx,
        )
    })
    .unwrap();
    got(cx, &engine, "the wheel", |m| {
        *m == ToEngine::Wheel(Wheel {
            x: 240.,
            y: 135.,
            dx: 0.,
            dy: 30.,
            modifiers: 0,
        })
    });
    // Keys go to the page as the DOM names them, with what they type.
    press(&f, cx, "k");
    press(&f, cx, "left");
    got(
        cx,
        &engine,
        "the keys",
        |m| matches!(m, ToEngine::Key(Key { down: false, key, .. }) if key == "ArrowLeft"),
    );
    let got = engine.got();
    let k = got
        .iter()
        .position(|m| matches!(m, ToEngine::Key(k) if k.key == "k" && k.down))
        .expect("k down");
    assert_eq!(
        got[k],
        ToEngine::Key(Key {
            down: true,
            modifiers: 0,
            repeat: false,
            key: "k".into(),
            code: "KeyK".into(),
        })
    );
    assert_eq!(got[k + 1], ToEngine::Text("k".into()));
    assert!(
        !got.iter()
            .any(|m| matches!(m, ToEngine::Text(t) if t != "k")),
        "an arrow types nothing"
    );
}

#[gpui_kit::test]
fn escape_belongs_to_the_page_and_marks_nothing_read(cx: &mut TestAppContext) {
    let (f, engine) = fixture(cx, true, true);
    play(&f, cx, &engine);
    press_at(&f, cx, &engine, 100., 50.);
    got(cx, &engine, "focus", |m| *m == ToEngine::Focus(true));
    // Mark read reaching the app counts here (registered last, it runs
    // before the app's own).
    let marks = std::rc::Rc::new(std::cell::Cell::new(0));
    let m = marks.clone();
    cx.update(|cx| {
        cx.on_action(move |_: &MarkRead, _| m.set(m.get() + 1));
    });
    press(&f, cx, "escape");
    press(&f, cx, "k");
    got(
        cx,
        &engine,
        "k after escape",
        |m| matches!(m, ToEngine::Key(Key { down: false, key, .. }) if key == "k"),
    );
    let keys = engine.keys();
    assert!(
        keys.contains(&"Escape:true".to_string()) && keys.contains(&"Escape:false".to_string()),
        "Escape down and up reach the page: {keys:?}"
    );
    settle(&f, cx);
    assert_eq!(marks.get(), 0, "Escape marked nothing read");
}

#[gpui_kit::test]
fn the_page_opens_web_links_only_after_a_press(cx: &mut TestAppContext) {
    let (f, engine) = fixture(cx, true, true);
    play(&f, cx, &engine);
    // Without a press: nothing opens.
    engine.say(FromEngine::Open(LINK.into()));
    settle(&f, cx);
    assert_eq!(cx.opened_url(), None, "script alone opens nothing");
    // After a press: not a non-web link, but one web link.
    press_at(&f, cx, &engine, 100., 50.);
    engine.say(FromEngine::Open("javascript:alert(1)".into()));
    settle(&f, cx);
    assert_eq!(cx.opened_url(), None, "a non-web link never opens");
    engine.say(FromEngine::Open(LINK.into()));
    let deadline = Instant::now() + Duration::from_secs(10);
    while cx.opened_url().is_none() {
        assert!(Instant::now() < deadline, "the link did not open");
        draw(&f, cx);
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(cx.opened_url().as_deref(), Some(LINK));
    // The press is used up: a second link waits for the next one.
    engine.say(FromEngine::Open(
        "https://www.youtube.com/watch?v=other".into(),
    ));
    settle(&f, cx);
    assert_eq!(cx.opened_url().as_deref(), Some(LINK));
}

#[gpui_kit::test]
fn another_sound_or_video_closes_the_page(cx: &mut TestAppContext) {
    let (f, engine) = fixture(cx, true, true);
    play(&f, cx, &engine);
    cx.update(|cx| media::claim("file-a1-0", cx));
    assert_eq!(cx.update(|cx| link_cards::playing(cx)), None);
    got(cx, &engine, "Quit", |m| *m == ToEngine::Quit);
    assert!(shown(&f, cx, &format!("{KEY}-web-poster")));
    // Turning the setting off closes a playing page and brings the card back.
    play(&f, cx, &engine);
    assert_eq!(engine.seen().launches, 2);
    let session = f.session.clone();
    cx.update(|cx| link_cards::set_enabled(&session, false, cx));
    assert_eq!(cx.update(|cx| link_cards::playing(cx)), None);
    assert!(shown(&f, cx, &format!("{KEY}-player")));
}

#[gpui_kit::test]
fn another_conversation_closes_the_page(cx: &mut TestAppContext) {
    let (f, engine) = fixture(cx, true, true);
    play(&f, cx, &engine);
    f.session
        .update(cx, |s, cx| s.select_conversation("c-random", cx));
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| link_cards::playing(cx)), None);
    assert_eq!(cx.update(|cx| media::holder(cx)), None);
    let e = engine.clone();
    wait(cx, "the page to close", move |_| e.seen().out.is_none());
    assert!(engine.got().contains(&ToEngine::Quit));
}

/// Play, let the engine do `what`, and expect today's card back.
fn falls_back(cx: &mut TestAppContext, what: impl FnOnce(&StandIn)) {
    let (f, engine) = fixture(cx, true, true);
    play(&f, cx, &engine);
    what(&engine);
    let card = format!("{KEY}-player");
    let window = f.window;
    wait(cx, "today's card", move |cx| {
        window
            .update(cx, |_, window, cx| {
                window.refresh();
                window.render_frame(cx);
                window
                    .try_find(gpui_kit::ElementId::Name(card.clone().into()))
                    .is_some()
            })
            .unwrap_or(false)
    });
    assert_eq!(cx.update(|cx| link_cards::playing(cx)), None);
    assert_eq!(cx.update(|cx| media::holder(cx)), None);
    assert!(!shown(&f, cx, &format!("{KEY}-web-poster")), "no retry");
}

#[gpui_kit::test]
fn a_withheld_stream_shows_the_card(cx: &mut TestAppContext) {
    falls_back(cx, |e| {
        e.say(FromEngine::Protection(1));
        e.say(FromEngine::Protection(2));
    });
}

#[gpui_kit::test]
fn a_player_the_engine_cannot_run_shows_the_card(cx: &mut TestAppContext) {
    falls_back(cx, |e| e.say(FromEngine::Fallback("no MediaSource".into())));
}

#[gpui_kit::test]
fn an_engine_that_stops_shows_the_card(cx: &mut TestAppContext) {
    falls_back(cx, |e| e.seen().out = None);
}

#[gpui_kit::test]
fn an_engine_that_cannot_start_shows_the_card(cx: &mut TestAppContext) {
    let (f, engine) = fixture(cx, true, true);
    engine.seen().refuse = true;
    click(&f, cx, &format!("{KEY}-web-poster"));
    assert_eq!(cx.update(|cx| link_cards::playing(cx)), None);
    assert!(shown(&f, cx, &format!("{KEY}-player")));
}

/// Draws a page while `show` is set.
struct Host {
    show: bool,
    page: Entity<PageView>,
}

impl Render for Host {
    fn render(
        &mut self,
        _: &mut gpui_kit::Window,
        _: &mut gpui_kit::Context<Self>,
    ) -> impl IntoElement {
        gpui_kit::div()
            .size_full()
            .when(self.show, |d| d.child(self.page.clone()))
    }
}

/// A page in a window of its own, drawn by a [`Host`].
fn hosted(cx: &mut TestAppContext, engine: &StandIn) -> (gpui_kit::AnyWindowHandle, Entity<Host>) {
    cx.update(gpui_kit::init);
    let connection = engine.connect();
    cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(480.), px(270.)),
                })),
                ..Default::default()
            },
            cx,
            |_, cx| {
                let page = cx.new(|cx| {
                    PageView::new(
                        "t".into(),
                        "a page".into(),
                        connection,
                        PLAYER,
                        (480., 270.),
                        1.,
                        cx,
                    )
                });
                cx.new(|_| Host { show: true, page })
            },
        )
        .unwrap()
    })
}

fn frames(cx: &mut TestAppContext, window: gpui_kit::AnyWindowHandle, n: usize) -> usize {
    let mut ran = 0;
    for _ in 0..n {
        ran += window
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        cx.run_until_parked();
    }
    ran
}

#[gpui_kit::test]
fn off_screen_the_page_is_told_it_is_hidden(cx: &mut TestAppContext) {
    let engine = StandIn::default();
    let (window, host) = hosted(cx, &engine);
    let page = host.read_with(cx, |h, _| h.page.clone());
    // The first picture arrives and is drawn: the page is changing.
    wait(cx, "the first picture", move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            window.refresh();
            window.render_frame(cx)
        });
        page.read(cx).shown() > 0
    });
    let page = host.read_with(cx, |h, _| h.page.clone());
    frames(cx, window, 3);
    assert!(!page.read_with(cx, |p, _| p.hidden()));
    assert!(
        !engine.got().contains(&ToEngine::Shown(false)),
        "shown: plays on"
    );
    engine.picture(4, 2);
    let p = page.clone();
    wait(cx, "a picture to wait", move |cx| {
        p.read(cx).connection().waiting().is_some()
    });
    host.update(cx, |h, cx| {
        h.show = false;
        cx.notify();
    });
    frames(cx, window, 3);
    assert!(page.read_with(cx, |p, _| p.hidden()));
    got(cx, &engine, "hidden", |m| *m == ToEngine::Shown(false));
    // Shown again: told so, and still paused until the person plays it.
    host.update(cx, |h, cx| {
        h.show = true;
        cx.notify();
    });
    frames(cx, window, 3);
    assert!(!page.read_with(cx, |p, _| p.hidden()));
    got(cx, &engine, "shown again", |m| *m == ToEngine::Shown(true));
    let hides = engine
        .got()
        .iter()
        .filter(|m| **m == ToEngine::Shown(false))
        .count();
    assert_eq!(hides, 1, "told once");
}

#[gpui_kit::test]
fn a_still_page_asks_for_no_frames(cx: &mut TestAppContext) {
    let engine = StandIn::default();
    let (window, host) = hosted(cx, &engine);
    let page = host.read_with(cx, |h, _| h.page.clone());
    let p = page.clone();
    wait(cx, "the first picture", move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            window.refresh();
            window.render_frame(cx)
        });
        p.read(cx).shown() > 0
    });
    assert!(frames(cx, window, 2) > 0, "changing: it asks for frames");
    // Nothing new for a while: no more frames, and not taken for hidden.
    std::thread::sleep(Duration::from_millis(600));
    frames(cx, window, 3);
    assert_eq!(frames(cx, window, 3), 0, "still: no frames asked for");
    assert!(!page.read_with(cx, |p, _| p.hidden()));
    assert!(!engine.got().contains(&ToEngine::Shown(false)));
}
