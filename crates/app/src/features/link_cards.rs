//! Link previews and the open-in-browser card for players (package L1).
//!
//! The previews draw in each message row (`message/links.rs`) from what
//! the server resolved (`ircord_client::store::link_media`); nothing needs
//! registering.
//!
//! Players in the app (experimental, ircord/issues#246, off by default):
//! with Settings → Experimental → "Play YouTube here" on, a YouTube link's
//! card becomes a still with a play mark. Playing it starts the app's own
//! web engine (a child process, `ircord --web-engine`) on the provider's
//! embedded player and shows the engine's pictures in the message
//! ([`view::PageView`]), with the pointer, wheel and keys passed through
//! ([`wire`] is the protocol). Nothing is drawn over the player and
//! nothing is added to it.
//!
//! - One plays at a time: playing claims `media::claim`, and another sound
//!   or video (or another page) closes it.
//! - Off screen it is paused; another conversation closes it.
//! - Whatever the engine cannot run, the provider withholding the stream
//!   included, shows today's card that opens the browser instead, and no
//!   workaround is tried.
//! - The engine is installed with [`install`]; a build without it never
//!   offers the player and says so in the setting.

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::TestSupportExt;
use gpui_kit::component::Disableable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::switch::Switch;
use gpui_kit::prelude::*;
use gpui_kit::*;
use tokio::runtime::Runtime;

use crate::media;
use crate::registry::{
    self, EmbedCtx, SettingsCtx, SettingsGroup, SettingsRow, SettingsSection, Slot,
};
use crate::session::{Session, SessionEvent};
use crate::theme::{self, Theme};
use crate::ui;
use crate::ui::focus::Reachable;
use crate::ui::icon::IconName;

pub mod engine;
pub mod view;
pub mod wire;

pub use engine::Connection;
pub use view::PageView;

/// The page's box is this wide; its height follows the player's shape.
const BOX_W: f32 = 480.;
const MIN_H: f32 = 200.;
const MAX_H: f32 = 360.;
/// How often a playing page is asked whether it failed.
const TICK: Duration = Duration::from_millis(250);
/// The setting's place in the app's state file.
const SECTION: &str = "inlinePlayer";

/// Opens one engine page.
pub type Launch = Rc<dyn Fn() -> Result<Connection, String>>;

/// The web engine, when this build has one (see [`install`]).
pub struct Engine(pub Launch);
impl Global for Engine {}

/// Use `launch` to open engine pages: [`child_process`] in the app, a
/// stand-in in tests. Without it the player is never offered.
pub fn install(launch: Launch, cx: &mut App) {
    cx.set_global(Engine(launch));
    cx.refresh_windows();
}

/// Pages in a child process: this executable started with
/// [`engine::SWITCH`].
pub fn child_process() -> Launch {
    Rc::new(|| {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        Connection::child(&exe).map_err(|e| e.to_string())
    })
}

/// Whether this build has a web engine.
pub fn available(cx: &App) -> bool {
    cx.has_global::<Engine>()
}

/// The setting, once read from the state file.
#[derive(Default)]
struct Setting(Option<bool>);
impl Global for Setting {}

/// Whether "Play YouTube here" is on (off until turned on).
pub fn enabled(session: &Entity<Session>, cx: &mut App) -> bool {
    if let Some(on) = cx.try_global::<Setting>().and_then(|s| s.0) {
        return on;
    }
    let saved: BTreeMap<String, bool> = session.read(cx).config.section(SECTION);
    let on = saved.get("on").copied().unwrap_or(false);
    cx.default_global::<Setting>().0 = Some(on);
    on
}

/// Turn "Play YouTube here" on or off; off closes a playing page.
pub fn set_enabled(session: &Entity<Session>, on: bool, cx: &mut App) {
    let config = session.read(cx).config.clone();
    let mut saved: BTreeMap<String, bool> = config.section(SECTION);
    saved.insert("on".into(), on);
    if let Err(e) = config.save_section(SECTION, &saved) {
        log::warn!("save the inline player setting: {e}");
    }
    cx.default_global::<Setting>().0 = Some(on);
    if !on {
        stop(cx);
    }
    cx.refresh_windows();
}

/// The page playing.
struct Live {
    key: String,
    conversation: String,
    view: Entity<PageView>,
    _tick: Task<()>,
}

#[derive(Default)]
struct Playing(Option<Live>);
impl Global for Playing {}

/// Keys whose page could not be shown: they show the card until the
/// app restarts.
#[derive(Default)]
struct Failed(HashSet<String>);
impl Global for Failed {}

