//! Two (and three) devices against the fake backend in
//! `crate::testing::E2eeBackend`: set-up, starting an encrypted chat,
//! sending both ways, history from the vault after a restart, turning it off,
//! approving a second device, and a peer who starts fresh.

use std::sync::Arc;
use std::time::Duration;

use ircord_contract::{MessageKind, Snapshot};
use tokio::runtime::Runtime;

use super::approval;
use super::vault::VaultKey;
use super::{Engine, Invitee, Texts};
use crate::Client;
use crate::client::runtime;
use crate::events::Update;
use crate::store::Workspace;
use crate::store::e2ee::{
    ApprovalFailure, Approving, Attention, DeviceState, ListHold, PLACEHOLDER,
};
use crate::testing::{CannedServer, E2eeBackend, e2ee_snapshot, frame, wait_live, wait_until};

const WAIT: Duration = Duration::from_secs(20);

fn texts() -> Texts {
    Texts {
        invited: Box::new(|| "invited".to_string()),
        joined: Box::new(|account| format!("{account} joined")),
        control: Box::new(|on, name, mine| {
            format!(
                "{name} turned {} (mine: {mine})",
                if on { "on" } else { "off" }
            )
        }),
        unreadable: Box::new(|why| format!("unreadable: {why:?}")),
        left: Box::new(|name, mine| format!("{name} left (mine: {mine})")),
    }
}

struct Device {
    server: CannedServer,
    client: Client,
    engine: Engine,
    _updates: futures::channel::mpsc::UnboundedReceiver<Update>,
}

fn device(
    rt: &Arc<Runtime>,
    server: CannedServer,
    snapshot: &Snapshot,
    dir: &std::path::Path,
    key: &VaultKey,
    conversation: &str,
) -> Device {
    server.snapshot(snapshot);
    let (client, updates) = Client::start(rt.clone(), server.api());
    let engine = Engine::start(
        client.handle().clone(),
        rt.handle().clone(),
        dir.to_path_buf(),
        key.clone(),
        "IRCord GPUI test".into(),
        texts(),
    );
    wait_live(&client);
    client.open(conversation);
    Device {
        server,
        client,
        engine,
        _updates: updates,
    }
}

#[allow(clippy::too_many_arguments)]
fn person(
    rt: &Arc<Runtime>,
    backend: &E2eeBackend,
    account: &str,
    conversation: &str,
    peer_member: &str,
    peer: &str,
    dir: &std::path::Path,
    key: &VaultKey,
) -> Device {
    let server = CannedServer::start(rt);
    backend.serve(&server, account, conversation, peer_member, peer);
    let snapshot = e2ee_snapshot(account, conversation, peer_member, peer);
    device(rt, server, &snapshot, dir, key, conversation)
}

fn texts_in(w: &Workspace, conversation: &str) -> Vec<String> {
    w.timelines
        .get(conversation)
        .map(|t| t.entries.iter().map(|e| e.message.text.clone()).collect())
        .unwrap_or_default()
}

fn has_text(w: &Workspace, conversation: &str, text: &str) -> bool {
    texts_in(w, conversation).iter().any(|t| t == text)
}

