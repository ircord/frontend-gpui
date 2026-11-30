//! End-to-end encrypted direct messages (experimental), through the views:
//! the lock and the panel start an encrypted chat with a peer (a headless
//! client with its own engine, against the same fake backend); the composer
//! says the message is encrypted, and what is typed reaches the peer only as
//! ciphertext; the peer's answer is decrypted into the timeline; turning it
//! off asks first. A second device of the account shows its QR code and the
//! code, and the first device approves it, typed or scanned with a fake
//! camera; scanning someone's security code verifies them. Each view passes
//! the audit.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::test::{TestEventExt, TestQueryExt, TestWindowExt};
use gpui_kit::{AppContext, TestAppContext};
use ircord_client::Client;
use ircord_client::e2ee::vault::VaultKey;
use ircord_client::e2ee::{Engine, Texts};
use ircord_client::events::Update;
use ircord_client::store::Workspace;
use ircord_client::store::e2ee::DeviceState;
use ircord_client::testing::{CannedServer, E2eeBackend, e2ee_snapshot, wait_live, wait_until};
use tokio::runtime::Runtime;

use crate::fixture::{Fixture, open_with, wait};

const WAIT: Duration = crate::fixture::HANG_GUARD;

/// A peer's (or another device's) headless client and engine.
struct Peer {
    client: Client,
    engine: Engine,
    _server: CannedServer,
    _dir: tempfile_dir::Dir,
    key: VaultKey,
    _updates: futures::channel::mpsc::UnboundedReceiver<Update>,
}

mod tempfile_dir {
    pub struct Dir(pub std::path::PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    pub fn new() -> Dir {
        let dir = std::env::temp_dir().join(format!(
            "ircord-e2ee-peer-{}",
            ircord_client::client::random_id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }
}

fn texts() -> Texts {
    Texts {
        invited: Box::new(|| "invited".to_string()),
        joined: Box::new(|account| format!("{account} joined")),
        control: Box::new(|on, name, _| format!("{name} turned {on}")),
        unreadable: Box::new(|why| format!("{why:?}")),
        left: Box::new(|name, _| format!("{name} left")),
    }
}

fn start_peer(
    rt: &Arc<Runtime>,
    server: CannedServer,
    snapshot: &ircord_client::contract::Snapshot,
    open: &str,
) -> Peer {
    server.snapshot(snapshot);
    let (client, updates) = Client::start(rt.clone(), server.api());
    let dir = tempfile_dir::new();
    let key = VaultKey::random();
    let engine = Engine::start(
        client.handle().clone(),
        rt.handle().clone(),
        dir.0.clone(),
        key.clone(),
        "Bob's laptop".into(),
        texts(),
    );
    wait_live(&client);
    client.open(open);
    Peer {
        client,
        engine,
        _server: server,
        _dir: dir,
        key,
        _updates: updates,
    }
}

fn has_text(w: &Workspace, conversation: &str, text: &str) -> bool {
    w.timelines
        .get(conversation)
        .is_some_and(|t| t.entries.iter().any(|e| e.message.text == text))
}

fn app<R>(f: &Fixture, cx: &mut TestAppContext, read: impl Fn(&Workspace) -> R) -> R {
    cx.update(|cx| read(&f.session.read(cx).client().unwrap().read()))
}

fn draw(f: &Fixture, cx: &mut TestAppContext) {
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn click(f: &Fixture, cx: &mut TestAppContext, id: &str) {
    let id: &'static str = Box::leak(id.to_string().into_boxed_str());
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn shown(f: &Fixture, cx: &mut TestAppContext, id: &str) -> bool {
    let id: &'static str = Box::leak(id.to_string().into_boxed_str());
    let mut seen = false;
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        seen = window.try_find(id).is_some_and(|e| e.visible());
    })
    .unwrap();
    seen
}

/// Scroll the encryption panel until `id` is in view.
fn reveal(f: &Fixture, cx: &mut TestAppContext, id: &str) {
    for _ in 0..20 {
        if shown(f, cx, id) {
            return;
        }
        cx.update_window(f.window, |_, window, cx| {
            let down = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                gpui_kit::px(0.),
                gpui_kit::px(-120.),
            ));
            window.scroll("encryption-panel", down, cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
}

/// Scroll `container` until `id` is in view.
fn reveal_in(f: &Fixture, cx: &mut TestAppContext, container: &'static str, id: &str) {
    for _ in 0..30 {
        if shown(f, cx, id) {
            return;
        }
        cx.update_window(f.window, |_, window, cx| {
            let down = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                gpui_kit::px(0.),
                gpui_kit::px(-120.),
            ));
            window.scroll(container, down, cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
}

fn present(f: &Fixture, cx: &mut TestAppContext, id: &str) -> bool {
    let id: &'static str = Box::leak(id.to_string().into_boxed_str());
    let mut seen = false;
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        seen = window.try_find(id).is_some();
    })
    .unwrap();
    seen
}

fn label(f: &Fixture, cx: &mut TestAppContext, id: &str) -> String {
    let id: &'static str = Box::leak(id.to_string().into_boxed_str());
    let mut text = String::new();
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        text = window
            .try_find(id)
            .and_then(|e| e.label().map(str::to_string))
            .unwrap_or_default();
    })
    .unwrap();
    text
}

fn audit(f: &Fixture, cx: &mut TestAppContext, view: &str) {
    let problems = cx
        .update_window(f.window, |_, window, cx| {
            crate::audit::audit(view, window, cx)
        })
        .unwrap();
    assert!(problems.is_empty(), "{problems:#?}");
}

#[gpui_kit::test]
fn an_encrypted_chat_through_the_lock_the_composer_and_the_panel(cx: &mut TestAppContext) {
    let backend = E2eeBackend::new();
    let shared = backend.clone();
    let f = open_with(cx, true, move |server| {
        shared.serve(server, "me", "d-bob", "m-bob", "bob");
        server.snapshot(&e2ee_snapshot("me", "d-bob", "m-bob", "bob"));
    });
    let rt = ircord_client::client::runtime().unwrap();
    let server = CannedServer::start(&rt);
    backend.serve(&server, "bob", "d-me", "m-me", "me");
    let bob = start_peer(
        &rt,
        server,
        &e2ee_snapshot("bob", "d-me", "m-me", "me"),
        "d-me",
    );
    wait_until(&bob.client, WAIT, "bob set up", |w| w.e2ee.device.ready());
    wait(cx, "this device set up", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.device.ready())
    });
    f.session
        .update(cx, |s, cx| s.select_conversation("d-bob", cx));
    draw(&f, cx);
    assert!(shown(&f, cx, "encryption-lock"));
    assert_eq!(label(&f, cx, "encryption-lock"), "Not end-to-end encrypted");
    audit(&f, cx, "an unencrypted direct conversation");

    click(&f, cx, "encryption-lock");
    wait(cx, "the panel", |cx| {
        f.session.read(cx).panel.as_deref() == Some(ircord_app::features::encryption::PANEL)
    });
    assert!(shown(&f, cx, "encryption-panel-caveat"));
    wait(cx, "the peer checked", |_| true);
    click(&f, cx, "encryption-panel-start");
    wait(cx, "encryption on", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.is_on("d-bob"))
    });
    wait_until(&bob.client, WAIT, "bob's side on", |w| w.e2ee.is_on("d-me"));
    wait(cx, "the control line", |cx| {
        let s = f.session.read(cx);
        let w = s.client().unwrap().read();
        has_text(
            &w,
            "d-bob",
            "You turned on end-to-end encryption. Messages from here on can only be read on your devices and the other person's.",
        )
    });
    draw(&f, cx);
    assert_eq!(
        label(&f, cx, "encryption-lock"),
        "End-to-end encrypted (experimental)"
    );
    assert_eq!(
        label(&f, cx, "encryption-composer"),
        "Encrypted message to bob"
    );
    wait(cx, "the security code", |_| true);
    for _ in 0..200 {
        if shown(&f, cx, "encryption-panel-digits") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
    }
    let digits = label(&f, cx, "encryption-panel-digits");
    assert_eq!(digits.split(' ').count(), 12, "{digits}");
    // Drawn below the digits, where the panel scrolls to it.
    assert!(present(&f, cx, "encryption-panel-qr"));
    audit(&f, cx, "an encrypted direct conversation with its panel");

    click(&f, cx, "composer-input");
    cx.update_window(f.window, |_, window, cx| {
        window.input("hello from the app", cx)
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(f.window, |_, window, cx| window.press("enter", cx))
        .unwrap();
    cx.run_until_parked();
    wait_until(&bob.client, WAIT, "bob reads it", |w| {
        has_text(w, "d-me", "hello from the app")
    });
    assert!(backend.plaintext().is_empty(), "{:?}", backend.plaintext());

    bob.engine.send("d-me", "hi back", None);
    wait(cx, "the answer decrypted", |cx| {
        let s = f.session.read(cx);
        let w = s.client().unwrap().read();
        has_text(&w, "d-bob", "hi back")
    });
    assert!(app(&f, cx, |w| has_text(w, "d-bob", "hello from the app")));

    reveal(&f, cx, "encryption-panel-verify");
    click(&f, cx, "encryption-panel-verify");
    wait(cx, "verified", |cx| {
        f.session.read(cx).client().is_some_and(|c| {
            c.read()
                .e2ee
                .conversation("d-bob")
                .is_some_and(|c| c.verified)
        })
    });
    draw(&f, cx);
    assert_eq!(
        label(&f, cx, "encryption-lock"),
        "End-to-end encrypted, bob verified (experimental)"
    );

    click(&f, cx, "encryption-panel-turn-off");
    click(&f, cx, "ok");
    wait(cx, "encryption off", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| !c.read().e2ee.is_on("d-bob"))
    });
    wait_until(&bob.client, WAIT, "bob sees it off", |w| {
        !w.e2ee.is_on("d-me")
    });

    // This is the account's only device, with an encrypted chat: logging
    // out says so (and keeps the keys here), as the web client warns.
    let session = f.session.clone();
    cx.update(|cx| ircord_app::settings::open(&session, Some("encryption-device"), cx));
    click(&f, cx, "settings-log-out");
    let body = label(&f, cx, "confirm-body");
    assert!(
        body.starts_with(
            "IRCord signs out on this device and returns to the sign-in screen. \
             This is your only device that can read your encrypted chats. \
             Its keys stay on this computer when you log out"
        ),
        "{body}"
    );
}

