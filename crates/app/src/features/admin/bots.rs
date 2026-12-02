//! Administration → Bots, after the web client's: every bot with its owner,
//! and a server owner can assign an owner without the bot's password,
//! change it, or remove it (the bot is a normal account afterwards). The
//! server refuses an account that someone is signed in to or that has a
//! passkey; its sentence is shown as it comes.

use gpui_kit::TestSupportExt;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use ircord_client::contract as c;

use super::{Kind, button, client, error_text, group, hint, notice};
use crate::session::Session;
use crate::theme;
use crate::ui;
use crate::ui::prompt::Prompt;

pub struct BotsPanel {
    session: Entity<Session>,
    /// The assign form: the bot's username.
    bot: Entity<InputState>,
    /// The assign form: the owner's username.
    owner: Entity<InputState>,
    /// The assign form: why, for the log (optional).
    reason: Entity<InputState>,
    bots: Vec<c::BotAccount>,
    loading: bool,
    error: Option<String>,
    notice: Option<String>,
    busy: bool,
    generation: u64,
    _subscriptions: Vec<Subscription>,
}

impl BotsPanel {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let bot = cx.new(|cx| InputState::new(window, cx));
        let owner = cx.new(|cx| InputState::new(window, cx));
        let reason = cx.new(|cx| InputState::new(window, cx));
        let subscriptions = [&bot, &owner, &reason]
            .into_iter()
            .map(|input| {
                cx.subscribe(input, |_, _, event: &InputEvent, cx| {
                    if let InputEvent::Change = event {
                        cx.notify();
                    }
                })
            })
            .collect();
        let mut panel = Self {
            session,
            bot,
            owner,
            reason,
            bots: Vec::new(),
            loading: false,
            error: None,
            notice: None,
            busy: false,
            generation: 0,
            _subscriptions: subscriptions,
        };
        panel.load(cx);
        panel
    }

    /// Read every managed bot.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        let Some(client) = client(&self.session, cx) else {
            return;
        };
        self.generation += 1;
        let generation = self.generation;
        self.loading = true;
        self.error = None;
        let task = client.request(|api| async move { api.administration_bots().await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(Ok(bots)) => this.bots = bots,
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

    /// Make `owner` the owner of `bot`; `from_form` empties the form after.
    fn assign(
        &mut self,
        bot: String,
        owner: String,
        reason: Option<String>,
        from_form: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = client(&self.session, cx) else {
            return;
        };
        self.busy = true;
        self.error = None;
        self.notice = None;
        cx.notify();
        let (sent_bot, sent_owner) = (bot.clone(), owner.clone());
        let task = client.request(move |api| async move {
            api.administration_assign_bot_owner(&sent_bot, &sent_owner, reason)
                .await
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(_)) => {
                        this.notice = Some(t!(
                            "admin-bots-assigned",
                            owner = owner.as_str(),
                            bot = bot.as_str()
                        ));
                        if from_form {
                            for field in [&this.bot, &this.owner, &this.reason] {
                                field.update(cx, |f, cx| f.set_value("", window, cx));
                            }
                        }
                        this.load(cx);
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
    }

    /// Assign what the form holds.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let bot = self.bot.read(cx).value().trim().to_string();
        let owner = self.owner.read(cx).value().trim().to_string();
        let reason = self.reason.read(cx).value().trim().to_string();
        if self.busy || bot.is_empty() || owner.is_empty() {
            return;
        }
        let reason = Some(reason).filter(|r| !r.is_empty());
        self.assign(bot, owner, reason, true, window, cx);
    }

    /// Ask for the new owner's username, then assign it.
    fn change_owner(&mut self, bot: c::BotAccount, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        ui::prompt::prompt(
            window,
            cx,
            Prompt {
                title: t!("admin-bots-change-title", name = bot.username.as_str()).into(),
                label: t!("admin-bots-owner").into(),
                initial: String::new(),
                ok: t!("admin-bots-change").into(),
            },
            move |text, window, cx| {
                let owner = text.trim().to_string();
                if owner.is_empty() {
                    return;
                }
                let bot = bot.username.clone();
                this.update(cx, |this, cx| {
                    this.assign(bot, owner, None, false, window, cx)
                })
                .ok();
            },
        );
    }

    /// Ask for a reason, then remove the bot's owner.
    fn remove(&mut self, bot: c::BotAccount, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        ui::prompt::prompt(
            window,
            cx,
            Prompt {
                title: t!("admin-bots-remove-title", name = bot.username.as_str()).into(),
                label: t!("admin-reason-optional").into(),
                initial: String::new(),
                ok: t!("admin-bots-remove").into(),
            },
            move |reason, _, cx| {
                let bot = bot.clone();
                this.update(cx, |this, cx| this.remove_now(bot, reason, cx))
                    .ok();
            },
        );
    }

    fn remove_now(&mut self, bot: c::BotAccount, reason: String, cx: &mut Context<Self>) {
        let Some(client) = client(&self.session, cx) else {
            return;
        };
        self.busy = true;
        self.error = None;
        self.notice = None;
        cx.notify();
        let reason = Some(reason.trim().to_string()).filter(|r| !r.is_empty());
        let (id, name) = (bot.id.clone(), bot.username.clone());
        let task = client.request(move |api| async move {
            api.administration_remove_bot_owner(&id, reason).await
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(())) => {
                        this.notice = Some(t!("admin-bots-removed", name = name.as_str()));
                        this.load(cx);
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
    }

    fn row(&self, i: usize, bot: &c::BotAccount, cx: &mut Context<Self>) -> AnyElement {
        let theme = theme::get(cx).clone();
        let mut facts = vec![t!(
            "admin-bots-managed-by",
            owner = bot.owner.username.as_str()
        )];
        match bot.owner.source {
            c::BotOwnerSource::Password => facts.push(t!("admin-bots-source-password").into()),
            c::BotOwnerSource::Handover => facts.push(t!("admin-bots-source-handover").into()),
            c::BotOwnerSource::Admin => facts.push(t!(
                "admin-bots-source-admin",
                by = bot.owner.granted_by.as_deref().unwrap_or_default()
            )),
            c::BotOwnerSource::Unknown => {}
        }
        if let Some(offer) = &bot.offer {
            facts.push(t!("admin-bots-offered", to = offer.username.as_str()));
        }
        let facts = facts.join(" · ");
        let enabled = !self.busy;
        let (change, remove) = (bot.clone(), bot.clone());
        div()
            .id(ElementId::Name(format!("admin-bot-{i}").into()))
            .test_support()
            .role(Role::ListItem)
            .aria_label(format!("{}. {facts}", bot.username))
            .flex()
            .items_center()
            .gap_3()
            .px_3p5()
            .py_3()
            .rounded_lg()
            .bg(theme.raised)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text)
                            .child(bot.username.clone()),
                    )
                    .child(div().text_xs().text_color(theme.muted).child(facts)),
            )
            .child(button(
                ElementId::Name(format!("admin-bot-{i}-change").into()),
                t!("admin-bots-change"),
                Some(t!(
                    "admin-bots-change-title",
                    name = change.username.as_str()
                )),
                Kind::Secondary,
                enabled,
                &theme,
                cx.listener(move |this, _, window, cx| {
                    this.change_owner(change.clone(), window, cx)
                }),
            ))
            .child(button(
                ElementId::Name(format!("admin-bot-{i}-remove").into()),
                t!("admin-bots-remove"),
                Some(t!(
                    "admin-bots-remove-title",
                    name = remove.username.as_str()
                )),
                Kind::Secondary,
                enabled,
                &theme,
                cx.listener(move |this, _, window, cx| this.remove(remove.clone(), window, cx)),
            ))
            .into_any_element()
    }
}

impl Render for BotsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::get(cx).clone();
        let ready = !self.busy
            && !self.bot.read(cx).value().trim().is_empty()
            && !self.owner.read(cx).value().trim().is_empty();
        let mut form = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(hint(t!("admin-bots-help"), &theme))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div().flex_1().min_w(px(160.)).child(ui::field::field(
                            t!("admin-bots-bot"),
                            Input::new(&self.bot)
                                .id("admin-bots-bot")
                                .aria_label(t!("admin-bots-bot")),
                            &theme,
                        )),
                    )
                    .child(
                        div().flex_1().min_w(px(160.)).child(ui::field::field(
                            t!("admin-bots-owner"),
                            Input::new(&self.owner)
                                .id("admin-bots-owner")
                                .aria_label(t!("admin-bots-owner")),
                            &theme,
                        )),
                    ),
            )
            .child(ui::field::field(
                t!("admin-reason-optional"),
                Input::new(&self.reason)
                    .id("admin-bots-reason")
                    .aria_label(t!("admin-reason-optional")),
                &theme,
            ));
        if let Some(text) = &self.notice {
            form = form.child(notice("admin-bots-notice", text.clone(), false, &theme));
        }
        if let Some(error) = &self.error {
            form = form.child(notice("admin-bots-error", error.clone(), true, &theme));
        }
        form = form.child(div().child(button(
            "admin-bots-assign",
            t!("admin-bots-assign"),
            None,
            Kind::Primary,
            ready,
            &theme,
            cx.listener(|this, _, window, cx| this.submit(window, cx)),
        )));

        let bots = self.bots.clone();
        let mut list = div()
            .id("admin-bots")
            .test_support()
            .role(Role::List)
            .aria_label(t!("admin-section-bots"))
            .flex()
            .flex_col()
            .gap_2();
        for (i, bot) in bots.iter().enumerate() {
            list = list.child(self.row(i, bot, cx));
        }
        let mut listing = div().flex().flex_col().gap_2().child(list);
        if !self.loading && self.bots.is_empty() && self.error.is_none() {
            listing = listing.child(notice(
                "admin-bots-empty",
                t!("admin-bots-empty"),
                false,
                &theme,
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap_6()
            .child(group(
                "admin-bots-assign-group",
                t!("admin-bots-assign"),
                form,
                &theme,
            ))
            .child(group(
                "admin-bots-list",
                t!("admin-section-bots"),
                listing,
                &theme,
            ))
    }
}
