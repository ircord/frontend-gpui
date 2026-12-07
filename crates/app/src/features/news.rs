//! News (the core of ircord/issues#86, after the web client's News view):
//! the links shared in channels tagged news, read as a feed, newest first.
//! Channel operators tag a channel News in its settings (`channel_tags.rs`);
//! each page, video, audio or YouTube link shared there then shows here,
//! whatever its site, as a headline with its site, picture and summary from
//! the server's link-media service, who shared it where, and how often it was
//! shared. Pictures and GIFs belong to the gallery, so they stay out. A story
//! shared in a channel marked NSFW, or one not classified yet, hides behind a
//! notice (its preview not even asked for) until shown, unless your NSFW
//! content setting for its network allows it.
//!
//! Without a chosen channel this is the server-wide News: the news channels
//! that take part in server-wide views (no secret, private, invite-only or
//! keyed channel unless its operators include it), without NSFW channels
//! until Include NSFW is on. That switch is kept in the account's
//! preferences (`contentViews`, view `news`). A channel's own News, from its
//! menu, lists every link you hold there while it is tagged news. The
//! channel pills narrow the feed to some of your news channels.
//!
//! It asks the catalog (`/links`) the same way the links view does, with
//! `channelTag=news`, and only once the server's tag list shows it offers
//! the news tag, so a server without channel tags never gets an unfiltered
//! list. It reads again when a channel's classification changes and each
//! time it opens. No publisher data, reader mode, filter box or feeds: a
//! headline opens the article in the browser, Enter jumps to the post.
//!
//! It opens from the row under the conversation list (shown once one of your
//! channels is tagged News), a news channel's menu ("News in this channel")
//! and a key.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::TestSupportExt;
use gpui_kit::component::switch::Switch;
use gpui_kit::prelude::*;
use gpui_kit::*;
use ircord_client::Client;
use ircord_client::api::links::{self as catalog, LinkFilter, NEWS_TAG, NEWS_VIEW, StoredView};
use ircord_client::contract::{ConversationKind, LinkCard, LinkMediaResponseKind};
use ircord_client::store::link_media::{self, Preview};
use ircord_client::store::{Connection, Workspace};

use crate::features::channel_tags::{ChannelTags, get as channel_tags};
use crate::features::links::{
    List, Shown, ago, author, hidden_picture, is_channel, jump, notice_text, open_posts, place,
    reveal_card, still, when,
};
use crate::features::shortcuts::MarkRead;
use crate::menu_order;
use crate::registry::{
    self, ConversationCtx, KeyDefault, MenuItem, Pane, PaneCtx, SidebarCtx, Slot,
};
use crate::route::{PaneKind, Route};
use crate::session::{Session, SessionEvent};
use crate::sidebar::layout;
use crate::theme::{self, Theme};
use crate::ui;
use crate::ui::focus::Reachable;
use crate::ui::icon::{IconName, LucideIcon};
use crate::ui::page::Hint;
use ircord_client::api::links::Cover;

gpui_kit::actions!(
    news,
    [
        /// Open News.
        OpenNews,
    ]
);

/// A story's picture: 16:9 beside its text.
const THUMB_W: f32 = 176.0;
const THUMB_H: f32 = 99.0;
/// The feed's widest column, so lines stay readable.
const FEED_W: f32 = 760.0;

pub fn init(cx: &mut App) {
    cx.on_action(|_: &OpenNews, cx| {
        if let Some(session) = layout::session(cx) {
            open(&session, None, cx);
        }
    });
    registry::register(cx, |r| {
        r.panes
            .add(Pane::new(PaneKind::News, |ctx: &PaneCtx, window, cx| {
                view(ctx, window, cx).into_any_element()
            }));
        r.sidebar_footer.add(
            Slot::new("news", |ctx: &SidebarCtx, _, cx| {
                sidebar_row(&ctx.session, cx)
            })
            .order(-15),
        );
        r.conversation_menu.add(
            MenuItem::new(
                "news-in-channel",
                t!("news-view-in-channel"),
                |ctx: &ConversationCtx, _, cx| open(&ctx.session, Some(&ctx.conversation), cx),
            )
            .icon(IconName::BookOpen)
            .order(menu_order::conversation::NEWS)
            .when(|ctx: &ConversationCtx, cx: &App| {
                tagged_news(&ctx.session, &ctx.conversation, cx)
            }),
        );
        r.keys.add(KeyDefault::new(
            "news",
            t!("news-view-key"),
            "",
            Some("Root"),
            OpenNews,
        ));
    });
}