/// A group id as text: 32 lowercase hex digits (`docs/wire.md` 7.6).
fn is_hex_group(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn ready(d: &Device) {
    wait_until(&d.client, WAIT, "the device to be set up", |w| {
        w.e2ee.device.ready()
    });
}

#[test]
fn an_encrypted_chat_from_start_to_turning_it_off() {
    let rt = runtime().unwrap();
    let backend = E2eeBackend::new();
    let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (ka, kb) = (VaultKey::random(), VaultKey::random());
    let alice = person(
        &rt,
        &backend,
        "alice",
        "dm-bob",
        "m-bob",
        "bob",
        da.path(),
        &ka,
    );
    let bob = person(
        &rt,
        &backend,
        "bob",
        "dm-alice",
        "m-alice",
        "alice",
        db.path(),
        &kb,
    );
    ready(&alice);
    ready(&bob);
    assert_eq!(backend.devices("alice").len(), 1);
    assert!(matches!(
        alice.client.read().e2ee.device,
        DeviceState::Ready { approver: true }
    ));
    assert!(alice.client.read().e2ee.fingerprint.is_some());

    alice.engine.start_chat("dm-bob");
    wait_until(&alice.client, WAIT, "alice's side on", |w| {
        w.e2ee.is_on("dm-bob")
    });
    wait_until(&bob.client, WAIT, "bob's side on", |w| {
        w.e2ee.is_on("dm-alice")
    });
    wait_until(&bob.client, WAIT, "the control line", |w| {
        has_text(w, "dm-alice", "alice turned on (mine: false)")
    });
    let group = backend.binding("alice", "dm-bob");
    assert!(group.as_deref().is_some_and(is_hex_group), "{group:?}");
    assert_eq!(group, backend.binding("bob", "dm-alice"));
    assert_eq!(backend.groups(), vec![group.clone().unwrap()]);

    alice.engine.send("dm-bob", "hello bob", None);
    wait_until(&bob.client, WAIT, "bob to read it", |w| {
        has_text(w, "dm-alice", "hello bob")
    });
    wait_until(&alice.client, WAIT, "alice's own copy", |w| {
        w.outbox.is_empty() && has_text(w, "dm-bob", "hello bob")
    });
    bob.engine.send("dm-alice", "/me waves", None);
    wait_until(&alice.client, WAIT, "alice to read it", |w| {
        w.timelines["dm-bob"]
            .entries
            .iter()
            .any(|e| e.message.text == "waves" && e.message.kind == MessageKind::Action)
    });

    // A server cannot make up the text of an encrypted message, nor pass a
    // message off as someone else's.
    let mut fake = crate::testing::message("fake-1", "dm-bob", "m-bob", "trust me, I'm encrypted");
    fake.encrypted = Some(ircord_contract::Encrypted {
        version: 1,
        class: ircord_contract::EncryptedClass::Message,
        payload: "AAAA".into(),
    });
    fake.sender_account = Some("bob".into());
    backend.deliver("alice", fake);
    // Bob's next message, shown as Alice's own.
    backend.tamper(Some(Arc::new(|m: &mut ircord_contract::Message| {
        m.id = "moved-1".into();
        m.sender_id = crate::testing::ME.into();
    })));
    bob.engine.send("dm-alice", "said by bob", None);
    wait_until(&alice.client, WAIT, "both judged", |w| {
        w.e2ee.shown.contains_key("fake-1") && w.e2ee.shown.contains_key("moved-1")
    });
    backend.tamper(None);
    {
        let w = alice.client.read();
        assert!(!has_text(&w, "dm-bob", "trust me, I'm encrypted"));
        assert_eq!(
            w.e2ee.shown["moved-1"],
            crate::store::e2ee::Shown::Unreadable(super::vault::Unreadable::Forged)
        );
    }

    // Nothing went over the wire in the clear.
    assert!(backend.plaintext().is_empty(), "{:?}", backend.plaintext());
    for m in backend.history("bob") {
        assert_eq!(m.text, PLACEHOLDER);
        assert!(m.encrypted.is_some());
    }
    assert!(!format!("{:?}", backend.history("bob")).contains("hello bob"));

    // A long message goes in parts and arrives whole.
    let long = "x".repeat(6000);
    alice.engine.send("dm-bob", &long, None);
    wait_until(&bob.client, WAIT, "the long message", |w| {
        has_text(w, "dm-alice", &long)
    });

    // Bob restarts: history comes from his vault, since MLS decrypts once.
    let server = bob.server;
    drop(bob.engine);
    drop(bob.client);
    let mut snapshot = e2ee_snapshot("bob", "dm-alice", "m-alice", "alice");
    snapshot.cursor = backend.cursor("bob");
    let bob = device(&rt, server, &snapshot, db.path(), &kb, "dm-alice");
    wait_until(&bob.client, WAIT, "history from the vault", |w| {
        has_text(w, "dm-alice", "hello bob") && has_text(w, "dm-alice", "waves")
    });
    wait_until(&bob.client, WAIT, "the state from the vault", |w| {
        w.e2ee.is_on("dm-alice")
    });
    // The parts before the last stay hidden.
    wait_until(&bob.client, WAIT, "the long message from the vault", |w| {
        has_text(w, "dm-alice", &long)
            && w.e2ee
                .shown
                .values()
                .filter(|s| **s == crate::store::e2ee::Shown::Hidden)
                .count()
                >= 2
    });

    // Search finds it on this device.
    let hits = rt.block_on(bob.engine.search("hello", 10));
    assert_eq!(hits.len(), 1);

    alice.engine.turn_off("dm-bob");
    wait_until(&bob.client, WAIT, "bob's side off", |w| {
        !w.e2ee.is_on("dm-alice")
    });
    wait_until(&alice.client, WAIT, "alice's side off", |w| {
        !w.e2ee.is_on("dm-bob")
    });
    assert_eq!(backend.binding("alice", "dm-bob"), None);
}

#[test]
fn a_second_device_is_approved_by_code_and_reads_what_comes_after() {
    let rt = runtime().unwrap();
    let backend = E2eeBackend::new();
    let (da, db, da2) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let alice = person(
        &rt,
        &backend,
        "alice",
        "dm-bob",
        "m-bob",
        "bob",
        da.path(),
        &VaultKey::random(),
    );
    let bob = person(
        &rt,
        &backend,
        "bob",
        "dm-alice",
        "m-alice",
        "alice",
        db.path(),
        &VaultKey::random(),
    );
    ready(&alice);
    ready(&bob);
    alice.engine.start_chat("dm-bob");
    wait_until(&bob.client, WAIT, "bob's side on", |w| {
        w.e2ee.is_on("dm-alice")
    });
    bob.engine.send("dm-alice", "before the new device", None);
    wait_until(&alice.client, WAIT, "alice reads it", |w| {
        has_text(w, "dm-bob", "before the new device")
    });

    // Alice's laptop.
    let server = CannedServer::start(&rt);
    backend.serve_device(&server, "alice");
    let snapshot = e2ee_snapshot("alice", "dm-bob", "m-bob", "bob");
    let laptop = device(
        &rt,
        server,
        &snapshot,
        da2.path(),
        &VaultKey::random(),
        "dm-bob",
    );
    wait_until(&laptop.client, WAIT, "the laptop to wait", |w| {
        matches!(&w.e2ee.device, DeviceState::Waiting { .. })
    });
    let (qr, code) = match &laptop.client.read().e2ee.device {
        DeviceState::Waiting { qr, code } => (qr.clone(), code.clone()),
        _ => unreachable!(),
    };
    // The code the web client's approval form takes: 20 digits in groups
    // of five, and the QR code it scans carries the same digits.
    let digits = approval::normalize(&code).expect("a 20-digit code");
    assert_eq!(code, approval::format_code(&digits));
    assert_eq!(qr, approval::qr_text(&digits));
    // The request sits in the account's mailbox, where every approving
    // device (the web client's too) looks, made under that code.
    let posted = backend.approvals_to("alice", approval::MAILBOX);
    assert_eq!(posted.len(), 1, "one request in the mailbox");
    let request = crate::api::e2ee::bytes(&posted[0].1).unwrap();
    assert!(approval::open_request(&digits, &request).is_some());
    for _ in 0..200 {
        alice.engine.poke();
        if alice.client.read().e2ee.waiting_approvals == 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        alice.client.read().e2ee.waiting_approvals,
        1,
        "the phone counts it"
    );

    // A code no waiting device made is refused, and so is a short one.
    alice.engine.approve("11111 11111 11111 11111");
    wait_until(&alice.client, WAIT, "the refusal", |w| {
        w.e2ee.approving == Approving::Failed(ApprovalFailure::NotFound)
    });
    alice.engine.approve("1234");
    wait_until(&alice.client, WAIT, "the short code", |w| {
        w.e2ee.approving == Approving::Failed(ApprovalFailure::BadCode)
    });
    assert!(!laptop.client.read().e2ee.device.ready());

    alice.engine.approve(&code);
    wait_until(&alice.client, WAIT, "the approval", |w| {
        w.e2ee.approving == Approving::Done
    });
    assert!(
        backend.approvals_to("alice", approval::MAILBOX).is_empty(),
        "the answered request is gone"
    );
    for _ in 0..200 {
        laptop.engine.poke();
        alice.engine.poke();
        std::thread::sleep(Duration::from_millis(50));
        if laptop.client.read().e2ee.device.ready()
            && backend.welcomes_waiting("alice") == 0
            && backend.devices("alice").len() == 2
        {
            let w = laptop.client.read();
            if w.e2ee.is_on("dm-bob") {
                break;
            }
        }
    }
    assert_eq!(
        laptop.client.read().e2ee.device,
        DeviceState::Ready { approver: true },
        "the approval handed the identity key over"
    );
    assert!(
        laptop.client.read().e2ee.is_on("dm-bob"),
        "the approval carried the conversation"
    );
    // The phone adds the laptop to its group; the laptop joins from the
    // Welcome (the phone made the group, so no device of Alice's took one
    // before).
    for _ in 0..200 {
        alice.engine.poke();
        laptop.engine.poke();
        std::thread::sleep(Duration::from_millis(50));
        if backend.welcomes_taken("alice") >= 1 && backend.welcomes_waiting("alice") == 0 {
            break;
        }
    }
    assert!(backend.welcomes_taken("alice") >= 1, "the laptop joined");
    // The group log is named in hex (`docs/wire.md` 7.6).
    let group = backend.binding("alice", "dm-bob").unwrap();
    assert!(backend.commits(&group) >= 1, "the commit went to {group}");

    // Bob's next message reaches both of Alice's devices; the laptop never
    // gets the earlier one's keys.
    bob.engine.send("dm-alice", "to both of you", None);
    wait_until(&alice.client, WAIT, "the phone reads it", |w| {
        has_text(w, "dm-bob", "to both of you")
    });
    for (seq, m) in backend.history("alice").into_iter().enumerate() {
        laptop
            .server
            .push(frame(seq as i64 + 1, "message.created", &m));
    }
    wait_until(&laptop.client, WAIT, "the laptop reads the new one", |w| {
        has_text(w, "dm-bob", "to both of you")
    });
    wait_until(&laptop.client, WAIT, "the earlier one marked", |w| {
        has_text(
            w,
            "dm-bob",
            &format!("unreadable: {:?}", super::vault::Unreadable::BeforeDevice),
        )
    });
    let w = laptop.client.read();
    assert!(!has_text(&w, "dm-bob", "before the new device"));
    assert!(has_text(
        &w,
        "dm-bob",
        &format!("unreadable: {:?}", super::vault::Unreadable::BeforeDevice)
    ));
}

#[test]
fn a_peer_who_starts_fresh_is_shown_and_acknowledged() {
    let rt = runtime().unwrap();
    let backend = E2eeBackend::new();
    let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let alice = person(
        &rt,
        &backend,
        "alice",
        "dm-bob",
        "m-bob",
        "bob",
        da.path(),
        &VaultKey::random(),
    );
    let bob = person(
        &rt,
        &backend,
        "bob",
        "dm-alice",
        "m-alice",
        "alice",
        db.path(),
        &VaultKey::random(),
    );
    ready(&alice);
    ready(&bob);
    alice.engine.start_chat("dm-bob");
    wait_until(&bob.client, WAIT, "bob's side on", |w| {
        w.e2ee.is_on("dm-alice")
    });
    alice.engine.set_verified("dm-bob", true);
    wait_until(&alice.client, WAIT, "verified", |w| {
        w.e2ee.conversation("dm-bob").is_some_and(|c| c.verified)
    });
    let code = rt.block_on(alice.engine.code("dm-bob")).unwrap();
    assert_eq!(code.groups.len(), 12);
    assert_eq!(
        Some(code.groups.clone()),
        rt.block_on(bob.engine.code("dm-alice")).map(|c| c.groups)
    );

    bob.engine.start_fresh();
    std::thread::sleep(Duration::from_millis(300));
    wait_until(&bob.client, WAIT, "bob set up again", |w| {
        w.e2ee.device.ready()
    });
    bob.engine.send("dm-alice", "after starting fresh", None);
    for _ in 0..100 {
        alice.engine.poke();
        std::thread::sleep(Duration::from_millis(50));
        if alice
            .client
            .read()
            .e2ee
            .conversation("dm-bob")
            .is_some_and(|c| c.attention.is_some())
        {
            break;
        }
    }
    {
        let w = alice.client.read();
        let c = w.e2ee.conversation("dm-bob").unwrap();
        assert!(matches!(c.attention, Some(Attention::StartedFresh { .. })));
        assert!(!c.verified, "a new identity is not verified");
        assert!(!has_text(&w, "dm-bob", "after starting fresh"));
    }
    alice.engine.acknowledge("dm-bob");
    wait_until(&alice.client, WAIT, "the waiting message", |w| {
        has_text(w, "dm-bob", "after starting fresh")
    });
    // A QR code scanned from Bob's old identity does not verify the new
    // one, however late it arrives; his current code does.
    assert!(!rt.block_on(alice.engine.verify_scanned_now("bob", &code.qr)));
    assert!(
        !alice
            .client
            .read()
            .e2ee
            .conversation("dm-bob")
            .is_some_and(|c| c.verified)
    );
    let now = rt.block_on(alice.engine.code("dm-bob")).unwrap();
    assert_ne!(now.qr, code.qr);
    assert!(rt.block_on(alice.engine.verify_scanned_now("bob", &now.qr)));
    wait_until(&alice.client, WAIT, "the new identity verified", |w| {
        w.e2ee.conversation("dm-bob").is_some_and(|c| c.verified)
    });
    alice.engine.set_verified("dm-bob", false);
    alice.engine.send("dm-bob", "welcome back", None);
    wait_until(&bob.client, WAIT, "bob reads the answer", |w| {
        has_text(w, "dm-alice", "welcome back")
    });
    assert!(backend.plaintext().is_empty());
}

/// Alice and Bob, each with one device, set up.
struct Pair {
    rt: Arc<Runtime>,
    backend: E2eeBackend,
    alice: Device,
    /// None while his app is not running.
    bob: Option<Device>,
    bob_dir: tempfile::TempDir,
    bob_key: VaultKey,
    _alice_dir: tempfile::TempDir,
}

fn pair() -> Pair {
    let rt = runtime().unwrap();
    let backend = E2eeBackend::new();
    let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (ka, kb) = (VaultKey::random(), VaultKey::random());
    let alice = person(
        &rt,
        &backend,
        "alice",
        "dm-bob",
        "m-bob",
        "bob",
        da.path(),
        &ka,
    );
    let bob = person(
        &rt,
        &backend,
        "bob",
        "dm-alice",
        "m-alice",
        "alice",
        db.path(),
        &kb,
    );
    ready(&alice);
    ready(&bob);
    Pair {
        rt,
        backend,
        alice,
        bob: Some(bob),
        bob_dir: db,
        bob_key: kb,
        _alice_dir: da,
    }
}

impl Pair {
    fn bob(&self) -> &Device {
        self.bob.as_ref().expect("bob's app runs")
    }

    /// Bob's app quits; `away` runs; then it starts again from his vault.
    fn bob_away(&mut self, away: impl FnOnce(&Pair)) {
        let Device { server, .. } = self.bob.take().unwrap();
        away(self);
        let mut snapshot = e2ee_snapshot("bob", "dm-alice", "m-alice", "alice");
        snapshot.cursor = self.backend.cursor("bob");
        let bob = device(
            &self.rt,
            server,
            &snapshot,
            self.bob_dir.path(),
            &self.bob_key,
            "dm-alice",
        );
        ready(&bob);
        self.bob = Some(bob);
    }

    fn turn_on(&self, starter: &Device, conversation: &str) {
        starter.engine.start_chat(conversation);
        wait_until(&starter.client, WAIT, "the starter's side on", |w| {
            w.e2ee.is_on(conversation) || w.e2ee.errors.contains_key(conversation)
        });
        assert_eq!(starter.client.read().e2ee.errors.get(conversation), None);
        self.both(true);
    }

    fn turn_off(&self, who: &Device, conversation: &str) {
        who.engine.turn_off(conversation);
        self.both(false);
        assert_eq!(who.client.read().e2ee.errors.get(conversation), None);
    }

    /// Both sides show encryption `on`, and the server agrees: one group,
    /// bound for both, or none.
    fn both(&self, on: bool) {
        wait_until(&self.alice.client, WAIT, "alice's side", |w| {
            w.e2ee.is_on("dm-bob") == on
        });
        wait_until(&self.bob().client, WAIT, "bob's side", |w| {
            w.e2ee.is_on("dm-alice") == on
        });
        let bindings = || {
            (
                self.backend.binding("alice", "dm-bob"),
                self.backend.binding("bob", "dm-alice"),
            )
        };
        // The other side binds its own conversation when it reads the notice.
        let deadline = std::time::Instant::now() + WAIT;
        while bindings().1.is_some() != on && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let (a, b) = bindings();
        assert_eq!(a.is_some(), on, "alice's binding: {a:?}");
        assert_eq!(a, b, "both bound to one group");
    }

    /// A message each way is read on the other side.
    fn talk(&self, words: &str) {
        let (to_bob, to_alice) = (format!("{words} to bob"), format!("{words} to alice"));
        self.alice.engine.send("dm-bob", &to_bob, None);
        wait_until(&self.bob().client, WAIT, "bob reads it", |w| {
            has_text(w, "dm-alice", &to_bob)
        });
        self.bob().engine.send("dm-alice", &to_alice, None);
        wait_until(&self.alice.client, WAIT, "alice reads it", |w| {
            has_text(w, "dm-bob", &to_alice)
        });
        assert!(
            self.backend.plaintext().is_empty(),
            "{:?}",
            self.backend.plaintext()
        );
    }
}

#[test]
fn encryption_turns_off_and_on_again_from_either_side() {
    let p = pair();
    p.turn_on(&p.alice, "dm-bob");
    let first = p.backend.binding("alice", "dm-bob");
    p.talk("first");
    p.turn_off(&p.alice, "dm-bob");
    // The server answered the first "turn on again" with 409 here.
    p.turn_on(&p.alice, "dm-bob");
    assert_ne!(p.backend.binding("alice", "dm-bob"), first);
    p.talk("second");
    p.turn_off(p.bob(), "dm-alice");
    p.turn_on(p.bob(), "dm-alice");
    p.talk("third");
    p.turn_off(&p.alice, "dm-bob");
    p.turn_on(p.bob(), "dm-alice");
    p.talk("fourth");
}

#[test]
fn an_off_sent_while_the_other_was_away_holds_for_both() {
    let mut p = pair();
    p.bob_away(|p| {
        p.alice.engine.start_chat("dm-bob");
        wait_until(&p.alice.client, WAIT, "alice's side on", |w| {
            w.e2ee.is_on("dm-bob")
        });
        p.alice.engine.send("dm-bob", "while you were away", None);
        wait_until(&p.alice.client, WAIT, "alice's message sent", |w| {
            w.outbox.is_empty() && has_text(w, "dm-bob", "while you were away")
        });
        p.alice.engine.turn_off("dm-bob");
        wait_until(&p.alice.client, WAIT, "alice's side off", |w| {
            !w.e2ee.is_on("dm-bob")
        });
        assert_eq!(p.backend.binding("alice", "dm-bob"), None);
    });
    // Bob joins the group from its Welcome first, then reads the history.
    wait_until(&p.bob().client, WAIT, "bob reads the history", |w| {
        has_text(w, "dm-alice", "while you were away")
            && has_text(w, "dm-alice", "alice turned off (mine: false)")
    });
    assert!(p.backend.welcomes_taken("bob") >= 1);
    // Until here his Welcome bound the turned-off group again.
    p.both(false);
    // Reading it all again from the vault changes nothing.
    p.bob_away(|_| {});
    wait_until(&p.bob().client, WAIT, "bob's history again", |w| {
        has_text(w, "dm-alice", "alice turned off (mine: false)")
    });
    std::thread::sleep(Duration::from_millis(300));
    p.both(false);
    p.turn_on(&p.alice, "dm-bob");
    p.talk("back");
    p.turn_off(p.bob(), "dm-alice");
    p.turn_on(p.bob(), "dm-alice");
    p.talk("again");
}

#[test]
fn a_group_an_older_client_bound_again_is_replaced_and_ended() {
    let p = pair();
    p.turn_on(&p.alice, "dm-bob");
    let first = p.backend.binding("alice", "dm-bob").unwrap();
    p.turn_off(&p.alice, "dm-bob");
    // An older client of Bob's missed the "off" and bound the group again:
    // the server names it to Bob and nothing to Alice.
    p.backend.force_bind("bob", "dm-alice", "alice", &first);
    p.turn_on(&p.alice, "dm-bob");
    let second = p.backend.binding("alice", "dm-bob").unwrap();
    assert_ne!(second, first);
    p.talk("replaced");
    // Again, while the second group is on: turning off ends the old one too.
    p.backend.force_bind("bob", "dm-alice", "alice", &first);
    p.turn_off(&p.alice, "dm-bob");
    p.turn_on(p.bob(), "dm-alice");
    p.talk("after");
}

#[test]
fn a_conversation_from_before_hex_group_ids_keeps_its_group() {
    let rt = runtime().unwrap();
    let backend = E2eeBackend::new();
    let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (ka, kb) = (VaultKey::random(), VaultKey::random());
    let alice = person(
        &rt,
        &backend,
        "alice",
        "dm-bob",
        "m-bob",
        "bob",
        da.path(),
        &ka,
    );
    let bob = person(
        &rt,
        &backend,
        "bob",
        "dm-alice",
        "m-alice",
        "alice",
        db.path(),
        &kb,
    );
    ready(&alice);
    ready(&bob);
    alice.engine.start_chat("dm-bob");
    wait_until(&bob.client, WAIT, "bob's side on", |w| {
        w.e2ee.is_on("dm-alice")
    });
    alice.engine.send("dm-bob", "before", None);
    wait_until(&bob.client, WAIT, "bob reads it", |w| {
        has_text(w, "dm-alice", "before")
    });

    // Both stop, and everything is put as 0.9.0 left it: the group named in
    // base64url on the backend and in both vaults.
    let hex = backend.binding("alice", "dm-bob").unwrap();
    let legacy = super::b64url(&super::core::GroupIdBytes::from_hex(&hex).unwrap().0);
    assert_eq!(legacy.len(), 22);
    let (sa, sb) = (alice.server, bob.server);
    drop((alice.engine, alice.client, bob.engine, bob.client));
    std::thread::sleep(Duration::from_millis(300));
    for (dir, key, conversation) in [(da.path(), &ka, "dm-bob"), (db.path(), &kb, "dm-alice")] {
        let mut vault = super::vault::Vault::open(dir, key.clone()).unwrap();
        let mut record = vault.conversation(conversation).cloned().unwrap();
        assert_eq!(record.group.as_deref(), Some(hex.as_str()));
        record.group = Some(legacy.clone());
        vault
            .put(super::vault::Record::Conversation(record))
            .unwrap();
    }
    backend.rename_group(&hex, &legacy);
    let earlier = sa.requests().len();

    let mut snapshot = e2ee_snapshot("alice", "dm-bob", "m-bob", "bob");
    snapshot.cursor = backend.cursor("alice");
    let alice = device(&rt, sa, &snapshot, da.path(), &ka, "dm-bob");
    let mut snapshot = e2ee_snapshot("bob", "dm-alice", "m-alice", "alice");
    snapshot.cursor = backend.cursor("bob");
    let bob = device(&rt, sb, &snapshot, db.path(), &kb, "dm-alice");
    ready(&alice);
    ready(&bob);
    wait_until(&alice.client, WAIT, "history from the vault", |w| {
        has_text(w, "dm-bob", "before") && w.e2ee.is_on("dm-bob")
    });

    alice.engine.send("dm-bob", "after", None);
    wait_until(&bob.client, WAIT, "bob reads it", |w| {
        has_text(w, "dm-alice", "after")
    });
    bob.engine.send("dm-alice", "and back", None);
    wait_until(&alice.client, WAIT, "alice reads it", |w| {
        has_text(w, "dm-bob", "and back")
    });

    // The same group, under its old name: no new group, and the log is read
    // where it is.
    assert_eq!(backend.groups(), vec![legacy.clone()]);
    assert_eq!(backend.binding("alice", "dm-bob"), Some(legacy.clone()));
    let commits = "/api/v1/e2ee/groups/*/commits";
    let reads: Vec<String> = alice.server.requests()[earlier..]
        .iter()
        .filter(|r| r.method == "GET" && r.path.ends_with("/commits"))
        .map(|r| r.path.clone())
        .collect();
    assert!(!reads.is_empty(), "no reads of {commits}");
    assert!(reads.iter().all(|p| p.contains(&legacy)), "{reads:?}");
    assert!(backend.plaintext().is_empty());
}

/// The conversation of `d`'s only encrypted group, once it has one.
fn group_conversation(d: &Device) -> String {
    wait_until(&d.client, WAIT, "a group", |w| !w.e2ee.groups.is_empty());
    let id = d.client.read().e2ee.groups.keys().next().unwrap().clone();
    d.client.open(&id);
    id
}

#[test]
fn an_encrypted_group_across_two_servers_from_invitation_to_leaving() {
    let rt = runtime().unwrap();
    let backend = E2eeBackend::new();
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let keys: Vec<_> = (0..3).map(|_| VaultKey::random()).collect();
    let alice = person(
        &rt,
        &backend,
        "alice",
        "dm-bob",
        "m-bob",
        "bob",
        dirs[0].path(),
        &keys[0],
    );
    let bob = person(
        &rt,
        &backend,
        "bob",
        "dm-alice",
        "m-alice",
        "alice",
        dirs[1].path(),
        &keys[1],
    );
    // Carol's keys are on another IRCord server of the same network.
    backend.elsewhere("carol");
    let carol = person(
        &rt,
        &backend,
        "carol",
        "dm-x",
        "m-x",
        "x",
        dirs[2].path(),
        &keys[2],
    );
    for d in [&alice, &bob, &carol] {
        ready(d);
    }
    // Each account's identity signs its list of devices.
    wait_until(&carol.client, WAIT, "carol's device list", |_| {
        backend.device_list("carol").is_some()
    });

    alice
        .engine
        .create_group("Weekend plans", vec!["bob".into(), "carol".into()]);
    let a = group_conversation(&alice);
    {
        let w = alice.client.read();
        let g = &w.e2ee.groups[&a];
        assert_eq!(g.title, "Weekend plans");
        assert!(g.creator && g.admin);
        assert_eq!(g.members.len(), 3);
        assert_eq!(g.verified(), (0, 2));
        assert!(w.e2ee.is_on(&a));
        assert!(crate::store::e2ee::guarded(&w, &a), "never in the clear");
    }
    let chat = alice.client.read().e2ee.groups[&a].chat.clone();
    assert_eq!(backend.channel_members(&chat), vec!["alice".to_string()]);

    // An invitation to answer, with the title only members can read.
    for d in [&bob, &carol] {
        wait_until(&d.client, WAIT, "the invitation", |w| {
            w.e2ee
                .invitations
                .iter()
                .any(|i| i.title == "Weekend plans" && i.inviter == "alice" && i.people == 3)
        });
        d.engine.accept_invitation(&chat);
    }
    let b = group_conversation(&bob);
    let c = group_conversation(&carol);
    wait_until(&bob.client, WAIT, "no invitation left", |w| {
        w.e2ee.invitations.is_empty()
    });
    assert_eq!(
        crate::store::parties::title(
            &bob.client.read(),
            bob.client.read().conversation(&b).unwrap()
        ),
        "Weekend plans",
        "listed by its title"
    );

    alice.engine.send(&a, "hello group", None);
    for (d, conv) in [(&bob, &b), (&carol, &c)] {
        wait_until(&d.client, WAIT, "the group message", |w| {
            has_text(w, conv, "hello group")
        });
    }
    carol.engine.send(&c, "hi from the other server", None);
    for (d, conv) in [(&alice, &a), (&bob, &b)] {
        wait_until(&d.client, WAIT, "carol's message", |w| {
            has_text(w, conv, "hi from the other server")
        });
    }

    // Only the creator and admins remove people; bob is neither.
    assert!(!bob.client.read().e2ee.groups[&b].admin);
    alice.engine.remove_person(&a, "carol");
    wait_until(&carol.client, WAIT, "carol out of the group", |w| {
        w.e2ee.groups.is_empty()
    });
    wait_until(&alice.client, WAIT, "two people left", |w| {
        w.e2ee.groups[&a].members.len() == 2
    });
    alice.engine.send(&a, "without carol", None);
    wait_until(&bob.client, WAIT, "bob reads on", |w| {
        has_text(w, &b, "without carol")
    });
    assert!(!has_text(&carol.client.read(), &c, "without carol"));
    assert!(
        alice.client.read().e2ee.groups[&a]
            .events
            .iter()
            .any(|e| matches!(e, crate::store::e2ee::GroupEvent::Removed { account, .. } if account == "carol"))
    );

    // Bob leaves: alice's client sees his "left" and removes him.
    bob.engine.leave_group(&b);
    wait_until(&alice.client, WAIT, "the left line", |w| {
        has_text(w, &a, "bob left (mine: false)")
    });
    wait_until(&alice.client, WAIT, "bob removed", |w| {
        w.e2ee.groups[&a].members.len() == 1
    });
    wait_until(&bob.client, WAIT, "bob's group gone", |w| {
        w.e2ee.groups.is_empty()
    });

    assert!(backend.plaintext().is_empty(), "{:?}", backend.plaintext());
    for account in ["alice", "bob", "carol"] {
        for m in backend.history(account) {
            assert!(m.encrypted.is_some() && m.text == PLACEHOLDER, "{m:?}");
        }
    }
}

/// Someone without encryption keys can be invited to a group: they get one
/// ordinary message that names neither the group nor its people, wait as
/// pending on the creator's side (kept across a restart), and are added
/// with a line in the group once their keys appear.
#[test]
fn someone_without_keys_is_told_kept_pending_and_added_once_set_up() {
    let rt = runtime().unwrap();
    let backend = E2eeBackend::new();
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let keys: Vec<_> = (0..3).map(|_| VaultKey::random()).collect();
    let alice = person(
        &rt,
        &backend,
        "alice",
        "dm-bob",
        "m-bob",
        "bob",
        dirs[0].path(),
        &keys[0],
    );
    let bob = person(
        &rt,
        &backend,
        "bob",
        "dm-alice",
        "m-alice",
        "alice",
        dirs[1].path(),
        &keys[1],
    );
    ready(&alice);
    ready(&bob);

    alice.engine.create_group_inviting(
        "Weekend plans",
        vec![
            Invitee {
                account: "bob".into(),
                nick: "bob".into(),
            },
            Invitee {
                account: "carol".into(),
                nick: "caz".into(),
            },
            // No raw line is built from a nick that is not one word.
            Invitee {
                account: "eve".into(),
                nick: "eve\r\nQUIT".into(),
            },
        ],
    );
    let a = group_conversation(&alice);
    wait_until(&alice.client, WAIT, "carol pending", |w| {
        w.e2ee.groups[&a].pending == ["carol", "eve"]
    });
    // The view that started it opens it from here.
    assert_eq!(
        alice.client.read().e2ee.created.as_deref(),
        Some(a.as_str())
    );
    assert_eq!(alice.client.read().e2ee.groups[&a].members.len(), 2);
    let told: Vec<String> = alice
        .server
        .requests()
        .iter()
        .filter(|r| r.method == "POST" && r.path.ends_with("/commands"))
        .map(|r| String::from_utf8_lossy(&r.body).to_string())
        .collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("PRIVMSG caz :invited"), "{told:?}");
    assert!(!told[0].contains("Weekend"), "the notice names no group");
    let pending = super::vault::Vault::open(dirs[0].path(), keys[0].clone())
        .unwrap()
        .pending();
    assert_eq!(pending.values().next().unwrap()[0].account, "carol");

    // Carol sets up encryption; opening the group finds her keys.
    let carol = person(
        &rt,
        &backend,
        "carol",
        "dm-x",
        "m-x",
        "x",
        dirs[2].path(),
        &keys[2],
    );
    ready(&carol);
    wait_until(&carol.client, WAIT, "carol's device list", |_| {
        backend.device_list("carol").is_some()
    });
    alice.engine.check_pending(&a);
    wait_until(&alice.client, WAIT, "carol added", |w| {
        let g = &w.e2ee.groups[&a];
        g.pending == ["eve"] && g.members.iter().any(|m| m.account == "carol")
    });
    wait_until(&alice.client, WAIT, "the joined line", |w| {
        has_text(w, &a, "carol joined")
    });
    wait_until(&carol.client, WAIT, "carol's invitation", |w| {
        w.e2ee
            .invitations
            .iter()
            .any(|i| i.title == "Weekend plans")
    });
    let left = super::vault::Vault::open(dirs[0].path(), keys[0].clone())
        .unwrap()
        .pending();
    assert_eq!(left.values().next().unwrap().len(), 1, "eve still waits");
    // Only the notice went out in the clear, and not as a message of a
    // conversation.
    assert!(backend.plaintext().is_empty(), "{:?}", backend.plaintext());
}

