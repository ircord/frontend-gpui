//! Settings → Encryption (experimental): this device's end-to-end
//! encryption. A device set up shows the account's fingerprint, its devices
//! and, when it can approve others, a field for the approval code a new
//! device shows and how many wait; a new device shows that code, as text and
//! as a QR code, as the web client does. The approving device types the
//! code or scans the QR code with its camera (`features::encryption::scan`). Starting fresh is here too, behind
//! a confirmation that says what follows. There is no recovery key: the page
//! says so.
//!
//! A passkey the person turned on (here or in the web client) can add a
//! device here
//! instead of a code (ircord/issues#236): a new device offers **Use a
//! passkey**, which opens the server's `/desktop/unlock` page in the browser
//! for the prompt. A device that holds the identity key lists every passkey
//! of the account with a switch: turning one on opens the same page with a
//! hand-off from the server, whose secret the page's answer must carry
//! before this app seals the identity key under the passkey's output (the
//! core's `docs/wire.md` 12.5.1). Devices of the account that another device
//! added are noticed here until dismissed.

use gpui_kit::TestSupportExt;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;
use ircord_client::api::ApiError;
use ircord_client::browser_sign_in::{
    BrowserSignInError, BrowserTurnOn, BrowserUnlock, ReturnPage,
};
use ircord_client::e2ee::approval;
use ircord_client::store::e2ee::{
    AccountPasskey, AddedWith, ApprovalFailure, Approving, DeviceNotice, DeviceState,
    TurnOnFailure, TurningOn, UnlockFailure, Unlocking, WrappedPasskey,
};

use super::{block, row};
use crate::features::encryption::{engine, qr_code, scan};
use crate::registry::{self, SettingsCtx, SettingsGroup, SettingsRow, SettingsSection};
use crate::session::Session;
use crate::theme::{self, Theme};
use crate::ui::confirm::{Confirm, confirm};

pub fn init(cx: &mut App) {
    registry::register(cx, |r| {
        r.settings_sections.add(
            SettingsSection::new("encryption", t!("encryption-settings-title"), render)
                .group(SettingsGroup::User)
                .order(30)
                .keywords(t!("encryption-settings-keywords").split(", "))
                .row(
                    SettingsRow::new("encryption-device", t!("encryption-settings-device"))
                        .description(t!("encryption-settings-device-help"))
                        .keywords(t!("encryption-settings-device-keywords")),
                )
                .row(
                    SettingsRow::new("encryption-devices", t!("encryption-settings-devices"))
                        .keywords(t!("encryption-settings-devices-keywords")),
                )
                .row(
                    SettingsRow::new("encryption-passkeys", t!("encryption-passkey-title"))
                        .keywords(t!("encryption-passkey-keywords")),
                )
                .row(
                    SettingsRow::new("encryption-fresh", t!("encryption-settings-fresh"))
                        .description(t!("encryption-settings-fresh-help"))
                        .keywords(t!("encryption-settings-fresh-keywords")),
                ),
        );
    });
}

