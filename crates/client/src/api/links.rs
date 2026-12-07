//! Shared links: `/links`, and link media on a message (`/conversations/{id}/messages/{messageId}/link-media`, used by L1).
//!
//! Owned by package FD3. The links view and the channel gallery read the
//! server's link catalog with [`Api::list_links`]: links from your own
//! stored channel history, grouped by what they point to, newest post
//! first. The rest of this file is what those views decide without a
//! window, after `shared/utils/link-catalog.ts` in the web client: the
//! filter and its query, the `in:`/`type:`/`host:`… tokens typed into the
//! filter box, the host and date checks, a card's title, and paging.
//!
//! Channel tags and server-wide views (after the web client's
//! `link-catalog.ts`, `search-filter.ts` and `preferences.ts`) are here too:
//! without chosen channels the list is the server-wide view, narrowed by
//! channel tag and the Include NSFW switch that each view keeps in the
//! account's preferences (`contentViews`), and [`views_changed`] tells which
//! conversation updates change what such a view lists.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::{NaiveDate, SecondsFormat, TimeZone};
use ircord_contract as c;
use ircord_contract::{
    ChannelSettingsServerViews, ChannelTagUse, ClientPreferences, ContentView, Conversation,
    ConversationKind, LinkCard, LinkCardKind, LinkSource,
};

#[allow(unused_imports)]
use super::{Api, ApiError, Method, segment};

/// Cards asked for per page, as the web client does.
pub const PAGE: i64 = 30;
/// The server keeps at most this many channels in one filter.
pub const MAX_CHANNELS: usize = 50;

/// Every kind the catalog sorts links into, in the order filters list them.
pub const KINDS: [LinkCardKind; 6] = [
    LinkCardKind::Link,
    LinkCardKind::Image,
    LinkCardKind::Gif,
    LinkCardKind::Video,
    LinkCardKind::Audio,
    LinkCardKind::Youtube,
];

/// The kinds the channel gallery shows.
pub const PICTURES: [LinkCardKind; 2] = [LinkCardKind::Image, LinkCardKind::Gif];

/// The kinds News lists, as the web's `newsKinds`: pages, videos, audio and
/// YouTube. Images and GIFs belong to the gallery, so a news channel's memes
/// and photos stay out of the feed.
pub const NEWS_KINDS: [LinkCardKind; 4] = [
    LinkCardKind::Link,
    LinkCardKind::Video,
    LinkCardKind::Audio,
    LinkCardKind::Youtube,
];

impl Api {
    /// What the server found behind `url`, a link in the text of a message
    /// you can read: media from its cache, a file, a card or a player.
    /// Content it could not or would not fetch comes back as a card with a
    /// reason, not as an error.
    pub async fn resolve_link_media(
        &self,
        conversation: &str,
        message: &str,
        url: &str,
    ) -> Result<c::LinkMediaResponse, ApiError> {
        let path = format!(
            "/api/v1/conversations/{}/messages/{}/link-media",
            segment(conversation),
            segment(message)
        );
        let body = c::LinkMediaInputBody {
            url: url.to_string(),
            widget: None,
        };
        self.call(Method::POST, &path, &body).await
    }

    /// One page of the link catalog for `filter`, from `cursor` (a page's
    /// `next_cursor`) or from the newest.
    pub async fn list_links(
        &self,
        filter: &LinkFilter,
        cursor: Option<&str>,
    ) -> Result<c::LinkPage, ApiError> {
        self.get_query("/api/v1/links", &filter.query(cursor, PAGE))
            .await
    }

    /// The server's channel tags, each with your joined channels that have
    /// it. Tag filters offer only these, so a filter never names a channel
    /// you can't read.
    pub async fn channel_tags(&self) -> Result<c::ChannelTagList, ApiError> {
        self.get("/api/v1/channel-tags").await
    }
}

/// What the links view (or the gallery) asks the catalog for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct LinkFilter {
    /// Channels to keep links from; none is the server-wide view (no
    /// hidden channels, NSFW only with `include_nsfw`).
    pub conversations: Vec<String>,
    /// A network to keep links from, used only when no channel is chosen.
    pub network: String,
    pub kinds: Vec<LinkCardKind>,
    /// Text the link or its message contains.
    pub q: String,
    /// A host already checked by [`host_filter`].
    pub host: String,
    /// RFC 3339 times from [`date_range`].
    pub since: Option<String>,
    pub until: Option<String>,
    /// Keep channels with one of these channel tags; none keeps every channel.
    pub channel_tags: Vec<String>,
    /// The server-wide list's Include NSFW switch. Off, the server leaves out
    /// channels marked NSFW or not yet classified, so nothing sensitive is
    /// listed or loaded.
    pub include_nsfw: bool,
}

impl LinkFilter {
    /// The links of one channel's pictures, for its gallery.
    pub fn pictures(conversation: &str) -> Self {
        Self {
            conversations: vec![conversation.to_string()],
            kinds: PICTURES.to_vec(),
            ..Self::default()
        }
    }

    /// The gallery page's pictures and GIFs: of the chosen `conversations`
    /// (their own view, sensitive ones covered until shown), or with none
    /// chosen of your server-wide channels tagged [`GALLERY_TAG`], channels
    /// marked NSFW only with `include_nsfw`.
    pub fn gallery(conversations: Vec<String>, include_nsfw: bool) -> Self {
        let server_wide = conversations.is_empty();
        Self {
            conversations,
            kinds: PICTURES.to_vec(),
            channel_tags: if server_wide {
                vec![GALLERY_TAG.to_string()]
            } else {
                Vec::new()
            },
            include_nsfw: server_wide && include_nsfw,
            ..Self::default()
        }
    }

    /// The News view (after the web's core News): the links of channels
    /// tagged [`NEWS_TAG`], of the [`NEWS_KINDS`]. Without chosen `conversations` it
    /// is the server-wide News, without sensitive channels unless
    /// `include_nsfw`; chosen ones are their own News, which keeps only
    /// those still tagged news.
    pub fn news(conversations: Vec<String>, include_nsfw: bool) -> Self {
        let include_nsfw = include_nsfw && conversations.is_empty();
        Self {
            conversations,
            kinds: NEWS_KINDS.to_vec(),
            channel_tags: vec![NEWS_TAG.to_string()],
            include_nsfw,
            ..Self::default()
        }
    }

    /// Whether this is the server-wide view: no channel is chosen. It lists
    /// the channels that take part in server-wide views (see
    /// `inServerViews`), without sensitive ones unless Include NSFW is on.
    /// Chosen channels are their own view and list every link you hold in
    /// them.
    pub fn server_wide(&self) -> bool {
        self.conversations.is_empty()
    }