pub fn init(cx: &mut App) {
    cx.default_global::<Playing>();
    cx.default_global::<Failed>();
    registry::register(cx, |r| {
        r.embeds.add(Slot::new("web-engine", render));
        r.settings_sections.add(
            SettingsSection::new("experimental", t!("link-cards-experimental"), settings)
                .group(SettingsGroup::App)
                .order(65)
                .keywords(t!("link-cards-keywords").split(", "))
                .row(
                    SettingsRow::new("link-cards-inline-player", t!("link-cards-inline-player"))
                        .description(t!("link-cards-inline-player-help"))
                        .keywords(t!("link-cards-inline-player-keywords")),
                ),
        );
    });
    // Another sound, video or page started: this page closes.
    cx.observe_global::<media::NowPlaying>(|cx| {
        let ours = playing(cx);
        if ours.is_some() && media::holder(cx).as_deref() != ours.as_deref() {
            stop(cx);
        }
    })
    .detach();
    // Another conversation opened: the page in this one closes.
    cx.observe_new::<Session>(|_, _, cx| {
        cx.subscribe_self(|session: &mut Session, event: &SessionEvent, cx| {
            if let SessionEvent::Selection = event {
                let to = session.conversation.clone();
                let elsewhere = cx
                    .try_global::<Playing>()
                    .and_then(|p| p.0.as_ref())
                    .is_some_and(|l| to.as_deref() != Some(l.conversation.as_str()));
                if elsewhere {
                    stop(cx);
                }
            }
        })
        .detach();
    })
    .detach();
}

/// The players the engine is built for: YouTube's embedded player, and
/// only over HTTPS.
pub fn supported(player: &str) -> bool {
    let Ok(url) = url::Url::parse(player) else {
        return false;
    };
    url.scheme() == "https"
        && matches!(
            url.host_str(),
            Some("www.youtube.com" | "youtube.com" | "www.youtube-nocookie.com")
        )
        && url.path().starts_with("/embed/")
}

/// The page's box for a player `aspect` wide per unit high (16:9 unknown).
pub fn box_size(aspect: Option<f32>) -> (f32, f32) {
    let aspect = aspect
        .filter(|a| a.is_finite() && *a > 0.)
        .unwrap_or(16. / 9.);
    (BOX_W, (BOX_W / aspect).round().clamp(MIN_H, MAX_H))
}

/// The key of the page playing.
pub fn playing(cx: &App) -> Option<String> {
    cx.try_global::<Playing>()
        .and_then(|p| p.0.as_ref())
        .map(|l| l.key.clone())
}

/// The view of the page playing.
pub fn page(cx: &App) -> Option<Entity<PageView>> {
    cx.try_global::<Playing>()
        .and_then(|p| p.0.as_ref())
        .map(|l| l.view.clone())
}

fn view_of(key: &str, cx: &App) -> Option<Entity<PageView>> {
    cx.try_global::<Playing>()
        .and_then(|p| p.0.as_ref())
        .filter(|l| l.key == key)
        .map(|l| l.view.clone())
}

fn failed(key: &str, cx: &App) -> bool {
    cx.try_global::<Failed>().is_some_and(|f| f.0.contains(key))
}

/// Close the page playing.
pub fn stop(cx: &mut App) {
    let Some(live) = cx.default_global::<Playing>().0.take() else {
        return;
    };
    media::release(&live.key, cx);
    drop(live);
    cx.refresh_windows();
}

/// `key` cannot be shown here: close it and show the card instead.
fn fail(key: &str, why: &str, cx: &mut App) {
    log::warn!("the inline player {key} cannot play here: {why}");
    if playing(cx).as_deref() == Some(key) {
        stop(cx);
    }
    cx.default_global::<Failed>().0.insert(key.to_string());
    cx.refresh_windows();
}

/// Start the engine on `ctx`'s player in its box.
fn play(ctx: &EmbedCtx, window: &mut Window, cx: &mut App) {
    stop(cx);
    let Some(launch) = cx.try_global::<Engine>().map(|e| e.0.clone()) else {
        return;
    };
    let connection = match launch() {
        Ok(c) => c,
        Err(why) => return fail(&ctx.key, &why, cx),
    };
    let (w, h) = box_size(ctx.aspect);
    let scale = window.scale_factor();
    let label = SharedString::from(t!("link-cards-page", title = ctx.title.clone()));
    let (key, player) = (ctx.key.clone(), ctx.player.clone());
    let view = cx.new(|cx| {
        PageView::new(
            key,
            label,
            connection,
            &player,
            (w as u32, h as u32),
            scale,
            cx,
        )
    });
    window.focus(&view.focus_handle(cx), cx);
    let runtime = ctx.session.read(cx).runtime.clone();
    let tick = ticker(ctx.key.clone(), runtime, cx);
    cx.default_global::<Playing>().0 = Some(Live {
        key: ctx.key.clone(),
        conversation: ctx.conversation.clone(),
        view,
        _tick: tick,
    });
    media::claim(&ctx.key, cx);
}

/// Whether `key` still plays; a page that failed is closed for the card.
fn tick(key: &str, cx: &mut App) -> bool {
    let Some(view) = view_of(key, cx) else {
        return false;
    };
    match view.read(cx).connection().failed() {
        Some(why) => {
            fail(key, &why, cx);
            false
        }
        None => true,
    }
}