/// Show News: `conversation`'s own when it is a channel, else the
/// server-wide News.
pub fn open(session: &Entity<Session>, conversation: Option<&str>, cx: &mut App) {
    let scope = conversation
        .filter(|id| is_channel(session, id, cx))
        .map(str::to_string);
    session.update(cx, |s, cx| s.navigate(Route::News(scope), cx));
}

/// A channel whose shared settings carry the news tag.
pub(crate) fn tagged_news(session: &Entity<Session>, conversation: &str, cx: &App) -> bool {
    is_channel(session, conversation, cx)
        && session.read(cx).client().is_some_and(|c| {
            c.read().conversation(conversation).is_some_and(|c| {
                c.channel_settings
                    .as_ref()
                    .is_some_and(|s| s.tags.iter().any(|t| t == NEWS_TAG))
            })
        })
}

/// Whether one of your joined channels is tagged news, as the workspace
/// knows it (no request needed).
fn has_news_channel(session: &Entity<Session>, cx: &App) -> bool {
    session.read(cx).client().is_some_and(|c| {
        c.read().conversations.iter().any(|c| {
            c.kind == ConversationKind::Channel
                && c.party.is_none()
                && c.joined
                && c.channel_settings
                    .as_ref()
                    .is_some_and(|s| s.tags.iter().any(|t| t == NEWS_TAG))
        })
    })
}

/// The sidebar row, as the web's: once one of your channels is tagged
/// News, or while News shows.
fn sidebar_row(session: &Entity<Session>, cx: &App) -> Option<AnyElement> {
    let theme = theme::get(cx);
    let active = matches!(session.read(cx).route(), Some(Route::News(_)));
    if !active && !has_news_channel(session, cx) {
        return None;
    }
    let session = session.clone();
    let hover = theme.hover;
    div()
        .id("sidebar-news")
        .test_support()
        .role(Role::Button)
        .reachable(theme)
        .aria_label(t!("news-view-title"))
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
        .child(ui::icon::icon(LucideIcon::Newspaper, theme.muted))
        .child(div().flex_1().truncate().child(t!("news-view-title")))
        .on_click(move |_, _, cx| open(&session, None, cx))
        .into_any_element()
        .into()
}

/// The view of each session, kept across visits so the chosen channels
/// stay, and one per session so two windows signed in at once keep their
/// own.
#[derive(Default)]
struct Pages(HashMap<EntityId, Entity<NewsView>>);
impl Global for Pages {}

fn view(ctx: &PaneCtx, window: &mut Window, cx: &mut App) -> Entity<NewsView> {
    let scope = match &ctx.route {
        Route::News(scope) => scope.clone(),
        _ => None,
    };
    let key = ctx.session.entity_id();
    let view = match cx.default_global::<Pages>().0.get(&key).cloned() {
        Some(view) => view,
        None => {
            let view = cx.new(|cx| NewsView::new(ctx.session.clone(), window, cx));
            cx.default_global::<Pages>().0.insert(key, view.clone());
            view
        }
    };
    view.update(cx, |v, cx| v.opened_for(scope, cx));
    view
}

/// What the server's tag list says of News.
#[derive(Clone, Debug, PartialEq)]
enum Offer {
    /// The list is being read.
    Reading,
    /// It could not be read: the server may not have channel tags.
    Failed,
    /// The server offers no news tag.
    NoTag,
    /// Your joined channels tagged news.
    Channels(Vec<String>),
}

pub struct NewsView {
    session: Entity<Session>,
    /// The route's channel the view was last opened for.
    scope: Option<Option<String>>,
    /// Chosen channels; none is the server-wide News.
    chosen: Vec<String>,
    /// The stored Include NSFW switch last seen, to follow other devices.
    stored: StoredView,
    tags: Option<Entity<ChannelTags>>,
    tags_generation: u64,
    _tags_watch: Option<Subscription>,
    list: List,
    selected: usize,
    showing: bool,
    focus: FocusHandle,
    /// Take the keyboard on the next draw (the page was just shown).
    take_focus: bool,
    _subscriptions: Vec<Subscription>,
}