    /// The query string, with repeated `conversation`, `kind` and `channelTag`.
    pub fn query(&self, cursor: Option<&str>, limit: i64) -> Vec<(&'static str, String)> {
        let mut q: Vec<(&'static str, String)> = Vec::new();
        for id in &self.conversations {
            q.push(("conversation", id.clone()));
        }
        if self.server_wide() {
            q.push(("scope", "server".to_string()));
            let sensitive = if self.include_nsfw {
                "include"
            } else {
                "exclude"
            };
            q.push(("sensitive", sensitive.to_string()));
        }
        for tag in &self.channel_tags {
            q.push(("channelTag", tag.clone()));
        }
        if self.conversations.is_empty() && !self.network.is_empty() {
            q.push(("network", self.network.clone()));
        }
        for kind in &self.kinds {
            if let Some(value) = kind_value(*kind) {
                q.push(("kind", value.to_string()));
            }
        }
        for (key, value) in [("q", &self.q), ("host", &self.host)] {
            if !value.is_empty() {
                q.push((key, value.clone()));
            }
        }
        for (key, value) in [("since", &self.since), ("until", &self.until)] {
            if let Some(value) = value {
                q.push((key, value.clone()));
            }
        }
        if let Some(cursor) = cursor {
            q.push(("cursor", cursor.to_string()));
        }
        q.push(("limit", limit.to_string()));
        q
    }

    /// Whether anything beyond the channels narrows the list, so an empty
    /// list means "nothing matches" rather than "nothing posted".
    pub fn narrowed(&self) -> bool {
        !self.q.is_empty()
            || !self.kinds.is_empty()
            || !self.channel_tags.is_empty()
            || (self.conversations.is_empty() && !self.network.is_empty())
            || !self.host.is_empty()
            || self.since.is_some()
            || self.until.is_some()
    }
}

// ---- Channel tags and server-wide views ----

/// The server takes at most this many channel tags in one request, and a
/// view stores at most this many.
pub const MAX_CHANNEL_TAGS: usize = 8;
/// The view name the links view stores its filters under in `contentViews`.
pub const LINKS_VIEW: &str = "links";
/// The view name the gallery page stores its Include NSFW switch under.
pub const GALLERY_VIEW: &str = "gallery";
/// The built-in channel tag whose channels fill the gallery page.
pub const GALLERY_TAG: &str = "gallery";
/// The built-in channel tag whose channels' links make up News.
pub const NEWS_TAG: &str = "news";
/// The view name News stores its Include NSFW switch under in `contentViews`.
pub const NEWS_VIEW: &str = "news";
/// The account's preferences keep at most this many views.
const MAX_VIEWS: usize = 20;

/// Like the backend: a tag ID (`^[a-z0-9][a-z0-9-]{0,23}$`) that isn't
/// reserved (`nsfw`, `sfw`, `all`, `none`, `nsfw-…`).
pub fn valid_channel_tag(id: &str) -> bool {
    let b = id.as_bytes();
    let shaped = !b.is_empty()
        && b.len() <= 24
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || *ch == b'-');
    shaped && !matches!(id, "nsfw" | "sfw" | "all" | "none") && !id.starts_with("nsfw-")
}

/// Stored channel tag IDs as the backend keeps them: valid, distinct, at
/// most [`MAX_CHANNEL_TAGS`], in their order.
pub fn channel_tag_ids<S: AsRef<str>>(values: &[S]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in values.iter().map(AsRef::as_ref) {
        if valid_channel_tag(id) && !out.iter().any(|x| x == id) {
            out.push(id.to_string());
        }
        if out.len() == MAX_CHANNEL_TAGS {
            break;
        }
    }
    out
}

/// A view's stored filters: its channel tags and its Include NSFW switch.
/// None stored means every tag and NSFW left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoredView {
    pub channel_tags: Vec<String>,
    pub include_nsfw: bool,
}

/// `view`'s stored filters in the account's preferences, cleaned as the
/// backend would keep them.
pub fn stored_view(preferences: Option<&ClientPreferences>, view: &str) -> StoredView {
    let stored = preferences
        .and_then(|p| p.content_views.as_ref())
        .and_then(|views| views.get(view));
    StoredView {
        channel_tags: channel_tag_ids(
            stored
                .and_then(|v| v.channel_tags.as_deref())
                .unwrap_or_default(),
        ),
        include_nsfw: stored.and_then(|v| v.include_nsfw) == Some(true),
    }
}

/// Whether a view name is one the backend keeps.
fn view_name(view: &str) -> bool {
    let b = view.as_bytes();
    !b.is_empty()
        && b.len() <= 120
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'.' | b'_' | b':' | b'-'))
}

/// Store `view`'s filters in `preferences`, keeping the other views (cleaned
/// as the backend keeps them: at most 20, each with valid tags).
pub fn store_view(preferences: &mut ClientPreferences, view: &str, stored: &StoredView) {
    let mut views: BTreeMap<String, ContentView> = BTreeMap::new();
    for (name, v) in preferences.content_views.take().unwrap_or_default() {
        if view_name(&name) && name != view {
            views.insert(
                name,
                ContentView {
                    channel_tags: Some(channel_tag_ids(
                        v.channel_tags.as_deref().unwrap_or_default(),
                    )),
                    include_nsfw: Some(v.include_nsfw == Some(true)),
                },
            );
        }
    }
    if view_name(view) {
        views.insert(
            view.to_string(),
            ContentView {
                channel_tags: Some(channel_tag_ids(&stored.channel_tags)),
                include_nsfw: Some(stored.include_nsfw),
            },
        );
    }
    // The view being stored stays; the last names make room for it.
    while views.len() > MAX_VIEWS {
        let Some(last) = views.keys().rev().find(|name| *name != view).cloned() else {
            break;
        };
        views.remove(&last);
    }
    preferences.content_views = Some(views);
}

/// Tags the server still offers. While its list loads or can't be read
/// (`None`), the chosen ones as they are: the server checks them and
/// explains a tag it doesn't know.
pub fn active_tags(chosen: &[String], list: Option<&[ChannelTagUse]>) -> Vec<String> {
    match list {
        Some(list) => chosen
            .iter()
            .filter(|id| list.iter().any(|tag| &tag.id == *id))
            .cloned()
            .collect(),
        None => chosen.to_vec(),
    }
}

/// Your joined channels with one of these tags, from the server's list.
pub fn channels_with(list: &[ChannelTagUse], ids: &[String]) -> BTreeSet<String> {
    list.iter()
        .filter(|tag| ids.contains(&tag.id))
        .flat_map(|tag| tag.conversation_ids.iter().cloned())
        .collect()
}

/// No channel you're in has one of the active tags, so nothing can match.
/// Only known once the server's list is read.
pub fn no_tagged_channel(list: Option<&[ChannelTagUse]>, active: &[String]) -> bool {
    list.is_some_and(|list| !active.is_empty() && channels_with(list, active).is_empty())
}

/// Your joined channels tagged news, from the server's list, or `None` when
/// the server offers no news tag (News then has nothing to list).
pub fn news_channels(list: &[ChannelTagUse]) -> Option<&[String]> {
    list.iter()
        .find(|tag| tag.id == NEWS_TAG)
        .map(|tag| tag.conversation_ids.as_slice())
}

/// Whether a tag filter is worth offering: some of your channels have a tag.
pub fn tags_offered(list: &[ChannelTagUse]) -> bool {
    list.iter().any(|tag| !tag.conversation_ids.is_empty())
}