fn render(ctx: &SettingsCtx, window: &mut Window, cx: &mut App) -> AnyElement {
    let theme = theme::get(cx).clone();
    let Some(client) = ctx.session.read(cx).client().cloned() else {
        return div().into_any_element();
    };
    if let Some(engine) = engine(&ctx.session, cx) {
        // Also syncs: the passkeys below are read while they show.
        engine.want_passkeys();
    }
    let w = client.read();
    let offered = w.capabilities.encryption.is_some();
    let state = w.e2ee.device.clone();
    let fingerprint = w.e2ee.fingerprint.clone();
    let devices = w.e2ee.devices.clone();
    let waiting_approvals = w.e2ee.waiting_approvals;
    let approving = w.e2ee.approving.clone();
    let error = w.e2ee.errors.get("").cloned();
    let passkeys = w.e2ee.passkeys.clone().unwrap_or_default();
    // Without a relying-party ID the server has passkeys turned off.
    let passkeys_usable = !passkeys.is_empty() && w.e2ee.passkey_rp.is_some();
    let account_passkeys = w.e2ee.account_passkeys.clone();
    let passkey_rp = w.e2ee.passkey_rp.is_some();
    let turning_on = w.e2ee.turning_on.clone();
    let unlocking = w.e2ee.unlocking.clone();
    let added_with_passkey = w.e2ee.added_with_passkey;
    let vanished = w.e2ee.passkeys_vanished;
    let too_large = w.e2ee.record_too_large;
    let notices = w.e2ee.notices.clone();
    let only_device = w.e2ee.only_device();
    drop(w);
    let mut page = div()
        .id("encryption-settings")
        .test_support()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .id("encryption-settings-experimental")
                .test_support()
                .role(Role::Note)
                .text_sm()
                .text_color(theme.warning)
                .child(t!("encryption-settings-experimental")),
        );
    if !offered {
        return page
            .child(
                div()
                    .id("encryption-settings-off")
                    .test_support()
                    .role(Role::Status)
                    .text_sm()
                    .text_color(theme.muted)
                    .child(t!("encryption-settings-off")),
            )
            .into_any_element();
    }
    page = page.child(row(
        ctx,
        "encryption-device",
        t!("encryption-settings-device"),
        Some(status_text(&state).into()),
        device_control(&ctx.session, &state, &theme),
        &theme,
    ));
    if only_device {
        page = page.child(
            div()
                .id("encryption-settings-second-device")
                .test_support()
                .role(Role::Note)
                .text_sm()
                .text_color(theme.muted)
                .child(t!("encryption-settings-second-device")),
        );
    }
    for n in &notices {
        page = page.child(notice(&ctx.session, n, &theme));
    }
    if vanished || added_with_passkey {
        let text = if vanished {
            t!("encryption-passkey-vanished").to_string()
        } else {
            format!(
                "{} {}",
                t!("encryption-passkey-added"),
                t!("encryption-passkey-review")
            )
        };
        let session = ctx.session.clone();
        page = page.child(
            div()
                .id("encryption-passkey-note")
                .test_support()
                .role(Role::Status)
                .aria_label(SharedString::from(text.clone()))
                .flex()
                .items_center()
                .gap_3()
                .p_3()
                .rounded(theme.radius)
                .border_1()
                .border_color(if vanished {
                    theme.warning
                } else {
                    theme.border
                })
                .child(div().flex_1().text_sm().text_color(theme.text).child(text))
                .child(
                    Button::new("encryption-passkey-note-ok")
                        .small()
                        .label(t!("encryption-passkey-ok"))
                        .on_click(move |_, _, cx| {
                            if let Some(engine) = engine(&session, cx) {
                                engine.dismiss_passkey_notes();
                            }
                        }),
                ),
        );
    }
    if let DeviceState::Waiting { qr, code } = &state {
        if passkeys_usable || unlocking != Unlocking::Idle {
            // Cancel stops a wait for the browser, not the engine's own work.
            let browser = cx
                .try_global::<UnlockWaits>()
                .is_some_and(|w| w.0.contains_key(&ctx.session.entity_id()));
            page = page.child(use_passkey_block(&ctx.session, &unlocking, browser, &theme));
        }
        page = page.child(waiting(qr, code, &theme));
    }
    if let Some(e) = error {
        page = page.child(
            div()
                .id("encryption-settings-error")
                .test_support()
                .role(Role::Alert)
                .text_sm()
                .text_color(theme.danger)
                .child(t!("encryption-error", error = e)),
        );
    }
    if matches!(state, DeviceState::Ready { approver: true }) {
        page = page.child(approve_block(
            ctx,
            waiting_approvals,
            &approving,
            window,
            cx,
        ));
    }
    if let Some(f) = fingerprint {
        page = page.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.text)
                        .child(t!("encryption-settings-fingerprint")),
                )
                .child(
                    div()
                        .id("encryption-settings-fingerprint")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(SharedString::from(f.clone()))
                        .font_family(theme.mono_font.clone())
                        .text_sm()
                        .text_color(theme.muted)
                        .child(f),
                ),
        );
    }
    page = page.child(
        div()
            .text_sm()
            .text_color(theme.muted)
            .child(t!("encryption-settings-keys-only")),
    );
    if matches!(state, DeviceState::Ready { approver: true }) {
        page = page.child(block(
            ctx,
            "encryption-passkeys",
            t!("encryption-passkey-title"),
            passkeys_block(
                &ctx.session,
                client.api().server().add_passkey_page().to_string(),
                &PasskeyRows::new(
                    account_passkeys.as_deref(),
                    &passkeys,
                    passkey_rp,
                    turning_on,
                ),
                too_large,
                &theme,
            ),
            &theme,
        ));
    }
    if state.ready() {
        page = page.child(block(
            ctx,
            "encryption-devices",
            t!("encryption-settings-devices"),
            device_list(&ctx.session, &devices, &theme),
            &theme,
        ));
        page = page.child(
            div()
                .text_xs()
                .text_color(theme.muted)
                .child(t!("encryption-settings-approver-only")),
        );
    }
    if matches!(state, DeviceState::Ready { .. }) {
        let session = ctx.session.clone();
        page = page.child(row(
            ctx,
            "encryption-fresh",
            t!("encryption-settings-fresh"),
            Some(t!("encryption-settings-fresh-help").into()),
            Button::new("encryption-settings-fresh-button")
                .small()
                .danger()
                .label(t!("encryption-settings-fresh"))
                .on_click(move |_, window, cx| ask_fresh(&session, window, cx)),
            &theme,
        ));
    }
    page.into_any_element()
}

fn status_text(state: &DeviceState) -> String {
    match state {
        DeviceState::Off => t!("encryption-settings-off").into(),
        DeviceState::Starting => t!("encryption-settings-starting").into(),
        DeviceState::Ready { approver: true } => t!("encryption-settings-ready-approver").into(),
        DeviceState::Ready { approver: false } => t!("encryption-settings-ready").into(),
        DeviceState::Waiting { .. } => t!("encryption-settings-waiting").into(),
        DeviceState::ResetElsewhere => t!("encryption-settings-reset").into(),
        DeviceState::OtherServer => t!("encryption-settings-other-server").into(),
        DeviceState::Failed(e) => t!("encryption-settings-failed", error = e),
    }
}