#[gpui_kit::test]
fn a_new_device_shows_its_codes_and_another_approves_it(cx: &mut TestAppContext) {
    let backend = E2eeBackend::new();
    let rt = ircord_client::client::runtime().unwrap();
    // The account's first device, headless.
    let server = CannedServer::start(&rt);
    backend.serve(&server, "me", "d-bob", "m-bob", "bob");
    let phone = start_peer(
        &rt,
        server,
        &e2ee_snapshot("me", "d-bob", "m-bob", "bob"),
        "d-bob",
    );
    wait_until(&phone.client, WAIT, "the phone set up", |w| {
        w.e2ee.device.ready()
    });

    let shared = backend.clone();
    let f = open_with(cx, true, move |server| {
        shared.serve_device(server, "me");
        server.snapshot(&e2ee_snapshot("me", "d-bob", "m-bob", "bob"));
    });
    wait(cx, "this device waiting", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| matches!(c.read().e2ee.device, DeviceState::Waiting { .. }))
    });
    // The lock beside Direct messages says to set up this device first,
    // and takes you there.
    draw(&f, cx);
    assert_eq!(
        label(&f, cx, "encryption-group-new"),
        "New encrypted group: set up encryption on this device first, in Settings → Encryption."
    );
    click(&f, cx, "encryption-group-new");
    draw(&f, cx);
    assert!(shown(&f, cx, "encryption-settings-qr"));
    assert!(shown(&f, cx, "encryption-settings-experimental"));

    // The code the web client asks for: 20 digits in groups of five, and
    // the request is already in the mailbox every approving device reads.
    let code = label(&f, cx, "encryption-settings-code");
    assert_eq!(code.len(), 23, "20 digits in groups of five: {code}");
    assert_eq!(backend.approvals_to("me", "pending").len(), 1);
    audit(&f, cx, "settings while waiting for approval");

    phone.engine.approve(&code);
    wait(cx, "approved", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.device.ready())
    });
    draw(&f, cx);
    assert!(!shown(&f, cx, "encryption-settings-qr"));
    assert!(shown(&f, cx, "encryption-settings-fingerprint"));
    wait(cx, "both devices listed", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.devices.len() == 2)
    });
    audit(&f, cx, "settings once approved");
    let _ = cx.update(|cx| {
        let s = f.session.read(cx);
        let w = s.client().unwrap().read();
        w.e2ee.devices.iter().filter(|d| d.approved).count()
    });
    assert!(
        cx.update_window(f.window, |_, window, _| window
            .find_all_by_role(gpui_kit::Role::ListItem)
            .len())
            .unwrap()
            >= 2
    );
}

/// Your channel with bob and eve, on a server with encryption on; no direct
/// conversation with bob yet. Eve has no account, so encryption can't reach her.
fn channel_snapshot() -> ircord_client::contract::Snapshot {
    let mut s = crate::fixture::snapshot();
    let home = &mut s.networks[0];
    home.account = Some("me".into());
    home.features.encryption = true;
    s.capabilities.encryption = Some(ircord_client::contract::EncryptionCapability {
        experimental: true,
        max_payload: 3800,
        ..Default::default()
    });
    let eve = s.members.iter_mut().find(|m| m.id == "m-eve").unwrap();
    eve.account = "*".into();
    s
}

/// Right-click `id` and wait for its menu.
fn person_menu(f: &Fixture, cx: &mut TestAppContext, id: &'static str) {
    wait(cx, id, |cx| {
        f.window
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                window.try_find(id).is_some_and(|e| e.visible())
            })
            .unwrap_or(false)
    });
    cx.update_window(f.window, |_, window, cx| {
        window.hover(id, cx);
        window.right_click(id, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn the_person_menu_starts_an_encrypted_chat(cx: &mut TestAppContext) {
    let backend = E2eeBackend::new();
    let shared = backend.clone();
    let dm = e2ee_snapshot("me", "d-bob", "m-bob", "bob")
        .conversations
        .into_iter()
        .find(|c| c.id == "d-bob")
        .unwrap();
    let f = open_with(cx, true, move |server| {
        shared.serve(server, "me", "d-bob", "m-bob", "bob");
        server.snapshot(&channel_snapshot());
        server.route(
            "POST",
            "/api/v1/conversations",
            200,
            serde_json::to_value(&dm).unwrap(),
        );
    });
    let rt = ircord_client::client::runtime().unwrap();
    let server = CannedServer::start(&rt);
    backend.serve(&server, "bob", "d-me", "m-me", "me");
    let bob = start_peer(
        &rt,
        server,
        &e2ee_snapshot("bob", "d-me", "m-me", "me"),
        "d-me",
    );
    wait_until(&bob.client, WAIT, "bob set up", |w| w.e2ee.device.ready());
    wait(cx, "this device set up", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.device.ready())
    });
    f.session
        .update(cx, |s, cx| s.select_conversation("c-general", cx));
    draw(&f, cx);

    // Eve has no account: the entry says why it can't start.
    person_menu(&f, cx, "member-m-eve");
    assert!(shown(&f, cx, "menu-unavailable-encryption-start-person"));
    assert_eq!(
        label(&f, cx, "menu-unavailable-reason-encryption-start-person"),
        "Encryption needs the other person to be signed in to an account on this network."
    );
    cx.update_window(f.window, |_, window, cx| window.press("escape", cx))
        .unwrap();
    cx.run_until_parked();

    // Bob: it opens the direct conversation and starts encrypting it.
    person_menu(&f, cx, "member-m-bob");
    assert!(!present(&f, cx, "menu-unavailable-encryption-start-person"));
    cx.update_window(f.window, |_, window, cx| {
        let at = window
            .find_all_by_role(gpui_kit::Role::MenuItem)
            .into_iter()
            .find(|i| i.visible() && i.label() == Some("Start encrypted chat"))
            .expect("the entry")
            .bounds()
            .center();
        window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
    })
    .unwrap();
    cx.run_until_parked();
    wait(cx, "the direct conversation and the panel", |cx| {
        let s = f.session.read(cx);
        s.conversation.as_deref() == Some("d-bob")
            && s.panel.as_deref() == Some(ircord_app::features::encryption::PANEL)
    });
    wait(cx, "encryption on", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.is_on("d-bob"))
    });
    wait_until(&bob.client, WAIT, "bob's side on", |w| w.e2ee.is_on("d-me"));
    assert!(backend.plaintext().is_empty(), "{:?}", backend.plaintext());

    // Once on, the person menu no longer offers it.
    f.session.update(cx, |s, cx| {
        s.select_conversation("c-general", cx);
        s.set_panel(None, cx);
    });
    draw(&f, cx);
    person_menu(&f, cx, "member-m-bob");
    assert!(!present(&f, cx, "menu-unavailable-encryption-start-person"));
    let mut rows = Vec::new();
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        rows = crate::fixture::menu_rows(window, false);
    })
    .unwrap();
    assert!(rows.iter().any(|r| r == "Message"), "{rows:?}");
    assert!(
        !rows.iter().any(|r| r == "Start encrypted chat"),
        "already encrypted: {rows:?}"
    );
}

/// The other way round: this device set up encryption first, and a new
/// device of the account (as the web client's would) waits with its code.
/// The approval form counts it, refuses a wrong code, and approves the right
/// one typed in.
#[gpui_kit::test]
fn this_device_approves_a_new_one_by_its_code(cx: &mut TestAppContext) {
    let backend = E2eeBackend::new();
    let shared = backend.clone();
    let f = open_with(cx, true, move |server| {
        shared.serve(server, "me", "d-bob", "m-bob", "bob");
        server.snapshot(&e2ee_snapshot("me", "d-bob", "m-bob", "bob"));
    });
    wait(cx, "this device set up", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.device.ready())
    });
    let session = f.session.clone();
    cx.update(|cx| ircord_app::settings::open(&session, Some("encryption-device"), cx));
    draw(&f, cx);
    assert!(shown(&f, cx, "encryption-approve"));
    assert_eq!(
        label(&f, cx, "encryption-approve-waiting"),
        "No device is waiting. Open Settings → Encryption on the new device first."
    );

    let rt = ircord_client::client::runtime().unwrap();
    let server = CannedServer::start(&rt);
    backend.serve_device(&server, "me");
    let laptop = start_peer(
        &rt,
        server,
        &e2ee_snapshot("me", "d-bob", "m-bob", "bob"),
        "d-bob",
    );
    wait_until(&laptop.client, WAIT, "the laptop to wait", |w| {
        matches!(w.e2ee.device, DeviceState::Waiting { .. })
    });
    let DeviceState::Waiting { code, .. } = laptop.client.read().e2ee.device.clone() else {
        unreachable!()
    };
    for _ in 0..200 {
        cx.update(|cx| ircord_app::settings::open(&session, Some("encryption-device"), cx));
        draw(&f, cx);
        if app(&f, cx, |w| w.e2ee.waiting_approvals == 1) {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    draw(&f, cx);
    assert_eq!(
        label(&f, cx, "encryption-approve-waiting"),
        "1 device is waiting for approval."
    );
    audit(&f, cx, "settings with a device waiting for approval");

    type_enter(&f, cx, "encryption-approve-code", "11111 11111 11111 11111");
    wait(cx, "the refusal", |cx| {
        f.session.read(cx).client().is_some_and(|c| {
            matches!(
                c.read().e2ee.approving,
                ircord_client::store::e2ee::Approving::Failed(_)
            )
        })
    });
    draw(&f, cx);
    assert_eq!(
        label(&f, cx, "encryption-approve-outcome"),
        "No waiting device has this code. Check the code, or open it on the new device again."
    );

    type_enter(&f, cx, "encryption-approve-code", &code);
    wait(cx, "approved here", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.approving == ircord_client::store::e2ee::Approving::Done)
    });
    for _ in 0..200 {
        laptop.engine.poke();
        std::thread::sleep(Duration::from_millis(25));
        if laptop.client.read().e2ee.device.ready() {
            break;
        }
    }
    assert!(
        laptop.client.read().e2ee.device.ready(),
        "the laptop is approved"
    );
    draw(&f, cx);
    assert_eq!(
        label(&f, cx, "encryption-approve-outcome"),
        "The device is approved."
    );
}

