//! The gallery (package FD3): pictures and GIFs from the server's link
//! catalog, newest first, as a wall of tiles. A picture opens the viewer on
//! the pictures shown; the line under it jumps to its post. Sensitive
//! channels cover a picture until it is shown, or until your NSFW content
//! setting shows it.
//!
//! - The channel gallery is a panel beside a channel: every picture and GIF
//!   posted there (the web client's old gallery dialog read a `/gallery`
//!   route the server has since folded into the catalog). It opens from the
//!   channel's menu and a key.
//! - The gallery page, after the web client's Gallery page: the pictures of
//!   your server-wide channels tagged Gallery (`scope=server`,
//!   `channelTag=gallery`), or of the gallery channels you choose above the
//!   wall. Channels marked NSFW stay out until Include NSFW is on, a switch
//!   kept in the account's preferences (`contentViews.gallery`), so nothing
//!   sensitive is listed or loaded meanwhile. It opens from Gallery in the
//!   sidebar, under Links, from the channel gallery and with a key, and
//!   reads again when a channel's classification changes
//!   (`channel_tags.rs`). Unlike the web page, it also lets you choose
//!   gallery channels, as proposal #82 asks of each server-wide view.
//!
//! Both read their list again each time they open, so a picture posted
//! meanwhile is never missing.

use crate::features::channel_tags::{ChannelTags, get as channel_tags};
use crate::features::shortcuts::MarkRead;
use crate::menu_order;
use crate::ui::focus::Reachable;
use crate::ui::page::Hint;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::TestSupportExt;
use gpui_kit::component::switch::Switch;
use gpui_kit::prelude::*;
use gpui_kit::*;
use ircord_client::Client;
use ircord_client::api::links::{self as catalog, Cover, GALLERY_TAG, GALLERY_VIEW, LinkFilter};
use ircord_client::contract::{ConversationKind, LinkCard};
use ircord_client::store::link_media::Preview;
use ircord_client::store::{Connection, Workspace};

use crate::features::links::{
    self, List, ago, author, cover_view, covered, is_channel, jump, picture, place, preview, still,
};
use crate::features::viewer::{self, Media};
use crate::registry::{
    self, ConversationCtx, KeyDefault, MenuItem, Pane, PaneCtx, Panel, PanelCtx, SidebarCtx, Slot,
};
use crate::route::{PaneKind, Route};
use crate::session::{Session, SessionEvent};
use crate::sidebar::layout;
use crate::theme::{self, Theme};
use crate::ui;
use crate::ui::icon::IconName;

gpui_kit::actions!(
    gallery,
    [
        /// Open (or close) the gallery beside the open channel.
        ToggleGallery,
        /// Open the gallery page.
        OpenGallery,
    ]
);

/// The panel's ID.
pub const PANEL: &str = "gallery";
/// The page's ID in [`Route::Page`].
pub const PAGE: &str = "gallery";
/// A tile's side in the panel.
const TILE: f32 = 112.0;
/// A tile's side on the page.
const PAGE_TILE: f32 = 176.0;

pub fn init(cx: &mut App) {
    cx.on_action(|_: &ToggleGallery, cx| {
        if let Some(session) = layout::session(cx) {
            let open = session.read(cx).panel.as_deref() == Some(PANEL);
            toggle(&session, !open, cx);
        }
    });
    cx.on_action(|_: &OpenGallery, cx| {
        if let Some(session) = layout::session(cx) {
            open(&session, cx);
        }
    });
    registry::register(cx, |r| {
        r.panels
            .add(Panel::new(PANEL, |ctx: &PanelCtx, window, cx| {
                panel(ctx, window, cx)
            }));
        r.panes.add(Pane::new(
            PaneKind::Page(PAGE.into()),
            |ctx: &PaneCtx, window, cx| page(ctx, window, cx).into_any_element(),
        ));
        r.sidebar_footer.add(
            Slot::new("gallery", |ctx: &SidebarCtx, _, cx| {
                Some(sidebar_row(&ctx.session, cx))
            })
            .order(-19),
        );
        r.conversation_menu.add(
            MenuItem::new(
                "gallery",
                t!("links-view-gallery"),
                |ctx: &ConversationCtx, _, cx| {
                    ctx.session
                        .update(cx, |s, cx| s.select_conversation(&ctx.conversation, cx));
                    toggle(&ctx.session, true, cx);
                },
            )
            .icon(IconName::GalleryVerticalEnd)
            .order(menu_order::conversation::GALLERY)
            .when(|ctx: &ConversationCtx, cx: &App| {
                is_channel(&ctx.session, &ctx.conversation, cx)
            }),
        );
        r.keys.add(KeyDefault::new(
            "gallery",
            t!("links-view-gallery-key"),
            "",
            Some("Root"),
            ToggleGallery,
        ));
        r.keys.add(KeyDefault::new(
            "gallery-page",
            t!("links-view-gallery-page-key"),
            "",
            Some("Root"),
            OpenGallery,
        ));
    });
}