fn device_control(session: &Entity<Session>, state: &DeviceState, theme: &Theme) -> AnyElement {
    let session = session.clone();
    match state {
        DeviceState::ResetElsewhere | DeviceState::Failed(_) => {
            Button::new("encryption-settings-again")
                .small()
                .label(t!("encryption-settings-set-up-again"))
                .on_click(move |_, _, cx| {
                    if let Some(engine) = engine(&session, cx) {
                        engine.set_up_again();
                    }
                })
                .into_any_element()
        }
        DeviceState::Ready { .. } => div()
            .id("encryption-settings-state")
            .test_support()
            .role(Role::Status)
            .text_sm()
            .text_color(theme.online)
            .child(t!("encryption-settings-on"))
            .into_any_element(),
        _ => div().into_any_element(),
    }
}

/// What a new device shows while it waits: the QR code to scan and the
/// code to type on the approving device.
fn waiting(qr: &str, code: &str, theme: &Theme) -> impl IntoElement {
    div()
        .id("encryption-settings-waiting")
        .test_support()
        .flex()
        .gap_4()
        .items_start()
        .p_3()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .child(qr_code(
            "encryption-settings-qr",
            qr,
            t!("encryption-settings-qr"),
            3.0,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2()
                .text_sm()
                .text_color(theme.text)
                .child(t!("encryption-settings-waiting-how"))
                .child(
                    div()
                        .text_color(theme.muted)
                        .child(t!("encryption-settings-waiting-qr")),
                )
                .child(
                    div()
                        .id("encryption-settings-code")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(SharedString::from(code.to_string()))
                        .font_family(theme.mono_font.clone())
                        .text_xl()
                        .text_color(theme.text)
                        .child(code.to_string()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.warning)
                        .child(t!("encryption-settings-waiting-secret")),
                )
                .child(
                    div()
                        .text_color(theme.muted)
                        .child(t!("encryption-settings-waiting-answer")),
                ),
        )
}

/// On a device that can approve others: the code field, how many devices
/// wait, and how the last approval went.
fn approve_block(
    ctx: &SettingsCtx,
    waiting: usize,
    approving: &Approving,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let theme = theme::get(cx).clone();
    let form = form(&ctx.session, window, cx);
    let count = match waiting {
        0 => t!("encryption-settings-approve-none").to_string(),
        1 => t!("encryption-settings-approve-waiting-one").to_string(),
        n => t!("encryption-settings-approve-waiting", count = n).to_string(),
    };
    let outcome = match approving {
        Approving::Idle => None,
        Approving::Busy => Some((
            t!("encryption-settings-approve-busy").to_string(),
            theme.muted,
            Role::Status,
        )),
        Approving::Done => Some((
            t!("encryption-settings-approve-done").to_string(),
            theme.online,
            Role::Status,
        )),
        Approving::Failed(f) => Some((
            match f {
                ApprovalFailure::BadCode => t!("encryption-settings-approve-bad-code").to_string(),
                ApprovalFailure::NotFound => {
                    t!("encryption-settings-approve-not-found").to_string()
                }
                ApprovalFailure::Other(e) => {
                    t!("encryption-settings-approve-failed", error = e).to_string()
                }
            },
            theme.danger,
            Role::Alert,
        )),
    };
    div()
        .id("encryption-approve")
        .test_support()
        .role(Role::Group)
        .aria_label(t!("encryption-settings-approve-title"))
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .child(
            div()
                .text_color(theme.text)
                .child(t!("encryption-settings-approve-title")),
        )
        .child(
            div()
                .text_sm()
                .text_color(theme.muted)
                .child(t!("encryption-settings-approve-help")),
        )
        .child(
            div()
                .id("encryption-approve-waiting")
                .test_support()
                .role(Role::Status)
                .aria_label(SharedString::from(count.clone()))
                .text_sm()
                .text_color(if waiting > 0 { theme.text } else { theme.muted })
                .child(count),
        )
        .child(form)
        .children(outcome.map(|(text, color, role)| {
            div()
                .id("encryption-approve-outcome")
                .test_support()
                .role(role)
                .aria_label(SharedString::from(text.clone()))
                .text_sm()
                .text_color(color)
                .child(text)
        }))
}

/// The approval code field, one per session.
struct ApproveForm {
    session: Entity<Session>,
    code: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl ApproveForm {
    fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let code = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("encryption-settings-approve-placeholder"))
        });
        let subscriptions = vec![cx.subscribe_in(
            &code,
            window,
            |this: &mut Self, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.approve(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        )];
        Self {
            session,
            code,
            _subscriptions: subscriptions,
        }
    }

    fn approve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.code.read(cx).value().to_string();
        if typed.trim().is_empty() {
            return;
        }
        if let Some(engine) = engine(&self.session, cx) {
            engine.approve(&typed);
        }
        self.code
            .update(cx, |field, cx| field.set_value("", window, cx));
    }
}