/// The tags to suggest besides `chosen`: only tags some of your channels
/// have, and none once [`MAX_CHANNEL_TAGS`] are chosen.
pub fn tag_suggestions<'a>(list: &'a [ChannelTagUse], chosen: &[String]) -> Vec<&'a ChannelTagUse> {
    if chosen.len() >= MAX_CHANNEL_TAGS {
        return Vec::new();
    }
    list.iter()
        .filter(|tag| !tag.conversation_ids.is_empty() && !chosen.contains(&tag.id))
        .collect()
}

/// The parts of a conversation that decide whether server-wide views and
/// tag filters list it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewClass {
    /// A channel that is not a party's: nothing else is ever in server scope
    /// or a tag filter.
    pub channel: bool,
    pub joined: bool,
    /// The modes that hide a channel (`s`, `p`, `i`, `k`), sorted.
    pub hidden: String,
    pub in_server_views: bool,
    /// The shared settings, when known: NSFW, participation and sorted tags.
    pub settings: Option<(bool, ChannelSettingsServerViews, Vec<String>)>,
}

impl ViewClass {
    pub fn of(c: &Conversation) -> Self {
        let hidden: BTreeSet<char> = c.modes.chars().filter(|m| "spik".contains(*m)).collect();
        let server_views = |v: ChannelSettingsServerViews| match v {
            ChannelSettingsServerViews::Unknown => ChannelSettingsServerViews::Auto,
            v => v,
        };
        Self {
            channel: c.kind == ConversationKind::Channel && c.party.is_none(),
            joined: c.joined,
            hidden: hidden.into_iter().collect(),
            in_server_views: c.in_server_views,
            settings: c.channel_settings.as_ref().map(|s| {
                let mut tags = s.tags.clone();
                tags.sort();
                (s.nsfw, server_views(s.server_views), tags)
            }),
        }
    }
}

/// Whether a conversation update can change what server-wide views and tag
/// filters list: its tags, participation, sensitivity, hiding modes or
/// membership changed, or its shared settings became known or are no longer
/// known. Parties, and channels whose settings stay unknown, are never in
/// server scope or a tag filter: their updates change nothing listed.
pub fn views_affected(previous: Option<&ViewClass>, next: &ViewClass) -> bool {
    if !next.channel {
        return false;
    }
    let Some((previous, before)) = previous.and_then(|p| Some((p, p.settings.as_ref()?))) else {
        return next.settings.is_some();
    };
    let Some(after) = &next.settings else {
        return true;
    };
    before != after
        || previous.hidden != next.hidden
        || previous.joined != next.joined
        || previous.in_server_views != next.in_server_views
}

/// Every conversation's [`ViewClass`], by ID.
pub fn view_classes<'a>(
    conversations: impl IntoIterator<Item = &'a Conversation>,
) -> HashMap<String, ViewClass> {
    conversations
        .into_iter()
        .map(|c| (c.id.clone(), ViewClass::of(c)))
        .collect()
}

/// Whether going from `before` to `after` changes what server-wide views or
/// tag filters list: a conversation changed as [`views_affected`] says, or
/// a channel with known settings is gone (its content and tags leave every
/// view).
pub fn views_changed(
    before: &HashMap<String, ViewClass>,
    after: &HashMap<String, ViewClass>,
) -> bool {
    after
        .iter()
        .any(|(id, next)| views_affected(before.get(id), next))
        || before
            .iter()
            .any(|(id, gone)| !after.contains_key(id) && gone.channel && gone.settings.is_some())
}

/// A channel's tags while edits are being sent. Each edit replaces the whole
/// list, so quick toggles build on the list still being sent, not on the
/// last one the server confirmed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagEdits {
    pending: Option<Vec<String>>,
    in_flight: usize,
}

fn same_tags(a: &[String], b: &[String]) -> bool {
    let (mut a, mut b) = (a.to_vec(), b.to_vec());
    a.sort();
    b.sort();
    a == b
}

impl TagEdits {
    /// The tags to show: those being sent, else the channel's.
    pub fn current(&self, shared: &[String]) -> Vec<String> {
        self.pending.clone().unwrap_or_else(|| shared.to_vec())
    }

    /// Turn `id` on or off; returns the whole sorted list to send.
    pub fn toggle(&mut self, shared: &[String], id: &str) -> Vec<String> {
        let mut next = self.current(shared);
        if next.iter().any(|t| t == id) {
            next.retain(|t| t != id);
        } else {
            next.push(id.to_string());
        }
        next.sort();
        self.pending = Some(next.clone());
        self.in_flight += 1;
        next
    }

    /// An edit that sent `sent` finished; `shared` is the channel's tags now.
    pub fn settled(&mut self, shared: &[String], sent: &[String], failed: bool) {
        self.in_flight = self.in_flight.saturating_sub(1);
        if self.in_flight == 0 && (failed || same_tags(shared, sent)) {
            self.pending = None;
        }
    }

    /// The channel's tags arrived from the server: with nothing being sent,
    /// they are what shows.
    pub fn shared_changed(&mut self) {
        if self.in_flight == 0 {
            self.pending = None;
        }
    }

    pub fn sending(&self) -> bool {
        self.in_flight > 0
    }
}

/// The tags a channel's settings offer: the server's, then any the channel
/// still has that the list no longer offers.
pub fn tag_options(list: &[ChannelTagUse], current: &[String]) -> Vec<String> {
    let mut out: Vec<String> = list.iter().map(|t| t.id.clone()).collect();
    for id in current {
        if !out.contains(id) {
            out.push(id.clone());
        }
    }
    out
}

/// What a channel's settings mean for you in server-wide views, from the
/// server's own answer (`inServerViews`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Participation {
    Included,
    /// Its operators chose Exclude.
    Excluded,
    /// Hidden (secret, private, invite-only, keyed) or its modes are not
    /// confirmed yet: the client can't tell which.
    Hidden,
}

/// `None` while the channel's shared settings are unknown.
pub fn participation(c: &Conversation) -> Option<Participation> {
    let settings = c.channel_settings.as_ref()?;
    Some(if c.in_server_views {
        Participation::Included
    } else if settings.server_views == ChannelSettingsServerViews::Exclude {
        Participation::Excluded
    } else {
        Participation::Hidden
    })
}

/// The value the server knows a kind by.
pub fn kind_value(kind: LinkCardKind) -> Option<&'static str> {
    Some(match kind {
        LinkCardKind::Link => "link",
        LinkCardKind::Image => "image",
        LinkCardKind::Gif => "gif",
        LinkCardKind::Video => "video",
        LinkCardKind::Audio => "audio",
        LinkCardKind::Youtube => "youtube",
        LinkCardKind::Unknown => return None,
    })
}

/// A kind from what is typed after `type:`: the server's value or the
/// plural the filters show (`images`, `pages`).
pub fn parse_kind(typed: &str) -> Option<LinkCardKind> {
    let typed = typed.trim().to_lowercase();
    KINDS.into_iter().find(|k| {
        let value = kind_value(*k).unwrap_or_default();
        typed == value
            || typed == format!("{value}s")
            || (*k == LinkCardKind::Link && (typed == "page" || typed == "pages"))
    })
}