impl NewsView {
    fn new(session: Entity<Session>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscriptions =
            vec![
                cx.subscribe(&session, |this, _, event: &SessionEvent, cx| match event {
                    // Choosing a conversation leaves the view without a
                    // Route event, so a later visit counts as one.
                    SessionEvent::Route | SessionEvent::Selection => {
                        let route = this.session.read(cx).route();
                        let showing = matches!(route, Some(Route::News(_)));
                        if showing && !this.showing {
                            this.showing = true;
                            this.take_focus = true;
                            if let Some(Route::News(Some(channel))) = route {
                                // A channel's own News starts from that
                                // channel again on every visit, whatever was
                                // chosen since; that reads it too.
                                this.scope = None;
                                this.opened_for(Some(channel), cx);
                            } else {
                                // Read again on every visit: news shared
                                // meanwhile shows.
                                this.reload(cx);
                            }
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
                        let stored = this.follow_stored(cx);
                        if changes.sidebar || changes.reset {
                            this.ensure_loaded(cx);
                        }
                        if stored || changes.sidebar || changes.reset {
                            cx.notify();
                        }
                    }
                    _ => {}
                }),
            ];
        let mut view = Self {
            session,
            scope: None,
            chosen: Vec::new(),
            stored: StoredView::default(),
            tags: None,
            tags_generation: 0,
            _tags_watch: None,
            list: List::default(),
            selected: 0,
            showing: false,
            focus: cx.focus_handle(),
            take_focus: true,
            _subscriptions: subscriptions,
        };
        view.watch_tags(cx);
        view.stored = view.stored_view(cx);
        view
    }

    /// Follow the signed-in client's channel tags: News waits for the list,
    /// and reads again when what server-wide views list changes.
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

    fn offer(&self, cx: &App) -> Offer {
        let Some(tags) = self.tags.as_ref().map(|t| t.read(cx)) else {
            return Offer::Reading;
        };
        match tags.list() {
            Some(list) => match catalog::news_channels(list) {
                Some(ids) => Offer::Channels(ids.to_vec()),
                None => Offer::NoTag,
            },
            None if tags.failed() => Offer::Failed,
            None => Offer::Reading,
        }
    }

    fn client(&self, cx: &App) -> Option<Rc<Client>> {
        self.session.read(cx).client().cloned()
    }

    fn live(&self, cx: &App) -> Option<Rc<Client>> {
        let client = self.client(cx)?;
        let live = client.read().connection == Some(Connection::Live);
        (live && self.showing).then_some(client)
    }

    /// News' stored filters.
    fn stored_view(&self, cx: &App) -> StoredView {
        let Some(client) = self.client(cx) else {
            return StoredView::default();
        };
        let w = client.read();
        let prefs = w
            .documents
            .preferences
            .value()
            .and_then(|p| p.preferences.as_ref());
        catalog::stored_view(prefs, NEWS_VIEW)
    }

    /// Another device changed the stored switch, or the preferences arrived
    /// after the view opened. Says whether it changed.
    fn follow_stored(&mut self, cx: &mut Context<Self>) -> bool {
        let stored = self.stored_view(cx);
        if stored == self.stored {
            return false;
        }
        self.stored = stored;
        self.ensure_loaded(cx);
        true
    }

    fn set_include_nsfw(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some(client) = self.client(cx) else {
            return;
        };
        // Nothing is saved before the preferences are read, which would
        // replace the rest.
        if client.read().documents.preferences.value().is_none() {
            layout::watch_documents(Some(client), cx);
            return;
        }
        // Whatever else the view stores stays.
        let mut next = self.stored_view(cx);
        next.include_nsfw = on;
        self.stored = next.clone();
        crate::settings::messages::edit_preferences(&client, |p| {
            catalog::store_view(p, NEWS_VIEW, &next)
        });
        self.changed(cx);
    }

    /// The route opened the view for `scope`: a channel's own News starts
    /// with that channel chosen.
    fn opened_for(&mut self, scope: Option<String>, cx: &mut Context<Self>) {
        if self.scope.as_ref() == Some(&scope) {
            return;
        }
        self.chosen = scope.clone().into_iter().collect();
        self.scope = Some(scope);
        self.selected = 0;
        self.showing = true;
        self.take_focus = true;
        self.reload(cx);
    }

    /// The chosen channels that are still open channels.
    fn picked(&self, cx: &App) -> Vec<String> {
        let Some(client) = self.client(cx) else {
            return Vec::new();
        };
        let w = client.read();
        self.chosen
            .iter()
            .filter(|id| {
                w.conversation(id)
                    .is_some_and(|c| c.kind == ConversationKind::Channel && c.party.is_none())
            })
            .cloned()
            .collect()
    }

    /// The pills: your news channels, and a chosen channel that lost its
    /// tag, by name.
    fn pills(&self, offer: &Offer, cx: &App) -> Vec<String> {
        let Some(client) = self.client(cx) else {
            return Vec::new();
        };
        let w = client.read();
        let mut ids: Vec<String> = match offer {
            Offer::Channels(ids) => ids.clone(),
            _ => Vec::new(),
        };
        for id in self.picked(cx) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids.retain(|id| w.conversation(id).is_some());
        ids.sort_by_key(|id| place(&w, id).to_lowercase());
        ids
    }

    fn filter(&self, cx: &App) -> LinkFilter {
        LinkFilter::news(self.picked(cx), self.stored_view(cx).include_nsfw)
    }

    /// The filter to read now: only once the server offers the news tag,
    /// and server-wide only while some channel of yours has it.
    fn ready(&self, cx: &App) -> Option<(Rc<Client>, LinkFilter)> {
        let client = self.live(cx)?;
        let Offer::Channels(ids) = self.offer(cx) else {
            return None;
        };
        let filter = self.filter(cx);
        (!ids.is_empty() || !filter.server_wide()).then_some((client, filter))
    }

    /// Read the first page again.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some((client, filter)) = self.ready(cx) else {
            cx.notify();
            return;
        };
        List::load(self, |v| &mut v.list, &client, filter, false, cx);
    }

    /// Read the list if it is missing or for other filters.
    fn ensure_loaded(&mut self, cx: &mut Context<Self>) {
        let Some((client, filter)) = self.ready(cx) else {
            return;
        };
        let current = self.list.filter.as_ref() == Some(&filter);
        if !current || (!self.list.loaded && !self.list.loading && self.list.error.is_none()) {
            List::load(self, |v| &mut v.list, &client, filter, false, cx);
        }
    }

    fn load_more(&mut self, cx: &mut Context<Self>) {
        let Some((client, filter)) = self.ready(cx) else {
            return;
        };
        List::load(self, |v| &mut v.list, &client, filter, true, cx);
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.selected = 0;
        self.ensure_loaded(cx);
        cx.notify();
    }

    fn toggle_channel(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.chosen.iter().any(|c| c == id) {
            self.chosen.retain(|c| c != id);
        } else {
            self.chosen.push(id.to_string());
        }
        self.changed(cx);
    }

    fn all_channels(&mut self, cx: &mut Context<Self>) {
        self.chosen.clear();
        self.changed(cx);
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        if let Some(tags) = &self.tags
            && self.offer(cx) == Offer::Failed
        {
            tags.update(cx, |t, cx| t.retry(cx));
        }
        self.reload(cx);
    }

    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        if k.modifiers.modified() {
            return;
        }
        let count = if self.list.loaded {
            self.list.items.len()
        } else {
            0
        };
        match k.key.as_str() {
            "down" | "up" if count > 0 => {
                let step = if k.key == "down" { 1 } else { count - 1 };
                self.selected = (self.selected.min(count - 1) + step) % count;
                cx.notify();
            }
            // Enter on a focused button already clicks it.
            "enter" if self.focus.is_focused(window) => {
                if let Some(source) = self
                    .list
                    .items
                    .get(self.selected)
                    .and_then(|c| c.sources.first())
                    .cloned()
                {
                    jump(&self.session, &source, window, cx);
                }
            }
            _ => {}
        }
    }

    fn story(
        &self,
        i: usize,
        card: &LinkCard,
        shown: &Shown,
        w: &Workspace,
        theme: &Theme,
    ) -> AnyElement {
        let id = format!("news-item-{i}");
        let selected = i == self.selected;
        if let Some(why) = shown.hidden {
            return hidden_story(id, why, card, selected, theme);
        }
        let source = card.sources.first();
        let response = match &shown.preview {
            Some(Preview::Ready { response, .. }) => Some(response.as_ref()),
            _ => None,
        };
        let title = response
            .and_then(|r| {
                r.card
                    .as_ref()
                    .map(|c| c.title.clone())
                    .filter(|t| !t.is_empty())
                    .or_else(|| r.title.clone())
                    .filter(|t| !t.trim().is_empty())
            })
            .unwrap_or_else(|| catalog::link_title(&card.url));
        let site = response
            .and_then(|r| r.card.as_ref().map(|c| c.site.clone()))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| card.host.clone());
        let summary = response.and_then(|r| {
            r.card
                .as_ref()
                .and_then(|c| c.description.clone())
                .or_else(|| r.description.clone())
                .filter(|d| !d.trim().is_empty())
        });
        let remark = source
            .map(|s| catalog::remark(&s.excerpt))
            .filter(|r| !r.is_empty());
        let url = card.url.clone();
        let openable = catalog::openable(&url);

        let thumb: AnyElement = match &shown.picture {
            Some(media) => still(media),
            None if response.is_some() => {
                let art = link_media::artwork(
                    &card.url,
                    &site,
                    &title,
                    summary.as_deref().unwrap_or_default(),
                );
                crate::message::links::artwork(
                    format!("{id}-art"),
                    &art,
                    crate::message::links::ArtSize::Thumb,
                )
            }
            _ => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(ui::icon::icon(LucideIcon::Newspaper, theme.faint))
                .into_any_element(),
        };
        let widget = response.is_some_and(|r| r.kind == LinkMediaResponseKind::Widget);
        let thumb_url = url.clone();
        let thumb = div()
            .id(ElementId::Name(format!("{id}-picture").into()))
            .test_support()
            .flex_none()
            .w(px(THUMB_W))
            .h(px(THUMB_H))
            .relative()
            .rounded(theme.radius)
            .overflow_hidden()
            .bg(theme.input)
            .child(thumb)
            .when(widget, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .size(px(28.))
                                .rounded_full()
                                .bg(theme.accent)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(ui::icon::icon(IconName::Play, theme.on_accent)),
                        ),
                )
            });
        // A link only when it opens something.
        let thumb: AnyElement = if openable {
            thumb
                .role(Role::Link)
                .reachable(theme)
                .aria_label(SharedString::from(t!(
                    "news-view-open",
                    title = title.clone()
                )))
                .cursor_pointer()
                .on_click(move |_, _, cx| cx.open_url(&thumb_url))
                .into_any_element()
        } else {
            thumb.into_any_element()
        };

        let reason: Option<&'static str> = match &shown.preview {
            None | Some(Preview::Loading) => Some(t!("news-view-preview-loading")),
            Some(Preview::Failed { .. }) => Some(t!("news-view-preview-failed")),
            _ => None,
        };

        let headline_url = url.clone();
        let headline = div()
            .id(ElementId::Name(format!("{id}-headline").into()))
            .test_support()
            .aria_label(SharedString::from(title.clone()))
            .text_base()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.text)
            .line_clamp(2)
            .text_ellipsis()
            .child(title.clone());
        let headline: AnyElement = if openable {
            let link = theme.link;
            headline
                .role(Role::Link)
                .reachable(theme)
                .cursor_pointer()
                .hover(move |d| d.text_color(link))
                .on_click(move |_, _, cx| cx.open_url(&headline_url))
                .into_any_element()
        } else {
            headline.into_any_element()
        };

        let time_label = t!(
            "news-view-time",
            time = when(&card.last_posted_at),
            network = source
                .and_then(|s| w.network(&s.network_id).map(|n| n.name.clone()))
                .unwrap_or_else(|| t!("news-view-unknown-network").to_string())
        );
        let top = div()
            .flex()
            .items_center()
            .gap_1p5()
            .text_xs()
            .text_color(theme.muted)
            .child(
                div()
                    .id(ElementId::Name(format!("{id}-site").into()))
                    .test_support()
                    .role(Role::Status)
                    .aria_label(SharedString::from(site.clone()))
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(site.clone()),
            )
            .child(
                div()
                    .text_color(theme.faint)
                    .child(t!("news-view-separator")),
            )
            .child(
                div()
                    .id(ElementId::Name(format!("{id}-time").into()))
                    .flex_none()
                    .text_color(theme.faint)
                    .tooltip(ui::tooltip::text(time_label))
                    .child(ago(&card.last_posted_at)),
            );

        let shared = source.map(|source| {
            let (author, place) = (author(w, source), place(w, &source.conversation_id));
            let label = t!(
                "news-view-jump",
                author = author.clone(),
                place = place.clone()
            );
            let (session, source) = (self.session.clone(), source.clone());
            div()
                .id(ElementId::Name(format!("{id}-source").into()))
                .test_support()
                .role(Role::Button)
                .reachable(theme)
                .aria_label(SharedString::from(label))
                .min_w_0()
                .truncate()
                .cursor_pointer()
                .rounded_md()
                .text_color(theme.muted)
                .hover({
                    let text = theme.text;
                    move |d| d.text_color(text)
                })
                .child(t!("news-view-shared-by", author = author, place = place))
                .on_click(move |_, window, cx| jump(&session, &source, window, cx))
        });
        let posted = (card.count > 1).then(|| {
            let card = card.clone();
            let label = t!("news-view-shared-times", count = card.count);
            let session = self.session.clone();
            div()
                .id(ElementId::Name(format!("{id}-posts").into()))
                .test_support()
                .role(Role::Button)
                .reachable(theme)
                .aria_label(SharedString::from(label.clone()))
                .flex_none()
                .flex()
                .items_center()
                .gap_0p5()
                .cursor_pointer()
                .text_color(theme.link)
                .child(label)
                .child(ui::icon::icon(IconName::ChevronDown, theme.link))
                .on_click(move |_, window, cx| open_posts(&session, &card, window, cx))
        });

        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .child(top)
            .child(headline)
            .when_some(summary.or(reason.map(str::to_string)), |d, summary| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(theme.muted)
                        .line_clamp(2)
                        .text_ellipsis()
                        .child(summary),
                )
            })
            .when_some(remark, |d, remark| {
                d.child(
                    div()
                        .pl_2()
                        .border_l_2()
                        .border_color(theme.border)
                        .text_xs()
                        .italic()
                        .text_color(theme.muted)
                        .truncate()
                        .child(remark),
                )
            })
            .child(
                div()
                    .mt_0p5()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_xs()
                    .children(shared)
                    .child(div().flex_1())
                    .children(posted),
            );

        div()
            .id(ElementId::Name(id.into()))
            .test_support()
            .role(Role::Article)
            .aria_label(SharedString::from(title))
            .aria_selected(selected)
            .w_full()
            .p_3()
            .flex()
            .gap_4()
            .rounded(theme.radius_large)
            .border_1()
            .border_color(if selected { theme.accent } else { theme.border })
            .bg(theme.raised)
            .child(thumb)
            .child(text)
            .into_any_element()
    }
}

