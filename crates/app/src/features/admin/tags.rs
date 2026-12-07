//! Administration → Channel tags: the tags channel operators choose for
//! their channels and server-wide views filter by. News and Gallery come
//! with IRCord and can't change; an owner adds tags of their own, renames
//! them (the ID, and so every channel's use of the tag, stays) and removes
//! them (from every channel that has one, so the removal says how many
//! first). The backend checks every rule and its reason is shown as sent.

use gpui_kit::TestSupportExt;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use ircord_client::api::ApiError;
use ircord_client::api::admin as a;
use ircord_client::contract as c;

use super::{Kind, button, client, error_text, group, hint, notice};
use crate::features::channel_tags;
use crate::session::Session;
use crate::theme::{self, Theme};

pub struct TagsPanel {
    session: Entity<Session>,
    list: Option<c::AdminChannelTags>,
    loading: bool,
    /// A change is out; the controls wait for it.
    busy: bool,
    error: Option<String>,
    notice: Option<String>,
    /// The owner tag whose removal waits to be confirmed.
    removing: Option<String>,
    new_name: Entity<InputState>,
    new_id: Entity<InputState>,
    /// The ID was typed, so the name no longer suggests one.
    id_typed: bool,
    /// A field per owner tag's name, kept for as long as the tag is on the
    /// list so focus and unsaved typing survive other rows' changes.
    names: Vec<NameField>,
    names_stale: bool,
    /// Clear the add form at the next draw (it needs the window).
    clear_form: bool,
    /// Counts the reads and changes sent: an answer to a read that a later
    /// read or a change overtook is dropped, so it can't put back an older
    /// list.
    request: u64,
    _subscriptions: Vec<Subscription>,
}

/// One owner tag's name field.
struct NameField {
    id: String,
    /// The name the server last gave the tag; the field is set again only
    /// when this changes.
    saved: String,
    input: Entity<InputState>,
    _subscription: Subscription,
}