/// Why a typed host cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostError;

/// `example.com` from what was typed as a host: a name, an IP address or a
/// whole `https://` link. Empty input keeps every host.
pub fn host_filter(raw: &str) -> Result<String, HostError> {
    let mut host = raw.trim().to_string();
    if host.is_empty() {
        return Ok(host);
    }
    let lower = host.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        host = url::Url::parse(&host)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .ok_or(HostError)?;
    }
    if let Some(inner) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        host = inner.to_string();
    }
    if let Some(trimmed) = host.strip_suffix('.') {
        host = trimmed.to_string();
    }
    if host.is_empty() || host.len() > 253 {
        return Err(HostError);
    }
    if host.contains(':') {
        let shaped = host
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() || ch == ':' || ch == '.');
        return if shaped && host.parse::<std::net::Ipv6Addr>().is_ok() {
            Ok(host.to_lowercase())
        } else {
            Err(HostError)
        };
    }
    let label_ok = |label: &str| {
        let chars: Vec<char> = label.chars().collect();
        let inner =
            |ch: char| ch.is_alphanumeric() || ch == '-' || (!ch.is_ascii() && !ch.is_whitespace());
        !chars.is_empty()
            && chars.len() <= 63
            && chars[0].is_alphanumeric()
            && chars.iter().all(|ch| inner(*ch))
            && chars.last().is_some_and(|ch| *ch != '-')
    };
    if !host.split('.').all(label_ok) || url::Url::parse(&format!("http://{host}/")).is_err() {
        return Err(HostError);
    }
    Ok(host.to_lowercase())
}

/// Why typed days cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateError {
    /// Not a day written as `2026-11-08`.
    Format,
    /// The last day is before the first.
    Order,
}

/// The times from the start of day `from` to the end of day `to` (both
/// included) in the local time zone; either may be empty.
pub fn date_range(from: &str, to: &str) -> Result<(Option<String>, Option<String>), DateError> {
    date_range_in(from, to, &chrono::Local)
}

/// [`date_range`] in the time zone `tz`.
pub fn date_range_in<Tz: TimeZone>(
    from: &str,
    to: &str,
    tz: &Tz,
) -> Result<(Option<String>, Option<String>), DateError> {
    let day =
        |text: &str, offset: i64| -> Result<Option<chrono::DateTime<chrono::Utc>>, DateError> {
            let text = text.trim();
            if text.is_empty() {
                return Ok(None);
            }
            let shaped = text.len() == 10
                && text.char_indices().all(|(i, ch)| {
                    if i == 4 || i == 7 {
                        ch == '-'
                    } else {
                        ch.is_ascii_digit()
                    }
                });
            let date = shaped
                .then(|| NaiveDate::parse_from_str(text, "%Y-%m-%d").ok())
                .flatten()
                .and_then(|d| d.checked_add_signed(chrono::Duration::days(offset)))
                .ok_or(DateError::Format)?;
            let midnight = date.and_hms_opt(0, 0, 0).ok_or(DateError::Format)?;
            let local = tz
                .from_local_datetime(&midnight)
                .earliest()
                .ok_or(DateError::Format)?;
            Ok(Some(local.with_timezone(&chrono::Utc)))
        };
    let start = day(from, 0)?;
    let end = day(to, 1)?;
    if let (Some(start), Some(end)) = (start, end)
        && end <= start
    {
        return Err(DateError::Order);
    }
    let text = |t: chrono::DateTime<chrono::Utc>| t.to_rfc3339_opts(SecondsFormat::Millis, true);
    Ok((start.map(text), end.map(text)))
}

/// Whether a list ending at `until` can still gain posts.
pub fn range_open(until: Option<&str>, now_ms: i64) -> bool {
    until.is_none_or(|until| {
        chrono::DateTime::parse_from_rfc3339(until).map_or(true, |t| t.timestamp_millis() > now_ms)
    })
}

/// `example.com/page?x=1`: the link without its scheme and `www.`, for a
/// card whose page has no title.
pub fn link_title(url: &str) -> String {
    let Ok(parsed) = url::Url::parse(url) else {
        return url.to_string();
    };
    let Some(host) = parsed.host_str() else {
        return url.to_string();
    };
    let path = if parsed.path() == "/" {
        String::new()
    } else {
        percent_decode(parsed.path())
    };
    let query = parsed.query().map(|q| format!("?{q}")).unwrap_or_default();
    format!("{}{path}{query}", host.strip_prefix("www.").unwrap_or(host))
}

fn percent_decode(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escaped = (bytes[i] == b'%')
            .then(|| bytes.get(i + 1..i + 3))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        if let Some(byte) = escaped {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| path.to_string())
}

/// Only `http(s)` links are opened from a card.
pub fn openable(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://"))
        && url.len() > "https://".len()
        && !url.chars().any(char::is_whitespace)
}

/// What a post said besides its links, for the line under a card's title.
pub fn remark(excerpt: &str) -> String {
    let words: Vec<&str> = excerpt
        .split_whitespace()
        .filter(|w| {
            let lower = w.to_ascii_lowercase();
            !(lower.starts_with("http://") || lower.starts_with("https://"))
        })
        .collect();
    words
        .join(" ")
        .trim_end_matches(|ch: char| ch.is_whitespace() || matches!(ch, ':' | '–' | '—' | '-'))
        .trim()
        .to_string()
}

/// Add an older page's cards to those listed, leaving out any already
/// listed (a link reposted while paging moves to the top).
pub fn merge(items: &mut Vec<LinkCard>, page: Vec<LinkCard>) {
    for card in page {
        if !items.iter().any(|c| c.identity == card.identity) {
            items.push(card);
        }
    }
}

/// Why a source's media is covered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cover {
    /// Its channel is marked as sensitive.
    Nsfw,
    /// Its channel's classification is not known.
    Unknown,
}

/// Whether a source's media is covered until shown: `allowed` when your
/// settings show sensitive media on its network.
pub fn cover(source: &LinkSource, allowed: bool) -> Option<Cover> {
    if allowed {
        None
    } else if !source.nsfw_known {
        Some(Cover::Unknown)
    } else if source.nsfw {
        Some(Cover::Nsfw)
    } else {
        None
    }
}

/// Whether a whole catalog card (Links, News) hides behind a notice, after
/// the web's `useLinkCardSensitivity`: [`Cover::Nsfw`] when one of its
/// sources is in a channel marked NSFW, [`Cover::Unknown`] while one is not
/// classified yet (or the card has no source). `current` is the source
/// channel's NSFW mark as the workspace knows it now, which wins over the
/// catalog's; `allowed` says your settings show sensitive content on a
/// network, which lifts both for its sources.
pub fn card_cover(
    card: &LinkCard,
    current: impl Fn(&LinkSource) -> Option<bool>,
    allowed: impl Fn(&str) -> bool,
) -> Option<Cover> {
    if card.sources.is_empty() {
        return Some(Cover::Unknown);
    }
    let mut unknown = false;
    for source in &card.sources {
        let classification = current(source).or_else(|| source.nsfw_known.then_some(source.nsfw));
        if allowed(&source.network_id) || classification == Some(false) {
            continue;
        }
        if classification == Some(true) {
            return Some(Cover::Nsfw);
        }
        unknown = true;
    }
    unknown.then_some(Cover::Unknown)
}

