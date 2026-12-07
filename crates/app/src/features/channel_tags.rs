//! The server's channel tags (`GET /api/v1/channel-tags`), shared by the
//! links view, News, search, channel settings, the channel guide and the welcome
//! list, after `useChannelTags.ts` and
//! `viewsChanged` in the web client.
//!
//! One [`ChannelTags`] per signed-in client keeps the tag list and watches
//! the conversations: when an update changes what server-wide views or tag
//! filters list (a channel's tags, participation, NSFW mark, hiding modes or
//! membership; see [`catalog::views_changed`]), it bumps its `generation`
//! and reads the list again. Views observe it and ask the server again on a
//! new generation; other updates (unread counts, topics, parties) change
//! nothing, so they reload nothing.

use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gpui_kit::*;
use ircord_client::Client;
use ircord_client::api::links::{self as catalog, ViewClass};
use ircord_client::contract::ChannelTagUse;
use ircord_client::store::Connection;

use crate::session::{Session, SessionEvent};

/// A channel tag's name: built-in tags are translated, others show their ID.
pub(crate) fn name(id: &str) -> String {
    match id {
        "news" => t!("channel-tags-news").to_string(),
        "gallery" => t!("channel-tags-gallery").to_string(),
        other => other.to_string(),
    }
}

/// The tag a typed value names: its ID or its name, any case.
pub(crate) fn find<'a>(list: &'a [ChannelTagUse], typed: &str) -> Option<&'a ChannelTagUse> {
    let typed = typed.trim();
    list.iter()
        .find(|t| t.id.eq_ignore_ascii_case(typed) || name(&t.id).eq_ignore_ascii_case(typed))
}

pub(crate) struct ChannelTags {
    client: Weak<Client>,
    /// The server's list; `None` until read, or while it can't be.
    list: Option<Vec<ChannelTagUse>>,
    loading: bool,
    /// Whether a view needs the list, so it is read (and read again).
    wanted: bool,
    /// Counts the times what server-wide views list may have changed.
    pub generation: u64,
    classes: HashMap<String, ViewClass>,
    request: u64,
    /// When the last read failed: it is tried again on a later workspace
    /// change, at most once per [`RETRY`].
    failed: Option<Instant>,
    _subscription: Subscription,
}

/// How long a failed read of the list waits before a later workspace
/// change tries it again (a new connection tries at once).
pub const RETRY: Duration = Duration::from_secs(3);

/// One per session, so two windows signed in at once keep their own.
#[derive(Default)]
struct Shared(HashMap<EntityId, Entity<ChannelTags>>);
impl Global for Shared {}

/// The channel tags of `session`'s client, made on first use.
pub(crate) fn get(session: &Entity<Session>, cx: &mut App) -> Option<Entity<ChannelTags>> {
    let client = session.read(cx).client()?.clone();
    let key = session.entity_id();
    let found = cx
        .default_global::<Shared>()
        .0
        .get(&key)
        .cloned()
        .filter(|tags| {
            tags.read(cx)
                .client
                .upgrade()
                .is_some_and(|c| Rc::ptr_eq(&c, &client))
        });
    if let Some(tags) = found {
        return Some(tags);
    }
    let tags = cx.new(|cx| ChannelTags::new(session, &client, cx));
    // Drop the ones whose client is gone (signed out, window closed).
    let mut shared = std::mem::take(cx.default_global::<Shared>());
    shared.0.retain(|_, t| t.read(cx).client.strong_count() > 0);
    shared.0.insert(key, tags.clone());
    cx.set_global(shared);
    Some(tags)
}

impl ChannelTags {
    fn new(session: &Entity<Session>, client: &Rc<Client>, cx: &mut Context<Self>) -> Self {
        let classes = catalog::view_classes(&client.read().conversations);
        let subscription = cx.subscribe(session, |this, _, event: &SessionEvent, cx| match event {
            SessionEvent::Changed(changes) => {
                if changes.sidebar || changes.reset {
                    this.conversations_changed(cx);
                }
                // A list that could not be read is tried again.
                this.ensure(cx);
            }
            SessionEvent::Connection => {
                // A new connection tries a failed read again at once.
                this.failed = None;
                this.ensure(cx);
            }
            _ => {}
        });
        Self {
            client: Rc::downgrade(client),
            list: None,
            loading: false,
            wanted: false,
            generation: 0,
            classes,
            request: 0,
            failed: None,
            _subscription: subscription,
        }
    }

    /// The server's list, once read.
    pub fn list(&self) -> Option<&[ChannelTagUse]> {
        self.list.as_deref()
    }

    /// Whether the last read failed and no list is known: the server may not
    /// offer channel tags.
    pub fn failed(&self) -> bool {
        self.list.is_none() && !self.loading && self.failed.is_some()
    }

    /// Read the list again now, as a person asked.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.wanted = true;
        self.failed = None;
        if !self.loading {
            self.load(cx);
        }
        cx.notify();
    }

    /// The list, or none while it is read.
    pub fn tags(&self) -> &[ChannelTagUse] {
        self.list.as_deref().unwrap_or_default()
    }

    /// A view needs the list: read it unless it is read or being read.
    pub fn want(&mut self, cx: &mut Context<Self>) {
        self.wanted = true;
        self.ensure(cx);
    }

    fn ensure(&mut self, cx: &mut Context<Self>) {
        let waiting = self.failed.is_some_and(|at| at.elapsed() < RETRY);
        if self.wanted && self.list.is_none() && !self.loading && !waiting {
            self.load(cx);
        }
    }

    fn conversations_changed(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.upgrade() else {
            return;
        };
        let classes = catalog::view_classes(&client.read().conversations);
        if catalog::views_changed(&self.classes, &classes) {
            self.generation += 1;
            if self.wanted {
                self.load(cx);
            }
            cx.notify();
        }
        self.classes = classes;
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.upgrade() else {
            return;
        };
        if client.read().connection != Some(Connection::Live) {
            return;
        }
        self.request += 1;
        let request = self.request;
        self.loading = true;
        let answer = client.request(|api| async move { api.channel_tags().await });
        cx.spawn(async move |this, cx| {
            let result = answer.await;
            this.update(cx, |this, cx| {
                if this.request != request {
                    return;
                }
                this.loading = false;
                // A list that can't be read leaves the last one; the server
                // checks the chosen tags and explains one it doesn't know.
                match result {
                    Ok(Ok(list)) => {
                        this.list = Some(list.tags);
                        this.failed = None;
                    }
                    _ => this.failed = Some(Instant::now()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