impl TagsPanel {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let new_name =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("admin-tags-name-placeholder")));
        let new_id =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("admin-tags-id-placeholder")));
        let subscriptions = vec![
            cx.subscribe_in(
                &new_name,
                window,
                |this: &mut Self, input, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        if !this.id_typed {
                            let id = a::suggest_tag_id(input.read(cx).value().as_ref());
                            this.new_id.update(cx, |s, cx| s.set_value(id, window, cx));
                        }
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.add(cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &new_id,
                window,
                |this: &mut Self, input, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => {
                        // Typed by hand (not the suggestion): keep it.
                        let id = input.read(cx).value().to_string();
                        let name = this.new_name.read(cx).value().to_string();
                        this.id_typed = !id.is_empty() && id != a::suggest_tag_id(&name);
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.add(cx),
                    _ => {}
                },
            ),
        ];
        let mut panel = Self {
            session,
            list: None,
            loading: false,
            busy: false,
            error: None,
            notice: None,
            removing: None,
            new_name,
            new_id,
            id_typed: false,
            names: Vec::new(),
            names_stale: true,
            clear_form: false,
            request: 0,
            _subscriptions: subscriptions,
        };
        panel.load(cx);
        panel
    }

    pub fn load(&mut self, cx: &mut Context<Self>) {
        let Some(client) = client(&self.session, cx) else {
            return;
        };
        self.loading = true;
        self.request += 1;
        let request = self.request;
        let task = client.request(|api| async move { api.administration_channel_tags().await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.request != request {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(Ok(list)) => {
                        this.adopt(list);
                        this.error = None;
                    }
                    Ok(Err(e)) => {
                        super::refused(&client, &e, cx);
                        this.error = Some(error_text(&e));
                    }
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn adopt(&mut self, list: c::AdminChannelTags) {
        self.list = Some(list);
        self.names_stale = true;
    }

    /// Wait for one change; on success take the list the server answers
    /// with, say `done`, run `succeeded` and have the open views read the
    /// tags again. A refusal shows the backend's reason and changes nothing
    /// else, so what was typed stays.
    fn finish(
        &mut self,
        task: tokio::task::JoinHandle<Result<c::AdminChannelTags, ApiError>>,
        done: String,
        succeeded: impl FnOnce(&mut Self) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = client(&self.session, cx) else {
            return;
        };
        self.busy = true;
        self.error = None;
        self.notice = None;
        let session = self.session.clone();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                // The change's answer is the newest list: a read sent
                // before it may be older.
                this.request += 1;
                this.loading = false;
                match result {
                    Ok(Ok(list)) => {
                        this.adopt(list);
                        this.notice = Some(done);
                        this.removing = None;
                        succeeded(this);
                        if let Some(tags) = channel_tags::get(&session, cx) {
                            tags.update(cx, |t, cx| t.refresh(cx));
                        }
                    }
                    Ok(Err(e)) => {
                        super::refused(&client, &e, cx);
                        this.error = Some(error_text(&e));
                    }
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn add(&mut self, cx: &mut Context<Self>) {
        let name = self.new_name.read(cx).value().trim().to_string();
        let id = self.new_id.read(cx).value().trim().to_string();
        if self.busy || name.is_empty() || id.is_empty() || self.full() {
            return;
        }
        let Some(client) = client(&self.session, cx) else {
            return;
        };
        let task = {
            let (id, name) = (id.clone(), name.clone());
            client.request(move |api| async move { api.add_channel_tag(&id, &name).await })
        };
        self.finish(
            task,
            t!("admin-tags-added", name = name.as_str()),
            |this| this.clear_form = true,
            cx,
        );
    }

    fn rename(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(field) = self.names.iter().find(|f| f.id == id) else {
            return;
        };
        let name = field.input.read(cx).value().trim().to_string();
        if self.busy || name.is_empty() || Some(name.as_str()) == self.saved_name(id) {
            return;
        }
        let Some(client) = client(&self.session, cx) else {
            return;
        };
        let task = {
            let (id, name) = (id.to_string(), name.clone());
            client.request(move |api| async move { api.rename_channel_tag(&id, &name).await })
        };
        self.finish(
            task,
            t!("admin-tags-renamed", name = name.as_str()),
            |_| {},
            cx,
        );
    }

    fn remove(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(client) = client(&self.session, cx) else {
            return;
        };
        let name = self.saved_name(id).unwrap_or(id).to_string();
        let task = {
            let id = id.to_string();
            client.request(move |api| async move { api.remove_channel_tag(&id).await })
        };
        self.finish(
            task,
            t!("admin-tags-removed", name = name.as_str()),
            |_| {},
            cx,
        );
    }

    fn ask_remove(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.removing = id;
        self.notice = None;
        cx.notify();
    }

    /// The name owner tag `id` has on the server.
    fn saved_name(&self, id: &str) -> Option<&str> {
        self.list
            .as_ref()?
            .tags
            .iter()
            .find(|t| t.id == id)?
            .name
            .as_deref()
    }

    /// The list holds as many owner tags as it may.
    fn full(&self) -> bool {
        self.list
            .as_ref()
            .is_some_and(|l| a::owner_tags(l) as i64 >= l.max_owner_tags)
    }

    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.clear_form) {
            self.new_name
                .update(cx, |s, cx| s.set_value("", window, cx));
            self.new_id.update(cx, |s, cx| s.set_value("", window, cx));
            self.id_typed = false;
        }
        if !std::mem::take(&mut self.names_stale) {
            return;
        }
        let owned: Vec<(String, String)> = self
            .list
            .as_ref()
            .map(|l| {
                l.tags
                    .iter()
                    .filter(|t| !t.built_in)
                    .map(|t| (t.id.clone(), t.name.clone().unwrap_or_default()))
                    .collect()
            })
            .unwrap_or_default();
        // Keep the field of every tag still listed, setting it only when
        // its saved name changed; make fields for new tags, in list order.
        let mut kept = std::mem::take(&mut self.names);
        for (id, name) in owned {
            if let Some(at) = kept.iter().position(|f| f.id == id) {
                let mut field = kept.remove(at);
                if field.saved != name {
                    field
                        .input
                        .update(cx, |s, cx| s.set_value(name.clone(), window, cx));
                    field.saved = name;
                }
                self.names.push(field);
                continue;
            }
            let input = cx.new(|cx| {
                let mut s =
                    InputState::new(window, cx).placeholder(t!("admin-tags-name-placeholder"));
                s.set_value(name.clone(), window, cx);
                s
            });
            let rename_id = id.clone();
            let subscription = cx.subscribe(
                &input,
                move |this: &mut Self, _, event: &InputEvent, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => this.rename(&rename_id, cx),
                    _ => {}
                },
            );
            self.names.push(NameField {
                id,
                saved: name,
                input,
                _subscription: subscription,
            });
        }
    }

    fn row(&self, i: usize, tag: &c::AdminChannelTag, cx: &mut Context<Self>) -> AnyElement {
        let theme = theme::get(cx).clone();
        let shown = channel_tags::admin_name(tag);
        let uses = uses(tag.channels);
        let mut row = div()
            .id(ElementId::Name(format!("admin-tag-{}", tag.id).into()))
            .test_support()
            .role(Role::ListItem)
            .aria_label(format!("{shown} ({}), {uses}", tag.id))
            .flex()
            .flex_col()
            .gap_2()
            .px_3p5()
            .py_2p5()
            .rounded_lg()
            .bg(theme.raised)
            .border_1()
            .border_color(theme.border);
        let id_label = div()
            .flex_none()
            .text_xs()
            .text_color(theme.faint)
            .child(tag.id.clone());
        let count = div()
            .flex_none()
            .text_xs()
            .text_color(theme.muted)
            .child(uses.clone());
        let mut line = div().flex().items_center().gap_3();
        if tag.built_in {
            line = line
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .child(shown.clone()),
                )
                .child(id_label)
                .child(count)
                .child(
                    div()
                        .id(ElementId::Name(format!("admin-tag-{i}-built-in").into()))
                        .flex_none()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .text_xs()
                        .bg(theme.input)
                        .text_color(theme.muted)
                        .tooltip(crate::ui::tooltip::text(t!("admin-tags-built-in-help")))
                        .child(t!("admin-tags-built-in")),
                );
            return row.child(line).into_any_element();
        }
        let Some(input) = self
            .names
            .iter()
            .find(|f| f.id == tag.id)
            .map(|f| f.input.clone())
        else {
            return row.into_any_element();
        };
        let typed = input.read(cx).value().trim().to_string();
        let changed = !typed.is_empty() && Some(typed.as_str()) != tag.name.as_deref();
        let (rename_id, remove_id) = (tag.id.clone(), tag.id.clone());
        line = line
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&input)
                        .id(ElementId::Name(format!("admin-tag-{}-name", tag.id).into()))
                        .aria_label(t!("admin-tags-name-of", id = tag.id.as_str())),
                ),
            )
            .child(id_label)
            .child(count)
            .child(button(
                ElementId::Name(format!("admin-tag-{}-rename", tag.id).into()),
                t!("admin-tags-rename"),
                Some(t!("admin-tags-rename-tag", name = shown.as_str())),
                Kind::Secondary,
                changed && !self.busy,
                &theme,
                cx.listener(move |this, _, _, cx| this.rename(&rename_id, cx)),
            ))
            .child(button(
                ElementId::Name(format!("admin-tag-{}-remove", tag.id).into()),
                t!("admin-tags-remove"),
                Some(t!("admin-tags-remove-tag", name = shown.as_str())),
                Kind::Secondary,
                !self.busy && self.removing.as_deref() != Some(tag.id.as_str()),
                &theme,
                cx.listener(move |this, _, _, cx| this.ask_remove(Some(remove_id.clone()), cx)),
            ));
        row = row.child(line);
        if self.removing.as_deref() == Some(tag.id.as_str()) {
            let question = if tag.channels > 0 {
                t!(
                    "admin-tags-remove-question-used",
                    name = shown.as_str(),
                    channels = uses.as_str()
                )
            } else {
                t!("admin-tags-remove-question", name = shown.as_str())
            };
            let id = tag.id.clone();
            row = row.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(notice(
                        "admin-tags-remove-confirm",
                        question,
                        true,
                        &theme,
                    )))
                    .child(button(
                        "admin-tags-remove-cancel",
                        t!("admin-tags-cancel"),
                        None,
                        Kind::Ghost,
                        !self.busy,
                        &theme,
                        cx.listener(|this, _, _, cx| this.ask_remove(None, cx)),
                    ))
                    .child(button(
                        "admin-tags-remove-yes",
                        t!("admin-tags-remove-confirm"),
                        Some(t!("admin-tags-remove-tag", name = shown.as_str())),
                        Kind::Primary,
                        !self.busy,
                        &theme,
                        cx.listener(move |this, _, _, cx| this.remove(&id, cx)),
                    )),
            );
        }
        row.into_any_element()
    }

    fn add_form(&self, list: &c::AdminChannelTags, cx: &mut Context<Self>) -> AnyElement {
        let theme = theme::get(cx).clone();
        let name = self.new_name.read(cx).value().trim().to_string();
        let id = self.new_id.read(cx).value().trim().to_string();
        let full = self.full();
        let fields = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.new_name)
                        .id("admin-tags-new-name")
                        .aria_label(t!("admin-tags-name")),
                ),
            )
            .child(
                div().w(px(200.)).flex_none().child(
                    Input::new(&self.new_id)
                        .id("admin-tags-new-id")
                        .aria_label(t!("admin-tags-id")),
                ),
            )
            .child(button(
                "admin-tags-add",
                t!("admin-tags-add"),
                None,
                Kind::Primary,
                !name.is_empty() && !id.is_empty() && !full && !self.busy,
                &theme,
                cx.listener(|this, _, _, cx| this.add(cx)),
            ));
        let count = t!(
            "admin-tags-count",
            count = a::owner_tags(list) as i64,
            max = list.max_owner_tags
        );
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(hint(t!("admin-tags-add-help"), &theme))
            .child(fields)
            .child(hint(count, &theme));
        if full {
            body = body.child(notice(
                "admin-tags-full",
                t!("admin-tags-full"),
                false,
                &theme,
            ));
        }
        group(
            "admin-tags-add-group",
            t!("admin-tags-add-title"),
            body,
            &theme,
        )
    }
}