/// What a card's reveal is kept under: the card, its sources and why it is
/// hidden, so a new reason to hide it hides it again.
pub fn reveal_key(card: &LinkCard, why: Cover) -> String {
    let mut key = format!("{}\n{}\n{why:?}", card.identity, card.url);
    for s in &card.sources {
        key.push_str(&format!(
            "\n{}/{}/{}",
            s.network_id, s.conversation_id, s.message_id
        ));
    }
    key
}

/// A filter typed into the links filter box as `key:value`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    /// `in:#general`: a channel by name.
    In(String),
    /// `network:libera`: a network by name.
    Network(String),
    /// `type:images`.
    Type(String),
    /// `host:example.com` (or `site:`).
    Host(String),
    /// `since:2026-11-08`.
    Since(String),
    /// `until:2026-11-08`.
    Until(String),
    /// `channel-tag:news`: a channel tag by ID or name.
    ChannelTag(String),
}

/// The keys the filter box knows, as typed before the colon.
pub const TOKEN_KEYS: [&str; 7] = [
    "in",
    "channel-tag",
    "network",
    "type",
    "host",
    "since",
    "until",
];

fn token(word: &str) -> Option<Token> {
    let (key, value) = word.split_once(':')?;
    if value.is_empty() {
        return None;
    }
    let value = value.to_string();
    Some(match key.to_ascii_lowercase().as_str() {
        "in" => Token::In(value),
        "network" => Token::Network(value),
        "type" => Token::Type(value),
        "host" | "site" => Token::Host(value),
        "since" => Token::Since(value),
        "until" => Token::Until(value),
        "channel-tag" => Token::ChannelTag(value),
        _ => return None,
    })
}

/// What is typed in the filter box: the finished `key:value` tokens, each
/// followed by a space, and the text to search for. A token still being
/// written at the end (`type:im`) is in neither, so the list does not jump
/// while it is typed. `rest` is the box's text without the finished tokens.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Typed {
    pub tokens: Vec<Token>,
    pub text: String,
    pub rest: String,
}

pub fn parse_typed(input: &str) -> Typed {
    let finished = input.is_empty() || input.ends_with(char::is_whitespace);
    let words: Vec<&str> = input.split_whitespace().collect();
    let pending = !finished && words.last().is_some_and(|w| is_key(w));
    let done = if pending {
        &words[..words.len() - 1]
    } else {
        &words[..]
    };
    let mut typed = Typed::default();
    let mut kept: Vec<&str> = Vec::new();
    for word in done {
        match token(word) {
            Some(t) => typed.tokens.push(t),
            None => kept.push(word),
        }
    }
    typed.text = kept.join(" ");
    if pending {
        kept.extend(words.last());
    }
    typed.rest = kept.join(" ");
    if finished && !typed.rest.is_empty() {
        typed.rest.push(' ');
    }
    typed
}