impl Render for ApproveForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = self.code.read(cx).value().trim().is_empty();
        div()
            .flex()
            .gap_2()
            .items_center()
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.code)
                        .id("encryption-approve-code")
                        .aria_label(t!("encryption-settings-approve-placeholder"))
                        .small(),
                ),
            )
            .child(
                Button::new("encryption-approve-button")
                    .small()
                    .primary()
                    .label(t!("encryption-settings-approve"))
                    .disabled(empty)
                    .on_click(cx.listener(|this, _, window, cx| this.approve(window, cx))),
            )
            .child(
                Button::new("encryption-approve-scan")
                    .small()
                    .label(t!("encryption-settings-approve-scan"))
                    .on_click({
                        let session = self.session.clone();
                        move |_, window, cx| scan_to_approve(&session, window, cx)
                    }),
            )
    }
}

/// Scan the new device's QR code with the camera, and approve the device
/// whose approval code it holds.
fn scan_to_approve(session: &Entity<Session>, window: &mut Window, cx: &mut App) {
    let session = session.clone();
    let check: scan::Check = Rc::new(move |text, _, cx| {
        if approval::normalize(text).is_none() {
            return scan::Read::Wrong(t!("encryption-settings-approve-scan-other").into());
        }
        match engine(&session, cx) {
            Some(engine) => {
                engine.approve(text);
                scan::Read::Done
            }
            None => scan::Read::Wrong(t!("encryption-scan-no-engine").into()),
        }
    });
    scan::open(
        t!("encryption-settings-approve-scan-title"),
        check,
        window,
        cx,
    );
}

#[derive(Default)]
struct Forms(HashMap<EntityId, Entity<ApproveForm>>);
impl Global for Forms {}

fn form(session: &Entity<Session>, window: &mut Window, cx: &mut App) -> Entity<ApproveForm> {
    let key = session.entity_id();
    if let Some(form) = cx.default_global::<Forms>().0.get(&key) {
        return form.clone();
    }
    let form = cx.new(|cx| ApproveForm::new(session.clone(), window, cx));
    cx.default_global::<Forms>().0.insert(key, form.clone());
    form
}

fn device_list(
    session: &Entity<Session>,
    devices: &[ircord_client::store::e2ee::OwnDevice],
    theme: &Theme,
) -> impl IntoElement {
    div()
        .id("encryption-devices-list")
        .test_support()
        .role(Role::List)
        .flex()
        .flex_col()
        .gap_1()
        .children(devices.iter().map(|d| {
            let label = if d.label.is_empty() {
                t!("encryption-settings-unnamed").to_string()
            } else {
                d.label.clone()
            };
            let state = if d.this {
                t!("encryption-settings-device-this")
            } else if d.approved {
                t!("encryption-settings-device-approved")
            } else {
                t!("encryption-settings-device-unapproved")
            };
            // How it was added, as the account record says: only the
            // account's own devices can read it.
            let added = match (d.added, &d.passkey) {
                (Some(AddedWith::Passkey), Some(name)) => Some(t!(
                    "encryption-settings-device-passkey",
                    name = name.clone()
                )),
                (Some(AddedWith::Code), _) => Some(t!("encryption-settings-device-code").into()),
                (Some(AddedWith::First), _) => Some(t!("encryption-settings-device-first").into()),
                _ => None,
            };
            let state: String = match added {
                Some(added) => format!("{state} · {added}"),
                None => state.to_string(),
            };
            let (session, id) = (session.clone(), d.id.clone());
            div()
                .id(SharedString::from(format!("encryption-device-{}", d.id)))
                .test_support()
                .role(Role::ListItem)
                .aria_label(SharedString::from(format!("{label}, {state}")))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .py_1()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_sm().text_color(theme.text).child(label))
                        .child(div().text_xs().text_color(theme.muted).child(state)),
                )
                .when(!d.this, |row| {
                    row.child(
                        Button::new(SharedString::from(format!(
                            "encryption-device-remove-{}",
                            d.id
                        )))
                        .small()
                        .label(t!("encryption-settings-remove"))
                        .on_click(move |_, _, cx| {
                            if let Some(engine) = engine(&session, cx) {
                                engine.remove_device(&id);
                            }
                        }),
                    )
                })
        }))
}

fn ask_fresh(session: &Entity<Session>, window: &mut Window, cx: &mut App) {
    let session = session.clone();
    confirm(
        window,
        cx,
        Confirm {
            title: t!("encryption-settings-fresh-title").into(),
            body: t!("encryption-settings-fresh-body").into(),
            ok: t!("encryption-settings-fresh-ok").into(),
            danger: true,
        },
        move |_, cx| {
            if let Some(engine) = engine(&session, cx) {
                engine.start_fresh();
            }
        },
    );
}

