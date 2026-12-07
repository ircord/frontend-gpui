//! Players in the app (experimental): a YouTube link played by the app's
//! web engine inside the message. A stand-in engine on a thread speaks the
//! child-process protocol (`link_cards::wire`) over real pipes, so the
//! app's side runs exactly as it does against `ircord --web-engine`.

use std::io::{PipeReader, PipeWriter};
use std::sync::{Arc, Mutex};

use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    Bounds, Entity, Point, ScrollDelta, TestAppContext, WindowBounds, WindowOptions, point, px,
    size,
};
use ircord_app::features::link_cards::wire::{
    self, Button, FromEngine, PageState, Picture, Pointer, ToEngine,
};
use ircord_app::features::link_cards::{self, Connection, Engine, PageView};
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
    serial: u64,
    launches: usize,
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

    /// Say `message` to the app, as the engine.
    fn say(&self, message: FromEngine) {
        let mut seen = self.seen();
        if let Some(out) = seen.out.as_mut() {
            let _ = wire::write(out, &message);
        }
    }

    /// A new picture `w` by `h`, one colour.
    fn picture(&self, w: u32, h: u32) {
        let serial = {
            let mut seen = self.seen();
            seen.serial += 1;
            seen.serial
        };
        self.say(FromEngine::Picture(Picture {
            serial,
            width: w,
            height: h,
            bgra: vec![serial as u8; (w * h * 4) as usize],
        }));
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

    /// The engine's side: answer Load with Ready and a picture, a press
    /// with playing, a pause with paused; leave on Close or a closed pipe.
    fn run(self, from: PipeReader) {
        let mut from = std::io::BufReader::new(from);
        while let Ok(Some(message)) = wire::read::<ToEngine>(&mut from) {
            self.seen().got.push(message.clone());
            match message {
                ToEngine::Load {
                    width,
                    height,
                    scale,
                    ..
                } => {
                    self.say(FromEngine::Ready {
                        version: wire::VERSION,
                        engine: "StandIn/1".into(),
                    });
                    self.say(FromEngine::State(PageState::Idle));
                    self.picture(
                        (width as f32 * scale) as u32,
                        (height as f32 * scale) as u32,
                    );
                }
                ToEngine::Pointer {
                    kind: Pointer::Down,
                    ..
                } => {
                    self.say(FromEngine::State(PageState::Playing));
                    self.picture(4, 2);
                }
                ToEngine::Pause => self.say(FromEngine::State(PageState::Paused)),
                ToEngine::Close => break,
                _ => {}
            }
        }
        self.seen().out = None;
    }

    fn install(&self, cx: &mut TestAppContext) {
        let me = self.clone();
        cx.update(|cx| {
            link_cards::install(
                std::rc::Rc::new(move || {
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
fn play(f: &Fixture, cx: &mut TestAppContext, engine: &StandIn) -> Entity<PageView> {
    click(f, cx, &format!("{KEY}-web-poster"));
    let window = f.window;
    let e = engine.clone();
    wait(cx, "the first picture", move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            window.refresh();
            window.render_frame(cx)
        });
        e.seen().serial > 0
            && link_cards::page(cx).is_some_and(|p| p.read(cx).shown() == e.seen().serial)
    });
    cx.update(|cx| link_cards::page(cx)).unwrap()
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
    let page = play(&f, cx, &engine);
    assert_eq!(
        cx.update(|cx| link_cards::playing(cx)).as_deref(),
        Some(KEY)
    );
    assert_eq!(cx.update(|cx| media::holder(cx)).as_deref(), Some(KEY));
    let scale = cx
        .update_window(f.window, |_, window, _| window.scale_factor())
        .unwrap();
    assert_eq!(
        engine.got().first(),
        Some(&ToEngine::Load {
            url: PLAYER.into(),
            width: 480,
            height: 270,
            scale,
        }),
        "the server's player URL at the box's size"
    );
    assert!(shown(&f, cx, &format!("{KEY}-web")));
    assert!(!shown(&f, cx, &format!("{KEY}-web-poster")));
    assert_eq!(
        label(&f, cx, &format!("{KEY}-web")).as_deref(),
        Some("Rick Astley - Never Gonna Give You Up, playing in the message")
    );
    // Each new picture is drawn.
    let before = cx.update(|cx| page.read(cx).shown());
    engine.picture(8, 4);
    let window = f.window;
    let p = page.clone();
    wait(cx, "the next picture", move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            window.refresh();
            window.render_frame(cx)
        });
        p.read(cx).shown() > before
    });
    // The engine's name is known; nothing failed.
    assert_eq!(
        cx.update(|cx| page.read(cx).connection().engine())
            .as_deref(),
        Some("StandIn/1")
    );
    // Stop closes the page and brings the still back.
    drop(page);
    click(&f, cx, &format!("{KEY}-web-stop"));
    assert_eq!(cx.update(|cx| link_cards::playing(cx)), None);
    assert_eq!(cx.update(|cx| media::holder(cx)), None);
    got(cx, &engine, "Close", |m| *m == ToEngine::Close);
    assert!(shown(&f, cx, &format!("{KEY}-web-poster")));
}

#[gpui_kit::test]
fn the_pointer_wheel_and_keys_reach_the_page_in_its_own_pixels(cx: &mut TestAppContext) {
    let (f, engine) = fixture(cx, true, true);
    play(&f, cx, &engine);
    let id = format!("{KEY}-web");
    let at = id.clone();
    cx.update_window(f.window, move |_, window, cx| {
        window.click_at(
            gpui_kit::ElementId::Name(at.into()),
            point(px(100.), px(50.)),
            cx,
        )
    })
    .unwrap();
    got(cx, &engine, "the press", |m| {
        matches!(
            m,
            ToEngine::Pointer {
                kind: Pointer::Up,
                ..
            }
        )
    });
    let pointer: Vec<ToEngine> = engine
        .got()
        .into_iter()
        .filter(|m| matches!(m, ToEngine::Pointer { .. }))
        .collect();
    let press = |kind| ToEngine::Pointer {
        kind,
        x: 100.,
        y: 50.,
        button: Button::Main,
        modifiers: 0,
        clicks: if kind == Pointer::Move { 0 } else { 1 },
    };
    assert_eq!(
        pointer
            .iter()
            .rev()
            .take(3)
            .rev()
            .cloned()
            .collect::<Vec<_>>(),
        vec![
            press(Pointer::Move),
            press(Pointer::Down),
            press(Pointer::Up)
        ],
        "{pointer:?}"
    );
    // The press gave the page the keyboard.
    got(cx, &engine, "focus", |m| *m == ToEngine::Focus(true));
    // The wheel scrolls the page, at the page's centre.
    let at = id.clone();
    cx.update_window(f.window, move |_, window, cx| {
        window.scroll(
            gpui_kit::ElementId::Name(at.into()),
            ScrollDelta::Pixels(point(px(0.), px(-30.))),
            cx,
        )
    })
    .unwrap();
    got(cx, &engine, "the wheel", |m| {
        *m == ToEngine::Wheel {
            x: 240.,
            y: 135.,
            dx: 0.,
            dy: 30.,
            modifiers: 0,
        }
    });
    // Keys go to the page while it has the keyboard.
    cx.update_window(f.window, |_, window, cx| window.press("k", cx))
        .unwrap();
    got(cx, &engine, "the key", |m| {
        matches!(m, ToEngine::Key { down: true, key, text, .. }
            if key == "k" && text.as_deref() == Some("k"))
    });
    got(
        cx,
        &engine,
        "the key's release",
        |m| matches!(m, ToEngine::Key { down: false, key, .. } if key == "k"),
    );
    // The page's link opens in the browser; nothing but web links do.
    engine.say(FromEngine::OpenUrl("javascript:alert(1)".into()));
    engine.say(FromEngine::OpenUrl(LINK.into()));
    // The view picks links up as it draws.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while cx.opened_url().is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "the link did not open"
        );
        draw(&f, cx);
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(cx.opened_url().as_deref(), Some(LINK));
}