fn type_enter(f: &Fixture, cx: &mut TestAppContext, id: &'static str, text: &str) {
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
        window.press("ctrl-a", cx);
        window.input(text, cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// An encrypted group from the views: the lock beside Direct messages
/// opens the picker; Bob invites this account, the
/// invitation card's Join enters it, the sidebar and header name it by its
/// title, the lock counts who is verified, and the panel lists every person
/// with their devices, the trust caveat and the security code to verify
/// one. Each view passes the audit.
#[gpui_kit::test]
fn an_encrypted_group_from_invitation_to_its_panel(cx: &mut TestAppContext) {
    let backend = E2eeBackend::new();
    let shared = backend.clone();
    let f = open_with(cx, true, move |server| {
        shared.serve(server, "me", "d-bob", "m-bob", "bob");
        server.snapshot(&e2ee_snapshot("me", "d-bob", "m-bob", "bob"));
    });
    let rt = ircord_client::client::runtime().unwrap();
    let server = CannedServer::start(&rt);
    backend.serve(&server, "bob", "d-me", "m-me", "me");
    let bob = start_peer(
        &rt,
        server,
        &e2ee_snapshot("bob", "d-me", "m-me", "me"),
        "d-me",
    );
    wait_until(&bob.client, WAIT, "bob set up", |w| w.e2ee.device.ready());
    wait(cx, "this device set up", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.device.ready())
    });

    // A group is started from the lock beside the Direct messages heading,
    // as in the web client, and no longer from the network menu.
    draw(&f, cx);
    assert!(shown(&f, cx, "encryption-group-new"));
    assert_eq!(label(&f, cx, "encryption-group-new"), "New encrypted group");
    audit(&f, cx, "the sidebar with New encrypted group");
    click(&f, cx, "encryption-group-new");
    assert!(shown(&f, cx, "encryption-group-submit"));
    // People are found as they are typed and chosen as chips; an account
    // that matches nobody can be added as typed, and one without
    // encryption keys is marked as waiting for an invitation message.
    type_enter(&f, cx, "people-picker-input", "bob");
    assert_eq!(label(&f, cx, "encryption-group-chip-0"), "bob");
    type_enter(&f, cx, "people-picker-input", "zed");
    wait(cx, "zed marked as waiting", |cx| {
        let mut text = String::new();
        cx.update_window(f.window, |_, window, cx| {
            window.render_frame(cx);
            text = window
                .try_find("encryption-group-chip-1")
                .and_then(|e| e.label().map(str::to_string))
                .unwrap_or_default();
        })
        .unwrap();
        text == "zed, gets an invitation once they set up encryption"
    });
    assert!(shown(&f, cx, "encryption-group-pending-note"));
    let problems = cx
        .update_window(f.window, |_, window, cx| {
            crate::audit::audit_dialog("the new group's people picker", window, cx)
        })
        .unwrap();
    assert!(problems.is_empty(), "{problems:#?}");
    // Backspace in the empty search takes back the last one.
    cx.update_window(f.window, |_, window, cx| {
        window.click("people-picker-input", cx);
        window.press("backspace", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!present(&f, cx, "encryption-group-chip-1"));
    assert!(present(&f, cx, "encryption-group-chip-0"));
    click(&f, cx, "encryption-group-cancel");
    assert!(!present(&f, cx, "encryption-group-submit"));
    assert!(cx.update(|cx| {
        ircord_app::registry::get(cx)
            .network_menu
            .get("encryption-group-new")
            .is_none()
    }));

    bob.engine.create_group("Weekend plans", vec!["me".into()]);
    wait(cx, "the invitation", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| !c.read().e2ee.invitations.is_empty())
    });
    f.session
        .update(cx, |s, cx| s.select_conversation("d-bob", cx));
    draw(&f, cx);
    assert!(shown(&f, cx, "encryption-invitation-0"));
    assert_eq!(
        label(&f, cx, "encryption-invitation-0"),
        "bob invited you to the encrypted group \"Weekend plans\"."
    );
    audit(&f, cx, "an invitation to an encrypted group");
    click(&f, cx, "encryption-invitation-join-0");
    wait(cx, "the group", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| !c.read().e2ee.groups.is_empty())
    });
    let group = app(&f, cx, |w| w.e2ee.groups.keys().next().unwrap().clone());
    assert_eq!(
        app(&f, cx, |w| ircord_client::store::parties::title(
            w,
            w.conversation(&group).unwrap()
        )),
        "Weekend plans"
    );
    assert!(app(&f, cx, |w| w.e2ee.invitations.is_empty()));
    f.session
        .update(cx, |s, cx| s.select_conversation(&group, cx));
    draw(&f, cx);
    assert!(shown(&f, cx, "encryption-lock"));
    assert_eq!(
        label(&f, cx, "encryption-lock"),
        "Encrypted group, 0 of 1 people verified (experimental)"
    );
    click(&f, cx, "encryption-lock");
    draw(&f, cx);
    assert!(shown(&f, cx, "encryption-group-panel"));
    assert_eq!(
        label(&f, cx, "encryption-group-state"),
        "Encrypted. 0 of 1 people verified."
    );
    assert!(
        label(&f, cx, "encryption-group-caveat").starts_with("An encrypted group is only as safe")
    );
    assert!(present(&f, cx, "encryption-group-member-0"));
    assert!(present(&f, cx, "encryption-group-member-1"));
    // This account is neither creator nor admin: nothing to remove or add.
    assert!(!present(&f, cx, "encryption-group-remove-0"));
    assert!(!present(&f, cx, "encryption-group-add-people"));
    audit(&f, cx, "an encrypted group's panel");

    // Verify Bob from here: his code, then the mark.
    let bob_row = app(&f, cx, |w| {
        w.e2ee.groups[&group]
            .members
            .iter()
            .position(|m| m.account == "bob")
            .unwrap()
    });
    click(&f, cx, &format!("encryption-group-verify-{bob_row}"));
    wait(cx, "the code", |cx| {
        let mut seen = false;
        let _ = cx.update_window(f.window, |_, window, cx| {
            window.render_frame(cx);
            seen = window.try_find("encryption-group-digits").is_some();
        });
        seen
    });
    for _ in 0..20 {
        if shown(&f, cx, "encryption-group-scan") {
            break;
        }
        cx.update_window(f.window, |_, window, cx| {
            let down = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                gpui_kit::px(0.),
                gpui_kit::px(-120.),
            ));
            window.scroll("encryption-group-panel", down, cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
    // By scanning his code, as the web client offers for each person; the
    // mark stays beside it.
    assert!(present(&f, cx, "encryption-group-mark"));
    let camera = FakeCamera::new(ircord_platform::camera::State::Running);
    camera.install(cx);
    click(&f, cx, "encryption-group-scan");
    assert!(camera.on.get());
    let theirs = rt.block_on(bob.engine.code_for("me")).unwrap().qr;
    camera.show(&theirs);
    draw_until(&f, cx, "bob verified", |cx| {
        f.session.read(cx).client().is_some_and(|c| {
            c.read()
                .e2ee
                .groups
                .values()
                .any(|g| g.verified() == (1, 1))
        })
    });
    draw(&f, cx);
    assert!(!camera.on.get(), "the scanner closed");
    assert_eq!(
        label(&f, cx, "encryption-group-state"),
        "Encrypted. You verified everyone in this group."
    );

    // Messages both ways, never in the clear.
    bob.engine.send(
        &bob.client.read().e2ee.groups.keys().next().unwrap().clone(),
        "hello from bob",
        None,
    );
    wait(cx, "bob's message", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| has_text(&c.read(), &group, "hello from bob"))
    });
    assert!(backend.plaintext().is_empty(), "{:?}", backend.plaintext());
}