/// Whether `word` starts with a key the filter box knows.
fn is_key(word: &str) -> bool {
    word.split_once(':').is_some_and(|(key, _)| {
        let key = key.to_ascii_lowercase();
        TOKEN_KEYS.contains(&key.as_str()) || key == "site"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn news_asks_for_the_news_tag_server_wide_or_in_chosen_channels() {
        let server = LinkFilter::news(Vec::new(), false);
        assert_eq!(
            server.query(None, 30),
            vec![
                ("scope", "server".to_string()),
                ("sensitive", "exclude".to_string()),
                ("channelTag", "news".to_string()),
                ("kind", "link".to_string()),
                ("kind", "video".to_string()),
                ("kind", "audio".to_string()),
                ("kind", "youtube".to_string()),
                ("limit", "30".to_string()),
            ],
            "pages, videos, audio and YouTube from server-wide news channels without NSFW"
        );
        assert!(
            LinkFilter::news(Vec::new(), true)
                .query(None, 30)
                .contains(&("sensitive", "include".to_string()))
        );
        // A channel's own News: no scope or sensitivity, still the tag, so a
        // channel that loses it lists nothing.
        let own = LinkFilter::news(vec!["c1".into()], true);
        assert!(!own.include_nsfw);
        assert_eq!(
            own.query(None, 30),
            vec![
                ("conversation", "c1".to_string()),
                ("channelTag", "news".to_string()),
                ("kind", "link".to_string()),
                ("kind", "video".to_string()),
                ("kind", "audio".to_string()),
                ("kind", "youtube".to_string()),
                ("limit", "30".to_string()),
            ]
        );
    }

    #[test]
    fn news_channels_come_from_the_news_tag() {
        let tag = |id: &str, ids: &[&str]| ChannelTagUse {
            id: id.into(),
            built_in: true,
            conversation_ids: ids.iter().map(|s| s.to_string()).collect(),
            name: None,
        };
        let list = vec![tag("gallery", &["c2"]), tag("news", &["c1", "c3"])];
        assert_eq!(
            news_channels(&list),
            Some(&["c1".to_string(), "c3".to_string()][..])
        );
        assert_eq!(news_channels(&[tag("gallery", &["c2"])]), None);
        assert_eq!(news_channels(&[tag("news", &[])]), Some(&[][..]));
    }

    #[test]
    fn the_query_repeats_channels_and_kinds() {
        let filter = LinkFilter {
            conversations: vec!["c1".into(), "c2".into()],
            network: "n1".into(),
            kinds: vec![LinkCardKind::Image, LinkCardKind::Gif],
            q: "cats".into(),
            host: "example.com".into(),
            since: Some("2026-11-08T00:00:00.000Z".into()),
            until: None,
            channel_tags: vec!["news".into()],
            include_nsfw: true,
        };
        let q = filter.query(Some("next"), 30);
        assert_eq!(
            q,
            vec![
                ("conversation", "c1".to_string()),
                ("conversation", "c2".to_string()),
                ("channelTag", "news".to_string()),
                ("kind", "image".to_string()),
                ("kind", "gif".to_string()),
                ("q", "cats".to_string()),
                ("host", "example.com".to_string()),
                ("since", "2026-11-08T00:00:00.000Z".to_string()),
                ("cursor", "next".to_string()),
                ("limit", "30".to_string()),
            ],
            "a network is left out when channels are chosen, and so is server scope"
        );
        let all = LinkFilter {
            network: "n1".into(),
            ..Default::default()
        };
        assert!(all.query(None, 30).contains(&("network", "n1".to_string())));
        assert!(all.narrowed());
        assert!(
            LinkFilter {
                channel_tags: vec!["news".into()],
                ..Default::default()
            }
            .narrowed()
        );
        assert!(LinkFilter::pictures("c1").narrowed());
        assert!(!LinkFilter::default().narrowed());
    }

    #[test]
    fn kinds_parse_from_values_and_plurals() {
        assert_eq!(parse_kind("images"), Some(LinkCardKind::Image));
        assert_eq!(parse_kind("GIF"), Some(LinkCardKind::Gif));
        assert_eq!(parse_kind("pages"), Some(LinkCardKind::Link));
        assert_eq!(parse_kind("youtube"), Some(LinkCardKind::Youtube));
        assert_eq!(parse_kind("pictures"), None);
    }

    #[test]
    fn hosts_are_checked_like_the_web_client() {
        assert_eq!(host_filter(""), Ok(String::new()));
        assert_eq!(host_filter(" Example.COM "), Ok("example.com".into()));
        assert_eq!(
            host_filter("https://www.example.com/a?b"),
            Ok("www.example.com".into())
        );
        assert_eq!(host_filter("example.com."), Ok("example.com".into()));
        assert_eq!(host_filter("[::1]"), Ok("::1".into()));
        assert_eq!(host_filter("bücher.de"), Ok("bücher.de".into()));
        assert_eq!(host_filter("exa mple.com"), Err(HostError));
        assert_eq!(host_filter("-bad.com"), Err(HostError));
        assert_eq!(host_filter("bad-.com"), Err(HostError));
        assert_eq!(host_filter("a..b"), Err(HostError));
        assert_eq!(host_filter("zz::zz"), Err(HostError));
        assert_eq!(host_filter(&"a".repeat(254)), Err(HostError));
    }

    #[test]
    fn days_become_a_range_including_both() {
        let utc = chrono::Utc;
        assert_eq!(date_range_in("", "", &utc), Ok((None, None)));
        assert_eq!(
            date_range_in("2026-11-08", "2026-11-08", &utc),
            Ok((
                Some("2026-11-08T00:00:00.000Z".into()),
                Some("2026-11-09T00:00:00.000Z".into())
            ))
        );
        let plus_two = chrono::FixedOffset::east_opt(2 * 3600).unwrap();
        assert_eq!(
            date_range_in("2026-11-08", "", &plus_two),
            Ok((Some("2026-11-07T22:00:00.000Z".into()), None))
        );
        assert_eq!(date_range_in("8.11.2026", "", &utc), Err(DateError::Format));
        assert_eq!(
            date_range_in("2026-02-31", "", &utc),
            Err(DateError::Format)
        );
        assert_eq!(
            date_range_in("2026-11-09", "2026-11-08", &utc),
            Err(DateError::Order)
        );
    }

    #[test]
    fn a_range_that_ended_gains_no_posts() {
        assert!(range_open(None, 0));
        assert!(range_open(Some("2026-11-09T00:00:00.000Z"), 0));
        assert!(!range_open(Some("2026-11-09T00:00:00.000Z"), i64::MAX));
    }

    #[test]
    fn titles_drop_the_scheme_and_www() {
        assert_eq!(link_title("https://www.example.com/"), "example.com");
        assert_eq!(
            link_title("https://example.com/a%20b?x=1"),
            "example.com/a b?x=1"
        );
        assert_eq!(link_title("not a link"), "not a link");
    }

    #[test]
    fn only_web_links_open() {
        assert!(openable("https://example.com/x"));
        assert!(openable("HTTP://example.com"));
        assert!(!openable("javascript:alert(1)"));
        assert!(!openable("https://"));
        assert!(!openable("https://a b"));
    }

    #[test]
    fn remarks_leave_out_the_links() {
        assert_eq!(
            remark("look at this: https://example.com/x"),
            "look at this"
        );
        assert_eq!(remark("https://example.com"), "");
        assert_eq!(remark("a https://x.y b"), "a b");
    }

    #[test]
    fn older_pages_skip_cards_already_listed() {
        let card = |id: &str| LinkCard {
            identity: id.into(),
            ..Default::default()
        };
        let mut items = vec![card("a"), card("b")];
        merge(&mut items, vec![card("b"), card("c")]);
        let ids: Vec<_> = items.iter().map(|c| c.identity.as_str()).collect();
        assert_eq!(ids, ["a", "b", "c"]);
    }

    #[test]
    fn sensitive_sources_are_covered_unless_allowed() {
        let source = |known: bool, nsfw: bool| LinkSource {
            nsfw_known: known,
            nsfw,
            ..Default::default()
        };
        assert_eq!(cover(&source(true, false), false), None);
        assert_eq!(cover(&source(true, true), false), Some(Cover::Nsfw));
        assert_eq!(cover(&source(false, false), false), Some(Cover::Unknown));
        assert_eq!(cover(&source(true, true), true), None);
    }

    #[test]
    fn a_card_hides_when_any_source_is_sensitive_or_unclassified() {
        let source = |network: &str, conversation: &str, known: bool, nsfw: bool| LinkSource {
            network_id: network.into(),
            conversation_id: conversation.into(),
            nsfw_known: known,
            nsfw,
            ..Default::default()
        };
        let card = |sources: Vec<LinkSource>| LinkCard {
            sources,
            ..Default::default()
        };
        let none = |_: &LinkSource| None;
        let never = |_: &str| false;
        assert_eq!(
            card_cover(&card(vec![source("n1", "c1", true, false)]), none, never),
            None
        );
        // The second source is in an NSFW channel: the whole card hides.
        let mixed = card(vec![
            source("n1", "c1", true, false),
            source("n1", "c2", true, true),
        ]);
        assert_eq!(card_cover(&mixed, none, never), Some(Cover::Nsfw));
        // NSFW wins over not yet classified, wherever it is.
        let both = card(vec![
            source("n1", "c3", false, false),
            source("n1", "c2", true, true),
        ]);
        assert_eq!(card_cover(&both, none, never), Some(Cover::Nsfw));
        assert_eq!(
            card_cover(&card(vec![source("n1", "c3", false, false)]), none, never),
            Some(Cover::Unknown)
        );
        assert_eq!(
            card_cover(&card(Vec::new()), none, never),
            Some(Cover::Unknown)
        );
        // The workspace's current mark wins over the catalog's.
        let now_safe = |s: &LinkSource| (s.conversation_id == "c2").then_some(false);
        assert_eq!(card_cover(&mixed, now_safe, never), None);
        let now_nsfw = |s: &LinkSource| (s.conversation_id == "c1").then_some(true);
        assert_eq!(
            card_cover(
                &card(vec![source("n1", "c1", true, false)]),
                now_nsfw,
                never
            ),
            Some(Cover::Nsfw)
        );
        // Your setting for the network lifts it; another network's does not.
        assert_eq!(card_cover(&both, none, |n| n == "n1"), None);
        assert_eq!(card_cover(&both, none, |n| n == "n2"), Some(Cover::Nsfw));
        // A new reason to hide keeps a new reveal.
        assert_ne!(
            reveal_key(&mixed, Cover::Nsfw),
            reveal_key(&mixed, Cover::Unknown)
        );
    }

    #[test]
    fn typed_tokens_are_taken_once_finished() {
        let t = parse_typed("cats in:#general type:images ");
        assert_eq!(
            t.tokens,
            vec![Token::In("#general".into()), Token::Type("images".into())]
        );
        assert_eq!(t.text, "cats");
        assert_eq!(t.rest, "cats ");

        let t = parse_typed("cats type:im");
        assert!(t.tokens.is_empty(), "a token being written is not taken");
        assert_eq!(t.text, "cats", "nor searched for");
        assert_eq!(t.rest, "cats type:im");

        let t = parse_typed("host:example.com dogs");
        assert_eq!(t.tokens, vec![Token::Host("example.com".into())]);
        assert_eq!(t.text, "dogs");

        let t = parse_typed("ratio 16:9 ");
        assert!(t.tokens.is_empty(), "unknown keys are text");
        assert_eq!(t.text, "ratio 16:9");
    }

    #[test]
    fn without_channels_the_list_is_the_server_wide_view() {
        let pairs = |f: &LinkFilter| f.query(None, 30);
        let server = LinkFilter::default();
        assert!(server.server_wide());
        let q = pairs(&server);
        assert!(q.contains(&("scope", "server".to_string())));
        assert!(
            q.contains(&("sensitive", "exclude".to_string())),
            "NSFW stays out by default"
        );
        let nsfw = LinkFilter {
            include_nsfw: true,
            ..Default::default()
        };
        assert!(pairs(&nsfw).contains(&("sensitive", "include".to_string())));
        let own = LinkFilter {
            conversations: vec!["c1".into()],
            channel_tags: vec!["news".into()],
            include_nsfw: true,
            ..Default::default()
        };
        let q = pairs(&own);
        assert!(!own.server_wide());
        assert!(
            !q.iter().any(|(k, _)| *k == "scope" || *k == "sensitive"),
            "a channel's own view lists everything you hold in it: {q:?}"
        );
        assert!(q.contains(&("channelTag", "news".to_string())));
        assert!(
            LinkFilter::pictures("c1")
                .query(None, 30)
                .iter()
                .all(|(k, _)| *k != "scope")
        );
    }

    #[test]
    fn the_gallery_lists_pictures_of_gallery_channels_or_of_the_chosen_ones() {
        let pairs = |f: &LinkFilter| f.query(None, 30);
        let server = pairs(&LinkFilter::gallery(Vec::new(), false));
        for want in [
            ("scope", "server"),
            ("sensitive", "exclude"),
            ("channelTag", "gallery"),
            ("kind", "image"),
            ("kind", "gif"),
        ] {
            assert!(
                server.contains(&(want.0, want.1.to_string())),
                "{want:?} in {server:?}"
            );
        }
        assert!(
            pairs(&LinkFilter::gallery(Vec::new(), true))
                .contains(&("sensitive", "include".to_string()))
        );
        let chosen = LinkFilter::gallery(vec!["c1".into(), "c2".into()], true);
        assert!(
            !chosen.include_nsfw,
            "Include NSFW is the server-wide switch"
        );
        let q = pairs(&chosen);
        assert!(
            !q.iter()
                .any(|(k, _)| matches!(*k, "scope" | "sensitive" | "channelTag")),
            "chosen channels are their own view: {q:?}"
        );
        assert_eq!(
            q.iter()
                .filter(|(k, _)| *k == "conversation")
                .map(|(_, v)| v.as_str())
                .collect::<Vec<_>>(),
            ["c1", "c2"]
        );
        assert!(q.contains(&("kind", "gif".to_string())));
    }

    #[test]
    fn channel_tag_ids_follow_the_backend() {
        for ok in ["news", "gallery", "a", "0-x", &"a".repeat(24)] {
            assert!(valid_channel_tag(ok), "{ok}");
        }
        for bad in [
            "",
            "News",
            "-a",
            "a_b",
            "nsfw",
            "sfw",
            "all",
            "none",
            "nsfw-art",
            &"a".repeat(25),
        ] {
            assert!(!valid_channel_tag(bad), "{bad}");
        }
        let ids = channel_tag_ids(&[
            "news", "news", "nsfw", "Bad", "a", "b", "c", "d", "e", "f", "g", "h",
        ]);
        assert_eq!(ids, ["news", "a", "b", "c", "d", "e", "f", "g"]);
    }

    #[test]
    fn views_store_their_tags_and_nsfw_switch_beside_the_others() {
        assert_eq!(stored_view(None, LINKS_VIEW), StoredView::default());
        let mut prefs = ClientPreferences::default();
        let mut views = BTreeMap::new();
        views.insert(
            "gallery".to_string(),
            ContentView {
                channel_tags: Some(vec!["gallery".into(), "nsfw".into()]),
                include_nsfw: Some(true),
            },
        );
        views.insert("bad name!".to_string(), ContentView::default());
        prefs.content_views = Some(views);
        store_view(
            &mut prefs,
            LINKS_VIEW,
            &StoredView {
                channel_tags: vec!["news".into(), "news".into(), "all".into()],
                include_nsfw: true,
            },
        );
        assert_eq!(
            stored_view(Some(&prefs), LINKS_VIEW),
            StoredView {
                channel_tags: vec!["news".into()],
                include_nsfw: true,
            },
            "reserved and repeated tags are dropped"
        );
        assert_eq!(
            stored_view(Some(&prefs), "gallery"),
            StoredView {
                channel_tags: vec!["gallery".into()],
                include_nsfw: true,
            },
            "another view keeps its filters"
        );
        let names: Vec<_> = prefs
            .content_views
            .as_ref()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        assert_eq!(
            names,
            ["gallery", "links"],
            "a malformed view name is dropped"
        );
        store_view(&mut prefs, "news", &StoredView::default());
        assert_eq!(
            stored_view(Some(&prefs), "news"),
            StoredView::default(),
            "a view stored with NSFW left out reads so"
        );
    }

    #[test]
    fn the_view_being_stored_stays_when_there_are_too_many() {
        let mut prefs = ClientPreferences {
            content_views: Some(
                (0..MAX_VIEWS)
                    .map(|n| (format!("view{n:02}"), ContentView::default()))
                    .collect(),
            ),
            ..Default::default()
        };
        store_view(&mut prefs, "aaa", &StoredView::default());
        let views = prefs.content_views.as_ref().unwrap();
        assert_eq!(views.len(), MAX_VIEWS);
        assert!(views.contains_key("aaa"), "the view being stored stays");
        let last = format!("view{:02}", MAX_VIEWS - 1);
        assert!(!views.contains_key(&last), "the last name made room");
        // Storing a view that comes last by name keeps it, too.
        store_view(&mut prefs, "zzz", &StoredView::default());
        let views = prefs.content_views.as_ref().unwrap();
        assert_eq!(views.len(), MAX_VIEWS);
        assert!(views.contains_key("zzz") && views.contains_key("aaa"));
    }

    fn tag(id: &str, channels: &[&str]) -> ChannelTagUse {
        ChannelTagUse {
            id: id.into(),
            built_in: true,
            conversation_ids: channels.iter().map(|c| c.to_string()).collect(),
            name: None,
        }
    }

    #[test]
    fn tag_filters_follow_the_servers_list() {
        let list = vec![tag("news", &["c1", "c2"]), tag("gallery", &[])];
        let chosen = vec!["news".to_string(), "gone".to_string()];
        assert_eq!(
            active_tags(&chosen, Some(&list)),
            ["news"],
            "a tag the server no longer offers is dropped"
        );
        assert_eq!(
            active_tags(&chosen, None),
            chosen,
            "until the list is read, the server checks the chosen tags"
        );
        assert_eq!(channels_with(&list, &["news".into()]).len(), 2);
        assert!(no_tagged_channel(Some(&list), &["gallery".into()]));
        assert!(!no_tagged_channel(Some(&list), &["news".into()]));
        assert!(!no_tagged_channel(None, &["gallery".into()]));
        assert!(!no_tagged_channel(Some(&list), &[]));
        assert!(tags_offered(&list));
        assert!(!tags_offered(&[tag("gallery", &[])]));
        let offered: Vec<_> = tag_suggestions(&list, &[])
            .iter()
            .map(|t| t.id.clone())
            .collect();
        assert_eq!(offered, ["news"], "only tags some of your channels have");
        assert!(tag_suggestions(&list, &["news".into()]).is_empty());
        let full: Vec<String> = (0..MAX_CHANNEL_TAGS).map(|i| format!("t{i}")).collect();
        assert!(tag_suggestions(&list, &full).is_empty());
        assert_eq!(
            tag_options(&list, &["old".into(), "news".into()]),
            ["news", "gallery", "old"]
        );
    }

    fn channel(id: &str) -> Conversation {
        Conversation {
            id: id.into(),
            kind: ConversationKind::Channel,
            joined: true,
            modes: "nt".into(),
            in_server_views: true,
            channel_settings: Some(c::ChannelSettings {
                tags: vec!["news".into(), "gallery".into()],
                server_views: ChannelSettingsServerViews::Auto,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn only_classification_changes_reload_views() {
        let before = channel("c1");
        let affected = |change: &dyn Fn(&mut Conversation)| {
            let mut next = before.clone();
            change(&mut next);
            views_affected(Some(&ViewClass::of(&before)), &ViewClass::of(&next))
        };
        assert!(!affected(&|_| {}));
        assert!(
            !affected(&|c| c.unread_count = 4),
            "activity is not classification"
        );
        assert!(!affected(&|c| c.topic = "new".into()));
        assert!(
            !affected(&|c| c.modes = "ntm".into()),
            "a mode that doesn't hide"
        );
        assert!(
            !affected(&|c| c.channel_settings.as_mut().unwrap().tags.reverse()),
            "tags compare by value, not order"
        );
        assert!(affected(&|c| {
            c.channel_settings.as_mut().unwrap().tags.pop();
        }));
        assert!(affected(
            &|c| c.channel_settings.as_mut().unwrap().nsfw = true
        ));
        assert!(affected(&|c| {
            c.channel_settings.as_mut().unwrap().server_views = ChannelSettingsServerViews::Exclude
        }));
        for hiding in ["nts", "ntp", "nti", "ntk"] {
            assert!(affected(&|c| c.modes = hiding.into()), "{hiding}");
        }
        assert!(affected(&|c| c.joined = false));
        assert!(affected(&|c| c.in_server_views = false));
        assert!(
            affected(&|c| c.channel_settings = None),
            "settings no longer known"
        );

        let mut party = before.clone();
        party.party = Some(Default::default());
        let mut party_next = party.clone();
        party_next.channel_settings.as_mut().unwrap().nsfw = true;
        assert!(
            !views_affected(Some(&ViewClass::of(&party)), &ViewClass::of(&party_next)),
            "a party is never in a server-wide view"
        );
        let mut unknown = before.clone();
        unknown.channel_settings = None;
        let mut unknown_next = unknown.clone();
        unknown_next.joined = false;
        assert!(
            !views_affected(
                Some(&ViewClass::of(&unknown)),
                &ViewClass::of(&unknown_next)
            ),
            "a channel whose settings stay unknown lists nothing"
        );
        assert!(
            views_affected(Some(&ViewClass::of(&unknown)), &ViewClass::of(&before)),
            "settings became known"
        );
        assert!(
            views_affected(None, &ViewClass::of(&before)),
            "a new channel"
        );
    }

    #[test]
    fn a_classified_channel_leaving_changes_the_views() {
        let tagged = channel("c1");
        let mut bare = channel("c2");
        bare.channel_settings = None;
        let both = view_classes([&tagged, &bare]);
        assert!(!views_changed(&both, &both.clone()));
        assert!(views_changed(&both, &view_classes([&bare])));
        assert!(
            !views_changed(&both, &view_classes([&tagged])),
            "a channel without settings was never listed"
        );
    }

    #[test]
    fn quick_tag_toggles_keep_every_edit() {
        let mut edits = TagEdits::default();
        let shared: Vec<String> = vec![];
        let first = edits.toggle(&shared, "news");
        assert_eq!(first, ["news"]);
        // The server has not confirmed yet: the next toggle builds on "news".
        let second = edits.toggle(&shared, "gallery");
        assert_eq!(second, ["gallery", "news"]);
        assert_eq!(edits.current(&shared), second);
        edits.shared_changed();
        assert_eq!(edits.current(&shared), second, "edits are still in flight");
        // The first answer arrives, the channel has only "news" so far.
        edits.settled(&["news".into()], &first, false);
        assert_eq!(edits.current(&["news".into()]), second);
        edits.settled(&second, &second, false);
        assert!(!edits.sending());
        assert_eq!(
            edits.current(&["news".into()]),
            ["news"],
            "the server's tags show again"
        );

        let mut failed = TagEdits::default();
        let sent = failed.toggle(&shared, "news");
        failed.settled(&shared, &sent, true);
        assert!(
            failed.current(&shared).is_empty(),
            "a failed edit shows the channel's tags"
        );
        let mut untoggle = TagEdits::default();
        assert!(untoggle.toggle(&["news".into()], "news").is_empty());

        // Every edit is answered but the channel's tags have not arrived
        // yet: the sent list stays until they do.
        let mut waiting = TagEdits::default();
        let first = waiting.toggle(&shared, "news");
        let second = waiting.toggle(&shared, "gallery");
        waiting.settled(&shared, &first, false);
        waiting.settled(&shared, &second, false);
        assert_eq!(
            waiting.current(&shared),
            ["gallery", "news"],
            "kept until the server's tags arrive"
        );
        waiting.shared_changed();
        assert!(waiting.current(&shared).is_empty());
    }

    #[test]
    fn participation_reads_the_servers_answer() {
        let mut c = channel("c1");
        assert_eq!(participation(&c), Some(Participation::Included));
        c.in_server_views = false;
        assert_eq!(participation(&c), Some(Participation::Hidden));
        c.channel_settings.as_mut().unwrap().server_views = ChannelSettingsServerViews::Exclude;
        assert_eq!(participation(&c), Some(Participation::Excluded));
        c.channel_settings = None;
        assert_eq!(participation(&c), None);
    }
}