/// Open (or close) the gallery beside the open channel.
pub fn toggle(session: &Entity<Session>, show: bool, cx: &mut App) {
    let channel = match session.read(cx).route() {
        Some(Route::Conversation(id)) => is_channel(session, &id, cx),
        _ => false,
    };
    if show && !channel {
        return;
    }
    session.update(cx, |s, cx| {
        s.set_panel(show.then(|| SharedString::from(PANEL)), cx)
    });
}

/// Show the gallery page.
pub fn open(session: &Entity<Session>, cx: &mut App) {
    session.update(cx, |s, cx| s.navigate(Route::Page(PAGE.into()), cx));
}

fn page_showing(session: &Entity<Session>, cx: &App) -> bool {
    session.read(cx).route() == Some(Route::Page(PAGE.into()))
}

fn sidebar_row(session: &Entity<Session>, cx: &App) -> AnyElement {
    let theme = theme::get(cx);
    let active = page_showing(session, cx);
    let session = session.clone();
    let hover = theme.hover;
    div()
        .id("sidebar-gallery")
        .test_support()
        .role(Role::Button)
        .reachable(theme)
        .aria_label(t!("links-view-gallery"))
        .aria_selected(active)
        .mx_2()
        .px_2()
        .py_1()
        .rounded_md()
        .flex()
        .items_center()
        .gap_2()
        .text_sm()
        .cursor_pointer()
        .text_color(if active { theme.text } else { theme.muted })
        .when(active, |d| d.bg(theme.selected))
        .hover(move |d| d.bg(hover))
        .child(ui::icon::icon(IconName::GalleryVerticalEnd, theme.muted))
        .child(div().flex_1().truncate().child(t!("links-view-gallery")))
        .on_click(move |_, _, cx| open(&session, cx))
        .into_any_element()
}

// ---- Shared by the panel and the page: the tiles ----

/// One tile: the card, its first post, and what its preview shows.
struct Tile {
    card: LinkCard,
    picture: Option<Media>,
    failed: bool,
    cover: Option<Cover>,
}

/// The tiles of `items`, their previews asked for, and the pictures the
/// viewer pages through: the ones shown, each with its tile's place.
fn tiles(
    client: &Rc<Client>,
    items: &[LinkCard],
    window: &mut Window,
    cx: &mut App,
) -> (Vec<Tile>, Vec<(usize, Media)>) {
    let tiles: Vec<Tile> = items
        .iter()
        .filter_map(|card| {
            let source = card.sources.first()?.clone();
            let state = preview(client, &source, &card.url, window, cx);
            let (picture, failed) = match &state {
                Some(Preview::Ready { response, .. }) => {
                    let p = picture(response);
                    let failed = p.is_none();
                    (p, failed)
                }
                Some(Preview::Failed { .. }) => (None, true),
                _ => (None, false),
            };
            let cover = picture
                .as_ref()
                .and_then(|_| covered(client, &source, &card.url, cx));
            Some(Tile {
                card: card.clone(),
                picture,
                failed,
                cover,
            })
        })
        .collect();
    let shown = tiles
        .iter()
        .enumerate()
        .filter(|(_, t)| t.cover.is_none())
        .filter_map(|(i, t)| Some((i, t.picture.clone()?)))
        .collect();
    (tiles, shown)
}

/// How a wall draws its tiles.
struct Wall<'a> {
    /// The tiles' ID prefix: tile `i` is `{prefix}-{i}`.
    prefix: &'static str,
    side: f32,
    /// Name each picture's channel (the page lists several).
    with_place: bool,
    session: &'a Entity<Session>,
    shown: &'a [(usize, Media)],
}