#[gpui_kit::test]
fn another_sound_or_video_closes_the_page(cx: &mut TestAppContext) {
    let (f, engine) = fixture(cx, true, true);
    play(&f, cx, &engine);
    cx.update(|cx| media::claim("file-a1-0", cx));
    assert_eq!(cx.update(|cx| link_cards::playing(cx)), None);
    got(cx, &engine, "Close", |m| *m == ToEngine::Close);
    assert!(shown(&f, cx, &format!("{KEY}-web-poster")));
    // Turning the setting off closes a playing page and brings the card back.
    play(&f, cx, &engine);
    assert_eq!(engine.seen().launches, 2);
    let session = f.session.clone();
    cx.update(|cx| link_cards::set_enabled(&session, false, cx));
    assert_eq!(cx.update(|cx| link_cards::playing(cx)), None);
    assert!(shown(&f, cx, &format!("{KEY}-player")));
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
    falls_back(cx, |e| e.say(FromEngine::Failed("no MediaSource".into())));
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

#[gpui_kit::test]
fn off_screen_the_page_pauses_and_stops_painting(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let engine = StandIn::default();
    let connection = engine.connect();
    let (window, host) = cx.update(|cx| {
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
                        (480, 270),
                        1.,
                        cx,
                    )
                });
                cx.new(|_| Host { show: true, page })
            },
        )
        .unwrap()
    });
    let frames = |cx: &mut TestAppContext, n: usize| {
        for _ in 0..n {
            window
                .update(cx, |_, window, cx| {
                    window.simulate_next_frame(cx);
                })
                .unwrap();
            cx.run_until_parked();
        }
    };
    frames(cx, 3);
    let page = host.read_with(cx, |h, _| h.page.clone());
    assert!(!page.read_with(cx, |p, _| p.hidden()));
    assert!(!engine.got().contains(&ToEngine::Pause), "shown: plays on");
    host.update(cx, |h, cx| {
        h.show = false;
        cx.notify();
    });
    frames(cx, 3);
    assert!(page.read_with(cx, |p, _| p.hidden()));
    let e = engine.clone();
    wait(cx, "the pause", move |_| {
        let got = e.got();
        got.contains(&ToEngine::Pause) && got.contains(&ToEngine::Visible(false))
    });
    // Shown again: visible, still paused until the person plays it.
    host.update(cx, |h, cx| {
        h.show = true;
        cx.notify();
    });
    frames(cx, 3);
    assert!(!page.read_with(cx, |p, _| p.hidden()));
    got(cx, &engine, "visible again", |m| {
        *m == ToEngine::Visible(true)
    });
    let pauses = engine
        .got()
        .iter()
        .filter(|m| **m == ToEngine::Pause)
        .count();
    assert_eq!(pauses, 1, "one pause, no play");
}