/// Every [`TICK`] while `key` plays. The sleep runs on the session's
/// runtime: GPUI timers never fire in the headless tests.
fn ticker(key: String, runtime: Arc<Runtime>, cx: &mut App) -> Task<()> {
    cx.spawn(async move |cx| {
        loop {
            let _ = runtime
                .spawn(async { tokio::time::sleep(TICK).await })
                .await;
            if !cx.update(|cx| tick(&key, cx)) {
                break;
            }
        }
    })
}

/// The player in the message: the still before it plays, the page while it
/// does. `None` (today's card) when the setting is off, the build has no
/// engine, the player is not one the engine runs, or it failed.
fn render(ctx: &EmbedCtx, _window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    if !available(cx)
        || !supported(&ctx.player)
        || failed(&ctx.key, cx)
        || !enabled(&ctx.session, cx)
    {
        return None;
    }
    let theme = theme::get(cx).clone();
    let (w, h) = box_size(ctx.aspect);
    let live = view_of(&ctx.key, cx);
    let stage = div().relative().w(px(w)).h(px(h)).bg(gpui_kit::black());
    let stage = match &live {
        Some(view) => stage.child(view.clone()),
        None => stage.child(poster(ctx, &theme)),
    };
    let key = ctx.key.clone();
    let open = ctx.page.clone();
    let mut actions = div().flex().items_center().gap_1().flex_none();
    if live.is_some() {
        actions = actions.child(
            Button::new(SharedString::from(format!("{key}-web-stop")))
                .ghost()
                .icon(IconName::Close)
                .label(t!("link-cards-stop"))
                .on_click(|_, _, cx| stop(cx)),
        );
    }
    actions = actions.child(
        Button::new(SharedString::from(format!("{key}-web-open")))
            .ghost()
            .icon(IconName::ExternalLink)
            .label(t!("link-cards-open"))
            .disabled(ircord_client::store::link_media::public_url(&open).is_none())
            .on_click(move |_, _, cx| {
                stop(cx);
                if let Some(url) = ircord_client::store::link_media::public_url(&open) {
                    cx.open_url(&url);
                }
            }),
    );
    Some(
        div()
            .id(ElementId::Name(key.clone().into()))
            .test_support()
            .role(Role::Group)
            .aria_label(SharedString::from(ctx.page.clone()))
            .w(px(w + 2.))
            .mt_1()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(stage)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text)
                                    .truncate()
                                    .child(ctx.title.clone()),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(format!("{key}-web-detail").into()))
                                    .test_support()
                                    .text_xs()
                                    .text_color(theme.muted)
                                    .truncate()
                                    .child(t!("link-cards-detail", site = ctx.site.clone())),
                            ),
                    )
                    .child(actions),
            )
            .into_any_element(),
    )
}

/// The still with a play mark; pressing it starts the page.
fn poster(ctx: &EmbedCtx, theme: &Theme) -> impl IntoElement + use<> {
    let c = ctx.clone();
    div()
        .id(ElementId::Name(format!("{}-web-poster", ctx.key).into()))
        .test_support()
        .role(Role::Button)
        .reachable(theme)
        .aria_label(SharedString::from(t!(
            "link-cards-play",
            title = ctx.title.clone()
        )))
        .size_full()
        .cursor_pointer()
        .on_click(move |_, window, cx| play(&c, window, cx))
        .when_some(ctx.thumbnail.clone(), |d, picture| {
            d.child(
                img(SharedUri::from(picture))
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            )
        })
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .size(px(56.))
                        .rounded_full()
                        .bg(theme.rail.opacity(0.8))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(ui::icon::icon(IconName::Play, theme.text)),
                ),
        )
}

/// Settings → Experimental.
fn settings(ctx: &SettingsCtx, _window: &mut Window, cx: &mut App) -> AnyElement {
    let theme = theme::get(cx).clone();
    let has_engine = available(cx);
    let on = has_engine && enabled(&ctx.session, cx);
    let session = ctx.session.clone();
    let help = if has_engine {
        t!("link-cards-inline-player-help")
    } else {
        t!("link-cards-inline-player-missing")
    };
    div()
        .id("experimental-settings")
        .test_support()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .text_sm()
                .text_color(theme.muted)
                .child(t!("link-cards-experimental-note")),
        )
        .child(crate::settings::row(
            ctx,
            "link-cards-inline-player",
            t!("link-cards-inline-player"),
            Some(help.into()),
            Switch::new("link-cards-inline-player-switch")
                .checked(on)
                .disabled(!has_engine)
                .accessibility_label(t!("link-cards-inline-player"))
                .on_click(move |on, _, cx| {
                    set_enabled(&session, *on, cx);
                    crate::settings::saved(cx);
                }),
            &theme,
        ))
        .into_any_element()
}