impl Wall<'_> {
    fn cell(&self, i: usize, tile: &Tile, w: &Workspace, theme: &Theme) -> AnyElement {
        let source = tile.card.sources.first().cloned().unwrap_or_default();
        let who = author(w, &source);
        let time = ago(&source.posted_at);
        let channel = place(w, &source.conversation_id);
        let id = format!("{}-{i}", self.prefix);
        let at = self.shown.iter().position(|(j, _)| *j == i);
        let total = self.shown.len();
        let picture: AnyElement = match (&tile.cover, &tile.picture) {
            (Some(why), _) => cover_view(
                id.clone(),
                *why,
                &source,
                &tile.card.url,
                self.side < 150.,
                theme,
            ),
            (None, Some(m)) => still(m),
            (None, None) => div()
                .size_full()
                .p_1()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(theme.faint)
                .when(tile.failed, |d| {
                    d.child(
                        div()
                            .w_full()
                            .text_center()
                            .child(t!("links-view-preview-failed")),
                    )
                })
                .into_any_element(),
        };
        let label = match (at, self.with_place) {
            (Some(at), false) => t!(
                "links-view-gallery-item",
                index = at + 1,
                total = total,
                author = who.clone(),
                time = time.clone()
            ),
            (Some(at), true) => t!(
                "links-view-gallery-item-in",
                index = at + 1,
                total = total,
                author = who.clone(),
                place = channel.clone(),
                time = time.clone()
            ),
            (None, _) => t!("links-view-gallery-picture", author = who.clone()),
        };
        let line = if self.with_place {
            format!("{channel} · {who} · {time}")
        } else {
            format!("{who} · {time}")
        };
        let items: Vec<Media> = self.shown.iter().map(|(_, m)| m.clone()).collect();
        let session = self.session.clone();
        let (jump_session, jump_source) = (self.session.clone(), source.clone());
        let jump_label = t!(
            "links-view-jump",
            author = who.clone(),
            place = channel.clone()
        );
        div()
            .w(px(self.side))
            .flex()
            .flex_col()
            .gap_0p5()
            .child(
                div()
                    .id(ElementId::Name(id.clone().into()))
                    .test_support()
                    .role(Role::Button)
                    .reachable(theme)
                    .aria_label(SharedString::from(label))
                    .size(px(self.side))
                    .rounded_md()
                    .overflow_hidden()
                    .bg(theme.input)
                    .when(at.is_some(), |d| d.cursor_pointer())
                    .child(picture)
                    .on_click(move |_, window, cx| {
                        if let Some(at) = at {
                            viewer::open(&session, items.clone(), at, window, cx);
                        }
                    }),
            )
            .child(
                div()
                    .id(ElementId::Name(format!("{id}-source").into()))
                    .test_support()
                    .role(Role::Button)
                    .reachable(theme)
                    .aria_label(SharedString::from(jump_label))
                    .text_xs()
                    .truncate()
                    .cursor_pointer()
                    .text_color(theme.muted)
                    .hover({
                        let text = theme.text;
                        move |d| d.text_color(text)
                    })
                    .child(line)
                    .on_click(move |_, window, cx| jump(&jump_session, &jump_source, window, cx)),
            )
            .into_any_element()
    }
}

/// "12 pictures", "1 picture", "30+ pictures".
fn count_text(list: &List) -> Option<String> {
    let count = list.items.len();
    (count > 0).then(|| {
        if list.cursor.is_some() {
            t!("links-view-gallery-count-more", count = count)
        } else if count == 1 {
            t!("links-view-gallery-count-one").to_string()
        } else {
            t!("links-view-gallery-count", count = count)
        }
    })
}

/// The list could not be read: why, and a button that tries again.
fn failed(
    id: &'static str,
    retry: &'static str,
    error: &str,
    theme: &Theme,
    on_retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let text = t!("links-view-gallery-failed", error = error.to_string());
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap_2()
        .child(
            div()
                .id(id)
                .test_support()
                .role(Role::Alert)
                .aria_label(SharedString::from(text.clone()))
                .text_sm()
                .text_color(theme.muted)
                .child(text),
        )
        .child(crate::features::inbox::link_button(
            retry,
            t!("links-view-try-again"),
            theme,
            on_retry,
        ))
}

// ---- The channel gallery, beside a channel ----

/// Each session's gallery of the channel beside it, kept while that channel
/// shows; one per session so two windows signed in at once keep their own.
#[derive(Default)]
struct Shown(HashMap<EntityId, Entity<GalleryView>>);
impl Global for Shown {}