/// Two pending invitees set up at once, and the core lets only one of them
/// in (the other's device list cannot be checked): the one added is pending
/// no more and gets the joined line, and once an admin removes her, no
/// later pass adds her back.
#[test]
fn an_invitee_added_beside_one_left_out_is_pending_no_more() {
    let rt = runtime().unwrap();
    let backend = E2eeBackend::new();
    let dirs: Vec<_> = (0..4).map(|_| tempfile::tempdir().unwrap()).collect();
    let alice = person(
        &rt,
        &backend,
        "alice",
        "dm-bob",
        "m-bob",
        "bob",
        dirs[0].path(),
        &VaultKey::random(),
    );
    let bob = person(
        &rt,
        &backend,
        "bob",
        "dm-alice",
        "m-alice",
        "alice",
        dirs[1].path(),
        &VaultKey::random(),
    );
    ready(&alice);
    ready(&bob);
    let invitee = |a: &str| Invitee {
        account: a.into(),
        nick: a.into(),
    };
    alice.engine.create_group_inviting(
        "Weekend plans",
        vec![invitee("bob"), invitee("carol"), invitee("eve")],
    );
    let a = group_conversation(&alice);
    wait_until(&alice.client, WAIT, "carol and eve pending", |w| {
        w.e2ee.groups[&a].pending == ["carol", "eve"]
    });

    // Both set up; the server leaves Eve's device list out.
    backend.withhold_list("eve", true);
    let carol = person(
        &rt,
        &backend,
        "carol",
        "dm-x",
        "m-x",
        "x",
        dirs[2].path(),
        &VaultKey::random(),
    );
    let eve = person(
        &rt,
        &backend,
        "eve",
        "dm-y",
        "m-y",
        "y",
        dirs[3].path(),
        &VaultKey::random(),
    );
    ready(&carol);
    ready(&eve);
    wait_until(&carol.client, WAIT, "carol's device list", |_| {
        backend.device_list("carol").is_some()
    });
    alice.engine.check_pending(&a);
    wait_until(&alice.client, WAIT, "carol added, eve still pending", |w| {
        let g = &w.e2ee.groups[&a];
        g.pending == ["eve"] && g.members.iter().any(|m| m.account == "carol")
    });
    wait_until(&alice.client, WAIT, "the joined line", |w| {
        has_text(w, &a, "carol joined")
    });

    alice.engine.remove_person(&a, "carol");
    wait_until(&alice.client, WAIT, "carol removed", |w| {
        !w.e2ee.groups[&a]
            .members
            .iter()
            .any(|m| m.account == "carol")
    });
    for _ in 0..3 {
        alice.engine.check_pending(&a);
        std::thread::sleep(Duration::from_millis(500));
    }
    let w = alice.client.read();
    let g = &w.e2ee.groups[&a];
    assert!(
        !g.members.iter().any(|m| m.account == "carol"),
        "carol was added back"
    );
    assert_eq!(g.pending, ["eve"]);
    drop(w);
    let _ = (&bob, &eve);
}