/// A device of the account that another device added: what, when and how,
/// until the person dismisses it.
fn notice(session: &Entity<Session>, n: &DeviceNotice, theme: &Theme) -> impl IntoElement {
    let text = notice_text(n);
    let (s1, s2, device) = (session.clone(), session.clone(), n.device.clone());
    div()
        .id(SharedString::from(format!(
            "encryption-notice-{}",
            n.device
        )))
        .test_support()
        .role(Role::Alert)
        .aria_label(SharedString::from(text.clone()))
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.warning)
        .child(
            div()
                .text_sm()
                .text_color(theme.text)
                .child(t!("encryption-added-title")),
        )
        .child(div().text_sm().text_color(theme.muted).child(text))
        .child(
            div()
                .flex()
                .gap_2()
                .child(
                    Button::new(SharedString::from(format!(
                        "encryption-notice-review-{}",
                        n.device
                    )))
                    .small()
                    .label(t!("encryption-added-review"))
                    .on_click(move |_, _, cx| {
                        crate::settings::open(&s1, Some("encryption-devices"), cx)
                    }),
                )
                .child(
                    Button::new(SharedString::from(format!(
                        "encryption-notice-dismiss-{}",
                        n.device
                    )))
                    .small()
                    .label(t!("encryption-added-dismiss"))
                    .on_click(move |_, _, cx| {
                        if let Some(engine) = engine(&s2, cx) {
                            engine.dismiss_notice(&device);
                        }
                    }),
                ),
        )
}

/// The words of a device notice, with the passkey's name when the account
/// record names one.
pub fn notice_text(n: &DeviceNotice) -> String {
    let when = chrono::DateTime::from_timestamp_millis(n.at)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default();
    match (n.added, &n.passkey) {
        (Some(AddedWith::Passkey), Some(passkey)) => t!(
            "encryption-added-passkey",
            passkey = passkey.clone(),
            device = n.label.clone(),
            when = when
        ),
        (Some(AddedWith::Code), _) => {
            t!(
                "encryption-added-code",
                device = n.label.clone(),
                when = when
            )
        }
        _ => t!(
            "encryption-added-unknown",
            device = n.label.clone(),
            when = when
        ),
    }
}

/// On a new device: add it with a passkey instead of a code.
fn use_passkey_block(
    session: &Entity<Session>,
    unlocking: &Unlocking,
    browser: bool,
    theme: &Theme,
) -> impl IntoElement {
    let outcome = match unlocking {
        Unlocking::Idle => None,
        Unlocking::Busy => Some((
            t!("encryption-passkey-busy").to_string(),
            theme.muted,
            Role::Status,
        )),
        Unlocking::Failed(f) => Some((
            match f {
                UnlockFailure::NoResult => t!("encryption-passkey-no-result").to_string(),
                UnlockFailure::WrongAccount => t!("encryption-passkey-wrong-account").to_string(),
                UnlockFailure::NoneOn => t!("encryption-passkey-none-on").to_string(),
                UnlockFailure::Other(e) => t!("encryption-passkey-failed", error = e.clone()),
            },
            theme.danger,
            Role::Alert,
        )),
    };
    let busy = *unlocking == Unlocking::Busy;
    let cancel = session.clone();
    let session = session.clone();
    div()
        .id("encryption-use-passkey")
        .test_support()
        .role(Role::Group)
        .aria_label(t!("encryption-passkey-use"))
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .child(
            div()
                .text_sm()
                .text_color(theme.muted)
                .child(t!("encryption-passkey-use-help")),
        )
        .child(
            div()
                .flex()
                .gap_2()
                .child(
                    Button::new("encryption-use-passkey-button")
                        .small()
                        .primary()
                        .label(t!("encryption-passkey-use"))
                        .disabled(busy)
                        .on_click(move |_, _, cx| use_passkey(&session, cx)),
                )
                .when(browser, |row| {
                    row.child(
                        Button::new("encryption-use-passkey-cancel")
                            .small()
                            .label(t!("encryption-passkey-cancel"))
                            .on_click(move |_, _, cx| cancel_passkey(&cancel, cx)),
                    )
                }),
        )
        .children(outcome.map(|(text, color, role)| {
            div()
                .id("encryption-use-passkey-outcome")
                .test_support()
                .role(role)
                .aria_label(SharedString::from(text.clone()))
                .text_sm()
                .text_color(color)
                .child(text)
        }))
}

