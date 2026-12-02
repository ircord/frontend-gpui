//! Settings → Account: who you are, the password, the passkeys, logging out,
//! deleting the account, and the devices signed in to it (package S0), as the
//! web client's `AccountSettings.vue`, `PasskeySettings.vue` and
//! `DeviceSessions.vue`.
//!
//! Passkeys are listed, renamed and removed here. Adding one needs WebAuthn
//! on the server's own site, which this app cannot reach, so **Add a
//! passkey** opens the web client in the system browser; the list is read
//! again whenever the app's window becomes active while Settings is open.
//!
//! An account with a passkey can change the password or delete the account
//! with it instead of the current password, as on the web: the app opens the
//! server's confirm page in the browser and collects a confirmation for its
//! own session (`ircord_client::browser_sign_in::BrowserConfirm`).

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use gpui_kit::TestSupportExt;
use gpui_kit::component::Disableable;
use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use ircord_client::api::ApiError;
use ircord_client::api::auth::{MAX_PASSKEYS, Proof, passkey_name};
use ircord_client::browser_sign_in::{BrowserConfirm, BrowserSignInError, ConfirmFor, ReturnPage};
use ircord_client::contract as c;
use ircord_client::store::topic;

use super::{block, row};
use crate::registry::{self, SettingsCtx, SettingsGroup, SettingsRow, SettingsSection};
use crate::session::{Session, SessionEvent};
use crate::theme::{self, Theme};
use crate::ui;

/// "Log out?", with what this device alone keeps for encrypted chats (as
/// the web client's `confirmLogout`). The log-out controls ask through here
/// (the sidebar's, the foot of Settings, Settings → Account); signing this
/// device out in the device list adds the same sentences through
/// [`log_out_body`].
pub fn confirm_log_out(session: &Entity<Session>, window: &mut Window, cx: &mut App) {
    let body = log_out_body(session, t!("settings-account-log-out-body"), cx);
    let session = session.clone();
    ui::confirm::confirm(
        window,
        cx,
        ui::confirm::Confirm {
            title: t!("settings-account-log-out-title").into(),
            body,
            ok: t!("settings-account-log-out").into(),
            danger: true,
        },
        move |_, cx| session.update(cx, |s, cx| s.sign_out(cx)),
    );
}

/// `base`, then a sentence for each thing only this device keeps.
fn log_out_body(session: &Entity<Session>, base: impl Into<String>, cx: &App) -> SharedString {
    let mut body: String = base.into();
    let risk = session
        .read(cx)
        .client()
        .map(|c| c.read().e2ee.log_out_risk())
        .unwrap_or_default();
    if risk.only_reader {
        body.push(' ');
        body.push_str(t!("settings-account-log-out-only-reader"));
    }
    if risk.only_identity {
        // After the history's sentence, which already says what losing
        // the keys costs, only what to do.
        if !risk.only_reader {
            body.push(' ');
            body.push_str(t!("settings-account-log-out-only-identity"));
        }
        body.push(' ');
        body.push_str(t!("settings-account-log-out-second-device"));
    }
    body.into()
}

pub fn init(cx: &mut App) {
    registry::register(cx, |r| {
        r.settings_sections.add(
            SettingsSection::new("account", t!("settings-account"), |ctx, window, cx| {
                let view = view(ctx, window, cx);
                view.update(cx, |v, _| v.ctx = Some(ctx.clone()));
                view.into_any_element()
            })
            .group(SettingsGroup::User)
            .order(20)
            .row(
                SettingsRow::new("password", t!("settings-account-password-label"))
                    .keywords(t!("settings-account-password-keywords")),
            )
            .row(
                SettingsRow::new("passkeys", t!("settings-passkeys"))
                    .description(t!("settings-passkeys-description"))
                    .keywords(t!("settings-passkeys-keywords")),
            )
            .row(
                SettingsRow::new("log-out", t!("settings-account-log-out"))
                    .description(t!("settings-account-log-out-description"))
                    .keywords(t!("settings-account-log-out-keywords")),
            )
            .row(
                SettingsRow::new("delete-account", t!("settings-account-delete"))
                    .description(t!("settings-account-delete-description"))
                    .keywords(t!("settings-account-delete-keywords")),
            )
            .row(
                SettingsRow::new("device-sessions", t!("settings-devices-label"))
                    .description(t!("settings-devices-description"))
                    .keywords(t!("settings-devices-keywords")),
            ),
        );
    });
}

/// The account view, kept while the session lasts.
struct Account(Entity<AccountView>);
impl Global for Account {}

fn view(ctx: &SettingsCtx, window: &mut Window, cx: &mut App) -> Entity<AccountView> {
    if let Some(Account(view)) = cx.try_global::<Account>()
        && view.read(cx).session == ctx.session
    {
        return view.clone();
    }
    let view = cx.new(|cx| AccountView::new(ctx.session.clone(), window, cx));
    cx.set_global(Account(view.clone()));
    view
}

/// What reading the passkeys found.
enum PasskeyRead {
    /// The server has no registration policy: no passkeys there.
    NoPolicy,
    Off,
    List(Vec<c::Passkey>),
}

/// Something read from the server.
enum Load<T> {
    Loading,
    Failed(String),
    Ready(T),
}