/// Starting a group from the lock beside Direct messages: the dialog waits
/// while the group is being started. With only someone who has no keys yet
/// it cannot start and says why, still open (the banner says it only once
/// the dialog is closed); with someone who has keys it
/// starts, the dialog closes, and the group opens, selected among its
/// network's channels and named by its title.
#[gpui_kit::test]
fn a_new_group_opens_among_the_channels(cx: &mut TestAppContext) {
    let backend = E2eeBackend::new();
    let shared = backend.clone();
    let f = open_with(cx, true, move |server| {
        shared.serve(server, "me", "d-bob", "m-bob", "bob");
        server.snapshot(&e2ee_snapshot("me", "d-bob", "m-bob", "bob"));
    });
    let rt = ircord_client::client::runtime().unwrap();
    let server = CannedServer::start(&rt);
    backend.serve(&server, "bob", "d-me", "m-me", "me");
    let bob = start_peer(
        &rt,
        server,
        &e2ee_snapshot("bob", "d-me", "m-me", "me"),
        "d-me",
    );
    wait_until(&bob.client, WAIT, "bob set up", |w| w.e2ee.device.ready());
    wait(cx, "this device set up", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.device.ready())
    });
    f.session
        .update(cx, |s, cx| s.select_conversation("d-bob", cx));
    draw(&f, cx);
    click(&f, cx, "encryption-group-new");
    type_enter(&f, cx, "people-picker-input", "zed");
    wait(cx, "zed marked as waiting", |cx| {
        let mut seen = false;
        cx.update_window(f.window, |_, window, cx| {
            window.render_frame(cx);
            seen = window.try_find("encryption-group-pending-note").is_some();
        })
        .unwrap();
        seen
    });
    click(&f, cx, "encryption-group-submit");
    wait(cx, "the refusal", |cx| {
        let mut seen = false;
        cx.update_window(f.window, |_, window, cx| {
            window.render_frame(cx);
            seen = window.try_find("encryption-group-failed").is_some();
        })
        .unwrap();
        seen
    });
    assert_eq!(
        label(&f, cx, "encryption-group-failed"),
        "Nobody you chose has encryption set up yet, so the group can't start. Add at least one person who has."
    );
    assert!(present(&f, cx, "encryption-group-submit"));
    let problems = cx
        .update_window(f.window, |_, window, cx| {
            crate::audit::audit_dialog("a new group that cannot start", window, cx)
        })
        .unwrap();
    assert!(problems.is_empty(), "{problems:#?}");
    // Said once, in the dialog; the banner says it once the dialog is gone.
    assert!(!present(&f, cx, "encryption-group-error"));
    click(&f, cx, "encryption-group-cancel");
    assert!(present(&f, cx, "encryption-group-error"));

    click(&f, cx, "encryption-group-new");
    type_enter(&f, cx, "people-picker-input", "bob");
    type_enter(&f, cx, "people-picker-input", "zed");
    click(&f, cx, "encryption-group-submit");
    wait(cx, "the group", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| !c.read().e2ee.groups.is_empty())
    });
    let group = app(&f, cx, |w| w.e2ee.groups.keys().next().unwrap().clone());
    assert_eq!(
        app(&f, cx, |w| ircord_client::store::sidebar_order::section_of(
            w.conversation(&group).unwrap()
        )),
        ircord_client::store::sidebar_order::Section::Channels
    );
    wait(cx, "the group opened", |cx| {
        f.session.read(cx).conversation.as_deref() == Some(group.as_str())
    });
    assert!(
        !present(&f, cx, "encryption-group-submit"),
        "the dialog closed"
    );
    // On its network's list, whichever network was showing.
    let network = app(&f, cx, |w| {
        w.conversation(&group).unwrap().network_id.clone()
    });
    assert_eq!(
        cx.update(|cx| f.session.read(cx).network.clone()),
        Some(network)
    );
    draw(&f, cx);
    assert!(shown(&f, cx, &format!("conversation-{group}")));
    assert_eq!(
        label(&f, cx, &format!("conversation-{group}")),
        app(&f, cx, |w| ircord_client::store::parties::title(
            w,
            w.conversation(&group).unwrap()
        ))
    );
}

/// One group starts at a time. While one is still being started (its
/// people's keys are slow to find), cancelling its dialog and opening New
/// encrypted group again shows that start under way, and starts nothing
/// new; the group that opens is the one started, on its network, even after
/// another network was chosen meanwhile.
#[gpui_kit::test]
fn a_group_still_starting_is_the_one_that_opens(cx: &mut TestAppContext) {
    let backend = E2eeBackend::new();
    backend.slow_directory("slowpoke", Duration::from_secs(3));
    let shared = backend.clone();
    let f = open_with(cx, true, move |server| {
        shared.serve(server, "me", "d-bob", "m-bob", "bob");
        let mut snapshot = e2ee_snapshot("me", "d-bob", "m-bob", "bob");
        snapshot
            .networks
            .push(ircord_client::testing::network("n-other", "Other"));
        snapshot
            .conversations
            .push(ircord_client::contract::Conversation {
                id: "c-other".into(),
                network_id: "n-other".into(),
                kind: ircord_client::contract::ConversationKind::Channel,
                name: "elsewhere".into(),
                joined: true,
                member_ids: vec![ircord_client::testing::ME.into()],
                ..Default::default()
            });
        server.snapshot(&snapshot);
    });
    let rt = ircord_client::client::runtime().unwrap();
    let server = CannedServer::start(&rt);
    backend.serve(&server, "bob", "d-me", "m-me", "me");
    let bob = start_peer(
        &rt,
        server,
        &e2ee_snapshot("bob", "d-me", "m-me", "me"),
        "d-me",
    );
    wait_until(&bob.client, WAIT, "bob set up", |w| w.e2ee.device.ready());
    wait(cx, "this device set up", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.device.ready())
    });
    let home = app(&f, cx, |w| {
        w.conversation("d-bob").unwrap().network_id.clone()
    });
    f.session
        .update(cx, |s, cx| s.select_conversation("d-bob", cx));
    draw(&f, cx);

    // The first start, slow: slowpoke's keys take a while to look up.
    click(&f, cx, "encryption-group-new");
    type_enter(&f, cx, "people-picker-input", "bob");
    type_enter(&f, cx, "people-picker-input", "slowpoke");
    click(&f, cx, "encryption-group-submit");
    assert!(shown(&f, cx, "encryption-group-starting"));
    assert_eq!(
        label(&f, cx, "encryption-group-starting"),
        "Starting the group. Finding out who has encryption set up can take half a minute or more for each person whose IRCord server is asked."
    );
    let problems = cx
        .update_window(f.window, |_, window, cx| {
            crate::audit::audit_dialog("a new group starting", window, cx)
        })
        .unwrap();
    assert!(problems.is_empty(), "{problems:#?}");
    click(&f, cx, "encryption-group-cancel");
    assert!(!present(&f, cx, "encryption-group-submit"));

    // Opened again meanwhile: the start under way, not a second one.
    click(&f, cx, "encryption-group-new");
    assert!(
        shown(&f, cx, "encryption-group-starting"),
        "the dialog shows the start under way"
    );
    type_enter(&f, cx, "people-picker-input", "bob");
    click(&f, cx, "encryption-group-submit");
    click(&f, cx, "encryption-group-cancel");

    // Another network is showing when the group is ready.
    f.session
        .update(cx, |s, cx| s.select_conversation("c-other", cx));
    assert_eq!(
        cx.update(|cx| f.session.read(cx).network.clone())
            .as_deref(),
        Some("n-other")
    );
    wait(cx, "the group opened", |cx| {
        let s = f.session.read(cx);
        s.conversation
            .as_deref()
            .is_some_and(|c| s.client().unwrap().read().e2ee.groups.contains_key(c))
    });
    let group = cx.update(|cx| f.session.read(cx).conversation.clone().unwrap());
    // The first start's group, with slowpoke waiting, and no second one.
    assert_eq!(
        app(&f, cx, |w| w.e2ee.groups[&group].pending.clone()),
        ["slowpoke"]
    );
    std::thread::sleep(Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(app(&f, cx, |w| w.e2ee.groups.len()), 1);
    assert_eq!(
        cx.update(|cx| f.session.read(cx).network.clone()),
        Some(home)
    );
    draw(&f, cx);
    assert!(shown(&f, cx, &format!("conversation-{group}")));
    assert!(!present(&f, cx, "encryption-group-submit"));
}