/// Open the server's unlock page in the browser, wait for what it returns,
/// and let the engine add this device with it.
fn use_passkey(session: &Entity<Session>, cx: &mut App) {
    let Some(engine) = engine(session, cx) else {
        return;
    };
    let Some(client) = session.read(cx).client().cloned() else {
        return;
    };
    let address = client.api().server().clone();
    let rp = client.read().e2ee.passkey_rp.clone();
    let runtime = session.read(cx).runtime.clone();
    let done = ReturnPage {
        title: t!("encryption-passkey-return-title").into(),
        body: t!("encryption-passkey-return-body").into(),
    };
    engine.unlock_started();
    let (opened, page) = futures::channel::oneshot::channel();
    let task = runtime.spawn(async move {
        let unlock = BrowserUnlock::start(&address, rp.as_deref()).await?;
        let _ = opened.send(unlock.page().to_string());
        unlock.finish(&done).await
    });
    let ticket = keep_wait(session, task.abort_handle(), cx);
    let key = session.entity_id();
    cx.spawn(async move |cx| {
        if let Ok(page) = page.await {
            cx.update(|cx| cx.open_url(&page));
        }
        let result = task.await;
        cx.update(|cx| end_wait(key, ticket, cx));
        match result {
            Ok(Ok(unlock)) => engine.add_with_handoff(unlock),
            // Closed on the page, or the browser never came back: nothing to say.
            Ok(Err(BrowserSignInError::Cancelled | BrowserSignInError::TimedOut)) => {
                engine.unlock_failed(None)
            }
            // A passkey that gave no secret never comes back: the page says
            // so. An answer that does not open was broken on the way.
            Ok(Err(BrowserSignInError::Unlock(_))) => engine.unlock_failed(Some(
                UnlockFailure::Other(t!("encryption-passkey-unreadable").into()),
            )),
            Ok(Err(e)) => engine.unlock_failed(Some(UnlockFailure::Other(e.to_string()))),
            // Stopped here: Cancel already said so.
            Err(e) if e.is_cancelled() => {}
            Err(e) => engine.unlock_failed(Some(UnlockFailure::Other(e.to_string()))),
        }
    })
    .detach();
}

/// The browser waits for a passkey, by session, so Cancel can stop it.
#[derive(Default)]
struct UnlockWaits(HashMap<EntityId, (u64, tokio::task::AbortHandle)>, u64);
impl Global for UnlockWaits {}

/// Keep a wait for the browser so Cancel can stop it. A newer wait
/// replaces an older one, which stops listening. Returns its ticket.
fn keep_wait(session: &Entity<Session>, wait: tokio::task::AbortHandle, cx: &mut App) -> u64 {
    let waits = cx.default_global::<UnlockWaits>();
    waits.1 += 1;
    let ticket = waits.1;
    if let Some((_, old)) = waits.0.insert(session.entity_id(), (ticket, wait)) {
        old.abort();
    }
    ticket
}

/// This wait is over: no Cancel for it any more.
fn end_wait(key: EntityId, ticket: u64, cx: &mut App) {
    let waits = cx.default_global::<UnlockWaits>();
    if waits.0.get(&key).is_some_and(|(t, _)| *t == ticket) {
        waits.0.remove(&key);
    }
}

/// Stop the browser wait of `session`; its loopback listener goes with it.
/// Whether there was one still waiting.
fn stop_wait(session: &Entity<Session>, cx: &mut App) -> bool {
    match cx
        .default_global::<UnlockWaits>()
        .0
        .remove(&session.entity_id())
    {
        Some((_, wait)) => {
            let waiting = !wait.is_finished();
            wait.abort();
            waiting
        }
        None => false,
    }
}

/// Stop waiting for the browser: the person closed the page, or changed
/// their mind. The loopback listener goes with the wait.
fn cancel_passkey(session: &Entity<Session>, cx: &mut App) {
    let _ = stop_wait(session, cx);
    if let Some(engine) = engine(session, cx) {
        engine.unlock_failed(None);
    }
}

/// On a device that holds the identity key: every passkey of the account,
/// each with a switch that lets it add devices, and what that costs.
fn passkeys_block(
    session: &Entity<Session>,
    add_page: String,
    passkeys: &PasskeyRows,
    too_large: bool,
    theme: &Theme,
) -> impl IntoElement {
    let mut list = div()
        .id("encryption-passkeys-list")
        .test_support()
        .role(Role::List)
        .flex()
        .flex_col()
        .gap_1();
    let busy = matches!(
        passkeys.turning_on,
        TurningOn::Busy { .. } | TurningOn::Storing { .. }
    );
    for p in &passkeys.rows {
        let label = t!("encryption-passkey-switch", name = p.name.clone());
        let status = if p.on {
            t!("encryption-passkey-on", name = p.name.clone())
        } else {
            t!("encryption-passkey-off", name = p.name.clone())
        };
        let (session, id, name) = (session.clone(), p.id.clone(), p.name.clone());
        list = list.child(
            div()
                .id(SharedString::from(format!("encryption-passkey-{}", p.id)))
                .test_support()
                .role(Role::ListItem)
                .aria_label(SharedString::from(status.clone()))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .py_1()
                .child(div().text_sm().text_color(theme.text).child(status))
                .child(
                    Switch::new(SharedString::from(format!(
                        "encryption-passkey-switch-{}",
                        p.id
                    )))
                    .checked(p.on)
                    .disabled(busy || (!p.on && !passkeys.usable))
                    .accessibility_label(label)
                    .on_click(move |on: &bool, window, cx| {
                        if *on {
                            ask_turn_on(&session, &id, &name, window, cx);
                        } else {
                            ask_turn_off(&session, &id, &name, window, cx);
                        }
                    }),
                ),
        );
    }
    let outcome = turn_on_outcome(session, passkeys, theme);
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .id("encryption-passkey-trade")
                .test_support()
                .role(Role::Note)
                .text_sm()
                .text_color(theme.muted)
                .child(t!("encryption-passkey-trade")),
        )
        .child(list)
        .when(!passkeys.usable, |d| {
            d.child(
                div()
                    .id("encryption-passkey-off-here")
                    .test_support()
                    .role(Role::Note)
                    .text_sm()
                    .text_color(theme.muted)
                    .child(t!("encryption-passkey-off-here")),
            )
        })
        .when(passkeys.none_yet(), |d| {
            d.child(
                div()
                    .id("encryption-passkey-none")
                    .test_support()
                    .role(Role::Note)
                    .text_sm()
                    .text_color(theme.muted)
                    .child(t!("encryption-passkey-none")),
            )
            .child(
                div().child(
                    Button::new("encryption-passkey-add")
                        .small()
                        .label(t!("encryption-passkey-add"))
                        .on_click(move |_, _, cx| cx.open_url(&add_page)),
                ),
            )
        })
        .when(passkeys.usable && !passkeys.rows.is_empty(), |d| {
            d.child(
                div()
                    .id("encryption-passkey-browser")
                    .test_support()
                    .role(Role::Note)
                    .text_xs()
                    .text_color(theme.muted)
                    .child(t!("encryption-passkey-browser")),
            )
        })
        .children(outcome)
        .when(too_large, |d| {
            d.child(
                div()
                    .id("encryption-passkey-too-large")
                    .test_support()
                    .role(Role::Alert)
                    .text_sm()
                    .text_color(theme.warning)
                    .child(t!("encryption-passkey-too-large")),
            )
        })
}