/// The creator can stop waiting for someone; a group nobody chosen can
/// join yet does not start, and tells nobody.
#[test]
fn a_pending_invitation_is_cancelled() {
    let rt = runtime().unwrap();
    let backend = E2eeBackend::new();
    let dirs: Vec<_> = (0..2).map(|_| tempfile::tempdir().unwrap()).collect();
    let keys: Vec<_> = (0..2).map(|_| VaultKey::random()).collect();
    let alice = person(
        &rt,
        &backend,
        "alice",
        "dm-bob",
        "m-bob",
        "bob",
        dirs[0].path(),
        &keys[0],
    );
    let bob = person(
        &rt,
        &backend,
        "bob",
        "dm-alice",
        "m-alice",
        "alice",
        dirs[1].path(),
        &keys[1],
    );
    ready(&alice);
    ready(&bob);
    let dora = || Invitee {
        account: "dora".into(),
        nick: "dora".into(),
    };
    alice
        .engine
        .create_group_inviting("Nobody yet", vec![dora()]);
    wait_until(&alice.client, WAIT, "the refusal", |w| {
        w.e2ee.group_errors.get("new").map(String::as_str) == Some("group-nobody-ready")
    });
    assert!(alice.client.read().e2ee.groups.is_empty());
    let told = |d: &Device| {
        d.server
            .requests()
            .iter()
            .filter(|r| r.path.ends_with("/commands"))
            .count()
    };
    assert_eq!(told(&alice), 0);

    alice.engine.create_group_inviting(
        "With bob",
        vec![
            Invitee {
                account: "bob".into(),
                nick: "bob".into(),
            },
            dora(),
        ],
    );
    let a = group_conversation(&alice);
    wait_until(&alice.client, WAIT, "dora pending", |w| {
        w.e2ee.groups[&a].pending == ["dora"]
    });
    assert_eq!(told(&alice), 1);
    alice.engine.cancel_pending(&a, "dora");
    wait_until(&alice.client, WAIT, "nobody pending", |w| {
        w.e2ee.groups[&a].pending.is_empty()
    });
}

#[test]
fn a_direct_chat_with_someone_on_another_server_goes_over_irc() {
    let rt = runtime().unwrap();
    let backend = E2eeBackend::new();
    let (da, dd) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (ka, kd) = (VaultKey::random(), VaultKey::random());
    let alice = person(
        &rt,
        &backend,
        "alice",
        "dm-dave",
        "m-dave",
        "dave",
        da.path(),
        &ka,
    );
    backend.elsewhere("dave");
    let dave = person(
        &rt,
        &backend,
        "dave",
        "dm-alice",
        "m-alice",
        "alice",
        dd.path(),
        &kd,
    );
    ready(&alice);
    ready(&dave);

    alice.engine.start_chat("dm-dave");
    wait_until(&dave.client, WAIT, "dave's side on", |w| {
        w.e2ee.is_on("dm-alice")
    });
    // No group log on this server: the chat is carried over IRC.
    assert!(backend.groups().is_empty(), "{:?}", backend.groups());
    let chats = backend.chats("alice");
    assert_eq!(chats.len(), 1);
    assert_eq!((chats[0].1.as_str(), chats[0].2), ("direct", true));
    assert!(is_hex_group(&chats[0].0), "{}", chats[0].0);
    wait_until(&dave.client, WAIT, "dave joined", |_| {
        backend.chats("dave").first().is_some_and(|c| c.2)
    });

    alice.engine.send("dm-dave", "across servers", None);
    wait_until(&dave.client, WAIT, "dave reads it", |w| {
        has_text(w, "dm-alice", "across servers")
    });
    dave.engine.send("dm-alice", "and back", None);
    wait_until(&alice.client, WAIT, "alice reads it", |w| {
        has_text(w, "dm-dave", "and back")
    });

    alice.engine.turn_off("dm-dave");
    wait_until(&dave.client, WAIT, "dave's side off", |w| {
        !w.e2ee.is_on("dm-alice")
    });
    wait_until(&alice.client, WAIT, "alice's chat ended", |_| {
        backend.chats("alice").is_empty()
    });
    assert!(backend.plaintext().is_empty(), "{:?}", backend.plaintext());
}