/// A story hidden behind its notice, as the web's: why it hides, and a
/// blur where its picture would be, all one button that shows it. Nothing
/// of the story, not even who shared it, shows until then.
fn hidden_story(
    id: String,
    why: Cover,
    card: &LinkCard,
    selected: bool,
    theme: &Theme,
) -> AnyElement {
    let (title, hint) = notice_text(why);
    let card = card.clone();
    div()
        .id(ElementId::Name(id.clone().into()))
        .test_support()
        .role(Role::Article)
        .aria_label(title)
        .aria_selected(selected)
        .w_full()
        .p_3()
        .rounded(theme.radius_large)
        .border_1()
        .border_color(if selected { theme.accent } else { theme.border })
        .bg(theme.raised)
        .child(
            div()
                .id(ElementId::Name(format!("{id}-show").into()))
                .test_support()
                .role(Role::Button)
                .reachable(theme)
                .aria_label(SharedString::from(t!("news-view-show-hidden", why = title)))
                .w_full()
                .flex()
                .items_center()
                .gap_4()
                .cursor_pointer()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .child(title),
                        )
                        .child(div().text_sm().text_color(theme.muted).child(hint)),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(THUMB_W))
                        .h(px(THUMB_H))
                        .rounded(theme.radius)
                        .overflow_hidden()
                        .child(hidden_picture(theme)),
                )
                .on_click(move |_, window, cx| reveal_card(&card, why, window, cx)),
        )
        .into_any_element()
}