/// The phone turns a passkey on the way the web client does (a wrap sealed
/// from its stored state), and writes the account record once it sees it.
fn passkey_on(backend: &E2eeBackend, phone: &Peer, credential: &[u8], prf: &[u8; 32]) {
    use ircord_client::e2ee::core::Device;
    use ircord_client::e2ee::vault::Vault;
    backend.add_passkey("me", "pk1", "YubiKey", credential);
    let storage = Vault::device_storage_in(&phone._dir.0, phone.key.clone());
    let wrap = Device::open(storage)
        .unwrap()
        .seal_passkey_wrap(credential, prf)
        .unwrap();
    backend.put_wrap("me", "pk1", &wrap);
    for _ in 0..400 {
        if backend.record_counter("me").is_some() {
            return;
        }
        phone.engine.poke();
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("the phone wrote no account record");
}

/// What the browser page hands back after the passkey prompt.
fn hand_off(credential: &[u8], prf: &[u8; 32]) -> ircord_client::e2ee::core::PasskeyUnlock {
    use ircord_client::e2ee::core::{HandoffKey, seal_handoff};
    let key = HandoffKey::generate().unwrap();
    let sealed = seal_handoff(&key.public_key(), credential, prf).unwrap();
    key.open(&sealed).unwrap()
}

/// The browser coming back to the app's loopback port.
fn come_back(port: u16, target: &str) -> String {
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        stream,
        "GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

/// The page the app opened in the browser, once it opened one at `path`
/// other than `before`.
fn opened_page(cx: &mut TestAppContext, path: &str, before: Option<&url::Url>) -> url::Url {
    let mut opened = None;
    for _ in 0..400 {
        cx.run_until_parked();
        opened = cx
            .opened_url()
            .filter(|u| u.contains(path) && before.is_none_or(|b| b.as_str() != u));
        if opened.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    url::Url::parse(&opened.expect("the page opened")).unwrap()
}

fn turning_on(f: &Fixture, cx: &mut TestAppContext) -> ircord_client::store::e2ee::TurningOn {
    app(f, cx, |w| w.e2ee.turning_on.clone())
}

/// This app is the account's only encrypted device: it lets a passkey add
/// devices itself. The switch asks first with the web client's trade-off,
/// opens the server's page with a hand-off (never its secret), and seals the
/// wrap with what the page returns; Cancel stops waiting; the switch turns
/// it off again.
#[gpui_kit::test]
fn this_device_turns_a_passkey_on_through_the_browser(cx: &mut TestAppContext) {
    use ircord_client::store::e2ee::TurningOn;
    let backend = E2eeBackend::new();
    let shared = backend.clone();
    let f = open_with(cx, true, move |server| {
        shared.serve(server, "me", "d-bob", "m-bob", "bob");
        server.snapshot(&e2ee_snapshot("me", "d-bob", "m-bob", "bob"));
    });
    wait(cx, "the passkeys read", |cx| {
        f.session.read(cx).client().is_some_and(|c| {
            let w = c.read();
            w.e2ee.device == DeviceState::Ready { approver: true }
                && w.e2ee.account_passkeys.is_some()
                && w.e2ee.passkey_rp.is_some()
        })
    });
    let session = f.session.clone();
    cx.update(|cx| ircord_app::settings::open(&session, Some("encryption-passkeys"), cx));
    draw(&f, cx);
    // No passkey yet: where to add one, which opens the web client there.
    assert!(present(&f, cx, "encryption-passkey-none"));
    assert!(!present(&f, cx, "encryption-passkey-browser"));
    click(&f, cx, "encryption-passkey-add");
    let add = opened_page(cx, "/?settings=add-passkey", None);
    assert_eq!(add.origin(), f.server.address().url().origin());
    // One added in the browser shows while Settings is open.
    backend.add_passkey("me", "pk1", "YubiKey", b"yubikey");
    for _ in 0..200 {
        draw(&f, cx);
        if present(&f, cx, "encryption-passkey-pk1") {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(label(&f, cx, "encryption-passkey-pk1"), "“YubiKey”");
    assert!(present(&f, cx, "encryption-passkey-switch-pk1"));
    assert!(present(&f, cx, "encryption-passkey-browser"));
    assert!(!present(&f, cx, "encryption-passkey-none"));
    audit(&f, cx, "settings with a passkey that is off");

    // The first try: the person cancels while the browser is open.
    click(&f, cx, "encryption-passkey-switch-pk1");
    click(&f, cx, "ok");
    let first = opened_page(cx, "/desktop/unlock?", None);
    let page = first.clone();
    let query: std::collections::HashMap<_, _> = page.query_pairs().into_owned().collect();
    assert_eq!(query["passkey"], "pk1");
    assert!(query.contains_key("handoff") && query.contains_key("unlock"));
    assert!(!query.contains_key("secret"));
    let port: u16 = query["port"].parse().unwrap();
    draw(&f, cx);
    assert_eq!(
        label(&f, cx, "encryption-passkey-turn-on-outcome"),
        "Waiting for the passkey in your browser…"
    );
    audit(
        &f,
        cx,
        "settings waiting for the browser to turn a passkey on",
    );
    click(&f, cx, "encryption-passkey-turn-on-cancel");
    assert_eq!(turning_on(&f, cx), TurningOn::Idle);
    let mut listening = true;
    for _ in 0..100 {
        listening = std::net::TcpStream::connect(("127.0.0.1", port)).is_ok();
        if !listening {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!listening, "the app still listens for the browser");

    // Again, and the page comes back with the passkey's output and the
    // secret the server gave it for an assertion of that passkey. While the
    // wrap is stored it is too late to cancel.
    backend.slow_wrap_puts("me", Duration::from_millis(1500));
    click(&f, cx, "encryption-passkey-switch-pk1");
    click(&f, cx, "ok");
    let page = opened_page(cx, "/desktop/unlock?", Some(&first));
    let (port, target) = backend
        .turn_on_answer("me", page.as_str(), &[6u8; 32])
        .expect("the hand-off the app made");
    let answer = std::thread::spawn(move || come_back(port, &target))
        .join()
        .unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    wait(cx, "the wrap being stored", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| matches!(c.read().e2ee.turning_on, TurningOn::Storing { .. }))
    });
    draw(&f, cx);
    assert_eq!(
        label(&f, cx, "encryption-passkey-turn-on-outcome"),
        "Turning on “YubiKey”…"
    );
    assert!(!present(&f, cx, "encryption-passkey-turn-on-cancel"));
    assert!(!present(&f, cx, "encryption-passkey-turn-on-ok"));
    wait(cx, "the passkey turned on", |cx| {
        f.session.read(cx).client().is_some_and(|c| {
            let w = c.read();
            w.e2ee.turning_on
                == TurningOn::Done {
                    passkey: "pk1".into(),
                }
                && w.e2ee.passkeys.as_ref().is_some_and(|p| p.len() == 1)
        })
    });
    assert!(backend.wrap("me", "pk1").is_some());
    draw(&f, cx);
    assert_eq!(
        label(&f, cx, "encryption-passkey-turn-on-outcome"),
        "“YubiKey” can now add devices to your encrypted chats."
    );
    assert_eq!(
        label(&f, cx, "encryption-passkey-pk1"),
        "“YubiKey” can add devices"
    );
    audit(&f, cx, "settings after turning a passkey on");
    click(&f, cx, "encryption-passkey-turn-on-ok");
    assert_eq!(turning_on(&f, cx), TurningOn::Idle);

    // The switch turns it off again, after asking.
    click(&f, cx, "encryption-passkey-switch-pk1");
    click(&f, cx, "ok");
    wait(cx, "the passkey turned off", |cx| {
        f.session.read(cx).client().is_some_and(|c| {
            c.read()
                .e2ee
                .passkeys
                .as_ref()
                .is_some_and(|p| p.is_empty())
        })
    });
    assert!(backend.wrap("me", "pk1").is_none());
}

#[gpui_kit::test]
fn removing_a_passkey_in_account_takes_its_encryption_with_it(cx: &mut TestAppContext) {
    let backend = E2eeBackend::new();
    let shared = backend.clone();
    let f = open_with(cx, true, move |server| {
        shared.serve(server, "me", "d-bob", "m-bob", "bob");
        server.snapshot(&e2ee_snapshot("me", "d-bob", "m-bob", "bob"));
        server.route(
            "GET",
            "/api/v1/auth/registration",
            200,
            serde_json::json!({"registrationEnabled": true, "passkeys": true}),
        );
    });
    backend.add_passkey("me", "pk1", "YubiKey", b"yubikey");
    backend.put_wrap("me", "pk1", b"sealed");
    let session = f.session.clone();
    cx.update(|cx| ircord_app::settings::open(&session, Some("encryption-passkeys"), cx));
    wait(cx, "the passkey that adds devices", |cx| {
        f.session.read(cx).client().is_some_and(|c| {
            let w = c.read();
            w.e2ee.device == DeviceState::Ready { approver: true }
                && w.e2ee.passkeys.as_ref().is_some_and(|p| p.len() == 1)
        })
    });
    cx.update(|cx| ircord_app::settings::open(&session, Some("passkeys"), cx));
    for _ in 0..200 {
        draw(&f, cx);
        if present(&f, cx, "passkey-pk1-details") {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(
        label(&f, cx, "passkey-pk1-details"),
        "Added 29 November 2026 · not used yet · syncs between devices · adds devices to encrypted chats"
    );
    click(&f, cx, "remove-passkey-pk1");
    assert!(present(&f, cx, "dialog"), "asks first");
    click(&f, cx, "ok");
    wait(cx, "the passkey and its wrap gone", |cx| {
        f.session.read(cx).client().is_some_and(|c| {
            let w = c.read();
            w.e2ee.passkeys.as_ref().is_some_and(|p| p.is_empty())
                && w.e2ee
                    .account_passkeys
                    .as_ref()
                    .is_some_and(|p| p.is_empty())
        })
    });
    assert!(backend.wrap("me", "pk1").is_none());
    // Removed on purpose here: no notice that the passkeys vanished.
    assert!(!app(&f, cx, |w| w.e2ee.passkeys_vanished));
}

#[gpui_kit::test]
fn removing_a_passkey_while_a_sync_holds_the_engine_is_not_reported_as_vanished(
    cx: &mut TestAppContext,
) {
    let backend = E2eeBackend::new();
    let shared = backend.clone();
    let f = open_with(cx, true, move |server| {
        shared.serve(server, "me", "d-bob", "m-bob", "bob");
        server.snapshot(&e2ee_snapshot("me", "d-bob", "m-bob", "bob"));
        server.route(
            "GET",
            "/api/v1/auth/registration",
            200,
            serde_json::json!({"registrationEnabled": true, "passkeys": true}),
        );
    });
    backend.add_passkey("me", "pk1", "YubiKey", b"yubikey");
    backend.put_wrap("me", "pk1", b"sealed");
    let session = f.session.clone();
    cx.update(|cx| ircord_app::settings::open(&session, Some("encryption-passkeys"), cx));
    wait(cx, "the passkey that adds devices", |cx| {
        f.session.read(cx).client().is_some_and(|c| {
            let w = c.read();
            w.e2ee.device == DeviceState::Ready { approver: true }
                && w.e2ee.passkeys.as_ref().is_some_and(|p| p.len() == 1)
        })
    });
    cx.update(|cx| ircord_app::settings::open(&session, Some("passkeys"), cx));
    for _ in 0..200 {
        draw(&f, cx);
        if present(&f, cx, "remove-passkey-pk1") {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    // A sync holds the engine, its wraps read answering only after the
    // passkey is gone.
    backend.slow_wrap_lists("me", Duration::from_millis(1500));
    cx.update(|cx| ircord_app::features::encryption::engine(&session, cx).map(|e| e.poke()));
    std::thread::sleep(Duration::from_millis(400));
    click(&f, cx, "remove-passkey-pk1");
    click(&f, cx, "ok");
    wait(cx, "the passkey and its wrap gone", |cx| {
        f.session.read(cx).client().is_some_and(|c| {
            let w = c.read();
            w.e2ee.passkeys.as_ref().is_some_and(|p| p.is_empty())
                && w.e2ee
                    .account_passkeys
                    .as_ref()
                    .is_some_and(|p| p.is_empty())
        })
    });
    std::thread::sleep(Duration::from_millis(2500));
    draw(&f, cx);
    assert!(!app(&f, cx, |w| w.e2ee.passkeys_vanished));
}

const LOG_OUT: &str = "IRCord signs out on this device and returns to the sign-in screen.";
const ONLY_IDENTITY: &str = "No other device or passkey holds your encryption identity: \
    if this device's keys are lost, your encrypted chats start fresh. Approve a second \
    device, or let a passkey add devices, in Settings → Encryption.";

/// The Log out prompt's text, after `open` asks, then Cancel.
fn log_out_says(
    f: &Fixture,
    cx: &mut TestAppContext,
    open: impl Fn(&mut TestAppContext),
) -> String {
    open(cx);
    draw(f, cx);
    assert!(present(f, cx, "dialog"), "asks first");
    let body = label(f, cx, "confirm-body");
    click(f, cx, "cancel");
    assert!(!present(f, cx, "dialog"));
    cx.update(|cx| {
        assert!(matches!(
            f.session.read(cx).phase,
            ircord_app::session::Phase::SignedIn { .. }
        ))
    });
    body
}

/// The only device of the account, holding its identity: Settings →
/// Encryption suggests a second device, and every log-out (the foot of
/// Settings, Settings → Account, your menu in the sidebar) says that no
/// other device or passkey holds the identity, until a passkey can add
/// devices.
#[gpui_kit::test]
fn logging_out_of_the_only_device_says_what_it_alone_holds(cx: &mut TestAppContext) {
    let backend = E2eeBackend::new();
    let shared = backend.clone();
    let f = open_with(cx, true, move |server| {
        shared.serve(server, "me", "d-bob", "m-bob", "bob");
        server.snapshot(&e2ee_snapshot("me", "d-bob", "m-bob", "bob"));
        server.route(
            "GET",
            "/api/v1/auth/devices",
            200,
            serde_json::json!({"devices": [
                {"id": "d-here", "current": true, "name": "", "browser": "IRCord-GPUI",
                 "os": "Linux", "formFactor": "desktop", "signedInAt": "2026-11-21T09:00:00Z",
                 "status": "connected"}
            ]}),
        );
    });
    wait(cx, "set up alone, no passkey", |cx| {
        f.session.read(cx).client().is_some_and(|c| {
            let w = c.read();
            w.e2ee.device == DeviceState::Ready { approver: true }
                && w.e2ee.devices.len() == 1
                && w.e2ee.passkeys.as_ref().is_some_and(|p| p.is_empty())
        })
    });
    let session = f.session.clone();
    cx.update(|cx| ircord_app::settings::open(&session, Some("encryption-device"), cx));
    draw(&f, cx);
    assert!(present(&f, cx, "encryption-settings-second-device"));
    audit(&f, cx, "settings on the only device");

    let alone = format!("{LOG_OUT} {ONLY_IDENTITY}");
    let foot = log_out_says(&f, cx, |cx| click(&f, cx, "settings-log-out"));
    assert_eq!(foot, alone);
    cx.update(|cx| ircord_app::settings::open(&session, Some("log-out"), cx));
    let account = log_out_says(&f, cx, |cx| click(&f, cx, "log-out-button"));
    assert_eq!(account, alone);
    let sidebar = log_out_says(&f, cx, |cx| {
        click(&f, cx, "self-menu");
        click(&f, cx, "menu-danger-sign-out");
    });
    assert_eq!(sidebar, alone);
    // Signing this device out in the device list says the same.
    cx.update(|cx| ircord_app::settings::open(&session, Some("device-sessions"), cx));
    for _ in 0..200 {
        draw(&f, cx);
        if present(&f, cx, "sign-out-d-here") {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let device_list = log_out_says(&f, cx, |cx| {
        reveal_in(&f, cx, "settings-content", "sign-out-d-here");
        click(&f, cx, "sign-out-d-here")
    });
    assert_eq!(device_list, alone);

    // A passkey that can add devices holds the identity too.
    backend.add_passkey("me", "pk1", "YubiKey", b"yubikey");
    backend.put_wrap("me", "pk1", b"sealed");
    cx.update(|cx| ircord_app::settings::open(&session, Some("encryption-passkeys"), cx));
    wait(cx, "the passkey that adds devices", |cx| {
        f.session.read(cx).client().is_some_and(|c| {
            c.read()
                .e2ee
                .passkeys
                .as_ref()
                .is_some_and(|p| p.len() == 1)
        })
    });
    // The history is still on this device alone.
    draw(&f, cx);
    assert!(present(&f, cx, "encryption-settings-second-device"));
    let with_passkey = log_out_says(&f, cx, |cx| click(&f, cx, "settings-log-out"));
    assert_eq!(with_passkey, LOG_OUT);

    click(&f, cx, "settings-log-out");
    click(&f, cx, "ok");
    wait(cx, "signed out", |cx| {
        matches!(
            f.session.read(cx).phase,
            ircord_app::session::Phase::SignIn { .. }
        )
    });
}

fn this_device(f: &Fixture, cx: &mut TestAppContext) -> DeviceState {
    cx.update(|cx| {
        f.session
            .read(cx)
            .client()
            .map(|c| c.read().e2ee.device.clone())
            .unwrap_or_default()
    })
}

#[gpui_kit::test]
fn a_new_device_uses_a_passkey_and_notices_a_device_added_later(cx: &mut TestAppContext) {
    let toasts = crate::notifications::record_toasts(cx);
    let backend = E2eeBackend::new();
    let rt = ircord_client::client::runtime().unwrap();
    let server = CannedServer::start(&rt);
    backend.serve(&server, "me", "d-bob", "m-bob", "bob");
    let phone = start_peer(
        &rt,
        server,
        &e2ee_snapshot("me", "d-bob", "m-bob", "bob"),
        "d-bob",
    );
    wait_until(&phone.client, WAIT, "the phone set up", |w| {
        w.e2ee.device.ready()
    });
    let (credential, prf) = (b"yubikey".as_slice(), [5u8; 32]);
    passkey_on(&backend, &phone, credential, &prf);
    drop(phone);

    let shared = backend.clone();
    let f = open_with(cx, true, move |server| {
        shared.serve_device(server, "me");
        server.snapshot(&e2ee_snapshot("me", "d-bob", "m-bob", "bob"));
    });
    wait(cx, "the passkey offered", |cx| {
        f.session.read(cx).client().is_some_and(|c| {
            let w = c.read();
            matches!(w.e2ee.device, DeviceState::Waiting { .. })
                && w.e2ee.passkeys.as_ref().is_some_and(|p| p.len() == 1)
        })
    });
    let session = f.session.clone();
    cx.update(|cx| ircord_app::settings::open(&session, Some("encryption-device"), cx));
    draw(&f, cx);
    // "Use a passkey" beside the code, which stays.
    assert!(shown(&f, cx, "encryption-use-passkey-button"));
    assert!(present(&f, cx, "encryption-settings-code"));
    audit(&f, cx, "settings offering a passkey");

    let engine = cx
        .update(|cx| ircord_app::features::encryption::engine(&session, cx))
        .unwrap();
    // Use a passkey opens the server's unlock page and listens for it;
    // Cancel stops the wait, and the app no longer listens.
    click(&f, cx, "encryption-use-passkey-button");
    let mut opened = None;
    for _ in 0..400 {
        cx.run_until_parked();
        opened = cx.opened_url().filter(|u| u.contains("/desktop/unlock?"));
        if opened.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let page = url::Url::parse(&opened.expect("the unlock page opened")).unwrap();
    let port: u16 = page
        .query_pairs()
        .find(|(k, _)| k == "port")
        .map(|(_, v)| v.parse().unwrap())
        .unwrap();
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_ok());
    draw(&f, cx);
    assert!(shown(&f, cx, "encryption-use-passkey-cancel"));
    click(&f, cx, "encryption-use-passkey-cancel");
    wait(cx, "the wait stopped", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.unlocking == ircord_client::store::e2ee::Unlocking::Idle)
    });
    let mut listening = true;
    for _ in 0..100 {
        listening = std::net::TcpStream::connect(("127.0.0.1", port)).is_ok();
        if !listening {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!listening, "the app still listens for the browser");
    draw(&f, cx);
    assert!(!present(&f, cx, "encryption-use-passkey-cancel"));
    // The engine's own work shows no Cancel.
    engine.unlock_started();
    wait(cx, "busy without a browser", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.unlocking == ircord_client::store::e2ee::Unlocking::Busy)
    });
    draw(&f, cx);
    assert!(!present(&f, cx, "encryption-use-passkey-cancel"));
    engine.unlock_failed(None);

    // The browser page came back with another passkey's secret.
    engine.add_with_handoff(hand_off(b"not-mine", &prf));
    wait(cx, "the refusal", |cx| {
        f.session.read(cx).client().is_some_and(|c| {
            matches!(
                c.read().e2ee.unlocking,
                ircord_client::store::e2ee::Unlocking::Failed(_)
            )
        })
    });
    draw(&f, cx);
    assert_eq!(
        label(&f, cx, "encryption-use-passkey-outcome"),
        "That passkey does not belong to this account's encryption keys."
    );

    engine.add_with_handoff(hand_off(credential, &prf));
    wait(cx, "added with the passkey", |cx| {
        f.session.read(cx).client().is_some_and(|c| {
            let w = c.read();
            w.e2ee.added_with_passkey && w.e2ee.device == DeviceState::Ready { approver: true }
        })
    });
    wait(cx, "both devices listed", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.devices.len() == 2)
    });
    cx.update(|cx| ircord_app::settings::open(&session, Some("encryption-device"), cx));
    draw(&f, cx);
    assert!(!shown(&f, cx, "encryption-settings-qr"));
    assert!(
        label(&f, cx, "encryption-passkey-note")
            .starts_with("This device was added. Your encrypted chats will open here"),
    );
    // The account's passkeys, each with its switch.
    assert!(present(&f, cx, "encryption-passkey-pk1"));
    assert_eq!(
        label(&f, cx, "encryption-passkey-pk1"),
        "“YubiKey” can add devices"
    );
    assert!(present(&f, cx, "encryption-passkey-switch-pk1"));
    let own = app(&f, cx, |w| {
        w.e2ee.devices.iter().find(|d| d.this).unwrap().id.clone()
    });
    assert!(
        label(&f, cx, &format!("encryption-device-{own}"))
            .ends_with("This device · Added with the passkey “YubiKey”"),
        "{}",
        label(&f, cx, &format!("encryption-device-{own}"))
    );
    audit(&f, cx, "settings after a passkey added this device");
    assert!(present(&f, cx, "encryption-passkey-note-ok"));
    engine.dismiss_passkey_notes();
    wait(cx, "the note dismissed", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| !c.read().e2ee.added_with_passkey)
    });

    // A tablet is approved by code from this device: no notice, since this
    // device added it. One the phone (back) adds is another matter.
    let server = CannedServer::start(&rt);
    backend.serve_device(&server, "me");
    let tablet = start_peer(
        &rt,
        server,
        &e2ee_snapshot("me", "d-bob", "m-bob", "bob"),
        "d-bob",
    );
    wait_until(&tablet.client, WAIT, "the tablet to wait", |w| {
        matches!(w.e2ee.device, DeviceState::Waiting { .. })
    });
    let DeviceState::Waiting { code, .. } = tablet.client.read().e2ee.device.clone() else {
        unreachable!()
    };
    let server = CannedServer::start(&rt);
    backend.serve_device(&server, "me");
    let other = start_peer(
        &rt,
        server,
        &e2ee_snapshot("me", "d-bob", "m-bob", "bob"),
        "d-bob",
    );
    wait_until(&other.client, WAIT, "the other device to wait", |w| {
        matches!(w.e2ee.device, DeviceState::Waiting { .. })
    });
    for _ in 0..200 {
        if app(&f, cx, |w| w.e2ee.waiting_approvals >= 1) {
            break;
        }
        engine.poke();
        std::thread::sleep(Duration::from_millis(25));
        cx.run_until_parked();
    }
    engine.approve(&code);
    wait(cx, "the tablet approved here", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.approving == ircord_client::store::e2ee::Approving::Done)
    });
    for _ in 0..200 {
        tablet.engine.poke();
        std::thread::sleep(Duration::from_millis(25));
        if tablet.client.read().e2ee.device.ready() {
            break;
        }
    }
    // The tablet now holds the identity key too, and approves the other one.
    let DeviceState::Waiting { code, .. } = other.client.read().e2ee.device.clone() else {
        unreachable!()
    };
    for _ in 0..200 {
        tablet.engine.poke();
        std::thread::sleep(Duration::from_millis(25));
        if tablet.client.read().e2ee.waiting_approvals >= 1 {
            break;
        }
    }
    tablet.engine.approve(&code);
    wait_until(&tablet.client, WAIT, "the other device approved", |w| {
        w.e2ee.approving == ircord_client::store::e2ee::Approving::Done
    });
    for _ in 0..200 {
        other.engine.poke();
        std::thread::sleep(Duration::from_millis(25));
        if other.client.read().e2ee.device.ready() {
            break;
        }
    }
    assert_eq!(
        other.client.read().e2ee.device,
        DeviceState::Ready { approver: true },
        "a device approved by a code-approved one holds the identity key"
    );
    for _ in 0..400 {
        if app(&f, cx, |w| !w.e2ee.notices.is_empty()) {
            break;
        }
        engine.poke();
        std::thread::sleep(Duration::from_millis(25));
        cx.run_until_parked();
    }
    let notices = app(&f, cx, |w| w.e2ee.notices.clone());
    assert_eq!(notices.len(), 1, "only the device another one added");
    cx.update(|cx| {
        session.update(cx, |s, cx| {
            s.navigate(ircord_app::route::Route::Conversation("d-bob".into()), cx)
        })
    });
    draw(&f, cx);
    assert!(shown(&f, cx, "encryption-banner-device"));
    assert!(
        label(&f, cx, "encryption-banner-device")
            .contains("A new device was added to your encrypted chats"),
    );
    assert!(
        toasts
            .borrow()
            .iter()
            .any(|t| t.title == "A new device was added to your encrypted chats"),
        "a system notification"
    );
    audit(&f, cx, "a conversation with a device notice");
    click(&f, cx, "encryption-banner-device-dismiss");
    wait(cx, "the notice dismissed", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.notices.is_empty())
    });
    draw(&f, cx);
    assert!(!present(&f, cx, "encryption-banner-device"));
}