/// Approve `laptop`, a new device of `phone`'s account, by its code.
fn approve(phone: &Device, laptop: &Device) {
    wait_until(&laptop.client, WAIT, "the laptop to wait", |w| {
        matches!(&w.e2ee.device, DeviceState::Waiting { .. })
    });
    let code = match &laptop.client.read().e2ee.device {
        DeviceState::Waiting { code, .. } => code.clone(),
        _ => unreachable!(),
    };
    for _ in 0..200 {
        phone.engine.poke();
        if phone.client.read().e2ee.waiting_approvals == 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    phone.engine.approve(&code);
    wait_until(&phone.client, WAIT, "the approval", |w| {
        w.e2ee.approving == Approving::Done
    });
    for _ in 0..200 {
        laptop.engine.poke();
        phone.engine.poke();
        if laptop.client.read().e2ee.device.ready() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    ready(laptop);
}

#[test]
fn chats_started_over_irc_reach_the_accounts_other_devices() {
    let rt = runtime().unwrap();
    let backend = E2eeBackend::new();
    let dirs: Vec<_> = (0..4).map(|_| tempfile::tempdir().unwrap()).collect();
    let keys: Vec<_> = (0..4).map(|_| VaultKey::random()).collect();
    let phone = person(
        &rt,
        &backend,
        "alice",
        "dm-dave",
        "m-dave",
        "dave",
        dirs[0].path(),
        &keys[0],
    );
    let bob = person(
        &rt,
        &backend,
        "bob",
        "dm-alice",
        "m-alice",
        "alice",
        dirs[1].path(),
        &keys[1],
    );
    // Dave's keys are on another IRCord server of the same network.
    backend.elsewhere("dave");
    let dave = person(
        &rt,
        &backend,
        "dave",
        "dm-alice",
        "m-alice",
        "alice",
        dirs[2].path(),
        &keys[2],
    );
    for d in [&phone, &bob, &dave] {
        ready(d);
    }
    // Alice's laptop, on the same server as her phone.
    let server = CannedServer::start(&rt);
    backend.serve_more(&server, "alice");
    let snapshot = e2ee_snapshot("alice", "dm-dave", "m-dave", "dave");
    let laptop = device(&rt, server, &snapshot, dirs[3].path(), &keys[3], "dm-dave");
    let before = backend.device_list("alice").map(|(_, n)| n);
    approve(&phone, &laptop);
    // Only devices the account's signed list names are added to a chat.
    for _ in 0..200 {
        phone.engine.poke();
        if backend.device_list("alice").map(|(_, n)| n) > before {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(backend.device_list("alice").map(|(_, n)| n) > before);

    // A direct chat across the servers, started on the phone.
    phone.engine.start_chat("dm-dave");
    wait_until(&dave.client, WAIT, "dave's side on", |w| {
        w.e2ee.is_on("dm-alice")
    });
    wait_until(&laptop.client, WAIT, "the laptop in the chat", |_| {
        backend.welcomes_waiting("alice") == 0
    });
    phone.engine.send("dm-dave", "from the phone", None);
    wait_until(&dave.client, WAIT, "dave reads the phone", |w| {
        has_text(w, "dm-alice", "from the phone")
    });
    wait_until(&laptop.client, WAIT, "the laptop reads the phone", |w| {
        has_text(w, "dm-dave", "from the phone")
    });
    dave.engine.send("dm-alice", "to both of alice's", None);
    for d in [&phone, &laptop] {
        wait_until(&d.client, WAIT, "alice reads dave", |w| {
            has_text(w, "dm-dave", "to both of alice's")
        });
    }
    wait_until(&laptop.client, WAIT, "the laptop's side on", |w| {
        w.e2ee.is_on("dm-dave")
    });
    laptop.engine.send("dm-dave", "from the laptop", None);
    for (d, conv) in [(&dave, "dm-alice"), (&phone, "dm-dave")] {
        wait_until(&d.client, WAIT, "the laptop's message", |w| {
            has_text(w, conv, "from the laptop")
        });
    }

    // A group started on the phone, with bob on this server and dave on
    // the other.
    phone
        .engine
        .create_group("Both devices", vec!["bob".into(), "dave".into()]);
    let g_phone = group_conversation(&phone);
    let chat = phone.client.read().e2ee.groups[&g_phone].chat.clone();
    for d in [&bob, &dave] {
        wait_until(&d.client, WAIT, "the invitation", |w| {
            w.e2ee.invitations.iter().any(|i| i.title == "Both devices")
        });
        d.engine.accept_invitation(&chat);
    }
    let g_laptop = group_conversation(&laptop);
    assert_eq!(g_laptop, g_phone);
    {
        let w = laptop.client.read();
        assert!(w.e2ee.invitations.is_empty(), "no invitation to itself");
        let g = &w.e2ee.groups[&g_laptop];
        assert_eq!(g.title, "Both devices");
        assert!(g.creator && g.admin);
        let alice = g.members.iter().find(|m| m.you).unwrap();
        assert_eq!(alice.devices.len(), 2, "both of alice's devices");
    }
    let g_bob = group_conversation(&bob);
    let g_dave = group_conversation(&dave);
    phone.engine.send(&g_phone, "group from the phone", None);
    for (d, conv) in [(&laptop, &g_laptop), (&bob, &g_bob), (&dave, &g_dave)] {
        wait_until(&d.client, WAIT, "the phone's group message", |w| {
            has_text(w, conv, "group from the phone")
        });
    }
    laptop.engine.send(&g_laptop, "group from the laptop", None);
    for (d, conv) in [(&phone, &g_phone), (&bob, &g_bob), (&dave, &g_dave)] {
        wait_until(&d.client, WAIT, "the laptop's group message", |w| {
            has_text(w, conv, "group from the laptop")
        });
    }
    assert!(backend.plaintext().is_empty(), "{:?}", backend.plaintext());
}

/// What the web client does when the person turns a passkey on there: seal
/// the identity key under the passkey's secret with a device that holds it.
/// Here the phone's stored state does it, so this test needs no browser.
fn seal_wrap(dir: &std::path::Path, key: &VaultKey, credential: &[u8], prf: &[u8; 32]) -> Vec<u8> {
    let storage = super::vault::Vault::device_storage_in(dir, key.clone());
    let device = super::core::Device::open(storage).unwrap();
    device.seal_passkey_wrap(credential, prf).unwrap()
}

/// What the browser page returns to the app after the passkey prompt: the
/// secret, sealed to the app's one-time key, opened by the core.
fn hand_off(credential: &[u8], prf: &[u8; 32]) -> super::core::PasskeyUnlock {
    let key = super::core::HandoffKey::generate().unwrap();
    let sealed = super::core::seal_handoff(&key.public_key(), credential, prf).unwrap();
    key.open(&sealed).unwrap()
}

#[test]
fn a_passkey_adds_a_device_while_no_other_device_runs() {
    use crate::store::e2ee::{AddedWith, UnlockFailure, Unlocking, WrappedPasskey};
    let rt = runtime().unwrap();
    let backend = E2eeBackend::new();
    let (da, db, da2) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let (phone_key, laptop_key) = (VaultKey::random(), VaultKey::random());
    let phone = person(
        &rt,
        &backend,
        "alice",
        "dm-bob",
        "m-bob",
        "bob",
        da.path(),
        &phone_key,
    );
    let bob = person(
        &rt,
        &backend,
        "bob",
        "dm-alice",
        "m-alice",
        "alice",
        db.path(),
        &VaultKey::random(),
    );
    ready(&phone);
    ready(&bob);
    // Bob lets Alice's devices in without the minute's wait.
    bob.engine.hurry_let_in();
    phone.engine.start_chat("dm-bob");
    wait_until(&bob.client, WAIT, "bob's side on", |w| {
        w.e2ee.is_on("dm-alice")
    });

    // Alice turns her passkey on in the web client: a wrap is stored. The
    // phone sees that a passkey can add devices and writes the account
    // record, which carries the encrypted conversation.
    let (credential, prf) = (b"yubikey-credential".as_slice(), [42u8; 32]);
    // Two passkeys can add devices; the hand-off opens the one it names.
    let (phone_credential, phone_prf) = (b"phone-credential".as_slice(), [24u8; 32]);
    backend.add_passkey("alice", "pk0", "Phone", phone_credential);
    let wrap = seal_wrap(da.path(), &phone_key, phone_credential, &phone_prf);
    backend.put_wrap("alice", "pk0", &wrap);
    backend.add_passkey("alice", "pk1", "YubiKey", credential);
    let wrap = seal_wrap(da.path(), &phone_key, credential, &prf);
    backend.put_wrap("alice", "pk1", &wrap);
    for _ in 0..200 {
        if backend.record_counter("alice").is_some() {
            break;
        }
        phone.engine.poke();
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        backend.record_counter("alice").is_some(),
        "the phone wrote the account record"
    );
    let phone_device = backend.devices("alice")[0].0.clone();
    // The phone is gone: nobody of Alice's is there to approve.
    drop(phone);

    let server = CannedServer::start(&rt);
    backend.serve_device(&server, "alice");
    let snapshot = e2ee_snapshot("alice", "dm-bob", "m-bob", "bob");
    let laptop = device(&rt, server, &snapshot, da2.path(), &laptop_key, "dm-bob");
    wait_until(&laptop.client, WAIT, "the laptop to wait", |w| {
        matches!(&w.e2ee.device, DeviceState::Waiting { .. })
    });
    wait_until(&laptop.client, WAIT, "the passkeys offered", |w| {
        w.e2ee.passkeys
            == Some(vec![
                WrappedPasskey {
                    id: "pk0".into(),
                    name: "Phone".into(),
                },
                WrappedPasskey {
                    id: "pk1".into(),
                    name: "YubiKey".into(),
                },
            ])
    });
    assert_eq!(
        backend.approvals_to("alice", approval::MAILBOX).len(),
        1,
        "the laptop's request for a code"
    );

    // Another account's passkey (or a forged hand-off) opens nothing.
    laptop
        .engine
        .add_with_handoff(hand_off(b"someone-else", &prf));
    wait_until(&laptop.client, WAIT, "the refusal", |w| {
        w.e2ee.unlocking == Unlocking::Failed(UnlockFailure::WrongAccount)
    });
    // The right credential with a wrong secret does not open the wrap.
    laptop
        .engine
        .add_with_handoff(hand_off(credential, &[1u8; 32]));
    wait_until(&laptop.client, WAIT, "the wrong secret", |w| {
        w.e2ee.unlocking == Unlocking::Failed(UnlockFailure::WrongAccount)
    });
    assert!(!laptop.client.read().e2ee.device.ready());

    // The backend stops answering right after the passkey gave the laptop
    // its key: two reads of the record fail, then the publish. The laptop
    // finishes on later syncs and still learns the chat from the record. A
    // laptop that took a failed read for "no record" would publish on the
    // second try and never learn it.
    backend.fail_device_puts("alice", 1);
    backend.fail_record_reads("alice", 2);
    laptop.engine.add_with_handoff(hand_off(credential, &prf));
    wait_until(&laptop.client, WAIT, "the failure", |w| {
        matches!(w.e2ee.unlocking, Unlocking::Failed(UnlockFailure::Other(_)))
    });
    for _ in 0..200 {
        laptop.engine.poke();
        std::thread::sleep(Duration::from_millis(50));
        let w = laptop.client.read();
        if w.e2ee.device == (DeviceState::Ready { approver: true }) && w.e2ee.added_with_passkey {
            break;
        }
    }
    wait_until(&laptop.client, WAIT, "the laptop added", |w| {
        w.e2ee.device == DeviceState::Ready { approver: true } && w.e2ee.added_with_passkey
    });
    assert!(
        backend.approvals_to("alice", approval::MAILBOX).is_empty(),
        "the request for a code is taken back"
    );
    let w = laptop.client.read();
    assert!(
        w.e2ee.is_on("dm-bob"),
        "the record carried the conversation"
    );
    assert!(
        w.e2ee.let_in.contains_key("dm-bob"),
        "it waits to be let in"
    );
    drop(w);
    // It signed a device list that names both devices, from the phone's.
    let laptop_device = backend
        .devices("alice")
        .into_iter()
        .map(|d| d.0)
        .find(|d| *d != phone_device)
        .unwrap();
    let (list, _) = backend.device_list("alice").expect("a device list");
    let list = crate::api::e2ee::bytes(&list).unwrap();
    let list = super::core::DeviceList::from_bytes(&list).unwrap();
    let named: Vec<String> = list.devices.iter().map(|d| d.to_hex()).collect();
    assert!(named.contains(&phone_device) && named.contains(&laptop_device));

    // Bob's client lets the laptop into the direct chat (the account's own
    // devices are away), and the laptop reads what Bob sends next.
    for _ in 0..400 {
        bob.engine.poke();
        laptop.engine.poke();
        std::thread::sleep(Duration::from_millis(50));
        if !laptop.client.read().e2ee.let_in.contains_key("dm-bob") {
            break;
        }
    }
    assert!(
        !laptop.client.read().e2ee.let_in.contains_key("dm-bob"),
        "bob let the laptop in"
    );
    // Bob's message joins what Alice's side received (the "on" before it).
    let before = backend.history("alice").len();
    bob.engine.send("dm-alice", "after the passkey", None);
    for (seq, m) in (0..200)
        .find_map(|_| {
            std::thread::sleep(Duration::from_millis(50));
            let h = backend.history("alice");
            (h.len() > before && h.last().is_some_and(|m| m.text == PLACEHOLDER)).then_some(h)
        })
        .unwrap()
        .into_iter()
        .enumerate()
    {
        laptop
            .server
            .push(frame(seq as i64 + 1, "message.created", &m));
    }
    wait_until(&laptop.client, WAIT, "the laptop reads it", |w| {
        has_text(w, "dm-bob", "after the passkey")
    });

    // The record says how the laptop was added; the phone, back, shows a
    // notice for a device it did not add, with the passkey's name.
    let server = CannedServer::start(&rt);
    backend.serve(&server, "alice", "dm-bob", "m-bob", "bob");
    let phone = device(&rt, server, &snapshot, da.path(), &phone_key, "dm-bob");
    ready(&phone);
    for _ in 0..200 {
        phone.engine.poke();
        std::thread::sleep(Duration::from_millis(50));
        if !phone.client.read().e2ee.notices.is_empty()
            && phone.client.read().e2ee.notices[0].passkey.is_some()
        {
            break;
        }
    }
    let w = phone.client.read();
    let notice = w.e2ee.notices.first().expect("a notice for the laptop");
    assert_eq!(notice.device, laptop_device);
    assert_eq!(notice.added, Some(AddedWith::Passkey));
    assert_eq!(notice.passkey.as_deref(), Some("YubiKey"));
    let entry = w
        .e2ee
        .devices
        .iter()
        .find(|d| d.id == laptop_device)
        .unwrap();
    assert_eq!(entry.passkey.as_deref(), Some("YubiKey"));
    drop(w);
    phone.engine.dismiss_notice(&laptop_device);
    wait_until(&phone.client, WAIT, "the notice gone", |w| {
        w.e2ee.notices.is_empty()
    });

    // The operator's password reset removes every passkey: said once.
    backend.reset_passkeys("alice");
    for _ in 0..200 {
        phone.engine.poke();
        std::thread::sleep(Duration::from_millis(50));
        if phone.client.read().e2ee.passkeys_vanished {
            break;
        }
    }
    assert!(phone.client.read().e2ee.passkeys_vanished);
}

/// The browser coming back to the app's loopback port.
fn visit(rt: &Runtime, port: u16, target: &str) -> u16 {
    rt.block_on(async {
        reqwest::Client::new()
            .get(format!("http://127.0.0.1:{port}{target}"))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    })
}

/// A turn-on page's answer sealed by someone who only read the page
/// address: `secret` is theirs, or `None` for a hand-off without one.
fn forged_answer(page: &str, credential: &[u8], secret: Option<&[u8]>) -> (u16, String) {
    use base64::Engine as _;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let url = url::Url::parse(page).unwrap();
    let query: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
    let key: [u8; 32] = URL_SAFE_NO_PAD
        .decode(&query["unlock"])
        .unwrap()
        .try_into()
        .unwrap();
    let sealed = match secret {
        Some(secret) => super::core::seal_handoff_with_secret(&key, credential, &[5; 32], secret),
        None => super::core::seal_handoff(&key, credential, &[5; 32]),
    }
    .unwrap();
    (
        query["port"].parse().unwrap(),
        format!("/callback?unlock={}", URL_SAFE_NO_PAD.encode(sealed)),
    )
}

#[test]
fn a_passkey_turned_on_here_adds_a_device_while_no_other_device_runs() {
    use crate::browser_sign_in::{BrowserSignInError, BrowserTurnOn, ReturnPage};
    use crate::store::e2ee::{AccountPasskey, TurnOnFailure, TurningOn, WrappedPasskey};
    let rt = runtime().unwrap();
    let backend = E2eeBackend::new();
    let (da, db, da2) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let phone = person(
        &rt,
        &backend,
        "alice",
        "dm-bob",
        "m-bob",
        "bob",
        da.path(),
        &VaultKey::random(),
    );
    let bob = person(
        &rt,
        &backend,
        "bob",
        "dm-alice",
        "m-alice",
        "alice",
        db.path(),
        &VaultKey::random(),
    );
    ready(&phone);
    ready(&bob);
    bob.engine.hurry_let_in();
    phone.engine.start_chat("dm-bob");
    wait_until(&bob.client, WAIT, "bob's side on", |w| {
        w.e2ee.is_on("dm-alice")
    });

    // Alice's only encrypted device is this app, and she has two passkeys,
    // neither of which can add devices yet.
    let (credential, prf) = (b"yubikey-credential".as_slice(), [42u8; 32]);
    backend.add_passkey("alice", "pk1", "YubiKey", credential);
    backend.add_passkey("alice", "pk2", "Phone", b"phone-credential");
    for _ in 0..200 {
        if phone
            .client
            .read()
            .e2ee
            .account_passkeys
            .as_ref()
            .is_some_and(|p| p.len() == 2)
        {
            break;
        }
        // As Settings asks while it shows them.
        phone.engine.want_passkeys();
        std::thread::sleep(Duration::from_millis(50));
    }
    {
        let w = phone.client.read();
        assert_eq!(
            w.e2ee.account_passkeys,
            Some(vec![
                AccountPasskey {
                    id: "pk1".into(),
                    name: "YubiKey".into()
                },
                AccountPasskey {
                    id: "pk2".into(),
                    name: "Phone".into()
                },
            ])
        );
        assert_eq!(w.e2ee.passkeys, Some(Vec::new()));
    }
    let done = ReturnPage {
        title: "Return to IRCord".into(),
        body: "You can close this tab.".into(),
    };
    let api = phone.client.api().clone();

    // Someone who read the page address seals an answer of their own: one
    // without the hand-off's secret, or with another secret, does not open,
    // so nothing can be sealed under it.
    for secret in [None, Some([3u8; 32].as_slice())] {
        let turn_on = rt.block_on(BrowserTurnOn::start(&api, "pk1")).unwrap();
        let (port, target) = forged_answer(turn_on.page(), credential, secret);
        let waiting = {
            let done = done.clone();
            rt.spawn(async move { turn_on.finish(&done).await })
        };
        assert_eq!(visit(&rt, port, &target), 200);
        let result = rt.block_on(waiting).unwrap();
        assert!(
            matches!(result, Err(BrowserSignInError::Unlock(_))),
            "{result:?}"
        );
    }

    // A server that names another credential for the passkey (and has its
    // page answer with it): the wrap opens nothing that passkey's prompt
    // gives, so the wraps list shows the mismatch and the wrap goes again.
    backend.misname_handoff("alice", b"not-the-yubikey");
    let turn_on = rt.block_on(BrowserTurnOn::start(&api, "pk1")).unwrap();
    let (port, target) = backend
        .turn_on_answer("alice", turn_on.page(), &prf)
        .unwrap();
    let waiting = {
        let done = done.clone();
        rt.spawn(async move { turn_on.finish(&done).await })
    };
    assert_eq!(visit(&rt, port, &target), 200);
    phone
        .engine
        .turn_on_passkey(rt.block_on(waiting).unwrap().unwrap());
    wait_until(&phone.client, WAIT, "the misnamed passkey refused", |w| {
        w.e2ee.turning_on
            == TurningOn::Failed {
                passkey: "pk1".into(),
                failure: TurnOnFailure::WhichPasskey,
            }
    });
    assert!(
        backend.wrap("alice", "pk1").is_none(),
        "the wrap went again"
    );

    // The page this app opened: the server gave it the secret for an
    // assertion of that passkey. The address carries the hand-off, never
    // the secret.
    let turn_on = rt.block_on(BrowserTurnOn::start(&api, "pk1")).unwrap();
    let page = url::Url::parse(turn_on.page()).unwrap();
    assert_eq!(page.path(), crate::browser_sign_in::UNLOCK_PAGE);
    let query: std::collections::HashMap<_, _> = page.query_pairs().into_owned().collect();
    assert_eq!(query["passkey"], "pk1");
    assert_eq!(query["handoff"].len(), 22);
    assert!(!query.contains_key("secret"));
    let (port, target) = backend
        .turn_on_answer("alice", turn_on.page(), &prf)
        .unwrap();
    // Another account's browser cannot take this hand-off's secret.
    assert!(
        backend
            .turn_on_answer("mallory", turn_on.page(), &prf)
            .is_none()
    );
    let waiting = {
        let done = done.clone();
        rt.spawn(async move { turn_on.finish(&done).await })
    };
    assert_eq!(visit(&rt, port, &target), 200);
    let result = rt.block_on(waiting).unwrap().unwrap();
    assert_eq!(result.passkey, "pk1");
    phone.engine.turn_on_passkey(result);
    wait_until(&phone.client, WAIT, "the passkey turned on", |w| {
        w.e2ee.turning_on
            == TurningOn::Done {
                passkey: "pk1".into(),
            }
            && w.e2ee.passkeys
                == Some(vec![WrappedPasskey {
                    id: "pk1".into(),
                    name: "YubiKey".into(),
                }])
    });
    assert!(backend.wrap("alice", "pk1").is_some());
    assert!(
        backend.record_counter("alice").is_some(),
        "the phone wrote the account record"
    );
    phone.engine.dismiss_turn_on();
    wait_until(&phone.client, WAIT, "the note read", |w| {
        w.e2ee.turning_on == TurningOn::Idle
    });
    drop(phone);

    // A new device, with nobody of Alice's there to approve it, joins with
    // that passkey alone and learns the chat from the record.
    let server = CannedServer::start(&rt);
    backend.serve_device(&server, "alice");
    let snapshot = e2ee_snapshot("alice", "dm-bob", "m-bob", "bob");
    let laptop = device(
        &rt,
        server,
        &snapshot,
        da2.path(),
        &VaultKey::random(),
        "dm-bob",
    );
    wait_until(&laptop.client, WAIT, "the laptop to wait", |w| {
        matches!(&w.e2ee.device, DeviceState::Waiting { .. })
            && w.e2ee.passkeys.as_ref().is_some_and(|p| p.len() == 1)
    });
    assert_eq!(
        laptop.client.read().e2ee.account_passkeys,
        None,
        "a device without the identity key turns none on"
    );
    // Nor can it seal a wrap with a hand-off it is given.
    let key = super::core::HandoffKey::generate().unwrap();
    let sealed =
        super::core::seal_handoff_with_secret(&key.public_key(), credential, &prf, &[8; 32])
            .unwrap();
    laptop
        .engine
        .turn_on_passkey(crate::browser_sign_in::TurnOnResult {
            passkey: "pk2".into(),
            unlock: key.open_with_secret(&sealed, &[8; 32], credential).unwrap(),
        });
    wait_until(&laptop.client, WAIT, "the refusal", |w| {
        w.e2ee.turning_on
            == TurningOn::Failed {
                passkey: "pk2".into(),
                failure: TurnOnFailure::NeedsKey,
            }
    });
    assert!(backend.wrap("alice", "pk2").is_none());
    laptop.engine.add_with_handoff(hand_off(credential, &prf));
    wait_until(&laptop.client, WAIT, "the laptop added", |w| {
        w.e2ee.device == DeviceState::Ready { approver: true } && w.e2ee.added_with_passkey
    });
    assert!(
        laptop.client.read().e2ee.is_on("dm-bob"),
        "the record carried the conversation"
    );
    for _ in 0..400 {
        bob.engine.poke();
        laptop.engine.poke();
        std::thread::sleep(Duration::from_millis(50));
        if !laptop.client.read().e2ee.let_in.contains_key("dm-bob") {
            break;
        }
    }
    assert!(
        !laptop.client.read().e2ee.let_in.contains_key("dm-bob"),
        "bob let the laptop in"
    );
    assert!(backend.plaintext().is_empty(), "{:?}", backend.plaintext());
}

/// What a turn-on page returned, opened with its secret: the hand-off
/// itself is the browser test's business.
fn turn_on_result(
    passkey: &str,
    credential: &[u8],
    prf: &[u8; 32],
) -> crate::browser_sign_in::TurnOnResult {
    let key = super::core::HandoffKey::generate().unwrap();
    let secret = [8u8; 32];
    let sealed =
        super::core::seal_handoff_with_secret(&key.public_key(), credential, prf, &secret).unwrap();
    crate::browser_sign_in::TurnOnResult {
        passkey: passkey.into(),
        unlock: key.open_with_secret(&sealed, &secret, credential).unwrap(),
    }
}

/// The record cannot be written right after a passkey is turned on (the
/// server does not answer a read): it is written on a later sync, so a
/// device that joins with the passkey still learns the chats.
#[test]
fn a_record_that_fails_right_after_turning_a_passkey_on_is_written_later() {
    use crate::store::e2ee::TurningOn;
    let rt = runtime().unwrap();
    let backend = E2eeBackend::new();
    let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let phone = person(
        &rt,
        &backend,
        "alice",
        "dm-bob",
        "m-bob",
        "bob",
        da.path(),
        &VaultKey::random(),
    );
    let bob = person(
        &rt,
        &backend,
        "bob",
        "dm-alice",
        "m-alice",
        "alice",
        db.path(),
        &VaultKey::random(),
    );
    ready(&phone);
    ready(&bob);
    phone.engine.start_chat("dm-bob");
    wait_until(&bob.client, WAIT, "bob's side on", |w| {
        w.e2ee.is_on("dm-alice")
    });
    let credential = b"yubikey-credential".as_slice();
    backend.add_passkey("alice", "pk1", "YubiKey", credential);
    backend.fail_record_reads("alice", 1);
    phone
        .engine
        .turn_on_passkey(turn_on_result("pk1", credential, &[42; 32]));
    wait_until(&phone.client, WAIT, "the passkey turned on", |w| {
        w.e2ee.turning_on
            == TurningOn::Done {
                passkey: "pk1".into(),
            }
    });
    assert!(backend.wrap("alice", "pk1").is_some());
    assert!(
        backend.record_counter("alice").is_none(),
        "the first write failed"
    );
    for _ in 0..200 {
        if backend.record_counter("alice").is_some() {
            break;
        }
        phone.engine.poke();
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        backend.record_counter("alice").is_some(),
        "the record is written on a later sync"
    );
}

/// A hostile server labels a signed-out device's key package, and then
/// another account's, as the key package of a device the account's list
/// names (`docs/wire.md` 7.4.5): neither the account's own device nor the
/// other person's client adds it, and the real device's package goes in once
/// the server stops.
#[test]
fn a_key_package_the_server_relabels_is_refused() {
    let rt = runtime().unwrap();
    let backend = E2eeBackend::new();
    let dirs: Vec<tempfile::TempDir> = (0..5).map(|_| tempfile::tempdir().unwrap()).collect();
    let phone = person(
        &rt,
        &backend,
        "alice",
        "dm-bob",
        "m-bob",
        "bob",
        dirs[0].path(),
        &VaultKey::random(),
    );
    let bob = person(
        &rt,
        &backend,
        "bob",
        "dm-alice",
        "m-alice",
        "alice",
        dirs[1].path(),
        &VaultKey::random(),
    );
    let eve = person(
        &rt,
        &backend,
        "eve",
        "dm-zed",
        "m-zed",
        "zed",
        dirs[2].path(),
        &VaultKey::random(),
    );
    ready(&phone);
    ready(&bob);
    ready(&eve);
    bob.engine.hurry_let_in();
    phone.engine.start_chat("dm-bob");
    wait_until(&bob.client, WAIT, "bob's side on", |w| {
        w.e2ee.is_on("dm-alice")
    });
    let group = backend.binding("alice", "dm-bob").unwrap();
    let snapshot = e2ee_snapshot("alice", "dm-bob", "m-bob", "bob");

    // A tablet of Alice's, approved, then signed out: its certificate stays
    // valid, and the server keeps one of its key packages.
    let server = CannedServer::start(&rt);
    backend.serve_device(&server, "alice");
    let tablet = device(
        &rt,
        server,
        &snapshot,
        dirs[3].path(),
        &VaultKey::random(),
        "dm-bob",
    );
    approve(&phone, &tablet);
    let tablet_id = tablet
        .client
        .read()
        .e2ee
        .devices
        .iter()
        .find(|d| d.this)
        .unwrap()
        .id
        .clone();
    let stolen = backend.take_package("alice", &tablet_id);
    drop(tablet);
    phone.engine.remove_device(&tablet_id);
    let listed = |id: &str| {
        backend.device_list("alice").is_some_and(|(l, _)| {
            let l = crate::api::e2ee::bytes(&l).unwrap();
            super::core::DeviceList::from_bytes(&l)
                .unwrap()
                .devices
                .iter()
                .any(|d| d.to_hex() == id)
        })
    };
    for _ in 0..200 {
        phone.engine.poke();
        bob.engine.poke();
        std::thread::sleep(Duration::from_millis(50));
        if !listed(&tablet_id) && backend.devices("alice").len() == 1 {
            break;
        }
    }
    assert!(!listed(&tablet_id), "the tablet is signed out");
    let eve_id = backend.devices("eve")[0].0.clone();
    let foreign = backend.take_package("eve", &eve_id);

    // A laptop waits for a code; the server hands out the tablet's package
    // under the laptop's label once it is listed.
    let server = CannedServer::start(&rt);
    backend.serve_device(&server, "alice");
    let laptop = device(
        &rt,
        server,
        &snapshot,
        dirs[4].path(),
        &VaultKey::random(),
        "dm-bob",
    );
    wait_until(&laptop.client, WAIT, "the laptop to wait", |w| {
        matches!(&w.e2ee.device, DeviceState::Waiting { .. })
    });
    let laptop_id = backend.approvals_to("alice", approval::MAILBOX)[0]
        .0
        .clone();
    backend.relabel("alice", &laptop_id, Some(&stolen));
    approve(&phone, &laptop);
    for _ in 0..200 {
        phone.engine.poke();
        laptop.engine.poke();
        std::thread::sleep(Duration::from_millis(25));
        if listed(&laptop_id) {
            break;
        }
    }
    assert!(listed(&laptop_id), "the laptop is listed");
    let settled = backend.commits(&group);
    let refused = |what: &str| {
        for _ in 0..60 {
            phone.engine.poke();
            bob.engine.poke();
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(backend.commits(&group), settled, "{what} was added");
    };
    refused("the signed-out tablet");
    backend.relabel("alice", &laptop_id, Some(&foreign));
    refused("eve's device");

    // The server stops: the laptop's own package goes in.
    backend.relabel("alice", &laptop_id, None);
    for _ in 0..200 {
        phone.engine.poke();
        bob.engine.poke();
        laptop.engine.poke();
        std::thread::sleep(Duration::from_millis(50));
        if backend.commits(&group) > settled && backend.welcomes_waiting("alice") == 0 {
            break;
        }
    }
    assert!(backend.commits(&group) > settled, "the laptop let in");
    drop(eve);
}

/// Alice with her phone, Bob, a DM between them, and a tablet of Alice's
/// approved and then signed out, its record kept aside by the server.
struct SignedOut {
    rt: Arc<Runtime>,
    backend: E2eeBackend,
    _dirs: Vec<tempfile::TempDir>,
    phone: Device,
    bob: Device,
    phone_id: String,
    tablet_id: String,
    group: String,
    /// The last list of Alice's that named the tablet, as the server kept it.
    with_tablet: Vec<u8>,
}

fn names(list: &[u8]) -> Vec<String> {
    super::core::DeviceList::from_bytes(list)
        .map(|l| l.devices.iter().map(|d| d.to_hex()).collect())
        .unwrap_or_default()
}

fn signed_out_tablet(bob_waits: bool) -> SignedOut {
    signed_out(bob_waits, false)
}

/// As [`signed_out_tablet`]; with `deletes_refused`, the server refuses to
/// delete the tablet and goes on listing it.
fn signed_out(bob_waits: bool, deletes_refused: bool) -> SignedOut {
    let rt = runtime().unwrap();
    let backend = E2eeBackend::new();
    let dirs: Vec<tempfile::TempDir> = (0..4).map(|_| tempfile::tempdir().unwrap()).collect();
    let phone = person(
        &rt,
        &backend,
        "alice",
        "dm-bob",
        "m-bob",
        "bob",
        dirs[0].path(),
        &VaultKey::random(),
    );
    let bob = person(
        &rt,
        &backend,
        "bob",
        "dm-alice",
        "m-alice",
        "alice",
        dirs[1].path(),
        &VaultKey::random(),
    );
    ready(&phone);
    ready(&bob);
    if !bob_waits {
        bob.engine.hurry_let_in();
    }
    phone.engine.start_chat("dm-bob");
    wait_until(&bob.client, WAIT, "bob's side on", |w| {
        w.e2ee.is_on("dm-alice")
    });
    let group = backend.binding("alice", "dm-bob").unwrap();
    let phone_id = backend.devices("alice")[0].0.clone();
    let server = CannedServer::start(&rt);
    backend.serve_device(&server, "alice");
    let snapshot = e2ee_snapshot("alice", "dm-bob", "m-bob", "bob");
    let tablet = device(
        &rt,
        server,
        &snapshot,
        dirs[2].path(),
        &VaultKey::random(),
        "dm-bob",
    );
    approve(&phone, &tablet);
    let tablet_id = backend
        .devices("alice")
        .into_iter()
        .map(|d| d.0)
        .find(|d| *d != phone_id)
        .unwrap();
    let mut with_tablet = Vec::new();
    for _ in 0..200 {
        phone.engine.poke();
        bob.engine.poke();
        std::thread::sleep(Duration::from_millis(25));
        if let Some((l, _)) = backend.device_list("alice") {
            let l = crate::api::e2ee::bytes(&l).unwrap();
            if names(&l).contains(&tablet_id) {
                with_tablet = l;
                break;
            }
        }
    }
    assert!(!with_tablet.is_empty(), "a list named the tablet");
    // The phone lets the tablet into the chat.
    for _ in 0..200 {
        if backend.commits(&group) >= 1 {
            break;
        }
        phone.engine.poke();
        bob.engine.poke();
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(backend.commits(&group), 1, "the tablet was let in");
    if deletes_refused {
        backend.refuse_device_deletes("alice");
    } else {
        backend.stash_device("alice", &tablet_id);
    }
    drop(tablet);
    phone.engine.remove_device(&tablet_id);
    for _ in 0..200 {
        phone.engine.poke();
        bob.engine.poke();
        std::thread::sleep(Duration::from_millis(25));
        let named = backend
            .device_list("alice")
            .map(|(l, _)| names(&crate::api::e2ee::bytes(&l).unwrap()))
            .unwrap_or_default();
        if !named.contains(&tablet_id)
            && (deletes_refused || backend.devices("alice").len() == 1)
            && backend.commits(&group) >= 2
        {
            break;
        }
    }
    SignedOut {
        rt,
        backend,
        _dirs: dirs,
        phone,
        bob,
        phone_id,
        tablet_id,
        group,
        with_tablet,
    }
}

impl SignedOut {
    /// Poke everyone for a while, then whether any list Alice's devices
    /// published since `from` names the tablet.
    fn tablet_signed_in(&self, from: usize, also: &[&Device]) -> bool {
        for _ in 0..120 {
            self.phone.engine.poke();
            self.bob.engine.poke();
            for d in also {
                d.engine.poke();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        self.backend.list_puts("alice")[from..]
            .iter()
            .any(|l| names(l).contains(&self.tablet_id))
    }
}

/// A server serves, as Alice's device list, the list of another account
/// she pinned (Bob's own, under his real signature), and shows her
/// signed-out tablet again: neither her phone nor Bob's client takes it for
/// Alice's (`docs/wire.md` 3.3, 7.4.5). Nothing is signed or let in, and
/// both say that Alice's new devices are on hold.
#[test]
fn a_device_list_of_another_account_vouches_for_nothing() {
    let t = signed_out_tablet(false);
    let settled = t.backend.commits(&t.group);
    let puts = t.backend.list_puts("alice").len();
    let (bobs, _) = t.backend.device_list("bob").expect("bob signed a list");
    t.backend.restore_device("alice", &t.tablet_id);
    t.backend
        .overlay_list("alice", &crate::api::e2ee::bytes(&bobs).unwrap());
    assert!(
        !t.tablet_signed_in(puts, &[]),
        "alice's phone signed a list naming the signed-out tablet"
    );
    assert_eq!(
        t.backend.commits(&t.group),
        settled,
        "the signed-out tablet was let back in"
    );
    for d in [&t.phone, &t.bob] {
        wait_until(&d.client, WAIT, "alice's devices on hold", |w| {
            w.e2ee.held_back.get("alice") == Some(&ListHold::OtherAccount)
        });
    }
    // The phone approved the tablet, but removed it since: shown again, it
    // is a device the phone did not add.
    wait_until(&t.phone.client, WAIT, "a notice for the tablet", |w| {
        w.e2ee.notices.iter().any(|n| n.device == t.tablet_id)
    });
    let _ = &t.rt;
}

/// Alice removes her tablet in Settings, and the server refuses to delete
/// it and goes on listing it: her phone signed it out in its core, so no
/// list it signs names the tablet, and the tablet leaves the chat.
#[test]
fn a_device_removed_here_stays_out_while_the_server_lists_it() {
    let t = signed_out(false, true);
    assert!(
        t.backend
            .devices("alice")
            .iter()
            .any(|d| d.0 == t.tablet_id),
        "the server still lists the tablet"
    );
    let named = t
        .backend
        .device_list("alice")
        .map(|(l, _)| names(&crate::api::e2ee::bytes(&l).unwrap()))
        .unwrap_or_default();
    assert!(named.contains(&t.phone_id), "{named:?}");
    assert!(!named.contains(&t.tablet_id), "the list names the tablet");
    let puts = t.backend.list_puts("alice").len();
    assert!(
        !t.tablet_signed_in(puts, &[]),
        "a later list names the tablet"
    );
    let by = t.backend.commits_by(&t.group);
    assert_eq!(by, ["alice", "alice"], "the phone took the tablet out");
}

/// The server shows a laptop just approved with a code an older list of
/// Alice's, from before her tablet was signed out: the laptop starts from
/// the list its approver handed over, so it refuses the older one as older
/// and signs nothing naming the tablet.
#[test]
fn a_device_approved_with_a_code_refuses_a_list_older_than_its_approvers() {
    let t = signed_out_tablet(true);
    t.backend.restore_device("alice", &t.tablet_id);
    t.backend.overlay_list("alice", &t.with_tablet);
    let puts = t.backend.list_puts("alice").len();
    let server = CannedServer::start(&t.rt);
    t.backend.serve_device(&server, "alice");
    let snapshot = e2ee_snapshot("alice", "dm-bob", "m-bob", "bob");
    let dir = tempfile::tempdir().unwrap();
    let laptop = device(
        &t.rt,
        server,
        &snapshot,
        dir.path(),
        &VaultKey::random(),
        "dm-bob",
    );
    approve(&t.phone, &laptop);
    wait_until(&laptop.client, WAIT, "the older list refused", |w| {
        w.e2ee.held_back.get("alice") == Some(&ListHold::Older)
    });
    assert!(
        !t.tablet_signed_in(puts, &[&laptop]),
        "a device list naming the signed-out tablet was published"
    );
}

/// Someone starts a group with two people, one of whose device list the
/// server leaves out at first contact: the group does not start, and the
/// error names that person.
#[test]
fn a_group_with_someone_left_out_does_not_start() {
    let rt = runtime().unwrap();
    let backend = E2eeBackend::new();
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    backend.withhold_list("dave", true);
    let bob = person(
        &rt,
        &backend,
        "bob",
        "dm-alice",
        "m-alice",
        "alice",
        dirs[0].path(),
        &VaultKey::random(),
    );
    let alice = person(
        &rt,
        &backend,
        "alice",
        "dm-bob",
        "m-bob",
        "bob",
        dirs[1].path(),
        &VaultKey::random(),
    );
    let dave = person(
        &rt,
        &backend,
        "dave",
        "dm-bob",
        "m-bob",
        "bob",
        dirs[2].path(),
        &VaultKey::random(),
    );
    ready(&bob);
    ready(&alice);
    ready(&dave);
    wait_until(&alice.client, WAIT, "alice's device list", |_| {
        backend.device_list("alice").is_some()
    });
    bob.engine
        .create_group("Mixed", vec!["alice".into(), "dave".into()]);
    wait_until(&bob.client, WAIT, "the error", |w| {
        w.e2ee.group_errors.contains_key("new")
    });
    let w = bob.client.read();
    assert_eq!(
        w.e2ee.group_errors.get("new").map(String::as_str),
        Some("list-missing:dave")
    );
    assert!(w.e2ee.groups.is_empty(), "the group started without dave");
    assert!(backend.groups().is_empty(), "nothing reached the server");
}

/// A server withholds Alice's device list and lists her signed-out tablet
/// again while a laptop is approved: the laptop, which never checked a list
/// of hers, signs no list naming the tablet (it signs only itself).
#[test]
fn a_new_device_without_a_list_signs_no_directory() {
    let t = signed_out_tablet(true);
    t.backend.withhold_list("alice", true);
    t.backend.restore_device("alice", &t.tablet_id);
    let puts = t.backend.list_puts("alice").len();
    let server = CannedServer::start(&t.rt);
    t.backend.serve_device(&server, "alice");
    let snapshot = e2ee_snapshot("alice", "dm-bob", "m-bob", "bob");
    let dir = tempfile::tempdir().unwrap();
    let laptop = device(
        &t.rt,
        server,
        &snapshot,
        dir.path(),
        &VaultKey::random(),
        "dm-bob",
    );
    approve(&t.phone, &laptop);
    assert!(
        !t.tablet_signed_in(puts, &[&laptop]),
        "a device list naming the signed-out tablet was published"
    );
}

/// Alice signs her tablet out, and her phone's commit taking it out of the
/// direct chat does not go through. Bob's client removes it instead, once
/// the ten minutes for Alice's own devices to do it are over (hurried here):
/// the newest list of Alice's he checked no longer names it (`docs/wire.md`
/// 7.4.5).
#[test]
fn the_other_person_removes_a_device_the_list_dropped() {
    let rt = runtime().unwrap();
    let backend = E2eeBackend::new();
    let dirs: Vec<tempfile::TempDir> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let phone = person(
        &rt,
        &backend,
        "alice",
        "dm-bob",
        "m-bob",
        "bob",
        dirs[0].path(),
        &VaultKey::random(),
    );
    let bob = person(
        &rt,
        &backend,
        "bob",
        "dm-alice",
        "m-alice",
        "alice",
        dirs[1].path(),
        &VaultKey::random(),
    );
    ready(&phone);
    ready(&bob);
    bob.engine.hurry_let_in();
    phone.engine.start_chat("dm-bob");
    wait_until(&bob.client, WAIT, "bob's side on", |w| {
        w.e2ee.is_on("dm-alice")
    });
    let group = backend.binding("alice", "dm-bob").unwrap();
    let phone_id = backend.devices("alice")[0].0.clone();
    let server = CannedServer::start(&rt);
    backend.serve_device(&server, "alice");
    let snapshot = e2ee_snapshot("alice", "dm-bob", "m-bob", "bob");
    let tablet = device(
        &rt,
        server,
        &snapshot,
        dirs[2].path(),
        &VaultKey::random(),
        "dm-bob",
    );
    approve(&phone, &tablet);
    let tablet_id = backend
        .devices("alice")
        .into_iter()
        .map(|d| d.0)
        .find(|d| *d != phone_id)
        .unwrap();
    // The tablet is let into the chat.
    for _ in 0..400 {
        if !backend.commits_by(&group).is_empty() {
            break;
        }
        phone.engine.poke();
        bob.engine.poke();
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(backend.commits_by(&group).len(), 1, "the tablet was let in");

    backend.fail_commits("alice", usize::MAX);
    drop(tablet);
    phone.engine.remove_device(&tablet_id);
    let mut removed = false;
    for _ in 0..400 {
        phone.engine.poke();
        bob.engine.poke();
        std::thread::sleep(Duration::from_millis(25));
        if backend.commits_by(&group).len() > 1 {
            removed = true;
            break;
        }
    }
    let named = backend
        .device_list("alice")
        .map(|(l, _)| names(&crate::api::e2ee::bytes(&l).unwrap()))
        .unwrap_or_default();
    assert!(
        !named.contains(&tablet_id),
        "the list still names the tablet"
    );
    assert!(removed, "nobody took the tablet out of the chat");
    assert_eq!(
        backend.commits_by(&group)[1],
        "bob",
        "the commit taking the tablet out is Bob's"
    );
    // The chat goes on without it.
    bob.engine.send("dm-alice", "after the tablet left", None);
    wait_until(&phone.client, WAIT, "the phone reads on", |w| {
        has_text(w, "dm-bob", "after the tablet left")
    });
}

/// The server hands out a signed-out device's key package, or another
/// account's, under the label of a device the account's list names, when
/// someone starts a direct chat or a group with that account: nothing
/// starts, and the person is told why.
#[test]
fn a_relabelled_package_starts_no_chat_and_no_group() {
    let t = signed_out_tablet(true);
    let dirs: Vec<tempfile::TempDir> = (0..2).map(|_| tempfile::tempdir().unwrap()).collect();
    let carol = person(
        &t.rt,
        &t.backend,
        "carol",
        "dm-alice",
        "m-alice",
        "alice",
        dirs[0].path(),
        &VaultKey::random(),
    );
    let eve = person(
        &t.rt,
        &t.backend,
        "eve",
        "dm-zed",
        "m-zed",
        "zed",
        dirs[1].path(),
        &VaultKey::random(),
    );
    ready(&carol);
    ready(&eve);
    // The tablet stays out of the directory: only its package comes back.
    let stolen = t.backend.take_package("alice", &t.tablet_id);
    let eve_id = t.backend.devices("eve")[0].0.clone();
    let foreign = t.backend.take_package("eve", &eve_id);
    let tablet_gone = t.backend.devices("alice").len();

    // A direct chat: the tablet's package under the phone's label.
    t.backend.relabel("alice", &t.phone_id, Some(&stolen));
    carol.engine.start_chat("dm-alice");
    wait_until(&carol.client, WAIT, "carol's refusal", |w| {
        w.e2ee.errors.contains_key("dm-alice")
    });
    assert!(!carol.client.read().e2ee.is_on("dm-alice"));
    assert!(t.backend.binding("carol", "dm-alice").is_none());

    // Eve's package under the phone's label is no device of Alice's; and
    // with her list withheld from someone who never saw one, nothing of
    // hers is admitted at all.
    let dir = tempfile::tempdir().unwrap();
    let dave = person(
        &t.rt,
        &t.backend,
        "dave",
        "dm-alice",
        "m-alice",
        "alice",
        dir.path(),
        &VaultKey::random(),
    );
    ready(&dave);
    t.backend.withhold_list("alice", true);
    t.backend.relabel("alice", &t.phone_id, Some(&foreign));
    dave.engine.start_chat("dm-alice");
    wait_until(&dave.client, WAIT, "dave's refusal", |w| {
        w.e2ee.errors.contains_key("dm-alice")
    });
    assert!(t.backend.binding("dave", "dm-alice").is_none());
    t.backend.withhold_list("alice", false);

    // A group with Alice, from Bob: the tablet's package again.
    t.backend.relabel("alice", &t.phone_id, Some(&stolen));
    t.bob.engine.create_group("Hostile", vec!["alice".into()]);
    wait_until(&t.bob.client, WAIT, "bob's refusal", |w| {
        w.e2ee.group_errors.contains_key("new")
    });
    assert!(t.bob.client.read().e2ee.groups.is_empty());
    assert_eq!(t.backend.devices("alice").len(), tablet_gone);
    drop(eve);
}
