//! Settings → Bots, as the web client's: the bots you manage, from your own
//! sign-in. Add a bot with its password (once), then change its profile,
//! picture and password, hand it over to someone else, see who changed what,
//! stop managing it or delete it. A bot someone offers you is accepted or
//! declined here too.
//!
//! The three actions that could take a bot away (a new password, a
//! hand-over, deleting it) ask for your own password, or a passkey
//! confirmation made in the browser, as deleting your account does
//! (`ircord_client::browser_sign_in::BrowserConfirm`). The section is always
//! listed; on a server that offers no bots, or for an account that is a bot,
//! it says so, as Encryption does.

use chrono::DateTime;
use gpui_kit::TestSupportExt;
use gpui_kit::component::Disableable;
use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use ircord_client::api::ApiError;
use ircord_client::api::auth::Proof;
use ircord_client::browser_sign_in::{BrowserConfirm, BrowserSignInError, ConfirmFor, ReturnPage};
use ircord_client::contract as c;
use zeroize::Zeroizing;

use super::account::password_problem;
use super::block;
use super::profile::ProfileView;
use crate::registry::{self, SettingsCtx, SettingsGroup, SettingsRow, SettingsSection};
use crate::route::Route;
use crate::session::{Session, SessionEvent};
use crate::theme::{self, Theme};
use crate::ui;

pub fn init(cx: &mut App) {
    registry::register(cx, |r| {
        r.settings_sections.add(
            SettingsSection::new("bots", t!("settings-bots-title"), |ctx, window, cx| {
                let view = view(ctx, window, cx);
                view.update(cx, |v, _| v.ctx = Some(ctx.clone()));
                view.into_any_element()
            })
            .group(SettingsGroup::User)
            .order(25)
            .keywords(t!("settings-bots-keywords").split(", "))
            .row(SettingsRow::new("bots-add", t!("settings-bots-add")))
            .row(SettingsRow::new(
                "bots-password",
                t!("settings-bots-password"),
            ))
            .row(SettingsRow::new(
                "bots-handover",
                t!("settings-bots-handover"),
            )),
        );
    });
}

/// The bots view, kept while the session lasts.
struct Bots(Entity<BotsView>);
impl Global for Bots {}

fn view(ctx: &SettingsCtx, window: &mut Window, cx: &mut App) -> Entity<BotsView> {
    if let Some(Bots(view)) = cx.try_global::<Bots>()
        && view.read(cx).session == ctx.session
    {
        return view.clone();
    }
    let view = cx.new(|cx| BotsView::new(ctx.session.clone(), window, cx));
    cx.set_global(Bots(view.clone()));
    view
}

/// Something read from the server.
enum Load<T> {
    Loading,
    Failed(String),
    Ready(T),
}

/// An action that needs your own password or passkey.
#[derive(Clone)]
enum Protected {
    Password { bot: String, new: String },
    Handover { bot: String, to: String },
    Delete { bot: String },
}

impl Protected {
    fn bot(&self) -> &str {
        match self {
            Protected::Password { bot, .. }
            | Protected::Handover { bot, .. }
            | Protected::Delete { bot } => bot,
        }
    }

    /// What the passkey confirmation is bound to on the server.
    fn purpose(&self) -> ConfirmFor {
        match self {
            Protected::Password { .. } => ConfirmFor::BotPassword,
            Protected::Handover { .. } => ConfirmFor::BotHandover,
            Protected::Delete { .. } => ConfirmFor::BotDelete,
        }
    }
}

/// Your proof for a protected action.
enum Secret {
    Password(String),
    Passkey(Zeroizing<String>),
}

impl Secret {
    fn proof(&self) -> Proof<'_> {
        match self {
            Secret::Password(p) => Proof::Password(p),
            Secret::Passkey(c) => Proof::Passkey(c),
        }
    }
}

/// How a protected action ended, when it went through.
enum Done {
    Password(c::PasswordResetResult),
    Handover,
    Deleted,
}

/// A passkey confirmation that is waiting for the browser.
struct Confirm {
    ticket: u64,
    /// Stops the wait for the browser; dropped when the confirmation runs or is cancelled.
    wait: Option<tokio::task::AbortHandle>,
}

/// Where a passkey confirmation failed.
#[derive(Debug)]
enum Confirming {
    /// Starting the hand-off.
    Start(BrowserSignInError),
    /// Waiting for the browser, or collecting the confirmation.
    Wait(BrowserSignInError),
}