/// The account's passkeys as the switches show them.
struct PasskeyRows {
    rows: Vec<PasskeyRow>,
    /// The account's passkeys were read (not only those that can add
    /// devices).
    read: bool,
    /// The server has passkeys turned on (a relying-party ID).
    usable: bool,
    turning_on: TurningOn,
}

struct PasskeyRow {
    id: String,
    name: String,
    /// It can add devices.
    on: bool,
}

impl PasskeyRows {
    /// Every passkey of the account, oldest first; one that can add devices
    /// but is missing from the list (not read yet) still shows, on.
    fn new(
        all: Option<&[AccountPasskey]>,
        wrapped: &[WrappedPasskey],
        usable: bool,
        turning_on: TurningOn,
    ) -> Self {
        let on = |id: &str| wrapped.iter().any(|w| w.id == id);
        let mut rows: Vec<PasskeyRow> = all
            .unwrap_or_default()
            .iter()
            .map(|p| PasskeyRow {
                id: p.id.clone(),
                name: p.name.clone(),
                on: on(&p.id),
            })
            .collect();
        for w in wrapped {
            if !rows.iter().any(|r| r.id == w.id) {
                rows.push(PasskeyRow {
                    id: w.id.clone(),
                    name: w.name.clone(),
                    on: true,
                });
            }
        }
        Self {
            rows,
            read: all.is_some(),
            usable,
            turning_on,
        }
    }

    /// The account has no passkey, as read, on a server that has passkeys.
    fn none_yet(&self) -> bool {
        self.read && self.usable && self.rows.is_empty()
    }

    fn name(&self, id: &str) -> String {
        self.rows
            .iter()
            .find(|r| r.id == id)
            .map_or_else(String::new, |r| r.name.clone())
    }
}

/// What turning a passkey on came to, with Cancel while the browser is
/// open and OK after.
fn turn_on_outcome(
    session: &Entity<Session>,
    passkeys: &PasskeyRows,
    theme: &Theme,
) -> Option<impl IntoElement> {
    let (text, color, role, busy) = match &passkeys.turning_on {
        TurningOn::Idle => return None,
        TurningOn::Busy { .. } => (
            t!("encryption-passkey-busy").to_string(),
            theme.muted,
            Role::Status,
            true,
        ),
        TurningOn::Storing { passkey } => (
            t!("encryption-passkey-storing", name = passkeys.name(passkey)),
            theme.muted,
            Role::Status,
            false,
        ),
        TurningOn::Done { passkey } => (
            t!(
                "encryption-passkey-turned-on",
                name = passkeys.name(passkey)
            ),
            theme.text,
            Role::Status,
            false,
        ),
        TurningOn::Failed { failure, .. } => (
            match failure {
                TurnOnFailure::NeedsKey => t!("encryption-passkey-needs-key").to_string(),
                TurnOnFailure::Gone => t!("encryption-passkey-gone").to_string(),
                TurnOnFailure::NotFromPage => t!("encryption-passkey-not-from-page").to_string(),
                TurnOnFailure::WhichPasskey => t!("encryption-passkey-which").to_string(),
                TurnOnFailure::CheckFailed => t!("encryption-passkey-check-failed").to_string(),
                TurnOnFailure::Other(e) => {
                    t!("encryption-passkey-turn-on-failed", error = e.clone())
                }
            },
            theme.danger,
            Role::Alert,
            false,
        ),
    };
    let storing = matches!(passkeys.turning_on, TurningOn::Storing { .. });
    let (session, cancel) = (session.clone(), session.clone());
    Some(
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .id("encryption-passkey-turn-on-outcome")
                    .test_support()
                    .role(role)
                    .aria_label(SharedString::from(text.clone()))
                    .text_sm()
                    .text_color(color)
                    .child(text),
            )
            .when(busy, |row| {
                row.child(
                    Button::new("encryption-passkey-turn-on-cancel")
                        .small()
                        .label(t!("encryption-passkey-cancel"))
                        .on_click(move |_, _, cx| cancel_turn_on(&cancel, cx)),
                )
            })
            .when(!busy && !storing, |row| {
                row.child(
                    Button::new("encryption-passkey-turn-on-ok")
                        .small()
                        .label(t!("encryption-passkey-ok"))
                        .on_click(move |_, _, cx| {
                            if let Some(engine) = engine(&session, cx) {
                                engine.dismiss_turn_on();
                            }
                        }),
                )
            }),
    )
}