#[gpui_kit::test]
fn a_passkey_the_sign_in_page_asked_adds_this_device(cx: &mut TestAppContext) {
    let backend = E2eeBackend::new();
    let rt = ircord_client::client::runtime().unwrap();
    let server = CannedServer::start(&rt);
    backend.serve(&server, "me", "d-bob", "m-bob", "bob");
    let phone = start_peer(
        &rt,
        server,
        &e2ee_snapshot("me", "d-bob", "m-bob", "bob"),
        "d-bob",
    );
    wait_until(&phone.client, WAIT, "the phone set up", |w| {
        w.e2ee.device.ready()
    });
    let (credential, prf) = (b"phone-passkey".as_slice(), [8u8; 32]);
    passkey_on(&backend, &phone, credential, &prf);

    let shared = backend.clone();
    let f = open_with(cx, true, move |server| {
        shared.serve_device(server, "me");
        server.snapshot(&e2ee_snapshot("me", "d-bob", "m-bob", "bob"));
        // The sign-in page asked the passkey and returned its secret.
        ircord_client::e2ee::passkey::hold(
            &server.api().server().origin(),
            hand_off(credential, &prf),
        );
    });
    wait(cx, "added with the passkey, no code shown", |cx| {
        f.session.read(cx).client().is_some_and(|c| {
            let w = c.read();
            w.e2ee.added_with_passkey && w.e2ee.device.ready()
        })
    });
    assert_eq!(this_device(&f, cx), DeviceState::Ready { approver: true });
}