pub struct BotsView {
    session: Entity<Session>,
    /// The settings context it was last drawn in, for the landing row.
    ctx: Option<SettingsCtx>,
    bots: Load<Vec<c::BotAccount>>,
    offers: Vec<c::BotOfferView>,
    /// The bot that is shown, by account ID.
    selected: Option<String>,
    /// The profile editor of the shown bot, with that bot's ID.
    editor: Option<(String, Entity<ProfileView>)>,
    activity: Vec<c::OwnerEvent>,
    add_username: Entity<InputState>,
    add_password: Entity<InputState>,
    new_password: Entity<InputState>,
    handover_to: Entity<InputState>,
    busy: bool,
    error: Option<String>,
    notice: Option<String>,
    /// Whether the account has a passkey the server can confirm with.
    passkey_offered: bool,
    confirming: Option<Confirm>,
    confirm_tickets: u64,
    /// The newest list read: an older one answering late is dropped.
    reads: u64,
    _subscriptions: Vec<Subscription>,
}

impl BotsView {
    fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let add_username = cx.new(|cx| InputState::new(window, cx));
        let add_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let new_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let handover_to = cx.new(|cx| InputState::new(window, cx));
        let mut subscriptions = Vec::new();
        for input in [&add_username, &add_password, &new_password, &handover_to] {
            subscriptions.push(cx.subscribe(input, |_, _, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    cx.notify();
                }
            }));
        }
        subscriptions.push(cx.subscribe_in(
            &add_password,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.add(window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &session,
            |this: &mut Self, session, event: &SessionEvent, cx| match event {
                SessionEvent::Route if session.read(cx).route() == Some(Route::Settings) => {
                    this.load(cx);
                    this.load_passkeys(cx);
                }
                SessionEvent::Phase => {
                    this.load(cx);
                    this.load_passkeys(cx);
                }
                // The workspace was replaced (a reconnect): the server's offer may have changed.
                SessionEvent::Changed(changes) if changes.reset => {
                    this.load(cx);
                    this.load_passkeys(cx);
                }
                _ => {}
            },
        ));
        let mut view = Self {
            session,
            ctx: None,
            bots: Load::Loading,
            offers: Vec::new(),
            selected: None,
            editor: None,
            activity: Vec::new(),
            add_username,
            add_password,
            new_password,
            handover_to,
            busy: false,
            error: None,
            notice: None,
            passkey_offered: false,
            confirming: None,
            confirm_tickets: 0,
            reads: 0,
            _subscriptions: subscriptions,
        };
        view.load(cx);
        view.load_passkeys(cx);
        view
    }

    fn client(&self, cx: &App) -> Option<std::rc::Rc<ircord_client::Client>> {
        self.session.read(cx).client().cloned()
    }

    /// What this server and account allow; `None` when bots are off.
    fn capability(&self, cx: &App) -> Option<c::BotCapability> {
        self.client(cx)
            .and_then(|client| client.read().capabilities.bots.clone())
    }

    /// Read the bots and the offers made to this account.
    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client(cx) else {
            return;
        };
        if self.capability(cx).is_none() {
            return;
        }
        self.reads += 1;
        let read = self.reads;
        let task = client.request(|api| async move {
            let bots = api.bots().await?;
            let offers = api.bot_offers().await?;
            Ok((bots, offers))
        });
        cx.spawn(async move |this, cx| {
            let result = joined(task.await);
            let _ = this.update(cx, |this, cx| {
                if read != this.reads {
                    return;
                }
                match result {
                    Ok((bots, offers)) => {
                        let next = this
                            .selected
                            .clone()
                            .filter(|id| bots.iter().any(|b| &b.id == id))
                            .or_else(|| bots.first().map(|b| b.id.clone()));
                        if next != this.selected {
                            this.editor = None;
                            this.activity.clear();
                        }
                        this.selected = next;
                        this.offers = offers;
                        this.bots = Load::Ready(bots);
                        this.load_activity(cx);
                    }
                    // A list already shown stays.
                    Err(e) if !matches!(this.bots, Load::Ready(_)) => this.bots = Load::Failed(e),
                    Err(e) => log::warn!("bots: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Whether a passkey can confirm: the server has them on and the account
    /// has one. A reduced `load_passkeys` of the account view.
    fn load_passkeys(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client(cx) else {
            return;
        };
        if self.capability(cx).is_none() {
            return;
        }
        let task = client.request(|api| async move {
            let on = match api.registration().await {
                Ok(policy) => policy.passkeys,
                Err(ApiError::Http { status: 404, .. }) => false,
                Err(e) => return Err(e),
            };
            if on {
                Ok(!api.passkeys().await?.passkeys.is_empty())
            } else {
                Ok(false)
            }
        });
        cx.spawn(async move |this, cx| {
            let offered = joined(task.await).unwrap_or(false);
            let _ = this.update(cx, |this, cx| {
                this.passkey_offered = offered;
                cx.notify();
            });
        })
        .detach();
    }

    /// Read who changed what on the shown bot.
    fn load_activity(&mut self, cx: &mut Context<Self>) {
        let (Some(client), Some(id)) = (self.client(cx), self.selected.clone()) else {
            return;
        };
        let bot = id.clone();
        let task = client.request(move |api| async move { api.bot_activity(&bot).await });
        cx.spawn(async move |this, cx| {
            let result = joined(task.await);
            let _ = this.update(cx, |this, cx| {
                if this.selected.as_deref() != Some(id.as_str()) {
                    return;
                }
                match result {
                    Ok(events) => this.activity = events,
                    Err(e) => log::warn!("bot activity: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn bot(&self, id: &str) -> Option<&c::BotAccount> {
        match &self.bots {
            Load::Ready(bots) => bots.iter().find(|b| b.id == id),
            _ => None,
        }
    }

    fn name_of(&self, id: &str) -> String {
        self.bot(id).map(|b| b.username.clone()).unwrap_or_default()
    }

    fn clear(&self, field: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) {
        field.update(cx, |f, cx| f.set_value("", window, cx));
    }

    /// Show another bot.
    fn pick(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(id);
        self.editor = None;
        self.activity.clear();
        self.error = None;
        self.notice = None;
        for field in [self.new_password.clone(), self.handover_to.clone()] {
            self.clear(&field, window, cx);
        }
        self.load_activity(cx);
        cx.notify();
    }

    /// Manage a bot, shown by its password.
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let username = self.add_username.read(cx).value().trim().to_string();
        let password = self.add_password.read(cx).value().to_string();
        if self.busy || username.is_empty() || password.is_empty() {
            return;
        }
        let Some(client) = self.client(cx) else {
            return;
        };
        self.busy = true;
        self.error = None;
        self.notice = None;
        cx.notify();
        let task =
            client.request(move |api| async move { api.link_bot(&username, &password).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = joined(task.await);
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(bot) => {
                        for field in [this.add_username.clone(), this.add_password.clone()] {
                            this.clear(&field, window, cx);
                        }
                        this.notice = Some(t!("settings-bots-added", name = bot.username.as_str()));
                        this.selected = Some(bot.id);
                        this.editor = None;
                        this.activity.clear();
                        this.load(cx);
                    }
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Ask for your own password (or a passkey) before `action`.
    fn ask(&mut self, action: Protected, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name_of(action.bot());
        let (title, body, confirm_label) = match &action {
            Protected::Password { .. } => (
                t!("settings-bots-proof-password-title", name = name.as_str()),
                t!("settings-bots-proof-body").to_string(),
                t!("settings-bots-change-password").to_string(),
            ),
            Protected::Handover { to, .. } => (
                t!(
                    "settings-bots-proof-handover-title",
                    name = name.as_str(),
                    to = to.as_str()
                ),
                t!(
                    "settings-bots-proof-handover-body",
                    name = name.as_str(),
                    to = to.as_str()
                ),
                t!("settings-bots-offer-button").to_string(),
            ),
            Protected::Delete { .. } => (
                t!("settings-bots-proof-delete-title", name = name.as_str()),
                t!("settings-bots-proof-delete-body").to_string(),
                t!("settings-bots-delete").to_string(),
            ),
        };
        let danger = matches!(action, Protected::Delete { .. });
        let passkey = self.passkey_offered && self.confirming.is_none();
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let this = cx.entity();
        let focus = std::cell::Cell::new(true);
        ui::dialog::open(window, cx, title, move |dialog, window, cx| {
            if focus.replace(false) {
                password.focus_handle(cx).focus(window, cx);
            }
            let theme = theme::get(cx).clone();
            let (this, password2, this2) = (this.clone(), password.clone(), this.clone());
            let (action, action2) = (action.clone(), action.clone());
            dialog
                // Enter in the field must not close the dialog before it is answered.
                .on_ok(|_, _, _| false)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(div().text_sm().text_color(theme.muted).child(body.clone()))
                        .child(ui::field::field(
                            t!("settings-bots-your-password"),
                            Input::new(&password)
                                .id("bots-proof-password")
                                .aria_label(t!("settings-bots-your-password")),
                            &theme,
                        )),
                )
                .footer(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("bots-proof-cancel")
                                .label(t!("core-cancel"))
                                .on_click(|_, window, cx| ui::dialog::close(window, cx)),
                        )
                        .when(passkey, |d| {
                            d.child(
                                Button::new("bots-proof-passkey")
                                    .label(t!("settings-account-use-passkey"))
                                    .on_click(move |_, window, cx| {
                                        ui::dialog::close(window, cx);
                                        let action = action2.clone();
                                        this2.update(cx, |v, cx| {
                                            v.confirm_with_passkey(action, window, cx)
                                        });
                                    }),
                            )
                        })
                        .child({
                            let button = Button::new("bots-proof-confirm")
                                .label(confirm_label.clone())
                                .on_click(move |_, window, cx| {
                                    let typed = password2.read(cx).value().to_string();
                                    if typed.is_empty() {
                                        return;
                                    }
                                    ui::dialog::close(window, cx);
                                    let action = action.clone();
                                    this.update(cx, |v, cx| {
                                        v.run(action, Secret::Password(typed), window, cx)
                                    });
                                });
                            if danger { button.danger() } else { button }
                        }),
                )
        });
    }

    /// Confirm with a passkey in the browser, then run `action` with that
    /// confirmation. Cancel stops the wait for the browser; once the browser
    /// has confirmed, the action is sent and there is nothing left to cancel.
    fn confirm_with_passkey(
        &mut self,
        action: Protected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.confirming.is_some() {
            return;
        }
        let Some(client) = self.client(cx) else {
            return;
        };
        let api = client.api().clone();
        let runtime = self.session.read(cx).runtime.clone();
        let purpose = action.purpose();
        let done = ReturnPage {
            title: t!("settings-account-passkey-return-title").into(),
            body: t!("settings-account-passkey-return-body").into(),
        };
        let (opened, page) = futures::channel::oneshot::channel();
        let wait_api = api.clone();
        let task = runtime.spawn(async move {
            let confirm = BrowserConfirm::start(&wait_api, purpose)
                .await
                .map_err(Confirming::Start)?;
            let _ = opened.send(confirm.page().to_string());
            confirm
                .finish(&wait_api, &done)
                .await
                .map_err(Confirming::Wait)
        });
        self.confirm_tickets += 1;
        let ticket = self.confirm_tickets;
        self.confirming = Some(Confirm {
            ticket,
            wait: Some(task.abort_handle()),
        });
        self.error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(page) = page.await {
                // Not when Cancel came first.
                let _ = this.update_in(cx, |this, _, cx| {
                    if this.is_current(ticket) {
                        cx.open_url(&page);
                    }
                });
            }
            match task.await {
                Ok(Ok(confirmation)) => {
                    let _ = this.update_in(cx, |this, window, cx| {
                        if this.is_current(ticket) {
                            this.run(action, Secret::Passkey(confirmation), window, cx);
                        }
                    });
                }
                other => {
                    let _ = this.update_in(cx, |this, _, cx| {
                        this.confirm_failed(ticket, other.map(|r| r.map(|_| ())), cx)
                    });
                }
            }
        })
        .detach();
    }

    /// Whether `ticket` is the passkey confirmation under way: one cancelled
    /// or replaced since changes nothing.
    fn is_current(&self, ticket: u64) -> bool {
        self.confirming.as_ref().is_some_and(|c| c.ticket == ticket)
    }

    /// The passkey confirmation ended without confirming: say how.
    fn confirm_failed(
        &mut self,
        ticket: u64,
        result: Result<Result<(), Confirming>, tokio::task::JoinError>,
        cx: &mut Context<Self>,
    ) {
        if !self.is_current(ticket) {
            return;
        }
        self.confirming = None;
        self.error = match result {
            Err(e) if e.is_cancelled() => None,
            Err(e) => Some(e.to_string()),
            Ok(Ok(())) => None,
            Ok(Err(e)) => confirm_problem(e),
        };
        cx.notify();
    }

    /// Stop waiting for the browser; its loopback listener goes with it.
    fn cancel_confirm(&mut self, cx: &mut Context<Self>) {
        if let Some(wait) = self.confirming.as_ref().and_then(|c| c.wait.clone()) {
            wait.abort();
            self.confirming = None;
            cx.notify();
        }
    }

    /// Send a protected action with the owner's proof.
    fn run(
        &mut self,
        action: Protected,
        secret: Secret,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirming = None;
        let Some(client) = self.client(cx) else {
            return;
        };
        self.busy = true;
        self.error = None;
        self.notice = None;
        cx.notify();
        let name = self.name_of(action.bot());
        let sent = action.clone();
        let task = client.request(move |api| async move {
            let proof = secret.proof();
            match sent {
                Protected::Password { bot, new } => api
                    .set_bot_password(&bot, proof, &new)
                    .await
                    .map(Done::Password),
                Protected::Handover { bot, to } => api
                    .offer_bot(&bot, proof, &to)
                    .await
                    .map(|_| Done::Handover),
                Protected::Delete { bot } => {
                    api.delete_bot(&bot, proof).await.map(|_| Done::Deleted)
                }
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = joined(task.await);
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(Done::Password(result)) => {
                        this.clear(&this.new_password.clone(), window, cx);
                        this.notice = Some(
                            if result.status == c::PasswordResetResultStatus::Completed {
                                t!("settings-bots-password-changed").to_string()
                            } else {
                                t!("settings-bots-password-pending").to_string()
                            },
                        );
                    }
                    Ok(Done::Handover) => {
                        this.clear(&this.handover_to.clone(), window, cx);
                        let to = match &action {
                            Protected::Handover { to, .. } => to.as_str(),
                            _ => "",
                        };
                        this.notice =
                            Some(t!("settings-bots-offered", name = name.as_str(), to = to));
                        this.load(cx);
                    }
                    Ok(Done::Deleted) => {
                        this.notice = Some(t!("settings-bots-deleted", name = name.as_str()));
                        this.selected = None;
                        this.editor = None;
                        this.activity.clear();
                        this.load(cx);
                    }
                    // The form stays, so the typed words are not lost.
                    Err(e) => this.error = Some(e),
                }
                // Refusals are recorded too.
                this.load_activity(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Withdraw the shown bot's offer.
    fn cancel_offer(&mut self, cx: &mut Context<Self>) {
        let (Some(client), Some(id)) = (self.client(cx), self.selected.clone()) else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        let task = client.request(move |api| async move { api.cancel_bot_offer(&id).await });
        cx.spawn(async move |this, cx| {
            let result = joined(task.await);
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                if let Err(e) = result {
                    this.error = Some(e);
                }
                this.load(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Stop managing the shown bot, after asking.
    fn release(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let name = self.name_of(&id);
        let this = cx.entity();
        ui::confirm::confirm(
            window,
            cx,
            ui::confirm::Confirm {
                title: t!("settings-bots-release-title", name = name.as_str()).into(),
                body: t!("settings-bots-release-body", name = name.as_str()).into(),
                ok: t!("settings-bots-release").into(),
                danger: false,
            },
            move |_, cx| {
                let id = id.clone();
                this.update(cx, |this, cx| this.release_now(id, cx));
            },
        );
    }

    fn release_now(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(client) = self.client(cx) else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        self.notice = None;
        let bot = id.clone();
        let task = client.request(move |api| async move { api.release_bot(&bot).await });
        cx.spawn(async move |this, cx| {
            let result = joined(task.await);
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(()) => {
                        if this.selected.as_deref() == Some(id.as_str()) {
                            this.selected = None;
                            this.editor = None;
                            this.activity.clear();
                        }
                        this.load(cx);
                    }
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Manage a bot someone offered you.
    fn accept(&mut self, bot: String, cx: &mut Context<Self>) {
        let Some(client) = self.client(cx) else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        self.notice = None;
        let task = client.request(move |api| async move { api.accept_bot_offer(&bot).await });
        cx.spawn(async move |this, cx| {
            let result = joined(task.await);
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(bot) => {
                        this.notice =
                            Some(t!("settings-bots-accepted", name = bot.username.as_str()));
                        this.selected = Some(bot.id);
                        this.editor = None;
                        this.activity.clear();
                        this.load(cx);
                    }
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn decline(&mut self, bot: String, cx: &mut Context<Self>) {
        let Some(client) = self.client(cx) else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let task = client.request(move |api| async move { api.decline_bot_offer(&bot).await });
        cx.spawn(async move |this, cx| {
            let result = joined(task.await);
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                if let Err(e) = result {
                    this.error = Some(e);
                }
                this.load(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The editor of `bot`'s profile, made once for each bot shown.
    fn editor(
        &mut self,
        bot: &c::BotAccount,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ProfileView> {
        if let Some((id, view)) = &self.editor
            && *id == bot.id
        {
            return view.clone();
        }
        let session = self.session.clone();
        let view = cx.new(|cx| ProfileView::for_bot(session, bot, window, cx));
        self.editor = Some((bot.id.clone(), view.clone()));
        view
    }

    // ---- Drawing ----

    fn offers_block(&self, ctx: &SettingsCtx, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div()
            .id("bots-offers-list")
            .test_support()
            .role(Role::List)
            .aria_label(t!("settings-bots-offers"))
            .flex()
            .flex_col()
            .gap_2();
        for (i, offer) in self.offers.iter().enumerate() {
            let text = t!(
                "settings-bots-offer",
                from = offer.from.as_str(),
                name = offer.username.as_str()
            );
            let (accept, decline) = (offer.bot_id.clone(), offer.bot_id.clone());
            list = list.child(
                div()
                    .id(ElementId::Name(format!("bots-offer-{i}").into()))
                    .test_support()
                    .role(Role::ListItem)
                    .aria_label(text.clone())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(div().flex_1().text_color(theme.text).child(text))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new(ElementId::Name(
                                    format!("bots-offer-{i}-accept").into(),
                                ))
                                .primary()
                                .small()
                                .label(t!("settings-bots-accept"))
                                .disabled(self.busy)
                                .on_click(cx.listener(
                                    move |this, _, _, cx| this.accept(accept.clone(), cx),
                                )),
                            )
                            .child(
                                Button::new(ElementId::Name(
                                    format!("bots-offer-{i}-decline").into(),
                                ))
                                .small()
                                .label(t!("settings-bots-decline"))
                                .disabled(self.busy)
                                .on_click(cx.listener(
                                    move |this, _, _, cx| this.decline(decline.clone(), cx),
                                )),
                            ),
                    ),
            );
        }
        block(ctx, "bots-offers", t!("settings-bots-offers"), list, theme).into_any_element()
    }

    /// The chooser between bots, when there is more than one.
    fn chooser(&self, bots: &[c::BotAccount], theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity();
        let options = bots
            .iter()
            .map(|b| (b.id.clone(), SharedString::from(format!("@{}", b.username))))
            .collect();
        super::profile::choices(
            "bots-pick",
            t!("settings-bots-bot").into(),
            options,
            self.selected.as_deref().unwrap_or_default(),
            theme,
            move |id, window, cx| {
                let id = id.to_string();
                this.update(cx, |v, cx| v.pick(id, window, cx));
            },
        )
    }

    fn password_block(
        &self,
        ctx: &SettingsCtx,
        bot: &c::BotAccount,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let new = self.new_password.read(cx).value().to_string();
        let problem = if new.is_empty() {
            None
        } else {
            password_problem(&new)
        };
        let ready = !self.busy && self.confirming.is_none() && !new.is_empty() && problem.is_none();
        let id = bot.id.clone();
        let mut form = div()
            .max_w(px(420.))
            .flex()
            .flex_col()
            .gap_2()
            .child(ui::field::field(
                t!("settings-bots-new-password"),
                Input::new(&self.new_password)
                    .id("bots-new-password")
                    .aria_label(t!("settings-bots-new-password")),
                theme,
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.faint)
                    .child(t!("settings-bots-password-help")),
            );
        if let Some(problem) = problem {
            form = form.child(note("bots-password-problem", problem, theme.danger, true));
        }
        form = form.child(
            div().flex().justify_end().child(
                Button::new("bots-change-password")
                    .primary()
                    .small()
                    .label(t!("settings-bots-change-password"))
                    .disabled(!ready)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let new = this.new_password.read(cx).value().to_string();
                        this.ask(
                            Protected::Password {
                                bot: id.clone(),
                                new,
                            },
                            window,
                            cx,
                        );
                    })),
            ),
        );
        block(
            ctx,
            "bots-password",
            t!("settings-bots-password"),
            form,
            theme,
        )
        .into_any_element()
    }

    fn handover_block(
        &self,
        ctx: &SettingsCtx,
        bot: &c::BotAccount,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = bot.id.clone();
        let mut form = div().max_w(px(420.)).flex().flex_col().gap_2();
        match &bot.offer {
            None => {
                let to = self.handover_to.read(cx).value().trim().to_string();
                form = form
                    .child(ui::field::field(
                        t!("settings-bots-handover-to"),
                        Input::new(&self.handover_to)
                            .id("bots-handover-to")
                            .aria_label(t!("settings-bots-handover-to")),
                        theme,
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.faint)
                            .child(t!("settings-bots-handover-help")),
                    )
                    .child(
                        div().flex().justify_end().child(
                            Button::new("bots-offer")
                                .small()
                                .label(t!("settings-bots-offer-button"))
                                .disabled(to.is_empty() || self.busy || self.confirming.is_some())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let to = this.handover_to.read(cx).value().trim().to_string();
                                    if to.is_empty() {
                                        return;
                                    }
                                    this.ask(
                                        Protected::Handover {
                                            bot: id.clone(),
                                            to,
                                        },
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                    );
            }
            Some(offer) => {
                form = form
                    .child(note(
                        "bots-offer-pending",
                        t!(
                            "settings-bots-offer-pending",
                            to = offer.username.as_str(),
                            date = date(&offer.expires_at)
                        ),
                        theme.muted,
                        false,
                    ))
                    .child(
                        div().flex().justify_end().child(
                            Button::new("bots-offer-cancel")
                                .small()
                                .label(t!("settings-bots-offer-cancel"))
                                .disabled(self.busy)
                                .on_click(cx.listener(|this, _, _, cx| this.cancel_offer(cx))),
                        ),
                    );
            }
        }
        block(
            ctx,
            "bots-handover",
            t!("settings-bots-handover"),
            form,
            theme,
        )
        .into_any_element()
    }

    fn activity_block(&self, ctx: &SettingsCtx, theme: &Theme) -> AnyElement {
        let mut list = div()
            .id("bots-activity-list")
            .test_support()
            .flex()
            .flex_col()
            .gap_1()
            .role(Role::List)
            .aria_label(t!("settings-bots-activity"));
        for (i, event) in self.activity.iter().enumerate() {
            let line = crate::features::admin::audit_line(event);
            list = list.child(
                div()
                    .id(ElementId::Name(format!("bots-activity-{i}").into()))
                    .test_support()
                    .role(Role::ListItem)
                    .aria_label(line.clone())
                    .text_sm()
                    .text_color(theme.muted)
                    .child(line),
            );
        }
        if self.activity.is_empty() {
            list = list.child(note(
                "bots-activity-empty",
                t!("settings-bots-activity-empty"),
                theme.muted,
                false,
            ));
        }
        block(
            ctx,
            "bots-activity",
            t!("settings-bots-activity"),
            list,
            theme,
        )
        .into_any_element()
    }

    fn danger_block(
        &self,
        ctx: &SettingsCtx,
        bot: &c::BotAccount,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = bot.id.clone();
        let busy = self.busy || self.confirming.is_some();
        let buttons = div()
            .flex()
            .gap_2()
            .child(
                Button::new("bots-release")
                    .small()
                    .label(t!("settings-bots-release"))
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.release(window, cx))),
            )
            .child(
                Button::new("bots-delete")
                    .small()
                    .danger()
                    .label(t!("settings-bots-delete"))
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.ask(Protected::Delete { bot: id.clone() }, window, cx)
                    })),
            );
        block(
            ctx,
            "bots-danger",
            t!("settings-bots-danger"),
            buttons,
            theme,
        )
        .into_any_element()
    }

    fn add_block(
        &self,
        ctx: &SettingsCtx,
        capability: &c::BotCapability,
        count: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if count as i64 >= capability.max_bots {
            return note("bots-limit", t!("settings-bots-limit"), theme.muted, false)
                .into_any_element();
        }
        let ready = !self.busy
            && !self.add_username.read(cx).value().trim().is_empty()
            && !self.add_password.read(cx).value().is_empty();
        let mut help = t!("settings-bots-add-help").to_string();
        if capability.can_create {
            help.push(' ');
            help.push_str(t!("settings-bots-add-help-create"));
        }
        let form = div()
            .max_w(px(420.))
            .flex()
            .flex_col()
            .gap_2()
            .child(ui::field::field(
                t!("settings-bots-add-username"),
                Input::new(&self.add_username)
                    .id("bots-add-username")
                    .aria_label(t!("settings-bots-add-username")),
                theme,
            ))
            .child(ui::field::field(
                t!("settings-bots-add-password"),
                Input::new(&self.add_password)
                    .id("bots-add-password")
                    .aria_label(t!("settings-bots-add-password")),
                theme,
            ))
            .child(div().text_xs().text_color(theme.faint).child(help))
            .child(
                div().flex().justify_end().child(
                    Button::new("bots-add-submit")
                        .primary()
                        .small()
                        .label(t!("settings-bots-add-submit"))
                        .disabled(!ready)
                        .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                ),
            );
        block(ctx, "bots-add", t!("settings-bots-add"), form, theme).into_any_element()
    }
}

impl Render for BotsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::get(cx).clone();
        let ctx = self.ctx.clone().unwrap_or(SettingsCtx {
            session: self.session.clone(),
            target: None,
        });
        let mut page = div()
            .id("bots-settings")
            .test_support()
            .flex()
            .flex_col()
            .gap_4();
        let Some(capability) = self.capability(cx) else {
            return page
                .child(note(
                    "bots-off",
                    t!("settings-bots-off"),
                    theme.muted,
                    false,
                ))
                .into_any_element();
        };
        page = page.child(note(
            "bots-intro",
            t!("settings-bots-intro"),
            theme.muted,
            false,
        ));
        if let Some(error) = &self.error {
            page = page.child(note("bots-error", error.clone(), theme.danger, true));
        }
        if let Some(text) = &self.notice {
            page = page.child(note("bots-notice", text.clone(), theme.online, false));
        }
        if self.confirming.as_ref().is_some_and(|c| c.wait.is_some()) {
            page = page.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(note(
                        "bots-passkey-waiting",
                        t!("settings-account-passkey-waiting"),
                        theme.muted,
                        false,
                    ))
                    .child(
                        Button::new("bots-passkey-cancel")
                            .small()
                            .label(t!("core-cancel"))
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_confirm(cx))),
                    ),
            );
        }
        if !self.offers.is_empty() {
            page = page.child(self.offers_block(&ctx, &theme, cx));
        }
        let bots = match &self.bots {
            Load::Loading => {
                return page
                    .child(note(
                        "bots-loading",
                        t!("settings-bots-loading"),
                        theme.muted,
                        false,
                    ))
                    .into_any_element();
            }
            Load::Failed(text) => {
                return page
                    .child(note("bots-load-failed", text.clone(), theme.danger, true))
                    .child(
                        div().child(
                            Button::new("bots-retry")
                                .small()
                                .label(t!("settings-bots-retry"))
                                .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
                        ),
                    )
                    .into_any_element();
            }
            Load::Ready(bots) => bots.clone(),
        };
        if bots.is_empty() {
            page = page.child(note(
                "bots-empty",
                t!("settings-bots-empty"),
                theme.muted,
                false,
            ));
        }
        if bots.len() > 1 {
            page = page.child(self.chooser(&bots, &theme, cx));
        }
        let shown = self
            .selected
            .as_deref()
            .and_then(|id| bots.iter().find(|b| b.id == id))
            .cloned();
        if let Some(bot) = shown {
            let connected = bot.status.as_deref() == Some("connected");
            page = page.child(
                div()
                    .id("bots-current")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(format!("@{}", bot.username))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text)
                            .child(format!("@{}", bot.username)),
                    )
                    .child(div().text_sm().text_color(theme.muted).child(if connected {
                        t!("settings-bots-connected")
                    } else {
                        t!("settings-bots-not-connected")
                    })),
            );
            if bot.network_id.as_deref().is_some_and(|n| !n.is_empty()) {
                let editor = self.editor(&bot, window, cx);
                let shown_in = SettingsCtx {
                    session: self.session.clone(),
                    target: None,
                };
                editor.update(cx, |e, _| e.show_in(&shown_in));
                page = page.child(editor);
            } else {
                page = page.child(note(
                    "bots-no-connection",
                    t!("settings-bots-no-connection"),
                    theme.muted,
                    false,
                ));
            }
            page = page
                .child(self.password_block(&ctx, &bot, &theme, cx))
                .child(self.handover_block(&ctx, &bot, &theme, cx))
                .child(self.activity_block(&ctx, &theme))
                .child(self.danger_block(&ctx, &bot, &theme, cx));
        }
        page.child(self.add_block(&ctx, &capability, bots.len(), &theme, cx))
            .into_any_element()
    }
}

/// A request's answer, with a lost task as its error text.
fn joined<T>(result: Result<Result<T, ApiError>, tokio::task::JoinError>) -> Result<T, String> {
    result
        .map_err(|e| e.to_string())
        .and_then(|r| r.map_err(|e| e.to_string()))
}

/// What a failed passkey confirmation says: the texts the account view uses.
fn confirm_problem(e: Confirming) -> Option<String> {
    let status = |e: &BrowserSignInError| match e {
        BrowserSignInError::Api(ApiError::Http { status, .. }) => Some(*status),
        _ => None,
    };
    Some(match e {
        // Closed on the page: nothing to say.
        Confirming::Wait(BrowserSignInError::Cancelled) => return None,
        Confirming::Start(e) if status(&e) == Some(404) => {
            t!("settings-account-passkey-unavailable").into()
        }
        Confirming::Wait(BrowserSignInError::TimedOut) => {
            t!("settings-account-passkey-timed-out").into()
        }
        Confirming::Wait(e) if status(&e) == Some(404) => {
            t!("settings-account-passkey-expired").into()
        }
        Confirming::Start(e) | Confirming::Wait(e) => {
            t!("settings-account-passkey-failed", error = e.to_string())
        }
    })
}

/// "26 November 2026".
fn date(iso: &str) -> String {
    DateTime::parse_from_rfc3339(iso)
        .map(|d| {
            d.with_timezone(&chrono::Local)
                .format("%-d %B %Y")
                .to_string()
        })
        .unwrap_or_default()
}

fn note<T: Into<SharedString>>(
    id: &'static str,
    text: T,
    color: Hsla,
    alert: bool,
) -> impl IntoElement + use<T> {
    let text: SharedString = text.into();
    div()
        .id(id)
        .role(if alert { Role::Alert } else { Role::Status })
        .aria_label(text.clone())
        .text_sm()
        .text_color(color)
        .child(text)
        .test_support()
}