pub struct AccountView {
    session: Entity<Session>,
    /// The settings context it was last drawn in, for the landing row.
    ctx: Option<SettingsCtx>,
    account: Load<c::Account>,
    devices: Load<Vec<c::Device>>,
    current: Entity<InputState>,
    new: Entity<InputState>,
    changing: bool,
    password_error: Option<String>,
    password_saved: bool,
    deleting: bool,
    delete_error: Option<String>,
    /// Whether the server has passkeys turned on: `None` until its
    /// registration policy is read.
    passkeys_on: Option<bool>,
    passkeys: Load<Vec<c::Passkey>>,
    /// A rename or removal is on its way.
    passkey_busy: bool,
    /// The newest list read: an older one answering late is dropped.
    passkey_reads: u64,
    passkey_notice: Option<String>,
    passkey_error: Option<String>,
    /// The password form asks for a passkey instead of the current password.
    use_passkey: bool,
    /// The server has no confirmation hand-off: no passkey in place of the
    /// password here.
    confirm_off: bool,
    /// A passkey confirmation under way.
    confirming: Option<Confirm>,
    /// The newest confirmation's ticket.
    confirm_tickets: u64,
    /// Devices being signed out.
    signing_out: Vec<String>,
    device_errors: HashMap<String, String>,
    notice: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl AccountView {
    fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let current = cx.new(|cx| InputState::new(window, cx).masked(true));
        let new = cx.new(|cx| InputState::new(window, cx).masked(true));
        let subscriptions = vec![
            cx.subscribe_in(&new, window, |this: &mut Self, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.change_password(window, cx);
                }
            }),
            cx.subscribe_in(&current, window, |_, _, event, _, cx| {
                if let InputEvent::Change = event {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&new, window, |_, _, event, _, cx| {
                if let InputEvent::Change = event {
                    cx.notify();
                }
            }),
            // Back from the browser, where passkeys are added: read them again.
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() && this.showing(cx) {
                    this.load_passkeys(cx);
                }
            }),
            // Another device signed in or out: read the list again.
            cx.subscribe(&session, |this, _, event: &SessionEvent, cx| {
                if let SessionEvent::Changed(changes) = event
                    && changes.topics.contains_key(topic::DEVICES)
                {
                    this.load_devices(cx);
                }
            }),
        ];
        let mut view = Self {
            session,
            ctx: None,
            account: Load::Loading,
            devices: Load::Loading,
            current,
            new,
            changing: false,
            password_error: None,
            password_saved: false,
            deleting: false,
            delete_error: None,
            passkeys_on: None,
            passkeys: Load::Loading,
            passkey_busy: false,
            passkey_reads: 0,
            passkey_notice: None,
            passkey_error: None,
            use_passkey: false,
            confirm_off: false,
            confirming: None,
            confirm_tickets: 0,
            signing_out: Vec::new(),
            device_errors: HashMap::new(),
            notice: None,
            _subscriptions: subscriptions,
        };
        view.load_account(cx);
        view.load_devices(cx);
        view.load_passkeys(cx);
        view
    }

    fn client(&self, cx: &App) -> Option<std::rc::Rc<ircord_client::Client>> {
        self.session.read(cx).client().cloned()
    }

    fn load_account(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client(cx) else {
            return;
        };
        self.account = Load::Loading;
        let task = client.request(|api| async move { api.account().await });
        cx.spawn(async move |this, cx| {
            let result = joined(task.await);
            let _ = this.update(cx, |this, cx| {
                this.account = match result {
                    Ok(Some(account)) => Load::Ready(account),
                    Ok(None) => Load::Failed(ApiError::Unauthorized.to_string()),
                    Err(e) => Load::Failed(e),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether Settings is open, so this page may be showing.
    fn showing(&self, cx: &App) -> bool {
        self.session.read(cx).route() == Some(crate::route::Route::Settings)
    }

    /// Read whether the server has passkeys on (once), then the account's
    /// passkeys. A list already shown stays when reading it again fails; with
    /// none shown, the group says why and offers to try again. A server
    /// without the policy route (404) has no passkeys and shows no group.
    fn load_passkeys(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client(cx) else {
            return;
        };
        self.passkey_reads += 1;
        let read = self.passkey_reads;
        let known = self.passkeys_on;
        let task = client.request(move |api| async move {
            let on = match known {
                Some(on) => on,
                None => match api.registration().await {
                    Ok(policy) => policy.passkeys,
                    Err(ApiError::Http { status: 404, .. }) => return Ok(PasskeyRead::NoPolicy),
                    Err(e) => return Err(e),
                },
            };
            Ok(if on {
                PasskeyRead::List(api.passkeys().await?.passkeys)
            } else {
                PasskeyRead::Off
            })
        });
        cx.spawn(async move |this, cx| {
            let result = joined(task.await);
            let _ = this.update(cx, |this, cx| {
                if read != this.passkey_reads {
                    return;
                }
                match result {
                    Ok(PasskeyRead::NoPolicy) => log::warn!("no registration policy"),
                    Ok(PasskeyRead::Off) => this.passkeys_on = Some(false),
                    Ok(PasskeyRead::List(list)) => {
                        this.passkeys_on = Some(true);
                        this.passkeys = Load::Ready(list);
                    }
                    Err(e) if !matches!(this.passkeys, Load::Ready(_)) => {
                        this.passkeys = Load::Failed(e)
                    }
                    Err(e) => log::warn!("passkeys: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Open the web client at Add a passkey (`ServerAddress::add_passkey_page`;
    /// an older one shows its home page); the list is read again when this
    /// window is active again.
    fn add_passkey(&mut self, cx: &mut Context<Self>) {
        let Some(server) = self.session.read(cx).server().cloned() else {
            return;
        };
        self.passkey_error = None;
        self.passkey_notice = Some(t!("settings-passkeys-add-in-browser").into());
        cx.open_url(server.add_passkey_page().as_str());
        cx.notify();
    }

    fn ask_rename(&mut self, passkey: c::Passkey, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity();
        ui::prompt::prompt(
            window,
            cx,
            ui::prompt::Prompt {
                title: t!("settings-passkeys-rename-title").into(),
                label: t!("settings-passkeys-name").into(),
                initial: passkey.name.clone(),
                ok: t!("settings-passkeys-save").into(),
            },
            move |typed, _, cx| {
                let name = passkey_name(&typed);
                if name.is_empty() || name == passkey.name {
                    return;
                }
                let id = passkey.id.clone();
                this.update(cx, |v, cx| v.rename_passkey(id, name, cx));
            },
        );
    }

    fn rename_passkey(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        let Some(client) = self.client(cx) else {
            return;
        };
        self.begin_passkey_change(cx);
        let task = client.request(move |api| async move { api.rename_passkey(&id, &name).await });
        cx.spawn(async move |this, cx| {
            let result = joined(task.await);
            let _ = this.update(cx, |this, cx| {
                let notice = result
                    .as_ref()
                    .map(|saved| t!("settings-passkeys-renamed", name = saved.name.clone()));
                this.end_passkey_change(notice.map_err(Clone::clone), cx);
            });
        })
        .detach();
    }

    fn ask_remove(&mut self, passkey: c::Passkey, window: &mut Window, cx: &mut Context<Self>) {
        let list = match &self.passkeys {
            Load::Ready(list) => list.as_slice(),
            _ => &[],
        };
        let body = passkey_remove_warning(list, &passkey);
        let this = cx.entity();
        ui::confirm::confirm(
            window,
            cx,
            ui::confirm::Confirm {
                title: t!(
                    "settings-passkeys-remove-title",
                    name = passkey.name.clone()
                )
                .into(),
                body: body.into(),
                ok: t!("settings-passkeys-remove").into(),
                danger: true,
            },
            move |_, cx| this.update(cx, |v, cx| v.remove_passkey(passkey.clone(), cx)),
        );
    }

    fn remove_passkey(&mut self, passkey: c::Passkey, cx: &mut Context<Self>) {
        let Some(client) = self.client(cx) else {
            return;
        };
        // Its wrap of the identity key, if it has one (the list may be older
        // than a turn-on elsewhere), goes with it: the encryption engine is
        // told first, so it does not report the passkeys as vanished.
        if let Some(engine) = crate::features::encryption::engine(&self.session, cx) {
            engine.turn_off_passkey(&passkey.id);
        }
        self.begin_passkey_change(cx);
        let id = passkey.id.clone();
        let task = client.request(move |api| async move { api.remove_passkey(&id).await });
        cx.spawn(async move |this, cx| {
            let result = joined(task.await);
            let _ = this.update(cx, |this, cx| {
                let notice = result.map(|_| t!("settings-passkeys-removed", name = passkey.name));
                this.end_passkey_change(notice, cx);
            });
        })
        .detach();
    }

    fn begin_passkey_change(&mut self, cx: &mut Context<Self>) {
        self.passkey_busy = true;
        self.passkey_error = None;
        self.passkey_notice = None;
        cx.notify();
    }

    /// A rename or removal answered: say so, and read the list again (also
    /// in Settings → Encryption, which lists the same passkeys).
    fn end_passkey_change(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        self.passkey_busy = false;
        match result {
            Ok(notice) => self.passkey_notice = Some(notice),
            Err(e) => self.passkey_error = Some(t!("settings-passkeys-failed", error = e)),
        }
        if let Some(engine) = crate::features::encryption::engine(&self.session, cx) {
            engine.want_passkeys();
        }
        self.load_passkeys(cx);
        cx.notify();
    }

    fn load_devices(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client(cx) else {
            return;
        };
        let task = client.request(|api| async move { api.devices().await });
        cx.spawn(async move |this, cx| {
            let result = joined(task.await);
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(devices) => this.devices = Load::Ready(devices),
                    // Keep a list already shown; say why only when there is none.
                    Err(e) if !matches!(this.devices, Load::Ready(_)) => {
                        this.devices = Load::Failed(e)
                    }
                    Err(e) => log::warn!("devices: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether the password change and the deletion offer a passkey: the
    /// account has one, and the server can hand a confirmation to the app.
    fn passkey_offered(&self) -> bool {
        !self.confirm_off
            && self.passkeys_on == Some(true)
            && matches!(&self.passkeys, Load::Ready(list) if !list.is_empty())
    }

    fn with_passkey(&self) -> bool {
        self.use_passkey && self.passkey_offered()
    }

    fn change_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.current.read(cx).value().to_string();
        let new = self.new.read(cx).value().to_string();
        let with_passkey = self.with_passkey();
        if self.changing || (current.is_empty() && !with_passkey) {
            return;
        }
        self.password_saved = false;
        if let Some(problem) = password_problem(&new) {
            self.password_error = Some(problem.into());
            cx.notify();
            return;
        }
        if with_passkey {
            self.password_error = None;
            self.confirm_with_passkey(ConfirmFor::Password, Some(new), window, cx);
            return;
        }
        let Some(client) = self.client(cx) else {
            return;
        };
        self.changing = true;
        self.password_error = None;
        cx.notify();
        let task =
            client.request(move |api| async move { api.change_password(&current, &new).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = joined(task.await);
            let _ = this.update_in(cx, |this, window, cx| {
                this.changing = false;
                match result {
                    Ok(()) => {
                        this.password_saved = true;
                        for field in [&this.current, &this.new] {
                            field.update(cx, |f, cx| f.set_value("", window, cx));
                        }
                    }
                    Err(e) => this.password_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Confirm with a passkey in the browser, then change the password to
    /// `new` or delete the account with that confirmation. Cancel stops the
    /// wait for the browser; once the browser has confirmed, the change is
    /// sent and there is nothing left to cancel.
    fn confirm_with_passkey(
        &mut self,
        purpose: ConfirmFor,
        new: Option<String>,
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
            purpose,
            ticket,
            wait: Some(task.abort_handle()),
        });
        // The account view starts only its own two purposes.
        match purpose {
            ConfirmFor::Password => self.password_error = None,
            ConfirmFor::DeleteAccount => self.delete_error = None,
            _ => {}
        }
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
            let confirmation = match task.await {
                Ok(Ok(confirmation)) => confirmation,
                other => {
                    let result = other.map(|r| r.map(|_| ()));
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.confirmed(ticket, purpose, result, window, cx)
                    });
                    return;
                }
            };
            // The browser confirmed: send the change, with no Cancel.
            let send = this.update_in(cx, |this, _, cx| {
                let confirm = this.confirming.as_mut().filter(|c| c.ticket == ticket)?;
                confirm.wait = None;
                match purpose {
                    ConfirmFor::Password => this.changing = true,
                    ConfirmFor::DeleteAccount => this.deleting = true,
                    _ => {}
                }
                cx.notify();
                Some(runtime.spawn(async move {
                    let proof = Proof::Passkey(&confirmation);
                    match new {
                        Some(new) => api.change_password_by(proof, &new).await,
                        None => api.delete_account_by(proof).await,
                    }
                    .map_err(Confirming::Send)
                }))
            });
            let Ok(Some(send)) = send else {
                return;
            };
            let result = send.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.confirmed(ticket, purpose, result, window, cx)
            });
        })
        .detach();
    }

    /// Whether `ticket` is the passkey confirmation under way: one cancelled
    /// or replaced since changes nothing.
    fn is_current(&self, ticket: u64) -> bool {
        self.confirming.as_ref().is_some_and(|c| c.ticket == ticket)
    }

    /// The passkey confirmation ended: say how, as the password would.
    fn confirmed(
        &mut self,
        ticket: u64,
        purpose: ConfirmFor,
        result: Result<Result<(), Confirming>, tokio::task::JoinError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_current(ticket) {
            return;
        }
        self.confirming = None;
        self.changing = false;
        self.deleting = false;
        let error = match result {
            Err(e) if e.is_cancelled() => None,
            Err(e) => Some(e.to_string()),
            Ok(Ok(())) => {
                match purpose {
                    ConfirmFor::Password => {
                        self.password_saved = true;
                        self.use_passkey = false;
                        for field in [&self.current, &self.new] {
                            field.update(cx, |f, cx| f.set_value("", window, cx));
                        }
                    }
                    ConfirmFor::DeleteAccount => self.session.update(cx, |s, cx| s.sign_out(cx)),
                    _ => {}
                }
                None
            }
            Ok(Err(e)) => self.confirm_problem(e, cx),
        };
        match purpose {
            ConfirmFor::Password => self.password_error = error,
            ConfirmFor::DeleteAccount => self.delete_error = error,
            _ => {}
        }
        cx.notify();
    }

    fn confirm_problem(&mut self, e: Confirming, cx: &mut Context<Self>) -> Option<String> {
        let status = |e: &BrowserSignInError| match e {
            BrowserSignInError::Api(ApiError::Http { status, .. }) => Some(*status),
            _ => None,
        };
        Some(match e {
            // Closed on the page: nothing to say.
            Confirming::Wait(BrowserSignInError::Cancelled) => return None,
            Confirming::Start(e) if status(&e) == Some(404) => {
                self.confirm_off = true;
                self.use_passkey = false;
                t!("settings-account-passkey-unavailable").into()
            }
            // No passkey any more, or too many confirmations waiting: the
            // server says which. The list shows whether any are left.
            Confirming::Start(e) if status(&e) == Some(409) => {
                self.load_passkeys(cx);
                t!("settings-account-passkey-failed", error = e.to_string())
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
            // What the server says of the change itself, as with a password.
            Confirming::Send(e) => e.to_string(),
        })
    }

    /// Stop waiting for the browser; its loopback listener goes with it.
    /// Once the browser has confirmed there is no wait left to stop.
    fn cancel_confirm(&mut self, cx: &mut Context<Self>) {
        if let Some(wait) = self.confirming.as_ref().and_then(|c| c.wait.clone()) {
            wait.abort();
            self.confirming = None;
            cx.notify();
        }
    }

    /// Waiting for the browser (not yet sending) for `purpose`.
    fn waiting_for(&self, purpose: ConfirmFor) -> bool {
        self.confirming
            .as_ref()
            .is_some_and(|c| c.purpose == purpose && c.wait.is_some())
    }

    fn log_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        confirm_log_out(&self.session, window, cx);
    }

    fn ask_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let passkey = self.passkey_offered() && self.confirming.is_none();
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let this = cx.entity();
        let focus = std::cell::Cell::new(true);
        ui::dialog::open(
            window,
            cx,
            t!("settings-account-delete-title"),
            move |dialog, window, cx| {
                if focus.replace(false) {
                    password.focus_handle(cx).focus(window, cx);
                }
                let theme = theme::get(cx).clone();
                let (this, password2, this2) = (this.clone(), password.clone(), this.clone());
                dialog
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted)
                                    .child(t!("settings-account-delete-body")),
                            )
                            .child(ui::field::field(
                                t!("settings-account-current-password"),
                                Input::new(&password)
                                    .id("delete-password")
                                    .aria_label(t!("settings-account-current-password")),
                                &theme,
                            )),
                    )
                    .footer(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("delete-cancel")
                                    .label(t!("core-cancel"))
                                    .on_click(|_, window, cx| ui::dialog::close(window, cx)),
                            )
                            .when(passkey, |d| {
                                d.child(
                                    Button::new("delete-passkey")
                                        .label(t!("settings-account-use-passkey"))
                                        .on_click(move |_, window, cx| {
                                            ui::dialog::close(window, cx);
                                            this2.update(cx, |v, cx| {
                                                v.confirm_with_passkey(
                                                    ConfirmFor::DeleteAccount,
                                                    None,
                                                    window,
                                                    cx,
                                                )
                                            });
                                        }),
                                )
                            })
                            .child(
                                Button::new("delete-confirm")
                                    .danger()
                                    .label(t!("settings-account-delete"))
                                    .on_click(move |_, window, cx| {
                                        let typed = password2.read(cx).value().to_string();
                                        if typed.is_empty() {
                                            return;
                                        }
                                        ui::dialog::close(window, cx);
                                        this.update(cx, |v, cx| v.delete(typed, cx));
                                    }),
                            ),
                    )
            },
        );
    }

    fn delete(&mut self, password: String, cx: &mut Context<Self>) {
        let Some(client) = self.client(cx) else {
            return;
        };
        self.deleting = true;
        self.delete_error = None;
        cx.notify();
        let task = client.request(move |api| async move { api.delete_account(&password).await });
        cx.spawn(async move |this, cx| {
            let result = joined(task.await);
            let _ = this.update(cx, |this, cx| {
                this.deleting = false;
                match result {
                    Ok(()) => this.session.update(cx, |s, cx| s.sign_out(cx)),
                    Err(e) => this.delete_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ask_sign_out(&mut self, device: c::Device, window: &mut Window, cx: &mut Context<Self>) {
        let name = device_name(&device);
        let confirm = if device.current {
            ui::confirm::Confirm {
                title: t!("settings-devices-sign-out-this-title").into(),
                body: log_out_body(&self.session, t!("settings-devices-sign-out-this-body"), cx),
                ok: t!("settings-devices-sign-out").into(),
                danger: true,
            }
        } else {
            ui::confirm::Confirm {
                title: t!("settings-devices-sign-out-other-title", name = name).into(),
                body: t!("settings-devices-sign-out-other-body").into(),
                ok: t!("settings-devices-sign-out-other-confirm").into(),
                danger: true,
            }
        };
        let this = cx.entity();
        ui::confirm::confirm(window, cx, confirm, move |_, cx| {
            this.update(cx, |v, cx| v.sign_out_device(device.clone(), cx))
        });
    }

    fn sign_out_device(&mut self, device: c::Device, cx: &mut Context<Self>) {
        let Some(client) = self.client(cx) else {
            return;
        };
        let name = device_name(&device);
        self.signing_out.push(device.id.clone());
        self.device_errors.remove(&device.id);
        self.notice = None;
        cx.notify();
        let id = device.id.clone();
        let task = client.request(move |api| async move { api.sign_out_device(&id).await });
        cx.spawn(async move |this, cx| {
            let result = joined(task.await);
            let _ = this.update(cx, |this, cx| {
                this.signing_out.retain(|d| d != &device.id);
                match result {
                    Ok(_) if device.current => {
                        return this.session.update(cx, |s, cx| s.sign_out(cx));
                    }
                    Ok(true) => this.notice = Some(t!("settings-devices-signed-out", name = name)),
                    Ok(false) => {
                        this.notice = Some(t!("settings-devices-already-signed-out", name = name))
                    }
                    Err(e) => {
                        this.device_errors.insert(
                            device.id.clone(),
                            t!("settings-devices-sign-out-failed", name = name, error = e),
                        );
                    }
                }
                this.load_devices(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

/// A request's answer, with a lost task as its error text.
fn joined<T>(result: Result<Result<T, ApiError>, tokio::task::JoinError>) -> Result<T, String> {
    result
        .map_err(|e| e.to_string())
        .and_then(|r| r.map_err(|e| e.to_string()))
}

/// Why the server would refuse a new password, checked before sending.
pub fn password_problem(password: &str) -> Option<&'static str> {
    if password.chars().count() < 8 {
        Some(t!("settings-account-password-short"))
    } else if password.chars().any(char::is_whitespace) {
        Some(t!("settings-account-password-spaces"))
    } else {
        None
    }
}

/// "Firefox on Linux"; the device's own name when it has one. The server
/// does not know this app's user agent, so this device is "IRCord on Linux".
pub fn device_name(d: &c::Device) -> String {
    if !d.name.is_empty() {
        return d.name.clone();
    }
    let browser = if d.browser.is_empty() && d.current {
        t!("core-app-name")
    } else {
        d.browser.as_str()
    };
    match (browser.is_empty(), d.os.is_empty()) {
        (false, false) => t!(
            "settings-devices-browser-on-os",
            browser = browser,
            os = d.os
        ),
        (false, true) => browser.to_string(),
        (true, false) => d.os.clone(),
        (true, true) => t!("settings-devices-unknown-browser").into(),
    }
}

/// "just now", "5 min ago", "2 wk ago".
pub fn ago(iso: &str, now: DateTime<Utc>) -> String {
    let Ok(then) = DateTime::parse_from_rfc3339(iso) else {
        return t!("settings-devices-unknown").into();
    };
    let seconds = (now - then.with_timezone(&Utc)).num_seconds().max(0);
    const STEPS: [(i64, &str); 6] = [
        (60, "minutes"),
        (3600, "hours"),
        (86_400, "days"),
        (7 * 86_400, "weeks"),
        (30 * 86_400, "months"),
        (365 * 86_400, "years"),
    ];
    if seconds < 60 {
        return t!("settings-devices-just-now").into();
    }
    let (size, unit) = STEPS
        .iter()
        .rev()
        .find(|(size, _)| seconds >= *size)
        .copied()
        .unwrap_or(STEPS[0]);
    let n = seconds / size;
    match unit {
        "minutes" => t!("settings-devices-minutes-ago", n = n),
        "hours" => t!("settings-devices-hours-ago", n = n),
        "days" => t!("settings-devices-days-ago", n = n),
        "weeks" => t!("settings-devices-weeks-ago", n = n),
        "months" => t!("settings-devices-months-ago", n = n),
        _ => t!("settings-devices-years-ago", n = n),
    }
}

/// How recently the device showed signs of life.
pub fn presence(d: &c::Device, now: DateTime<Utc>) -> String {
    if d.active {
        return t!("settings-devices-active-now").into();
    }
    if d.status == c::DeviceStatus::Connected {
        return t!("settings-devices-connected-now").into();
    }
    match &d.last_seen_at {
        Some(at) => t!("settings-devices-last-seen", time = ago(at, now)),
        None => t!("settings-devices-last-seen-unknown").into(),
    }
}

/// What removing `passkey` from `list` (the passkeys shown) asks.
pub fn passkey_remove_warning(list: &[c::Passkey], passkey: &c::Passkey) -> String {
    let last = list.len() == 1 && list[0].id == passkey.id;
    passkey_remove_body(last, passkey.encryption)
}

/// What removing a passkey asks, as the web client words it: the last
/// passkey leaves only the password, and one that adds devices to encrypted
/// chats takes that with it.
pub fn passkey_remove_body(last: bool, encryption: bool) -> String {
    let body = if last {
        t!("settings-passkeys-remove-last-body")
    } else {
        t!("settings-passkeys-remove-body")
    };
    if encryption {
        format!("{body} {}", t!("settings-passkeys-remove-encryption-body"))
    } else {
        body.to_string()
    }
}

/// "Added 3 November 2026 · last used 21 November 2026 · syncs between
/// devices", as the web client lists a passkey.
pub fn passkey_details(p: &c::Passkey) -> String {
    let mut parts = vec![t!("settings-passkeys-added", date = date(&p.created_at))];
    parts.push(match &p.last_used_at {
        Some(at) => t!("settings-passkeys-last-used", date = date(at)),
        None => t!("settings-passkeys-never-used").to_string(),
    });
    if p.synced {
        parts.push(t!("settings-passkeys-synced").to_string());
    }
    if p.encryption {
        parts.push(t!("settings-passkeys-encryption").to_string());
    }
    parts.join(" · ")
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

/// The device's type; this app, which the server cannot tell from its user
/// agent, is a desktop.
fn form_factor(d: &c::Device) -> &'static str {
    match d.form_factor {
        c::DeviceFormFactor::UnknownValue | c::DeviceFormFactor::Unknown if d.current => {
            t!("settings-devices-type-desktop")
        }
        c::DeviceFormFactor::Desktop => t!("settings-devices-type-desktop"),
        c::DeviceFormFactor::Phone => t!("settings-devices-type-phone"),
        c::DeviceFormFactor::Tablet => t!("settings-devices-type-tablet"),
        _ => t!("settings-devices-type-unknown"),
    }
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

/// A passkey confirmation under way.
struct Confirm {
    purpose: ConfirmFor,
    ticket: u64,
    /// Stops the wait for the browser; `None` once the browser has confirmed
    /// and the change is being sent.
    wait: Option<tokio::task::AbortHandle>,
}

/// Where a passkey confirmation failed.
#[derive(Debug)]
enum Confirming {
    /// Starting the hand-off.
    Start(BrowserSignInError),
    /// Waiting for the browser, or collecting the confirmation.
    Wait(BrowserSignInError),
    /// The change itself, with the confirmation.
    Send(ApiError),
}

impl Render for AccountView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::get(cx).clone();
        let ctx = self.ctx.clone().unwrap_or(SettingsCtx {
            session: self.session.clone(),
            target: None,
        });
        div()
            .id("account-settings")
            .flex()
            .flex_col()
            .gap_4()
            .child(self.summary(&theme, cx))
            .child(self.password(&ctx, &theme, cx))
            .when_some(self.passkeys_block(&ctx, &theme, cx), |d, block| {
                d.child(block)
            })
            .child(self.session_rows(&ctx, &theme, cx))
            .child(self.devices(&ctx, &theme, cx))
    }
}

impl AccountView {
    fn summary(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        match &self.account {
            Load::Loading => note(
                "account-summary",
                t!("settings-account-loading"),
                theme.muted,
                false,
            )
            .into_any_element(),
            Load::Failed(e) => div()
                .flex()
                .items_center()
                .gap_3()
                .child(note(
                    "account-summary",
                    t!("settings-account-load-failed", error = e),
                    theme.danger,
                    true,
                ))
                .child(
                    Button::new("account-retry")
                        .small()
                        .label(t!("settings-account-retry"))
                        .on_click(cx.listener(|this, _, _, cx| this.load_account(cx))),
                )
                .into_any_element(),
            Load::Ready(account) => {
                let text = t!(
                    "settings-account-summary",
                    created = date(&account.created_at),
                    expires = date(&account.expires_at)
                );
                div()
                    .id("account-summary")
                    .test_support()
                    .role(Role::Group)
                    .aria_label(SharedString::from(account.username.clone()))
                    .p_3()
                    .rounded_md()
                    .bg(theme.sidebar)
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(ui::icon::icon(ui::icon::IconName::User, theme.accent))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme.text)
                                    .child(account.username.clone()),
                            )
                            .child(div().text_sm().text_color(theme.muted).child(text)),
                    )
                    .into_any_element()
            }
        }
    }

    fn password(
        &self,
        ctx: &SettingsCtx,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let offered = self.passkey_offered();
        let with_passkey = self.with_passkey();
        let ready = (with_passkey || !self.current.read(cx).value().is_empty())
            && self.new.read(cx).value().chars().count() >= 8
            && !self.changing
            && self.confirming.is_none();
        let mut form = div().max_w(px(420.)).flex().flex_col().gap_2();
        form = if with_passkey {
            form.child(note(
                "password-passkey-hint",
                t!("settings-account-passkey-hint"),
                theme.muted,
                false,
            ))
        } else {
            form.child(ui::field::field(
                t!("settings-account-current-password"),
                Input::new(&self.current)
                    .id("current-password")
                    .aria_label(t!("settings-account-current-password")),
                theme,
            ))
        };
        if offered {
            form = form.child(
                div().child(
                    Button::new("password-use-passkey")
                        .small()
                        .ghost()
                        .label(if with_passkey {
                            t!("settings-account-use-password")
                        } else {
                            t!("settings-account-use-passkey")
                        })
                        .disabled(self.changing || self.confirming.is_some())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.use_passkey = !this.use_passkey;
                            this.password_error = None;
                            cx.notify();
                        })),
                ),
            );
        }
        form = form
            .child(ui::field::field(
                t!("settings-account-new-password"),
                Input::new(&self.new)
                    .id("new-password")
                    .aria_label(t!("settings-account-new-password")),
                theme,
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.faint)
                    .child(t!("settings-account-new-password-help")),
            );
        if self.waiting_for(ConfirmFor::Password) {
            form = form.child(self.waiting(ConfirmFor::Password, theme, cx));
        }
        if let Some(error) = &self.password_error {
            form = form.child(note("password-error", error.clone(), theme.danger, true));
        }
        if self.password_saved {
            form = form.child(note(
                "password-saved",
                t!("settings-account-password-changed"),
                theme.online,
                false,
            ));
        }
        form = form.child(
            div().flex().justify_end().child(
                Button::new("change-password")
                    .primary()
                    .small()
                    .label(if self.changing {
                        t!("settings-account-changing-password")
                    } else {
                        t!("settings-account-change-password")
                    })
                    .disabled(!ready)
                    .on_click(cx.listener(|this, _, window, cx| this.change_password(window, cx))),
            ),
        );
        block(
            ctx,
            "password",
            t!("settings-account-password"),
            form,
            theme,
        )
    }

    /// Waiting for the browser's passkey confirmation, with Cancel.
    fn waiting(
        &self,
        purpose: ConfirmFor,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (note_id, cancel_id) = match purpose {
            ConfirmFor::Password => ("password-passkey-waiting", "password-passkey-cancel"),
            ConfirmFor::DeleteAccount => ("delete-passkey-waiting", "delete-passkey-cancel"),
            _ => ("password-passkey-waiting", "password-passkey-cancel"),
        };
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(note(
                note_id,
                t!("settings-account-passkey-waiting"),
                theme.muted,
                false,
            ))
            .child(
                Button::new(cancel_id)
                    .small()
                    .label(t!("core-cancel"))
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_confirm(cx))),
            )
    }

    /// The Passkeys group: `None` until the server says whether it has
    /// passkeys on, a line saying so when it has them off.
    fn passkeys_block(
        &self,
        ctx: &SettingsCtx,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let on = match (self.passkeys_on, &self.passkeys) {
            (Some(on), _) => on,
            // The policy could not be read: say why, with Try again.
            (None, Load::Failed(_)) => true,
            (None, _) => return None,
        };
        let mut body = div().flex().flex_col().gap_2();
        if !on {
            body = body.child(note(
                "passkeys-status",
                t!("settings-passkeys-off"),
                theme.muted,
                false,
            ));
            return Some(
                block(ctx, "passkeys", t!("settings-passkeys"), body, theme).into_any_element(),
            );
        }
        body = body.child(
            div()
                .text_sm()
                .text_color(theme.muted)
                .child(t!("settings-passkeys-intro")),
        );
        let count = match &self.passkeys {
            Load::Loading => {
                body = body.child(note(
                    "passkeys-status",
                    t!("settings-passkeys-loading"),
                    theme.muted,
                    false,
                ));
                None
            }
            Load::Failed(e) => {
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(note(
                            "passkeys-status",
                            t!("settings-passkeys-load-failed", error = e),
                            theme.danger,
                            true,
                        ))
                        .child(
                            Button::new("passkeys-retry")
                                .small()
                                .label(t!("settings-account-retry"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.passkeys = Load::Loading;
                                    this.load_passkeys(cx);
                                    cx.notify();
                                })),
                        ),
                );
                None
            }
            Load::Ready(list) if list.is_empty() => {
                body = body.child(note(
                    "passkeys-status",
                    t!("settings-passkeys-none"),
                    theme.muted,
                    false,
                ));
                Some(0)
            }
            Load::Ready(list) => {
                let mut rows = div()
                    .id("passkey-list")
                    .test_support()
                    .role(Role::List)
                    .aria_label(t!("settings-passkeys-list"))
                    .flex()
                    .flex_col()
                    .gap_1();
                for passkey in list {
                    rows = rows.child(self.passkey_row(passkey, theme, cx));
                }
                body = body.child(rows);
                Some(list.len())
            }
        };
        if count == Some(1) {
            body = body.child(note(
                "passkeys-add-second",
                t!("settings-passkeys-add-second"),
                theme.muted,
                false,
            ));
        }
        if let Some(count) = count {
            body = body.child(
                div().flex().justify_end().child(
                    Button::new("add-passkey")
                        .primary()
                        .small()
                        .icon(ui::icon::IconName::ExternalLink)
                        .label(t!("settings-passkeys-add"))
                        .disabled(self.passkey_busy || count >= MAX_PASSKEYS)
                        .on_click(cx.listener(|this, _, _, cx| this.add_passkey(cx))),
                ),
            );
        }
        if let Some(notice) = &self.passkey_notice {
            body = body.child(note("passkeys-notice", notice.clone(), theme.muted, false));
        }
        if let Some(error) = &self.passkey_error {
            body = body.child(note("passkeys-error", error.clone(), theme.danger, true));
        }
        Some(block(ctx, "passkeys", t!("settings-passkeys"), body, theme).into_any_element())
    }

    fn passkey_row(
        &self,
        passkey: &c::Passkey,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = passkey.id.clone();
        let (renamed, removed) = (passkey.clone(), passkey.clone());
        let details = SharedString::from(passkey_details(passkey));
        div()
            .id(ElementId::Name(format!("passkey-{id}").into()))
            .role(Role::ListItem)
            .aria_label(SharedString::from(passkey.name.clone()))
            .px_3()
            .py_2()
            .rounded_md()
            .bg(theme.input)
            .flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text)
                            .child(passkey.name.clone()),
                    )
                    .child(
                        div()
                            .id(ElementId::Name(format!("passkey-{id}-details").into()))
                            .aria_label(details.clone())
                            .text_sm()
                            .text_color(theme.muted)
                            .child(details)
                            .test_support(),
                    ),
            )
            .child(
                Button::new(ElementId::Name(format!("rename-passkey-{id}").into()))
                    .small()
                    .label(t!("settings-passkeys-rename"))
                    .tooltip(SharedString::from(t!(
                        "settings-passkeys-rename-named",
                        name = passkey.name.clone()
                    )))
                    .disabled(self.passkey_busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.ask_rename(renamed.clone(), window, cx)
                    })),
            )
            .child(
                Button::new(ElementId::Name(format!("remove-passkey-{id}").into()))
                    .small()
                    .label(t!("settings-passkeys-remove"))
                    .tooltip(SharedString::from(t!(
                        "settings-passkeys-remove-named",
                        name = passkey.name.clone()
                    )))
                    .disabled(self.passkey_busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.ask_remove(removed.clone(), window, cx)
                    })),
            )
            .test_support()
    }

    fn session_rows(&self, ctx: &SettingsCtx, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let mut rows = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text)
                    .child(t!("settings-account-session")),
            )
            .child(row(
                ctx,
                "log-out",
                t!("settings-account-log-out"),
                Some(t!("settings-account-log-out-description").into()),
                Button::new("log-out-button")
                    .small()
                    .label(t!("settings-account-log-out"))
                    .on_click(cx.listener(|this, _, window, cx| this.log_out(window, cx))),
                theme,
            ))
            .child(row(
                ctx,
                "delete-account",
                t!("settings-account-delete"),
                Some(t!("settings-account-delete-description").into()),
                Button::new("delete-account-button")
                    .danger()
                    .small()
                    .label(if self.deleting {
                        t!("settings-account-deleting")
                    } else {
                        t!("settings-account-delete")
                    })
                    .disabled(self.deleting || self.confirming.is_some())
                    .on_click(cx.listener(|this, _, window, cx| this.ask_delete(window, cx))),
                theme,
            ));
        if self.waiting_for(ConfirmFor::DeleteAccount) {
            rows = rows.child(self.waiting(ConfirmFor::DeleteAccount, theme, cx));
        }
        if let Some(error) = &self.delete_error {
            rows = rows.child(note("delete-error", error.clone(), theme.danger, true));
        }
        rows
    }

    fn devices(
        &self,
        ctx: &SettingsCtx,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let mut body = div().flex().flex_col().gap_2().child(
            div()
                .text_sm()
                .text_color(theme.muted)
                .child(t!("settings-devices-intro")),
        );
        if let Some(notice) = &self.notice {
            body = body.child(note("devices-notice", notice.clone(), theme.muted, false));
        }
        body = match &self.devices {
            Load::Loading => body.child(note(
                "devices-status",
                t!("settings-devices-loading"),
                theme.muted,
                false,
            )),
            Load::Failed(e) => body.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(note(
                        "devices-status",
                        t!("settings-devices-load-failed", error = e),
                        theme.danger,
                        true,
                    ))
                    .child(
                        Button::new("devices-retry")
                            .small()
                            .label(t!("settings-account-retry"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.devices = Load::Loading;
                                this.load_devices(cx);
                                cx.notify();
                            })),
                    ),
            ),
            Load::Ready(devices) if devices.is_empty() => body.child(note(
                "devices-status",
                t!("settings-devices-none"),
                theme.muted,
                false,
            )),
            Load::Ready(devices) => {
                let now = Utc::now();
                let mut list = div()
                    .id("device-list")
                    .test_support()
                    .role(Role::List)
                    .aria_label(t!("settings-devices-label"))
                    .flex()
                    .flex_col()
                    .gap_1();
                for device in devices {
                    list = list.child(self.device_row(device, now, theme, cx));
                }
                body.child(list)
            }
        };
        block(ctx, "device-sessions", t!("settings-devices"), body, theme)
    }

    fn device_row(
        &self,
        device: &c::Device,
        now: DateTime<Utc>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let name = device_name(device);
        let label: SharedString = if device.current {
            t!("settings-devices-current-row", name = name).into()
        } else {
            name.clone().into()
        };
        let browser = [device.browser.as_str(), device.os.as_str()]
            .iter()
            .filter(|s| !s.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(" · ");
        let browser = if browser.is_empty() {
            t!("settings-devices-unknown").to_string()
        } else {
            browser
        };
        let details = format!(
            "{} · {}",
            presence(device, now),
            t!(
                "settings-devices-signed-in",
                time = ago(&device.signed_in_at, now)
            ),
        );
        let busy = self.signing_out.contains(&device.id);
        let id = device.id.clone();
        let sign_out_label: SharedString = if device.current {
            t!("settings-devices-sign-out").into()
        } else {
            t!("settings-devices-sign-out-named", name = name).into()
        };
        let d = device.clone();
        div()
            .id(ElementId::Name(format!("device-{id}").into()))
            .role(Role::ListItem)
            .aria_label(label)
            .px_3()
            .py_2()
            .rounded_md()
            .bg(theme.input)
            .flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text)
                                    .child(name),
                            )
                            .when(device.current, |d| {
                                d.child(
                                    div()
                                        .px_1p5()
                                        .rounded_md()
                                        .bg(theme.selected)
                                        .text_xs()
                                        .text_color(theme.text)
                                        .child(t!("settings-devices-this-device")),
                                )
                            }),
                    )
                    .child(div().text_sm().text_color(theme.muted).child(details))
                    .when(device.focal, |d| {
                        d.child(
                            div()
                                .text_sm()
                                .text_color(theme.muted)
                                .child(t!("settings-devices-selected")),
                        )
                    })
                    .child(div().text_sm().text_color(theme.faint).child(t!(
                        "settings-devices-details",
                        browser = browser,
                        kind = form_factor(device)
                    )))
                    .when_some(self.device_errors.get(&device.id), |d, error| {
                        d.child(
                            div()
                                .text_sm()
                                .text_color(theme.danger)
                                .child(error.clone()),
                        )
                    }),
            )
            .child(
                Button::new(ElementId::Name(format!("sign-out-{id}").into()))
                    .small()
                    .when(device.current, |b| b.danger())
                    .label(if busy {
                        t!("settings-devices-signing-out")
                    } else {
                        t!("settings-devices-sign-out")
                    })
                    .tooltip(sign_out_label)
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.ask_sign_out(d.clone(), window, cx)
                    })),
            )
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DateTime, Utc, ago, c, device_name, passkey_details, passkey_remove_body,
        passkey_remove_warning, password_problem,
    };

    fn device(browser: &str, os: &str, name: &str) -> c::Device {
        c::Device {
            browser: browser.into(),
            os: os.into(),
            name: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn device_names() {
        assert_eq!(
            device_name(&device("Firefox", "Linux", "")),
            "Firefox on Linux"
        );
        assert_eq!(device_name(&device("", "Android", "")), "Android");
        assert_eq!(device_name(&device("", "", "")), "Unknown browser");
        assert_eq!(device_name(&device("Firefox", "Linux", "Laptop")), "Laptop");
        let mut here = device("", "Linux", "");
        here.current = true;
        assert_eq!(device_name(&here), "IRCord on Linux");
    }

    #[test]
    fn relative_times() {
        let now = DateTime::parse_from_rfc3339("2026-11-21T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(ago("2026-11-21T11:59:30Z", now), "just now");
        assert_eq!(ago("2026-11-21T11:55:00Z", now), "5 min ago");
        assert_eq!(ago("2026-11-21T09:00:00Z", now), "3 h ago");
        assert_eq!(ago("2026-11-07T12:00:00Z", now), "2 wk ago");
        assert_eq!(ago("2024-11-21T12:00:00Z", now), "2 yr ago");
        assert_eq!(ago("not a time", now), "Unknown");
    }

    #[test]
    fn passkey_details_read_as_the_web_lists_them() {
        let mut p = c::Passkey {
            created_at: "2026-11-03T10:00:00Z".into(),
            ..Default::default()
        };
        assert_eq!(passkey_details(&p), "Added 3 November 2026 · not used yet");
        p.last_used_at = Some("2026-11-21T10:00:00Z".into());
        p.synced = true;
        p.encryption = true;
        assert_eq!(
            passkey_details(&p),
            "Added 3 November 2026 · last used 21 November 2026 · syncs between devices · adds devices to encrypted chats"
        );
    }

    #[test]
    fn removing_the_last_passkey_warns_as_the_web_does() {
        assert!(passkey_remove_body(false, false).contains("other passkeys still work"));
        assert!(passkey_remove_body(true, false).starts_with("This is your only passkey."));
        let both = passkey_remove_body(true, true);
        assert!(both.starts_with("This is your only passkey."));
        assert!(both.contains("Without it you will need another device and a code."));
    }

    #[test]
    fn the_only_passkey_left_gets_the_last_warning() {
        let key = |id: &str| c::Passkey {
            id: id.into(),
            ..Default::default()
        };
        let (a, b) = (key("a"), key("b"));
        let only = "This is your only passkey.";
        assert!(passkey_remove_warning(std::slice::from_ref(&a), &a).starts_with(only));
        assert!(!passkey_remove_warning(&[a.clone(), b.clone()], &a).starts_with(only));
        assert!(!passkey_remove_warning(&[], &a).starts_with(only));
    }

    #[test]
    fn passwords_are_checked_before_sending() {
        assert!(password_problem("short").is_some());
        assert!(password_problem("has a space").is_some());
        assert_eq!(password_problem("long-enough"), None);
    }
}