impl Render for NewsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::get(cx).clone();
        let Some(client) = self.client(cx) else {
            return div().into_any_element();
        };
        if std::mem::take(&mut self.take_focus) {
            self.focus.focus(window, cx);
        }
        let offer = self.offer(cx);
        let picked = self.picked(cx);
        let server_wide = picked.is_empty();
        let include_nsfw = self.stored_view(cx).include_nsfw;
        let filter = self.filter(cx);
        let pending = self.list.filter.as_ref() != Some(&filter);

        // Whether each story hides, and the previews of those that don't,
        // asked for before the workspace is read for names.
        let shown: Vec<Shown> = self
            .list
            .items
            .clone()
            .iter()
            .map(|card| Shown::of(&client, card, window, cx))
            .collect();

        let offline = client.read().connection != Some(Connection::Live);
        let count = self.list.items.len();
        let meta: String = if !self.list.loaded || count == 0 {
            String::new()
        } else if self.list.cursor.is_some() {
            t!("news-view-meta-more", count = count)
        } else if count == 1 {
            t!("news-view-meta-one").to_string()
        } else {
            t!("news-view-meta", count = count)
        };

        // The channel pills and the Include NSFW switch.
        let pills = self.pills(&offer, cx);
        let mut controls = div().flex().flex_wrap().items_center().gap_1p5();
        let pill = |id: String, label: String, on: bool, theme: &Theme| {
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
        };
        if !pills.is_empty() {
            controls = controls.child(
                pill(
                    "news-channel-all".into(),
                    t!("news-view-all-channels").to_string(),
                    server_wide,
                    &theme,
                )
                .on_click(cx.listener(|this, _, _, cx| this.all_channels(cx))),
            );
            let w = client.read();
            for (i, id) in pills.iter().enumerate() {
                let on = picked.contains(id);
                let id = id.clone();
                controls = controls.child(
                    pill(format!("news-channel-{i}"), place(&w, &id), on, &theme)
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_channel(&id, cx))),
                );
            }
        }
        if server_wide && matches!(&offer, Offer::Channels(ids) if !ids.is_empty()) {
            controls =
                controls.child(
                    div()
                        .ml_auto()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.muted)
                        .child(
                            Switch::new("news-include-nsfw")
                                .checked(include_nsfw)
                                .accessibility_label(t!("news-view-include-nsfw"))
                                .tooltip(t!("news-view-include-nsfw-about"))
                                .on_click(cx.listener(|this, on: &bool, _, cx| {
                                    this.set_include_nsfw(*on, cx)
                                })),
                        )
                        .child(
                            div()
                                .id("news-include-nsfw-label")
                                .tooltip(ui::tooltip::text(t!("news-view-include-nsfw-about")))
                                .child(t!("news-view-include-nsfw")),
                        ),
                );
        }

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
        let empty = |title: String, hint: Option<&'static str>| {
            ui::empty::with_icon(
                "news-empty",
                Some(IconName::Inbox),
                title,
                hint.map(SharedString::from),
                &theme,
            )
            .into_any_element()
        };

        let l = &self.list;
        let body: AnyElement = match &offer {
            Offer::Reading => {
                crate::features::inbox::loading("news-loading", t!("news-view-loading"), &theme)
            }
            Offer::Failed => div()
                .flex()
                .flex_col()
                .items_center()
                .child(empty(
                    t!("news-view-unavailable").to_string(),
                    Some(t!("news-view-unavailable-hint")),
                ))
                .child(crate::features::inbox::link_button(
                    "news-retry",
                    t!("news-view-try-again"),
                    &theme,
                    cx.listener(|this, _, _, cx| this.retry(cx)),
                ))
                .into_any_element(),
            Offer::NoTag => empty(t!("news-view-not-offered").to_string(), None),
            Offer::Channels(ids) if ids.is_empty() && server_wide => empty(
                t!("news-view-no-news-channel").to_string(),
                Some(t!("news-view-how-to-tag")),
            ),
            Offer::Channels(_) if !l.loaded && l.error.is_some() => {
                let text = t!(
                    "news-view-load-failed",
                    error = l.error.clone().unwrap_or_default()
                );
                div()
                    .id("news-failed")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(SharedString::from(text.clone()))
                    .p_8()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .text_color(theme.muted)
                    .child(text)
                    .child(crate::features::inbox::link_button(
                        "news-retry",
                        t!("news-view-try-again"),
                        &theme,
                        cx.listener(|this, _, _, cx| this.retry(cx)),
                    ))
                    .into_any_element()
            }
            Offer::Channels(_) if !l.loaded || (pending && l.items.is_empty()) => {
                crate::features::inbox::loading("news-loading", t!("news-view-loading"), &theme)
            }
            Offer::Channels(ids) if l.items.is_empty() => {
                let w = client.read();
                let untagged: Vec<&String> = picked.iter().filter(|id| !ids.contains(id)).collect();
                if picked.len() == 1 && untagged.len() == 1 {
                    empty(
                        t!("news-view-not-tagged", channel = place(&w, &picked[0])),
                        Some(t!("news-view-how-to-tag")),
                    )
                } else if picked.len() == 1 {
                    empty(
                        t!("news-view-none-in-channel", channel = place(&w, &picked[0])),
                        None,
                    )
                } else if !picked.is_empty() {
                    empty(t!("news-view-none-in-channels").to_string(), None)
                } else if include_nsfw {
                    empty(
                        t!("news-view-none-server-wide").to_string(),
                        Some(t!("news-view-server-scope-hint")),
                    )
                } else {
                    empty(
                        t!("news-view-none-server-wide").to_string(),
                        Some(t!("news-view-server-scope-nsfw-hint")),
                    )
                }
            }
            Offer::Channels(_) => {
                let items = l.items.clone();
                let more = crate::features::inbox::more(
                    "news-load-more",
                    t!("news-view-load-older"),
                    l.cursor.is_some(),
                    l.loading_more,
                    l.more_error.as_deref(),
                    &theme,
                    cx.listener(|this, _, _, cx| this.load_more(cx)),
                );
                let w_guard = client.clone();
                let w = w_guard.read();
                let stories: Vec<AnyElement> = items
                    .iter()
                    .zip(&shown)
                    .enumerate()
                    .map(|(i, (card, shown))| self.story(i, card, shown, &w, &theme))
                    .collect();
                drop(w);
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .id("news-list")
                            .test_support()
                            .role(Role::List)
                            .aria_label(t!("news-view-list"))
                            .flex()
                            .flex_col()
                            .gap_2()
                            .children(stories),
                    )
                    .children(more)
                    .into_any_element()
            }
        };
        let indexing = l.indexing && l.loaded;

        let page_body = div().px_4().pb_4().flex().flex_col().items_center().child(
            div()
                .w_full()
                .max_w(px(FEED_W))
                .flex()
                .flex_col()
                .gap_3()
                .child(controls)
                .when(offline, |d| {
                    d.child(notice("news-offline", t!("news-view-offline")))
                })
                .when(indexing, |d| {
                    d.child(notice("news-indexing", t!("news-view-indexing")))
                })
                .child(body),
        );
        let session = self.session.clone();
        let mut page = ui::page::Page::new("news-page", t!("news-view-title"), page_body)
            .description(t!("news-view-description"));
        if !meta.is_empty() {
            page = page.meta("news-meta", meta);
        }
        let page = page
            .close(t!("news-view-return"), move |_, _, cx| {
                ui::page::leave(&session, cx)
            })
            .hints(vec![
                Hint::new(
                    &[t!("news-view-key-up"), t!("news-view-key-down")],
                    t!("news-view-key-choose"),
                ),
                Hint::new(&[t!("news-view-key-enter")], t!("news-view-key-open")),
                Hint::new(&[t!("news-view-key-escape")], t!("news-view-key-return")),
            ])
            .render(&theme);
        div()
            .id("news-keys")
            .track_focus(&self.focus)
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .on_key_down(cx.listener(Self::on_key))
            // Escape is bound to Mark read, which means nothing here.
            .capture_action(cx.listener(|this, _: &MarkRead, _, cx| {
                ui::page::leave(&this.session, cx);
                cx.stop_propagation();
            }))
            .child(page)
            .into_any_element()
    }
}