/// Turning a passkey on: the web client's trade-off and confirmation, then
/// the browser.
fn ask_turn_on(
    session: &Entity<Session>,
    passkey: &str,
    name: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let (session, passkey) = (session.clone(), passkey.to_string());
    confirm(
        window,
        cx,
        Confirm {
            title: t!("encryption-passkey-turn-on-title", name = name.to_string()).into(),
            body: t!("encryption-passkey-trade").into(),
            ok: t!("encryption-passkey-turn-on").into(),
            danger: false,
        },
        move |_, cx| turn_on(&session, &passkey, cx),
    );
}

fn ask_turn_off(
    session: &Entity<Session>,
    passkey: &str,
    name: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let (session, passkey) = (session.clone(), passkey.to_string());
    confirm(
        window,
        cx,
        Confirm {
            title: t!("encryption-passkey-turn-off-title", name = name.to_string()).into(),
            body: t!("encryption-passkey-turn-off-body").into(),
            ok: t!("encryption-passkey-turn-off").into(),
            danger: false,
        },
        move |_, cx| {
            if let Some(engine) = engine(&session, cx) {
                engine.turn_off_passkey(&passkey);
            }
        },
    );
}

/// Ask the server for a hand-off for `passkey`, open the page that turns it
/// on in the browser, wait for what it returns, and let the engine seal and
/// store the wrap with it.
fn turn_on(session: &Entity<Session>, passkey: &str, cx: &mut App) {
    let Some(engine) = engine(session, cx) else {
        return;
    };
    let Some(client) = session.read(cx).client().cloned() else {
        return;
    };
    let api = client.api().clone();
    let runtime = session.read(cx).runtime.clone();
    let done = ReturnPage {
        title: t!("encryption-passkey-return-title").into(),
        body: t!("encryption-passkey-turned-on-return").into(),
    };
    let passkey = passkey.to_string();
    engine.turn_on_started(&passkey);
    let (opened, page) = futures::channel::oneshot::channel();
    let id = passkey.clone();
    let task = runtime.spawn(async move {
        let turn_on = BrowserTurnOn::start(&api, &id).await?;
        let _ = opened.send(turn_on.page().to_string());
        turn_on.finish(&done).await
    });
    let ticket = keep_wait(session, task.abort_handle(), cx);
    let key = session.entity_id();
    cx.spawn(async move |cx| {
        if let Ok(page) = page.await {
            cx.update(|cx| cx.open_url(&page));
        }
        let result = task.await;
        cx.update(|cx| end_wait(key, ticket, cx));
        match result {
            Ok(Ok(result)) => engine.turn_on_passkey(result),
            Ok(Err(BrowserSignInError::Cancelled | BrowserSignInError::TimedOut)) => {
                engine.turn_on_failed(&passkey, None)
            }
            // An answer without this hand-off's secret, or of another passkey.
            Ok(Err(BrowserSignInError::Unlock(_))) => {
                engine.turn_on_failed(&passkey, Some(TurnOnFailure::NotFromPage))
            }
            Ok(Err(BrowserSignInError::Api(ApiError::Http { status: 404, .. }))) => {
                engine.turn_on_failed(&passkey, Some(TurnOnFailure::Gone))
            }
            Ok(Err(e)) => {
                engine.turn_on_failed(&passkey, Some(TurnOnFailure::Other(e.to_string())))
            }
            Err(e) if e.is_cancelled() => {}
            Err(e) => engine.turn_on_failed(&passkey, Some(TurnOnFailure::Other(e.to_string()))),
        }
    })
    .detach();
}

/// Stop waiting for the browser to turn a passkey on. Once the browser has
/// come back there is no wait left to stop, and nothing changes: the wrap is
/// being stored.
fn cancel_turn_on(session: &Entity<Session>, cx: &mut App) {
    let passkey = session
        .read(cx)
        .client()
        .and_then(|c| match &c.read().e2ee.turning_on {
            TurningOn::Busy { passkey } => Some(passkey.clone()),
            _ => None,
        });
    if !stop_wait(session, cx) {
        return;
    }
    if let (Some(engine), Some(passkey)) = (engine(session, cx), passkey) {
        engine.turn_on_failed(&passkey, None);
    }
}