/// The server leaves Bob's device list out after this device checked one:
/// the chat says his new devices are on hold, and why, until it shows a list
/// that checks again.
#[gpui_kit::test]
fn a_withheld_device_list_puts_new_devices_on_hold(cx: &mut TestAppContext) {
    let backend = E2eeBackend::new();
    let shared = backend.clone();
    let f = open_with(cx, true, move |server| {
        shared.serve(server, "me", "d-bob", "m-bob", "bob");
        server.snapshot(&e2ee_snapshot("me", "d-bob", "m-bob", "bob"));
    });
    let rt = ircord_client::client::runtime().unwrap();
    let server = CannedServer::start(&rt);
    backend.serve(&server, "bob", "d-me", "m-me", "me");
    let bob = start_peer(
        &rt,
        server,
        &e2ee_snapshot("bob", "d-me", "m-me", "me"),
        "d-me",
    );
    wait_until(&bob.client, WAIT, "bob set up", |w| w.e2ee.device.ready());
    wait(cx, "this device set up", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.device.ready())
    });
    let session = f.session.clone();
    let engine = cx
        .update(|cx| ircord_app::features::encryption::engine(&session, cx))
        .unwrap();
    // Bob's directory is read on every pass, not once a minute.
    engine.hurry_let_in();
    engine.start_chat("d-bob");
    wait(cx, "encryption on", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.is_on("d-bob"))
    });
    f.session
        .update(cx, |s, cx| s.select_conversation("d-bob", cx));
    draw(&f, cx);
    assert!(!present(&f, cx, "encryption-banner-held"));

    backend.withhold_list("bob", true);
    for _ in 0..400 {
        if app(&f, cx, |w| w.e2ee.held_back.contains_key("bob")) {
            break;
        }
        engine.poke();
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
    }
    draw(&f, cx);
    assert!(shown(&f, cx, "encryption-banner-held"));
    let text = label(&f, cx, "encryption-banner-held");
    assert!(text.contains("bob"), "{text}");
    assert!(text.contains("left it out"), "{text}");
    audit(&f, cx, "a chat whose peer's new devices are on hold");

    backend.withhold_list("bob", false);
    for _ in 0..400 {
        if !app(&f, cx, |w| w.e2ee.held_back.contains_key("bob")) {
            break;
        }
        engine.poke();
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
    }
    draw(&f, cx);
    assert!(!present(&f, cx, "encryption-banner-held"));
}

/// A camera for tests: it shows whatever picture the test puts in front of
/// it, and notes when it is turned off.
#[derive(Clone)]
struct FakeCamera {
    picture: std::rc::Rc<std::cell::RefCell<Option<ircord_platform::camera::Frame>>>,
    state: std::rc::Rc<std::cell::Cell<ircord_platform::camera::State>>,
    on: std::rc::Rc<std::cell::Cell<bool>>,
    /// The one the app opened, whose going away turns the camera off.
    opened: bool,
}

impl FakeCamera {
    fn new(state: ircord_platform::camera::State) -> Self {
        Self {
            picture: Default::default(),
            state: std::rc::Rc::new(std::cell::Cell::new(state)),
            on: Default::default(),
            opened: false,
        }
    }

    /// Hold up a QR code of `text`.
    fn show(&self, text: &str) {
        let serial = self.picture.borrow().as_ref().map_or(0, |p| p.serial) + 1;
        let mut frame = ircord_platform::camera::qr_picture(text, 3, 320, 240).unwrap();
        frame.serial = serial;
        *self.picture.borrow_mut() = Some(frame);
    }

    /// Opening a camera hands out this one.
    fn install(&self, cx: &mut TestAppContext) {
        let fake = self.clone();
        cx.update(|cx| {
            cx.set_global(ircord_app::features::encryption::scan::Opener(
                std::rc::Rc::new(move |_, _| {
                    fake.on.set(true);
                    let mut opened = fake.clone();
                    opened.opened = true;
                    Ok(Box::new(opened) as Box<dyn ircord_platform::camera::Camera>)
                }),
            ))
        });
    }
}

impl ircord_platform::camera::Camera for FakeCamera {
    fn state(&self) -> ircord_platform::camera::State {
        self.state.get()
    }
    fn frame(&self, after: u64) -> Option<ircord_platform::camera::Frame> {
        self.picture
            .borrow()
            .as_ref()
            .filter(|p| p.serial > after)
            .cloned()
    }
}

impl Drop for FakeCamera {
    fn drop(&mut self) {
        if self.opened {
            self.on.set(false);
        }
    }
}