/// "3 channels", "1 channel", "No channels".
fn uses(channels: i64) -> String {
    match channels {
        0 => t!("admin-tags-channels-none").to_string(),
        1 => t!("admin-tags-channels-one").to_string(),
        n => t!("admin-tags-channels", count = n),
    }
}

impl Render for TagsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_inputs(window, cx);
        let theme: Theme = theme::get(cx).clone();
        let mut body = div()
            .flex()
            .flex_col()
            .gap_6()
            .child(hint(t!("admin-tags-intro"), &theme));
        if let Some(error) = &self.error {
            body = body.child(notice("admin-tags-error", error.clone(), true, &theme));
        }
        if let Some(text) = &self.notice {
            body = body.child(notice("admin-tags-notice", text.clone(), false, &theme));
        }
        let Some(list) = self.list.clone() else {
            if self.error.is_none() || self.loading {
                body = body.child(hint(t!("admin-loading"), &theme));
            }
            return body;
        };
        let mut rows = div()
            .id("admin-tags-list")
            .test_support()
            .role(Role::List)
            .aria_label(t!("admin-tags-list"))
            .flex()
            .flex_col()
            .gap_2();
        for (i, tag) in list.tags.iter().enumerate() {
            rows = rows.child(self.row(i, tag, cx));
        }
        body.child(group(
            "admin-tags-list-group",
            t!("admin-tags-list"),
            rows,
            &theme,
        ))
        .child(self.add_form(&list, cx))
    }
}