fn panel(ctx: &PanelCtx, window: &mut Window, cx: &mut App) -> AnyElement {
    let theme = theme::get(cx).clone();
    let Some(conversation) = ctx
        .conversation
        .clone()
        .filter(|c| is_channel(&ctx.session, c, cx))
    else {
        return ui::empty::empty(
            "gallery-not-channel",
            t!("links-view-gallery-not-channel"),
            None,
            &theme,
        )
        .into_any_element();
    };
    let key = ctx.session.entity_id();
    let view = match cx.default_global::<Shown>().0.get(&key).cloned() {
        Some(view) if view.read(cx).conversation == conversation => view,
        _ => {
            let session = ctx.session.clone();
            let view = cx.new(|cx| GalleryView::new(session, conversation, window, cx));
            cx.default_global::<Shown>().0.insert(key, view.clone());
            view
        }
    };
    view.into_any_element()
}

pub struct GalleryView {
    session: Entity<Session>,
    conversation: String,
    list: List,
    showing: bool,
    _subscription: Subscription,
}

impl GalleryView {
    fn new(
        session: Entity<Session>,
        conversation: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription =
            cx.subscribe(&session, |this, _, event: &SessionEvent, cx| match event {
                // Choosing a conversation emits Selection, not Route.
                SessionEvent::Route | SessionEvent::Selection => {
                    let showing = this.is_showing(cx);
                    if showing && !this.showing {
                        this.showing = true;
                        this.reload(cx);
                    }
                    this.showing = showing;
                }
                SessionEvent::Connection => this.ensure_loaded(cx),
                _ => {}
            });
        let mut this = Self {
            session,
            conversation,
            list: List::default(),
            showing: true,
            _subscription: subscription,
        };
        this.reload(cx);
        this
    }

    fn is_showing(&self, cx: &App) -> bool {
        let session = self.session.read(cx);
        session.panel.as_deref() == Some(PANEL)
            && session.route() == Some(Route::Conversation(self.conversation.clone()))
    }

    fn filter(&self) -> LinkFilter {
        LinkFilter::pictures(&self.conversation)
    }

    fn live(&self, cx: &App) -> Option<Rc<Client>> {
        let client = self.session.read(cx).client()?.clone();
        let live = client.read().connection == Some(Connection::Live);
        (live && self.showing).then_some(client)
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        if let Some(client) = self.live(cx) {
            let filter = self.filter();
            List::load(self, |v| &mut v.list, &client, filter, false, cx);
        }
    }

    fn ensure_loaded(&mut self, cx: &mut Context<Self>) {
        if !self.list.loaded && !self.list.loading {
            self.reload(cx);
        }
        cx.notify();
    }

    fn load_more(&mut self, cx: &mut Context<Self>) {
        if let Some(client) = self.session.read(cx).client().cloned() {
            let filter = self.filter();
            List::load(self, |v| &mut v.list, &client, filter, true, cx);
        }
    }
}

impl Render for GalleryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::get(cx).clone();
        let Some(client) = self.session.read(cx).client().cloned() else {
            return div().into_any_element();
        };
        let (tiles, shown) = tiles(&client, &self.list.items, window, cx);

        let w = client.read();
        let channel = place(&w, &self.conversation);
        let l = &self.list;
        let body: AnyElement = if !l.loaded && l.error.is_some() {
            failed(
                "gallery-failed",
                "gallery-retry",
                l.error.as_deref().unwrap_or_default(),
                &theme,
                cx.listener(|this, _, _, cx| this.reload(cx)),
            )
            .p_4()
            .into_any_element()
        } else if !l.loaded {
            crate::features::inbox::loading(
                "gallery-loading",
                t!("links-view-gallery-loading"),
                &theme,
            )
        } else if tiles.is_empty() {
            ui::empty::empty(
                "gallery-empty",
                t!("links-view-gallery-empty", channel = channel.clone()),
                None,
                &theme,
            )
            .into_any_element()
        } else {
            let wall = Wall {
                prefix: "gallery-item",
                side: TILE,
                with_place: false,
                session: &self.session,
                shown: &shown,
            };
            let cells: Vec<AnyElement> = tiles
                .iter()
                .enumerate()
                .map(|(i, tile)| wall.cell(i, tile, &w, &theme))
                .collect();
            let more = crate::features::inbox::more(
                "gallery-load-more",
                t!("links-view-gallery-load-older"),
                l.cursor.is_some(),
                l.loading_more,
                l.more_error.as_deref(),
                &theme,
                cx.listener(|this, _, _, cx| this.load_more(cx)),
            );
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .id("gallery-grid")
                        .test_support()
                        .role(Role::List)
                        .aria_label(SharedString::from(t!(
                            "links-view-gallery-of",
                            channel = channel.clone()
                        )))
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .children(cells),
                )
                .children(more)
                .into_any_element()
        };
        let meta = count_text(l);
        let indexing = l.indexing;
        drop(w);

        let (links_session, links_conversation) = (self.session.clone(), self.conversation.clone());
        let page_session = self.session.clone();
        let close_session = self.session.clone();
        div()
            .id("gallery-panel")
            .test_support()
            .role(Role::Region)
            .aria_label(SharedString::from(t!(
                "links-view-gallery-of",
                channel = channel.clone()
            )))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.sidebar)
            .child(
                div()
                    .h(px(48.))
                    .flex_none()
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme.rail)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme.text)
                                    .child(t!("links-view-gallery")),
                            )
                            .when_some(meta, |d, meta| {
                                d.child(
                                    div()
                                        .id("gallery-meta")
                                        .test_support()
                                        .role(Role::Status)
                                        .aria_label(SharedString::from(meta.clone()))
                                        .text_xs()
                                        .text_color(theme.muted)
                                        .child(meta),
                                )
                            }),
                    )
                    .child(ui::icon::button(
                        "gallery-open-page",
                        IconName::GalleryVerticalEnd,
                        t!("links-view-gallery-open-page"),
                        &theme,
                        move |_, _, cx| open(&page_session, cx),
                    ))
                    .child(ui::icon::button(
                        "gallery-all-links",
                        IconName::Globe,
                        t!("links-view-gallery-all-links"),
                        &theme,
                        move |_, _, cx| links::open(&links_session, Some(&links_conversation), cx),
                    ))
                    .child(ui::icon::button(
                        "gallery-close",
                        IconName::Close,
                        t!("links-view-gallery-close"),
                        &theme,
                        move |_, _, cx| toggle(&close_session, false, cx),
                    )),
            )
            .when(indexing, |d| {
                d.child(
                    div()
                        .id("gallery-indexing")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(t!("links-view-indexing"))
                        .px_3()
                        .pt_2()
                        .text_xs()
                        .text_color(theme.muted)
                        .child(t!("links-view-indexing")),
                )
            })
            .child(
                div()
                    .id("gallery-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_3()
                    .child(body),
            )
            .into_any_element()
    }
}