/// Draw until `condition`, so that the scanner reads what the camera shows.
fn draw_until(
    f: &Fixture,
    cx: &mut TestAppContext,
    what: &str,
    condition: impl Fn(&mut gpui_kit::App) -> bool,
) {
    let deadline = std::time::Instant::now() + WAIT;
    loop {
        draw(f, cx);
        if cx.update(|cx| condition(cx)) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Approving with the camera: Scan QR code opens the scanner, a QR code
/// that is no approval code is named as such and scanning goes on, and the
/// new device's QR code approves it, closes the scanner and turns the
/// camera off. Typing the code stays beside it.
#[gpui_kit::test]
fn this_device_approves_a_new_one_by_scanning_its_qr_code(cx: &mut TestAppContext) {
    let backend = E2eeBackend::new();
    let shared = backend.clone();
    let f = open_with(cx, true, move |server| {
        shared.serve(server, "me", "d-bob", "m-bob", "bob");
        server.snapshot(&e2ee_snapshot("me", "d-bob", "m-bob", "bob"));
    });
    let camera = FakeCamera::new(ircord_platform::camera::State::Running);
    camera.install(cx);
    wait(cx, "this device set up", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.device.ready())
    });
    let rt = ircord_client::client::runtime().unwrap();
    let server = CannedServer::start(&rt);
    backend.serve_device(&server, "me");
    let laptop = start_peer(
        &rt,
        server,
        &e2ee_snapshot("me", "d-bob", "m-bob", "bob"),
        "d-bob",
    );
    wait_until(&laptop.client, WAIT, "the laptop to wait", |w| {
        matches!(w.e2ee.device, DeviceState::Waiting { .. })
    });
    let DeviceState::Waiting { qr, .. } = laptop.client.read().e2ee.device.clone() else {
        unreachable!()
    };
    let session = f.session.clone();
    cx.update(|cx| ircord_app::settings::open(&session, Some("encryption-device"), cx));
    draw(&f, cx);
    assert!(shown(&f, cx, "encryption-approve-code"), "typing stays");
    click(&f, cx, "encryption-approve-scan");
    assert!(camera.on.get(), "the camera is on while the scanner is");
    assert_eq!(
        label(&f, cx, "encryption-scan-status"),
        "Hold the QR code up to the camera."
    );
    let problems = cx
        .update_window(f.window, |_, window, cx| {
            crate::audit::audit_dialog("the QR scanner", window, cx)
        })
        .unwrap();
    assert!(problems.is_empty(), "{problems:#?}");

    camera.show("https://ircord.com");
    for _ in 0..200 {
        if present(&f, cx, "encryption-scan-wrong") {
            break;
        }
        draw(&f, cx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        label(&f, cx, "encryption-scan-wrong"),
        "This QR code is not an approval code. Hold up the one Settings → Encryption shows on the new device."
    );
    assert!(app(&f, cx, |w| w.e2ee.approving
        == ircord_client::store::e2ee::Approving::Idle));

    // An approval code no waiting device has: the scanner closes on it,
    // and the outcome says so, as for one typed.
    camera.show(&ircord_client::e2ee::approval::qr_text(
        "00000000000000000000",
    ));
    draw_until(&f, cx, "the refusal", |cx| {
        f.session.read(cx).client().is_some_and(|c| {
            matches!(
                c.read().e2ee.approving,
                ircord_client::store::e2ee::Approving::Failed(_)
            )
        })
    });
    draw(&f, cx);
    assert!(!camera.on.get(), "the camera is off");
    assert!(
        !present(&f, cx, "encryption-scan-preview"),
        "the scanner closed"
    );
    assert_eq!(
        label(&f, cx, "encryption-approve-outcome"),
        "No waiting device has this code. Check the code, or open it on the new device again."
    );
    // The new device's own code this time.
    camera.show(&qr);
    click(&f, cx, "encryption-approve-scan");
    draw_until(&f, cx, "approved here", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.approving == ircord_client::store::e2ee::Approving::Done)
    });
    draw(&f, cx);
    assert!(
        !present(&f, cx, "encryption-scan-preview"),
        "the scanner closed"
    );
    assert!(!camera.on.get(), "the camera is off");
    for _ in 0..200 {
        laptop.engine.poke();
        std::thread::sleep(Duration::from_millis(25));
        if laptop.client.read().e2ee.device.ready() {
            break;
        }
    }
    assert!(
        laptop.client.read().e2ee.device.ready(),
        "the laptop is approved"
    );
    assert_eq!(
        label(&f, cx, "encryption-approve-outcome"),
        "The device is approved."
    );
}

/// A camera that is missing or refused says so, and Cancel closes the
/// scanner and turns the camera off.
#[gpui_kit::test]
fn the_scanner_says_why_the_camera_cannot_be_used(cx: &mut TestAppContext) {
    let backend = E2eeBackend::new();
    let shared = backend.clone();
    let f = open_with(cx, true, move |server| {
        shared.serve(server, "me", "d-bob", "m-bob", "bob");
        server.snapshot(&e2ee_snapshot("me", "d-bob", "m-bob", "bob"));
    });
    wait(cx, "this device set up", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.device.ready())
    });
    let session = f.session.clone();
    cx.update(|cx| ircord_app::settings::open(&session, Some("encryption-device"), cx));
    use ircord_platform::camera::State;
    for (state, text) in [
        (
            State::Denied,
            "This app may not use the camera. Allow it in your system's privacy settings, or type the code instead.",
        ),
        (
            State::NoCamera,
            "No camera was found. Type the code instead.",
        ),
        (
            State::Failed,
            "The camera could not be used. Type the code instead.",
        ),
        (State::Starting, "Turning the camera on…"),
    ] {
        let camera = FakeCamera::new(state);
        camera.install(cx);
        draw(&f, cx);
        click(&f, cx, "encryption-approve-scan");
        assert_eq!(label(&f, cx, "encryption-scan-status"), text);
        click(&f, cx, "encryption-scan-cancel");
        draw(&f, cx);
        assert!(
            !present(&f, cx, "encryption-scan-preview"),
            "{state:?}: closed"
        );
        assert!(!camera.on.get(), "{state:?}: the camera is off");
    }
    // A camera that opens but sends no picture fails after the limit.
    cx.update(|cx| {
        cx.set_global(ircord_app::features::encryption::scan::StartLimit(
            Duration::from_millis(30),
        ))
    });
    let stuck = FakeCamera::new(State::Starting);
    stuck.install(cx);
    click(&f, cx, "encryption-approve-scan");
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(
        label(&f, cx, "encryption-scan-status"),
        "The camera could not be used. Type the code instead."
    );
    click(&f, cx, "encryption-scan-cancel");
    assert!(!stuck.on.get());
    // No camera backend at all: the same as one that failed.
    cx.update(|cx| {
        cx.set_global(ircord_app::features::encryption::scan::Opener(
            std::rc::Rc::new(|_, _| Err("no camera backend in this build".into())),
        ))
    });
    click(&f, cx, "encryption-approve-scan");
    assert_eq!(
        label(&f, cx, "encryption-scan-status"),
        "The camera could not be used. Type the code instead."
    );
}

/// Verifying with the camera: in an encrypted chat the panel's Scan their
/// code reads the other person's QR code; another chat's code is named a
/// mismatch and does not verify, and theirs verifies them.
#[gpui_kit::test]
fn scanning_their_security_code_verifies_them(cx: &mut TestAppContext) {
    let backend = E2eeBackend::new();
    let shared = backend.clone();
    let f = open_with(cx, true, move |server| {
        shared.serve(server, "me", "d-bob", "m-bob", "bob");
        server.snapshot(&e2ee_snapshot("me", "d-bob", "m-bob", "bob"));
    });
    let camera = FakeCamera::new(ircord_platform::camera::State::Running);
    camera.install(cx);
    let rt = ircord_client::client::runtime().unwrap();
    let server = CannedServer::start(&rt);
    backend.serve(&server, "bob", "d-me", "m-me", "me");
    let bob = start_peer(
        &rt,
        server,
        &e2ee_snapshot("bob", "d-me", "m-me", "me"),
        "d-me",
    );
    wait_until(&bob.client, WAIT, "bob set up", |w| w.e2ee.device.ready());
    wait(cx, "this device set up", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.device.ready())
    });
    f.session
        .update(cx, |s, cx| s.select_conversation("d-bob", cx));
    draw(&f, cx);
    click(&f, cx, "encryption-lock");
    wait(cx, "the panel", |cx| {
        f.session.read(cx).panel.as_deref() == Some(ircord_app::features::encryption::PANEL)
    });
    click(&f, cx, "encryption-panel-start");
    wait(cx, "encryption on", |cx| {
        f.session
            .read(cx)
            .client()
            .is_some_and(|c| c.read().e2ee.is_on("d-bob"))
    });
    wait_until(&bob.client, WAIT, "bob's side on", |w| w.e2ee.is_on("d-me"));
    let mut theirs = None;
    for _ in 0..400 {
        theirs = rt.block_on(bob.engine.code("d-me"));
        if theirs.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let theirs = theirs.expect("bob's security code").qr;
    reveal(&f, cx, "encryption-panel-scan");
    click(&f, cx, "encryption-panel-scan");
    assert!(camera.on.get());

    camera.show("https://ircord.com");
    for _ in 0..400 {
        if present(&f, cx, "encryption-scan-wrong") {
            break;
        }
        draw(&f, cx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        label(&f, cx, "encryption-scan-wrong"),
        "This QR code is not a security code. Ask bob to show the one in their encryption panel for this chat."
    );
    camera.show("ircord-e2ee:1:00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff");
    for _ in 0..400 {
        if label(&f, cx, "encryption-scan-wrong").starts_with("This security code") {
            break;
        }
        draw(&f, cx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        label(&f, cx, "encryption-scan-wrong"),
        "This security code does not match yours. Do not mark bob as verified: it may be another chat's code, or someone may be in between."
    );
    assert!(!app(&f, cx, |w| w
        .e2ee
        .conversation("d-bob")
        .is_some_and(|c| c.verified)));

    camera.show(&theirs);
    draw_until(&f, cx, "verified", |cx| {
        f.session.read(cx).client().is_some_and(|c| {
            c.read()
                .e2ee
                .conversation("d-bob")
                .is_some_and(|c| c.verified)
        })
    });
    draw(&f, cx);
    assert!(
        !present(&f, cx, "encryption-scan-preview"),
        "the scanner closed"
    );
    assert!(!camera.on.get(), "the camera is off");
    assert_eq!(
        label(&f, cx, "encryption-lock"),
        "End-to-end encrypted, bob verified (experimental)"
    );
}