// ---- The gallery page ----

/// Each session's page, kept across visits so the chosen channels stay, and
/// one per session so two windows signed in at once keep their own.
#[derive(Default)]
struct PageShown(HashMap<EntityId, Entity<GalleryPage>>);
impl Global for PageShown {}

fn page(ctx: &PaneCtx, _window: &mut Window, cx: &mut App) -> Entity<GalleryPage> {
    let key = ctx.session.entity_id();
    if let Some(view) = cx.default_global::<PageShown>().0.get(&key).cloned() {
        return view;
    }
    let view = cx.new(|cx| GalleryPage::new(ctx.session.clone(), cx));
    cx.default_global::<PageShown>().0.insert(key, view.clone());
    view
}

pub struct GalleryPage {
    session: Entity<Session>,
    /// Gallery channels chosen above the wall; none is the server-wide view.
    chosen: Vec<String>,
    /// Why the last pill did nothing (too many channels chosen).
    notice: Option<String>,
    /// The stored Include NSFW last seen, to follow a change from another
    /// device.
    stored_nsfw: bool,
    tags: Option<Entity<ChannelTags>>,
    /// The tags' generation the list was last read for.
    tags_generation: u64,
    _tags_watch: Option<Subscription>,
    list: List,
    showing: bool,
    focus: FocusHandle,
    /// Take the keyboard on the next draw (the page just opened).
    take_focus: bool,
    _subscription: Subscription,
}

impl GalleryPage {
    fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event: &SessionEvent, cx| {
            match event {
                // Choosing a conversation leaves the page without a Route
                // event, so a later visit counts as one.
                SessionEvent::Route | SessionEvent::Selection => {
                    let showing = page_showing(&this.session, cx);
                    if showing && !this.showing {
                        // Read again on every visit: pictures posted meanwhile show.
                        this.showing = true;
                        this.take_focus = true;
                        this.reload(cx);
                    }
                    this.showing = showing;
                }
                SessionEvent::Connection => {
                    this.watch_tags(cx);
                    this.ensure_loaded(cx);
                    cx.notify();
                }
                SessionEvent::Changed(changes) => {
                    this.watch_tags(cx);
                    let stored = this.include_nsfw(cx);
                    let followed = stored != this.stored_nsfw;
                    this.stored_nsfw = stored;
                    if followed || changes.sidebar || changes.reset {
                        this.ensure_loaded(cx);
                        cx.notify();
                    }
                }
                _ => {}
            }
        });
        let showing = page_showing(&session, cx);
        let mut this = Self {
            session,
            chosen: Vec::new(),
            notice: None,
            stored_nsfw: false,
            tags: None,
            tags_generation: 0,
            _tags_watch: None,
            list: List::default(),
            showing,
            focus: cx.focus_handle(),
            take_focus: true,
            _subscription: subscription,
        };
        // Include NSFW is in the preferences.
        layout::watch_documents(this.client(cx), cx);
        this.watch_tags(cx);
        this.stored_nsfw = this.include_nsfw(cx);
        this.reload(cx);
        this
    }

    /// Follow the signed-in client's channel tags: read the list (it names
    /// the gallery channels), and read the pictures again when what
    /// server-wide views list changes.
    fn watch_tags(&mut self, cx: &mut Context<Self>) {
        let Some(tags) = channel_tags(&self.session, cx) else {
            return;
        };
        if self.tags.as_ref() == Some(&tags) {
            return;
        }
        tags.update(cx, |t, cx| t.want(cx));
        self.tags_generation = tags.read(cx).generation;
        self._tags_watch = Some(cx.observe(&tags, |this: &mut Self, tags, cx| {
            let generation = tags.read(cx).generation;
            if generation != this.tags_generation {
                this.tags_generation = generation;
                this.reload(cx);
            } else {
                this.ensure_loaded(cx);
            }
            cx.notify();
        }));
        self.tags = Some(tags);
    }

    fn client(&self, cx: &App) -> Option<Rc<Client>> {
        self.session.read(cx).client().cloned()
    }

    fn live(&self, cx: &App) -> Option<Rc<Client>> {
        let client = self.client(cx)?;
        let live = client.read().connection == Some(Connection::Live);
        (live && self.showing).then_some(client)
    }

    /// The stored Include NSFW switch.
    fn include_nsfw(&self, cx: &App) -> bool {
        let Some(client) = self.client(cx) else {
            return false;
        };
        let w = client.read();
        let prefs = w
            .documents
            .preferences
            .value()
            .and_then(|p| p.preferences.as_ref());
        catalog::stored_view(prefs, GALLERY_VIEW).include_nsfw
    }

    /// Keep Include NSFW. Nothing is saved before the preferences are read,
    /// which would replace the rest; the other filters stored for the view
    /// stay as they are.
    fn set_include_nsfw(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some(client) = self.client(cx) else {
            return;
        };
        if client.read().documents.preferences.value().is_none() {
            layout::watch_documents(Some(client), cx);
            return;
        }
        let mut next = {
            let w = client.read();
            let prefs = w
                .documents
                .preferences
                .value()
                .and_then(|p| p.preferences.as_ref());
            catalog::stored_view(prefs, GALLERY_VIEW)
        };
        next.include_nsfw = on;
        self.stored_nsfw = on;
        crate::settings::messages::edit_preferences(&client, |p| {
            catalog::store_view(p, GALLERY_VIEW, &next)
        });
        self.ensure_loaded(cx);
        cx.notify();
    }

    /// Your open channels tagged Gallery, by name; `None` until the
    /// server's tag list is read.
    fn gallery_channels(&self, cx: &App) -> Option<Vec<String>> {
        let list = self.tags.as_ref()?.read(cx).list()?;
        let client = self.client(cx)?;
        let w = client.read();
        let mut channels: Vec<(String, String)> =
            catalog::channels_with(list, &[GALLERY_TAG.to_string()])
                .into_iter()
                .filter(|id| {
                    w.conversation(id)
                        .is_some_and(|c| c.kind == ConversationKind::Channel && c.party.is_none())
                })
                .map(|id| (place(&w, &id).to_lowercase(), id))
                .collect();
        channels.sort();
        Some(channels.into_iter().map(|(_, id)| id).collect())
    }

    /// The chosen channels that are still gallery channels.
    fn picked(&self, cx: &App) -> Vec<String> {
        match self.gallery_channels(cx) {
            Some(channels) => self
                .chosen
                .iter()
                .filter(|id| channels.contains(id))
                .cloned()
                .collect(),
            // Until the tag list is read, the chosen ones still open.
            None => self
                .chosen
                .iter()
                .filter(|id| is_channel(&self.session, id, cx))
                .cloned()
                .collect(),
        }
    }

    fn filter(&self, cx: &App) -> LinkFilter {
        LinkFilter::gallery(self.picked(cx), self.include_nsfw(cx))
    }

    /// Read the first page again.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.live(cx) else {
            cx.notify();
            return;
        };
        let filter = self.filter(cx);
        List::load(self, |v| &mut v.list, &client, filter, false, cx);
    }

    /// Read the list if it is missing or for other filters.
    fn ensure_loaded(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.live(cx) else {
            return;
        };
        let filter = self.filter(cx);
        let current = self.list.filter.as_ref() == Some(&filter);
        if !current || (!self.list.loaded && !self.list.loading && self.list.error.is_none()) {
            List::load(self, |v| &mut v.list, &client, filter, false, cx);
        }
    }

    fn load_more(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client(cx) else {
            return;
        };
        let filter = self.filter(cx);
        List::load(self, |v| &mut v.list, &client, filter, true, cx);
    }

    /// Choose (or leave out) one gallery channel; `None` goes back to all.
    fn choose(&mut self, channel: Option<String>, cx: &mut Context<Self>) {
        self.notice = None;
        match channel {
            None => self.chosen.clear(),
            Some(id) => {
                self.chosen = self.picked(cx);
                match self.chosen.iter().position(|c| *c == id) {
                    Some(at) => {
                        self.chosen.remove(at);
                    }
                    None if self.chosen.len() < catalog::MAX_CHANNELS => self.chosen.push(id),
                    None => {
                        self.notice = Some(t!(
                            "links-view-too-many-channels",
                            count = catalog::MAX_CHANNELS
                        ));
                    }
                }
            }
        }
        self.ensure_loaded(cx);
        cx.notify();
    }

    /// A pill above the wall: all gallery channels, or one of them.
    fn pill(
        &self,
        id: String,
        label: String,
        on: bool,
        channel: Option<String>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(ElementId::Name(id.into()))
            .test_support()
            .role(Role::CheckBox)
            .reachable(theme)
            .aria_label(SharedString::from(label.clone()))
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .px_2p5()
            .py_0p5()
            .rounded_full()
            .cursor_pointer()
            .text_xs()
            .when(on, |d| d.bg(theme.accent).text_color(theme.on_accent))
            .when(!on, |d| {
                let hover = theme.hover;
                d.bg(theme.input)
                    .text_color(theme.text)
                    .hover(move |d| d.bg(hover))
            })
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| this.choose(channel.clone(), cx)))
            .into_any_element()
    }
}

impl Render for GalleryPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::get(cx).clone();
        let Some(client) = self.client(cx) else {
            return div().into_any_element();
        };
        if std::mem::take(&mut self.take_focus) {
            self.focus.focus(window, cx);
        }
        let filter = self.filter(cx);
        let pending = self.list.filter.as_ref() != Some(&filter);
        let picked = self.picked(cx);
        let channels = self.gallery_channels(cx);
        let include_nsfw = self.include_nsfw(cx);
        let (tiles, shown) = tiles(&client, &self.list.items, window, cx);

        // The channels to choose from, and Include NSFW for all of them.
        let several_networks = client.read().networks.len() > 1;
        let mut pills = div()
            .id("gallery-page-channels")
            .test_support()
            .role(Role::Group)
            .aria_label(t!("links-view-gallery-channels"))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5();
        let choices = channels.clone().unwrap_or_default();
        if !choices.is_empty() {
            pills = pills.child(self.pill(
                "gallery-page-all".into(),
                t!("links-view-gallery-all-channels").to_string(),
                picked.is_empty(),
                None,
                &theme,
                cx,
            ));
            for (i, id) in choices.iter().enumerate() {
                let label = {
                    let w = client.read();
                    let name = place(&w, id);
                    match w.conversation(id) {
                        Some(c) if several_networks => format!(
                            "{name} · {}",
                            crate::features::inbox::network_name(&w, &c.network_id)
                        ),
                        _ => name,
                    }
                };
                pills = pills.child(self.pill(
                    format!("gallery-page-channel-{i}"),
                    label,
                    picked.contains(id),
                    Some(id.clone()),
                    &theme,
                    cx,
                ));
            }
        }
        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(div().flex_1().min_w_0().child(pills))
            .when(picked.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.muted)
                        .child(
                            Switch::new("gallery-include-nsfw")
                                .checked(include_nsfw)
                                .accessibility_label(t!("links-view-include-nsfw"))
                                .tooltip(t!("links-view-gallery-include-nsfw-about"))
                                .on_click(cx.listener(|this, on: &bool, _, cx| {
                                    this.set_include_nsfw(*on, cx)
                                })),
                        )
                        .child(
                            div()
                                .id("gallery-include-nsfw-label")
                                .tooltip(crate::ui::tooltip::text(t!(
                                    "links-view-gallery-include-nsfw-about"
                                )))
                                .child(t!("links-view-include-nsfw")),
                        ),
                )
            });

        let w = client.read();
        let offline = w.connection != Some(Connection::Live);
        let l = &self.list;
        let body: AnyElement = if !l.loaded && l.error.is_some() {
            failed(
                "gallery-page-failed",
                "gallery-page-retry",
                l.error.as_deref().unwrap_or_default(),
                &theme,
                cx.listener(|this, _, _, cx| this.reload(cx)),
            )
            .p_8()
            .into_any_element()
        } else if !l.loaded || (pending && l.items.is_empty()) {
            crate::features::inbox::loading(
                "gallery-page-loading",
                t!("links-view-gallery-loading"),
                &theme,
            )
        } else if tiles.is_empty() {
            let (title, hint): (String, Option<String>) = if !picked.is_empty() {
                let title = if picked.len() == 1 {
                    t!("links-view-gallery-empty", channel = place(&w, &picked[0]))
                } else {
                    t!("links-view-gallery-empty-channels").to_string()
                };
                (title, None)
            } else if channels.as_ref().is_some_and(Vec::is_empty) {
                (
                    t!("links-view-gallery-no-channels").to_string(),
                    Some(t!("links-view-gallery-no-channels-hint").to_string()),
                )
            } else {
                let mut hint = t!("links-view-gallery-server-scope-hint").to_string();
                if !include_nsfw {
                    hint.push(' ');
                    hint.push_str(t!("links-view-gallery-nsfw-scope-hint"));
                }
                (
                    t!("links-view-gallery-none-server-wide").to_string(),
                    Some(hint),
                )
            };
            ui::empty::empty(
                "gallery-page-empty",
                title,
                hint.map(SharedString::from),
                &theme,
            )
            .into_any_element()
        } else {
            let wall = Wall {
                prefix: "gallery-page-item",
                side: PAGE_TILE,
                with_place: true,
                session: &self.session,
                shown: &shown,
            };
            let cells: Vec<AnyElement> = tiles
                .iter()
                .enumerate()
                .map(|(i, tile)| wall.cell(i, tile, &w, &theme))
                .collect();
            let more = crate::features::inbox::more(
                "gallery-page-load-more",
                t!("links-view-gallery-load-older"),
                l.cursor.is_some(),
                l.loading_more,
                l.more_error.as_deref(),
                &theme,
                cx.listener(|this, _, _, cx| this.load_more(cx)),
            );
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .id("gallery-page-grid")
                        .test_support()
                        .role(Role::List)
                        .aria_label(t!("links-view-gallery-pictures"))
                        .flex()
                        .flex_wrap()
                        .gap_3()
                        .children(cells),
                )
                .children(more)
                .into_any_element()
        };
        drop(w);
        let meta = count_text(l);
        let indexing = l.indexing;

        let notice = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .test_support()
                .role(Role::Status)
                .aria_label(text)
                .text_sm()
                .text_color(theme.muted)
                .child(text)
        };
        let page_body = div()
            .px_4()
            .pb_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(toolbar)
            .when_some(self.notice.clone(), |d, text| {
                d.child(
                    div()
                        .id("gallery-page-problem")
                        .test_support()
                        .role(Role::Alert)
                        .aria_label(SharedString::from(text.clone()))
                        .text_xs()
                        .text_color(theme.danger)
                        .child(text),
                )
            })
            .when(offline, |d| {
                d.child(notice(
                    "gallery-page-offline",
                    t!("links-view-gallery-offline"),
                ))
            })
            .when(indexing, |d| {
                d.child(notice("gallery-page-indexing", t!("links-view-indexing")))
            })
            .child(body);
        let session = self.session.clone();
        let mut frame = ui::page::Page::new("gallery-page", t!("links-view-gallery"), page_body)
            .description(t!("links-view-gallery-page-description"))
            .close(t!("links-view-gallery-return"), move |_, _, cx| {
                ui::page::leave(&session, cx)
            })
            .hints(vec![Hint::new(
                &[t!("links-view-gallery-key-escape")],
                t!("links-view-gallery-key-return"),
            )]);
        if let Some(meta) = meta {
            frame = frame.meta("gallery-page-meta", meta);
        }
        div()
            .id("gallery-page-keys")
            .track_focus(&self.focus)
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            // Escape is bound to Mark read, which means nothing here.
            .capture_action(cx.listener(|this, _: &MarkRead, _, cx| {
                ui::page::leave(&this.session, cx);
                cx.stop_propagation();
            }))
            .child(frame.render(&theme))
            .into_any_element()
    }
}
