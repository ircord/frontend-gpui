//! End-to-end encryption (experimental) between two fresh accounts on the
//! server's home network: both devices set up, one starts an encrypted chat,
//! messages go both ways and are read on the other side, the backend refuses
//! plaintext into the conversation, turning it off reaches both, and it
//! turns on and off again from either side.
//!
//! It needs a backend with `IRCORD_E2EE=experimental` and an associated
//! Ergo, so every account gets the home network that encryption works on:
//! `cargo xtask integration` sets `IRCORD_IT_E2EE` when it starts one so.

use std::time::Duration;

use ircord_client::api::Api;
use ircord_client::commands::run::{Plan, execute};
use ircord_client::contract as c;
use ircord_client::e2ee::vault::VaultKey;
use ircord_client::e2ee::{Engine, Texts};
use ircord_client::store::Workspace;
use ircord_client::store::e2ee::{Approving, DeviceState, PLACEHOLDER};
use ircord_client::{Client, ServerAddress};

use crate::support::{environment, unique, wait_for_backend};

pub(crate) const WAIT: Duration = Duration::from_secs(60);

pub(crate) fn wait_until(
    client: &Client,
    timeout: Duration,
    what: &str,
    ok: impl Fn(&Workspace) -> bool,
) {
    let deadline = std::time::Instant::now() + timeout;
    while !ok(&client.read()) {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub(crate) fn wait_live(client: &Client) {
    wait_until(client, WAIT, "the socket to go live", |w| {
        w.connection == Some(ircord_client::store::Connection::Live)
    });
}

pub(crate) fn texts() -> Texts {
    Texts {
        invited: Box::new(|| "invited".to_string()),
        joined: Box::new(|account| format!("{account} joined")),
        control: Box::new(|on, name, mine| format!("{name} on={on} mine={mine}")),
        unreadable: Box::new(|why| format!("unreadable {why:?}")),
        left: Box::new(|name, mine| format!("{name} left mine={mine}")),
    }
}

pub(crate) async fn signup(address: &ServerAddress, username: &str, password: &str) -> String {
    let http = reqwest::Client::new();
    let response = http
        .post(address.join("/api/v1/auth/signup"))
        .header("Origin", address.origin())
        .json(&serde_json::json!({"username": username, "password": password}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201, "signup");
    response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with("ircord_session="))
        .map(|v| v.split(';').next().unwrap().to_string())
        .expect("a session")
}

pub(crate) struct Person {
    pub(crate) client: Client,
    pub(crate) engine: Engine,
    _dir: tempfile::TempDir,
    _updates: futures::channel::mpsc::UnboundedReceiver<ircord_client::events::Update>,
}

pub(crate) fn person(
    rt: &std::sync::Arc<tokio::runtime::Runtime>,
    address: &ServerAddress,
    name: &str,
) -> Person {
    person_with(rt, address, name, &ircord_client::client::random_id())
}

/// A new account `name` with `password`, its first device set up.
fn person_with(
    rt: &std::sync::Arc<tokio::runtime::Runtime>,
    address: &ServerAddress,
    name: &str,
    password: &str,
) -> Person {
    let cookie = rt.block_on(signup(address, name, password));
    let api = Api::new(address.clone());
    api.set_cookie(Some(cookie));
    let person = start(rt, api, name);
    wait_until(&person.client, WAIT, "the device set up", |w| {
        w.e2ee.device.ready()
    });
    person
}

/// A signed-in session with its own device store.
fn start(rt: &std::sync::Arc<tokio::runtime::Runtime>, api: Api, name: &str) -> Person {
    let (client, updates) = Client::start(rt.clone(), api);
    wait_live(&client);
    wait_until(&client, WAIT, "the home network to carry encryption", |w| {
        w.capabilities.encryption.is_some() && w.networks.iter().any(|n| n.features.encryption)
    });
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::start(
        client.handle().clone(),
        rt.handle().clone(),
        dir.path().to_path_buf(),
        VaultKey::random(),
        format!("live test {name}"),
        texts(),
    );
    Person {
        client,
        engine,
        _dir: dir,
        _updates: updates,
    }
}

pub(crate) fn home(w: &Workspace) -> String {
    w.networks
        .iter()
        .find(|n| n.features.encryption)
        .map(|n| n.id.clone())
        .unwrap()
}

pub(crate) fn direct_with(w: &Workspace, nick: &str) -> Option<String> {
    w.conversations
        .iter()
        .find(|c| c.kind == c::ConversationKind::Direct && c.name.eq_ignore_ascii_case(nick))
        .map(|c| c.id.clone())
}

pub(crate) fn has_text(w: &Workspace, conversation: &str, text: &str) -> bool {
    w.timelines
        .get(conversation)
        .is_some_and(|t| t.entries.iter().any(|e| e.message.text == text))
}

#[test]
fn two_accounts_chat_encrypted_through_the_backend() {
    let Some((server, _)) = environment() else {
        return;
    };
    if std::env::var_os("IRCORD_IT_E2EE").is_none() {
        eprintln!("skipped: the backend runs without encryption");
        return;
    }
    let rt = ircord_client::client::runtime().unwrap();
    let address = ServerAddress::parse(&server).unwrap();
    wait_for_backend(&rt, &address);
    let (a, b) = (unique("ea"), unique("eb"));
    let alice = person(&rt, &address, &a);
    let bob = person(&rt, &address, &b);

    // An ordinary direct conversation first, so both sides have it.
    let network = home(&alice.client.read());
    let done = rt
        .block_on(execute(
            &alice.client,
            Plan::Direct {
                network,
                member: None,
                nickname: Some(b.clone()),
                text: None,
            },
        ))
        .unwrap()
        .expect("open the direct conversation");
    let at_alice = done.open.expect("a conversation");
    alice.client.open(&at_alice);
    alice.client.send(&at_alice, "hello in the clear");
    wait_until(&bob.client, WAIT, "bob's side of the conversation", |w| {
        direct_with(w, &a).is_some()
    });
    let at_bob = direct_with(&bob.client.read(), &a).unwrap();
    bob.client.open(&at_bob);
    // Bob has not spoken yet: the network is asked who he is.
    alice.engine.check_peer(&at_alice);
    wait_until(&alice.client, WAIT, "bob's account known and set up", |w| {
        ircord_client::e2ee::engine::peer_of(w, &at_alice).is_ok()
            && ircord_client::e2ee::engine::blocked(w, &at_alice).is_none()
    });

    alice.engine.start_chat(&at_alice);
    wait_until(&alice.client, WAIT, "alice's side on", |w| {
        w.e2ee.is_on(&at_alice) || w.e2ee.errors.contains_key(&at_alice)
    });
    assert_eq!(alice.client.read().e2ee.errors.get(&at_alice), None);
    wait_until(&bob.client, WAIT, "bob's side on", |w| {
        w.e2ee.is_on(&at_bob)
    });

    alice.engine.send(&at_alice, "only for bob", None);
    wait_until(&bob.client, WAIT, "bob reads it", |w| {
        has_text(w, &at_bob, "only for bob")
    });
    bob.engine.send(&at_bob, "only for alice", None);
    wait_until(&alice.client, WAIT, "alice reads it", |w| {
        has_text(w, &at_alice, "only for alice")
    });

    // What the server keeps is the placeholder and ciphertext.
    let page = rt
        .block_on(bob.client.api().messages(&at_bob, None, 50))
        .unwrap();
    let stored: Vec<_> = page
        .items
        .iter()
        .filter(|m| m.encrypted.is_some())
        .collect();
    assert!(stored.len() >= 3, "control, two messages: {}", stored.len());
    assert!(stored.iter().all(|m| m.text == PLACEHOLDER));
    assert!(!format!("{:?}", page.items).contains("only for"));

    // The backend refuses plaintext into it.
    let plain = c::MessageInputBody {
        client_id: ircord_client::client::random_id(),
        text: "sneaking past".into(),
        ..Default::default()
    };
    let refused = rt.block_on(alice.client.api().send_message(&at_alice, &plain));
    assert!(
        matches!(
            refused,
            Err(ircord_client::api::ApiError::Http { status: 409, .. })
        ),
        "{refused:?}"
    );

    alice.engine.turn_off(&at_alice);
    wait_until(&bob.client, WAIT, "bob sees it off", |w| {
        !w.e2ee.is_on(&at_bob)
    });
    let state = rt
        .block_on(alice.client.api().e2ee_conversation(&at_alice))
        .unwrap();
    assert!(!state.encrypted);

    // On again, from either side, and off from the other: each time a new
    // group that both sides and the server agree on.
    bob.engine.check_peer(&at_bob);
    wait_until(&bob.client, WAIT, "alice's account known to bob", |w| {
        ircord_client::e2ee::engine::peer_of(w, &at_bob).is_ok()
            && ircord_client::e2ee::engine::blocked(w, &at_bob).is_none()
    });
    let sides = [(&alice, &at_alice), (&bob, &at_bob)];
    let encrypted = |p: &Person, c: &str| {
        rt.block_on(p.client.api().e2ee_conversation(c))
            .unwrap()
            .encrypted
    };
    for (round, (starter, ender)) in [(0, 1), (1, 0), (1, 1), (0, 0)].into_iter().enumerate() {
        let (who, at) = sides[starter];
        who.engine.start_chat(at);
        wait_until(&who.client, WAIT, "the starter's side on", |w| {
            w.e2ee.is_on(at) || w.e2ee.errors.contains_key(at)
        });
        assert_eq!(who.client.read().e2ee.errors.get(at), None, "round {round}");
        for (p, c) in sides {
            wait_until(&p.client, WAIT, "both sides on", |w| w.e2ee.is_on(c));
        }
        let text = format!("round {round}");
        sides[1 - starter]
            .0
            .engine
            .send(sides[1 - starter].1, &text, None);
        wait_until(&who.client, WAIT, "the starter reads it", |w| {
            has_text(w, at, &text)
        });
        // Polled outside the workspace's lock: the call may need it.
        let deadline = std::time::Instant::now() + WAIT;
        while !sides.iter().all(|(p, c)| encrypted(p, c)) {
            assert!(
                std::time::Instant::now() < deadline,
                "round {round}: the server to refuse plaintext from both"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let (who, at) = sides[ender];
        who.engine.turn_off(at);
        for (p, c) in sides {
            wait_until(&p.client, WAIT, "both sides off", |w| !w.e2ee.is_on(c));
        }
        assert_eq!(who.client.read().e2ee.errors.get(at), None, "round {round}");
        for (p, c) in sides {
            assert!(!encrypted(p, c), "round {round}: still bound");
        }
    }
}

/// Open (or find) the direct conversation with `nick` from `p`'s side,
/// saying something in the clear so the other side has it too.
fn direct(rt: &tokio::runtime::Runtime, p: &Person, nick: &str) -> String {
    let network = home(&p.client.read());
    let done = rt
        .block_on(execute(
            &p.client,
            Plan::Direct {
                network,
                member: None,
                nickname: Some(nick.to_string()),
                text: None,
            },
        ))
        .unwrap()
        .expect("open the direct conversation");
    let id = done.open.expect("a conversation");
    p.client.open(&id);
    p.client.send(&id, "hello in the clear");
    id
}

/// Wait until `p` has a direct conversation with `nick`, and open it.
fn direct_from(p: &Person, nick: &str) -> String {
    wait_until(&p.client, WAIT, "the other side of the conversation", |w| {
        direct_with(w, nick).is_some()
    });
    let id = direct_with(&p.client.read(), nick).unwrap();
    p.client.open(&id);
    id
}

/// Start an encrypted chat in `p`'s conversation `at` once the peer is known.
fn start_encrypted(p: &Person, at: &str) {
    p.engine.check_peer(at);
    wait_until(&p.client, WAIT, "the peer's account and keys known", |w| {
        ircord_client::e2ee::engine::peer_of(w, at).is_ok()
            && ircord_client::e2ee::engine::blocked(w, at).is_none()
    });
    p.engine.start_chat(at);
    wait_until(&p.client, WAIT, "the starter's side on", |w| {
        w.e2ee.is_on(at) || w.e2ee.errors.contains_key(at)
    });
    assert_eq!(p.client.read().e2ee.errors.get(at), None);
}

/// The group's conversation at `p`, once it is there, opened.
fn group_at(p: &Person) -> String {
    wait_until(&p.client, WAIT, "the group", |w| !w.e2ee.groups.is_empty());
    let id = p.client.read().e2ee.groups.keys().next().unwrap().clone();
    p.client.open(&id);
    id
}

/// Two IRCord servers on one IRC network, two people on each, and a plain
/// IRC user: encrypted direct messages across the servers, started from
/// either side; an encrypted group created on server A with members on B,
/// where every member reads every message, the plain user reads nothing and
/// what it writes is marked; a member removed reads nothing sent after; and
/// neither server keeps any plaintext.
#[test]
fn two_servers_one_network_direct_chats_and_a_group() {
    let Some((server, _)) = environment() else {
        return;
    };
    let (Ok(server_b), Some(_)) = (
        std::env::var("IRCORD_IT_SERVER_B"),
        std::env::var_os("IRCORD_IT_E2EE"),
    ) else {
        eprintln!("skipped: needs two backends with encryption (IRCORD_IT_E2EE=1)");
        return;
    };
    let rt = ircord_client::client::runtime().unwrap();
    let a = ServerAddress::parse(&server).unwrap();
    let b = ServerAddress::parse(&server_b).unwrap();
    wait_for_backend(&rt, &a);
    wait_for_backend(&rt, &b);
    let names: Vec<String> = ["ga", "gb", "gc", "gd"].iter().map(|p| unique(p)).collect();
    let alice = person(&rt, &a, &names[0]);
    let bob = person(&rt, &a, &names[1]);
    let carol = person(&rt, &b, &names[2]);
    let dave = person(&rt, &b, &names[3]);
    let (na, nb, nc, nd) = (&names[0], &names[1], &names[2], &names[3]);

    // Across the servers, from A: alice and carol.
    let at_alice = direct(&rt, &alice, nc);
    let at_carol = direct_from(&carol, na);
    start_encrypted(&alice, &at_alice);
    wait_until(&carol.client, WAIT, "carol's side on", |w| {
        w.e2ee.is_on(&at_carol)
    });
    alice.engine.send(&at_alice, "across to B", None);
    wait_until(&carol.client, WAIT, "carol reads it", |w| {
        has_text(w, &at_carol, "across to B")
    });
    carol.engine.send(&at_carol, "back to A", None);
    wait_until(&alice.client, WAIT, "alice reads it", |w| {
        has_text(w, &at_alice, "back to A")
    });
    // Carried over IRC: no group log on either server.
    let chats = rt.block_on(alice.client.api().e2ee_chats()).unwrap();
    assert!(
        chats
            .iter()
            .any(|c| c.kind == c::E2EEChatKind::Direct && c.state == c::E2EEChatState::Joined),
        "{chats:?}"
    );

    // And from B: dave starts one with bob.
    let at_dave = direct(&rt, &dave, nb);
    let at_bob = direct_from(&bob, nd);
    start_encrypted(&dave, &at_dave);
    wait_until(&bob.client, WAIT, "bob's side on", |w| {
        w.e2ee.is_on(&at_bob)
    });
    bob.engine.send(&at_bob, "bob on A", None);
    wait_until(&dave.client, WAIT, "dave reads it", |w| {
        has_text(w, &at_dave, "bob on A")
    });

    // A group made on A, with people on both servers.
    alice
        .engine
        .create_group("Two servers", vec![nb.clone(), nc.clone(), nd.clone()]);
    let g_alice = group_at(&alice);
    let chat = alice.client.read().e2ee.groups[&g_alice].chat.clone();
    for p in [&bob, &carol, &dave] {
        wait_until(&p.client, WAIT, "the invitation", |w| {
            w.e2ee
                .invitations
                .iter()
                .any(|i| i.title == "Two servers" && i.people == 4)
        });
        p.engine.accept_invitation(&chat);
    }
    let g_bob = group_at(&bob);
    let g_carol = group_at(&carol);
    let g_dave = group_at(&dave);

    // A plain IRC user, let in by the group's creator.
    let channel = format!(
        "#{}",
        alice
            .client
            .read()
            .conversation(&g_alice)
            .unwrap()
            .name
            .trim_start_matches('#')
    );
    assert!(
        ircord_client::store::e2ee::is_group_channel(&channel),
        "{channel}"
    );
    assert!(
        ircord_client::store::e2ee::guarded(&alice.client.read(), &g_alice),
        "a group's channel never gets plaintext from here"
    );
    // Nor does the backend take any from its own users.
    let plain = c::MessageInputBody {
        client_id: ircord_client::client::random_id(),
        text: "sneaking past".into(),
        ..Default::default()
    };
    let refused = rt.block_on(alice.client.api().send_message(&g_alice, &plain));
    assert!(
        matches!(
            refused,
            Err(ircord_client::api::ApiError::Http { status: 409, .. })
        ),
        "{refused:?}"
    );
    let (irc, _) = environment().unwrap();
    let plain_nick = unique("plain");
    let mut plain = rt.block_on(async {
        let host = crate::support::irc_host_for_test(&irc);
        let stream = tokio::net::TcpStream::connect(&host).await.unwrap();
        let (read, mut write) = stream.into_split();
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        write
            .write_all(
                format!("CAP REQ :message-tags\r\nCAP END\r\nNICK {plain_nick}\r\nUSER {plain_nick} 0 * :{plain_nick}\r\n")
                    .as_bytes(),
            )
            .await
            .unwrap();
        let mut lines = tokio::io::BufReader::new(read).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if line.starts_with("PING") {
                let pong = line.replacen("PING", "PONG", 1) + "\r\n";
                write.write_all(pong.as_bytes()).await.unwrap();
            }
            if line.split(' ').nth(1) == Some("001") {
                break;
            }
        }
        (lines, write)
    });
    // Invite until the invitation arrives: the backend may not hold the
    // channel's operator rights yet when the first one goes out, and the
    // cases run side by side.
    let network = home(&alice.client.read());
    let deadline = std::time::Instant::now() + WAIT;
    loop {
        assert!(
            std::time::Instant::now() < deadline,
            "the plain user was never invited"
        );
        rt.block_on(execute(
            &alice.client,
            Plan::Raw {
                network: network.clone(),
                line: format!("INVITE {plain_nick} {channel}"),
                then: None,
            },
        ))
        .unwrap()
        .unwrap();
        let invited = rt.block_on(async {
            let until = tokio::time::Instant::now() + Duration::from_secs(3);
            while let Ok(Ok(Some(line))) = tokio::time::timeout_at(until, plain.0.next_line()).await
            {
                // `@tags :inviter INVITE nick #channel`
                if line.contains(" INVITE ") {
                    return true;
                }
            }
            false
        });
        if invited {
            break;
        }
    }
    rt.block_on(async {
        use tokio::io::AsyncWriteExt;
        plain
            .1
            .write_all(format!("JOIN {channel}\r\n").as_bytes())
            .await
            .unwrap();
    });

    alice.engine.send(&g_alice, "hello both servers", None);
    for (p, g) in [(&bob, &g_bob), (&carol, &g_carol), (&dave, &g_dave)] {
        wait_until(&p.client, WAIT, "the group message", |w| {
            has_text(w, g, "hello both servers")
        });
    }
    dave.engine.send(&g_dave, "dave on B", None);
    for (p, g) in [(&alice, &g_alice), (&bob, &g_bob), (&carol, &g_carol)] {
        wait_until(&p.client, WAIT, "dave's message", |w| {
            has_text(w, g, "dave on B")
        });
    }

    // The plain user read placeholders only; what it says is marked.
    let seen = rt.block_on(async {
        use tokio::io::AsyncWriteExt;
        plain
            .1
            .write_all(format!("PRIVMSG {channel} :plain words\r\n").as_bytes())
            .await
            .unwrap();
        let mut seen = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        while let Ok(Ok(Some(line))) = tokio::time::timeout_at(deadline, plain.0.next_line()).await
        {
            seen.push(line);
        }
        seen
    });
    let all = seen.join("\n");
    assert!(
        !all.contains("hello both servers") && !all.contains("dave on B"),
        "{all}"
    );
    assert!(
        all.contains("JOIN"),
        "the plain user is in the channel: {all}"
    );
    wait_until(&bob.client, WAIT, "the plain line marked", |w| {
        w.e2ee.conversation(&g_bob).is_some_and(|c| c.unencrypted)
            && has_text(w, &g_bob, "plain words")
    });

    // Dave (on B) is removed: he reads nothing sent after.
    alice.engine.remove_person(&g_alice, nd);
    wait_until(&dave.client, WAIT, "dave out of the group", |w| {
        w.e2ee.groups.is_empty()
    });
    alice.engine.send(&g_alice, "without dave", None);
    for (p, g) in [(&bob, &g_bob), (&carol, &g_carol)] {
        wait_until(&p.client, WAIT, "the message after", |w| {
            has_text(w, g, "without dave")
        });
    }
    std::thread::sleep(Duration::from_secs(2));
    assert!(!has_text(&dave.client.read(), &g_dave, "without dave"));

    // Neither server keeps any of it in the clear.
    for (p, convs) in [
        (&alice, vec![&at_alice, &g_alice]),
        (&bob, vec![&at_bob, &g_bob]),
        (&carol, vec![&at_carol, &g_carol]),
        (&dave, vec![&at_dave]),
    ] {
        for conv in convs {
            let page = rt
                .block_on(p.client.api().messages(conv, None, 100))
                .unwrap();
            let dump = format!("{:?}", page.items);
            for secret in [
                "across to B",
                "back to A",
                "bob on A",
                "hello both servers",
                "dave on B",
                "without dave",
            ] {
                assert!(!dump.contains(secret), "{secret} stored in the clear");
            }
        }
    }
}

/// A second device of `phone`'s account (`name`, `password`): it signs in,
/// waits, and `phone` approves it by its code.
fn second_device(
    rt: &std::sync::Arc<tokio::runtime::Runtime>,
    address: &ServerAddress,
    phone: &Person,
    name: &str,
    password: &str,
) -> Person {
    let api = Api::new(address.clone());
    rt.block_on(api.login(name, password)).expect("sign in");
    let laptop = start(rt, api, name);
    wait_until(&laptop.client, WAIT, "the new device to wait", |w| {
        matches!(w.e2ee.device, DeviceState::Waiting { .. })
    });
    let code = match &laptop.client.read().e2ee.device {
        DeviceState::Waiting { code, .. } => code.clone(),
        _ => unreachable!(),
    };
    let counter = || {
        rt.block_on(phone.client.api().e2ee_directory())
            .ok()
            .and_then(|d| d.device_list)
            .map(|l| l.counter)
    };
    let before = counter();
    let deadline = std::time::Instant::now() + WAIT;
    while phone.client.read().e2ee.waiting_approvals == 0 {
        assert!(std::time::Instant::now() < deadline, "no approval request");
        phone.engine.poke();
        std::thread::sleep(Duration::from_millis(200));
    }
    phone.engine.approve(&code);
    wait_until(&phone.client, WAIT, "the approval", |w| {
        w.e2ee.approving == Approving::Done
    });
    let deadline = std::time::Instant::now() + WAIT;
    while !laptop.client.read().e2ee.device.ready() {
        assert!(
            std::time::Instant::now() < deadline,
            "the new device approved"
        );
        laptop.engine.poke();
        std::thread::sleep(Duration::from_millis(200));
    }
    // Only devices the account's signed list names are added to a chat.
    let deadline = std::time::Instant::now() + WAIT;
    while counter() <= before {
        assert!(
            std::time::Instant::now() < deadline,
            "the device list names the new device"
        );
        phone.engine.poke();
        std::thread::sleep(Duration::from_millis(200));
    }
    laptop
}

/// One account on two devices on server A, a second account on A and a
/// peer on server B: a direct chat across the servers and a group, both
/// started on the first device, reach the second one, which reads and sends
/// in both (the backend hands a chat's Welcome to the starter's own devices).
#[test]
fn chats_started_over_irc_reach_the_accounts_other_devices() {
    let Some((server, _)) = environment() else {
        return;
    };
    let (Ok(server_b), Some(_)) = (
        std::env::var("IRCORD_IT_SERVER_B"),
        std::env::var_os("IRCORD_IT_E2EE"),
    ) else {
        eprintln!("skipped: needs two backends with encryption (IRCORD_IT_E2EE=1)");
        return;
    };
    let rt = ircord_client::client::runtime().unwrap();
    let a = ServerAddress::parse(&server).unwrap();
    let b = ServerAddress::parse(&server_b).unwrap();
    wait_for_backend(&rt, &a);
    wait_for_backend(&rt, &b);
    let names: Vec<String> = ["oa", "ob", "oc"].iter().map(|p| unique(p)).collect();
    let (na, nb, nc) = (&names[0], &names[1], &names[2]);
    let password = ircord_client::client::random_id();
    let phone = person_with(&rt, &a, na, &password);
    let laptop = second_device(&rt, &a, &phone, na, &password);
    let bob = person(&rt, &a, nb);
    let carol = person(&rt, &b, nc);

    // A direct chat across the servers, started on the phone.
    let at_phone = direct(&rt, &phone, nc);
    let at_carol = direct_from(&carol, na);
    start_encrypted(&phone, &at_phone);
    wait_until(&carol.client, WAIT, "carol's side on", |w| {
        w.e2ee.is_on(&at_carol)
    });
    let at_laptop = direct_from(&laptop, nc);
    assert_eq!(at_laptop, at_phone);
    phone.engine.send(&at_phone, "from the phone", None);
    wait_until(&carol.client, WAIT, "carol reads the phone", |w| {
        has_text(w, &at_carol, "from the phone")
    });
    let deadline = std::time::Instant::now() + WAIT;
    while !has_text(&laptop.client.read(), &at_laptop, "from the phone") {
        assert!(
            std::time::Instant::now() < deadline,
            "the laptop never read the phone's message"
        );
        laptop.engine.poke();
        std::thread::sleep(Duration::from_millis(200));
    }
    carol.engine.send(&at_carol, "to both devices", None);
    for p in [&phone, &laptop] {
        wait_until(&p.client, WAIT, "alice reads carol", |w| {
            has_text(w, &at_phone, "to both devices")
        });
    }
    wait_until(&laptop.client, WAIT, "the laptop's side on", |w| {
        w.e2ee.is_on(&at_laptop)
    });
    laptop.engine.send(&at_laptop, "from the laptop", None);
    wait_until(&carol.client, WAIT, "carol reads the laptop", |w| {
        has_text(w, &at_carol, "from the laptop")
    });
    wait_until(&phone.client, WAIT, "the phone reads the laptop", |w| {
        has_text(w, &at_phone, "from the laptop")
    });

    // A group started on the phone, with bob on A and carol on B.
    phone
        .engine
        .create_group("Two devices", vec![nb.clone(), nc.clone()]);
    let g_phone = group_at(&phone);
    let chat = phone.client.read().e2ee.groups[&g_phone].chat.clone();
    for p in [&bob, &carol] {
        wait_until(&p.client, WAIT, "the invitation", |w| {
            w.e2ee
                .invitations
                .iter()
                .any(|i| i.title == "Two devices" && i.people == 3)
        });
        p.engine.accept_invitation(&chat);
    }
    let deadline = std::time::Instant::now() + WAIT;
    while laptop.client.read().e2ee.groups.is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "the group never reached the laptop"
        );
        laptop.engine.poke();
        std::thread::sleep(Duration::from_millis(200));
    }
    let g_laptop = group_at(&laptop);
    assert_eq!(g_laptop, g_phone);
    {
        let w = laptop.client.read();
        assert!(w.e2ee.invitations.is_empty(), "no invitation to itself");
        let g = &w.e2ee.groups[&g_laptop];
        assert_eq!(g.title, "Two devices");
        let alice = g.members.iter().find(|m| m.you).unwrap();
        assert_eq!(alice.devices.len(), 2, "both of alice's devices");
    }
    let g_bob = group_at(&bob);
    let g_carol = group_at(&carol);
    phone.engine.send(&g_phone, "group from the phone", None);
    for (p, g) in [(&laptop, &g_laptop), (&bob, &g_bob), (&carol, &g_carol)] {
        wait_until(&p.client, WAIT, "the phone's group message", |w| {
            has_text(w, g, "group from the phone")
        });
    }
    laptop.engine.send(&g_laptop, "group from the laptop", None);
    for (p, g) in [(&phone, &g_phone), (&bob, &g_bob), (&carol, &g_carol)] {
        wait_until(&p.client, WAIT, "the laptop's group message", |w| {
            has_text(w, g, "group from the laptop")
        });
    }

    // Neither server keeps any of it in the clear.
    for (p, convs) in [
        (&phone, vec![&at_phone, &g_phone]),
        (&bob, vec![&g_bob]),
        (&carol, vec![&at_carol, &g_carol]),
    ] {
        for conv in convs {
            let page = rt
                .block_on(p.client.api().messages(conv, None, 100))
                .unwrap();
            let dump = format!("{:?}", page.items);
            for secret in [
                "from the phone",
                "to both devices",
                "from the laptop",
                "group from the phone",
                "group from the laptop",
            ] {
                assert!(!dump.contains(secret), "{secret} stored in the clear");
            }
        }
    }
}

/// A group started with someone who has keys and someone who has none yet:
/// the creator's own client lists it among the home network's channels as
/// soon as the invitations are out, names it as the group it started, and
/// still lists it after signing in again.
#[test]
fn a_new_group_with_invitees_is_listed_at_its_creator() {
    let Some((server, _)) = environment() else {
        return;
    };
    if std::env::var_os("IRCORD_IT_E2EE").is_none() {
        eprintln!("skipped: needs a backend with encryption (IRCORD_IT_E2EE=1)");
        return;
    }
    let rt = ircord_client::client::runtime().unwrap();
    let a = ServerAddress::parse(&server).unwrap();
    wait_for_backend(&rt, &a);
    let (na, nb, nw) = (unique("ta"), unique("tb"), unique("tw"));
    let alice = person(&rt, &a, &na);
    let _bob = person(&rt, &a, &nb);
    // An account without encryption keys: invited, not added.
    rt.block_on(signup(&a, &nw, &ircord_client::client::random_id()));

    use ircord_client::e2ee::vault::Invitee;
    use ircord_client::store::sidebar_order::{Section, section_of};
    alice.engine.create_group_inviting(
        "With invitees",
        [&nb, &nw]
            .into_iter()
            .map(|n| Invitee {
                account: n.clone(),
                nick: n.clone(),
            })
            .collect(),
    );
    let listed = |w: &Workspace, id: &str| {
        w.conversation(id)
            .is_some_and(|c| c.network_id == home(w) && section_of(c) == Section::Channels)
    };
    wait_until(&alice.client, WAIT, "the group among the channels", |w| {
        w.e2ee
            .created
            .as_deref()
            .is_some_and(|id| w.e2ee.groups.contains_key(id) && listed(w, id))
    });
    let group = alice.client.read().e2ee.created.clone().unwrap();
    assert_eq!(
        alice.client.read().e2ee.groups[&group].pending,
        [nw.as_str()]
    );

    // Signed in again, from what the server keeps.
    let (again, _updates) = Client::start(rt.clone(), alice.client.api().clone());
    wait_live(&again);
    wait_until(&again, WAIT, "the group after signing in again", |w| {
        listed(w, &group)
    });
}

/// The origin the backend allows for passkeys in this environment, for the
/// relying party `rp`.
fn passkey_origin(address: &ServerAddress, rp: &str) -> String {
    format!("http://{rp}:{}", address.url().port().unwrap_or(8080))
}

/// A passkey registered with a software authenticator: WebAuthn's "none"
/// attestation of a fresh P-256 key, from the origin the backend allows for
/// passkeys in this environment. The key signs assertions
/// ([`assert_handoff`]).
async fn register_passkey(
    address: &ServerAddress,
    cookie: &str,
    password: &str,
    name: &str,
) -> (String, Vec<u8>, p256::ecdsa::SigningKey) {
    use base64::Engine as _;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use sha2::{Digest, Sha256};
    let http = reqwest::Client::new();
    let options: serde_json::Value = http
        .post(address.join("/api/v1/auth/passkeys/registration/options"))
        .header("Origin", address.origin())
        .header("Cookie", cookie)
        .json(&serde_json::json!({"password": password}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ceremony = options["ceremony"]
        .as_str()
        .expect("a ceremony")
        .to_string();
    let creation = options["options"]
        .get("publicKey")
        .unwrap_or(&options["options"]);
    let challenge = creation["challenge"].as_str().expect("a challenge");
    let rp = creation["rp"]["id"].as_str().unwrap_or("localhost");
    let origin = passkey_origin(address, rp);
    let client_data = serde_json::json!({
        "type": "webauthn.create", "challenge": challenge, "origin": origin, "crossOrigin": false,
    })
    .to_string();
    let credential: Vec<u8> = (0..16).map(|_| rand::random::<u8>()).collect();
    let key = std::iter::repeat_with(rand::random::<[u8; 32]>)
        .find_map(|seed| p256::ecdsa::SigningKey::from_bytes(&seed.into()).ok())
        .unwrap();
    let point = key.verifying_key().to_encoded_point(false);
    let (x, y) = (point.x().unwrap().to_vec(), point.y().unwrap().to_vec());
    let mut cose = vec![0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20];
    cose.extend_from_slice(&x);
    cose.extend_from_slice(&[0x22, 0x58, 0x20]);
    cose.extend_from_slice(&y);
    let mut auth_data = Sha256::digest(rp.as_bytes()).to_vec();
    // User present, user verified, attested credential data.
    auth_data.push(0x45);
    auth_data.extend_from_slice(&[0; 4]);
    auth_data.extend_from_slice(&[0; 16]);
    auth_data.extend_from_slice(&(credential.len() as u16).to_be_bytes());
    auth_data.extend_from_slice(&credential);
    auth_data.extend_from_slice(&cose);
    let mut attestation = vec![0xa3, 0x63];
    attestation.extend_from_slice(b"fmt");
    attestation.push(0x64);
    attestation.extend_from_slice(b"none");
    attestation.push(0x67);
    attestation.extend_from_slice(b"attStmt");
    attestation.extend_from_slice(&[0xa0, 0x68]);
    attestation.extend_from_slice(b"authData");
    attestation.extend_from_slice(&[0x59]);
    attestation.extend_from_slice(&(auth_data.len() as u16).to_be_bytes());
    attestation.extend_from_slice(&auth_data);
    let id = URL_SAFE_NO_PAD.encode(&credential);
    let body = serde_json::json!({
        "ceremony": ceremony,
        "name": name,
        "credential": {
            "id": id, "rawId": id, "type": "public-key", "authenticatorAttachment": "platform",
            "response": {
                "clientDataJSON": URL_SAFE_NO_PAD.encode(client_data.as_bytes()),
                "attestationObject": URL_SAFE_NO_PAD.encode(&attestation),
                "transports": ["internal"],
            },
            "clientExtensionResults": {"credProps": {"rk": true}},
        },
    });
    let response = http
        .post(address.join("/api/v1/auth/passkeys"))
        .header("Origin", address.origin())
        .header("Cookie", cookie)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let added: serde_json::Value = response.json().await.unwrap();
    assert_eq!(status, 201, "add the passkey: {added}");
    (added["id"].as_str().unwrap().to_string(), credential, key)
}

/// What the browser page does to take a hand-off's secret (the web
/// client's `docs/desktop-sign-in.md`): signed in to the account, ask the
/// server for the hand-off's challenge, answer it with an assertion of the
/// hand-off's passkey (user present and verified), and take the secret the
/// server releases for it, once.
async fn assert_handoff(
    address: &ServerAddress,
    cookie: &str,
    handoff: &str,
    credential: &[u8],
    key: &p256::ecdsa::SigningKey,
) -> Vec<u8> {
    use base64::Engine as _;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use p256::ecdsa::signature::Signer as _;
    use sha2::{Digest, Sha256};
    let http = reqwest::Client::new();
    let base = format!("/api/v1/e2ee/passkey-handoffs/{handoff}");
    let response = http
        .post(address.join(&format!("{base}/challenge")))
        .header("Origin", address.origin())
        .header("Cookie", cookie)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let options: serde_json::Value = response.json().await.unwrap();
    assert_eq!(status, 200, "the hand-off's challenge: {options}");
    let ceremony = options["ceremony"].as_str().expect("a ceremony");
    let request = options["options"]
        .get("publicKey")
        .unwrap_or(&options["options"]);
    let id = URL_SAFE_NO_PAD.encode(credential);
    assert_eq!(
        request["allowCredentials"][0]["id"].as_str(),
        Some(id.as_str()),
        "only the hand-off's passkey: {request}"
    );
    let challenge = request["challenge"].as_str().expect("a challenge");
    let rp = request["rpId"].as_str().unwrap_or("localhost");
    let client_data = serde_json::json!({
        "type": "webauthn.get", "challenge": challenge,
        "origin": passkey_origin(address, rp), "crossOrigin": false,
    })
    .to_string();
    let mut auth_data = Sha256::digest(rp.as_bytes()).to_vec();
    // User present and verified.
    auth_data.push(0x05);
    auth_data.extend_from_slice(&1u32.to_be_bytes());
    let mut signed = auth_data.clone();
    signed.extend_from_slice(&Sha256::digest(client_data.as_bytes()));
    let signature: p256::ecdsa::Signature = key.sign(&signed);
    let body = serde_json::json!({
        "ceremony": ceremony,
        "credential": {
            "id": id, "rawId": id, "type": "public-key", "authenticatorAttachment": "platform",
            "response": {
                "clientDataJSON": URL_SAFE_NO_PAD.encode(client_data.as_bytes()),
                "authenticatorData": URL_SAFE_NO_PAD.encode(&auth_data),
                "signature": URL_SAFE_NO_PAD.encode(signature.to_der().as_bytes()),
            },
            "clientExtensionResults": {},
        },
    });
    let response = http
        .post(address.join(&format!("{base}/take")))
        .header("Origin", address.origin())
        .header("Cookie", cookie)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let taken: serde_json::Value = response.json().await.unwrap();
    assert_eq!(status, 200, "take the hand-off's secret: {taken}");
    ircord_client::api::e2ee::bytes(taken["secret"].as_str().expect("a secret")).unwrap()
}

/// Alice on server A has an encrypted direct chat with carol on server B
/// (carried over IRC), turns a passkey on (a wrap sealed from her phone's
/// stored state, as the web client seals it), and her phone stops. A new
/// device of hers joins with the passkey alone: it certifies itself, signs a
/// device list that adds it, takes the chat from the account record, carol's
/// client lets it in after the minute's wait, and it reads what carol sends.
#[test]
fn a_passkey_adds_a_device_while_no_other_device_runs() {
    let Some((server, _)) = environment() else {
        return;
    };
    let (Ok(server_b), Some(_)) = (
        std::env::var("IRCORD_IT_SERVER_B"),
        std::env::var_os("IRCORD_IT_E2EE"),
    ) else {
        eprintln!("skipped: needs two backends with encryption (IRCORD_IT_E2EE=1)");
        return;
    };
    use ircord_client::e2ee::core::{Device, HandoffKey, seal_handoff};
    use ircord_client::e2ee::vault::Vault;
    let rt = ircord_client::client::runtime().unwrap();
    let a = ServerAddress::parse(&server).unwrap();
    let b = ServerAddress::parse(&server_b).unwrap();
    wait_for_backend(&rt, &a);
    wait_for_backend(&rt, &b);
    let (na, nc) = (unique("pa"), unique("pc"));
    let password = ircord_client::client::random_id();
    let cookie = rt.block_on(signup(&a, &na, &password));
    let api = Api::new(a.clone());
    api.set_cookie(Some(cookie.clone()));
    let (client, updates) = Client::start(rt.clone(), api);
    wait_live(&client);
    wait_until(&client, WAIT, "the home network to carry encryption", |w| {
        w.capabilities.encryption.is_some() && w.networks.iter().any(|n| n.features.encryption)
    });
    let phone_dir = tempfile::tempdir().unwrap();
    let phone_key = VaultKey::random();
    let engine = Engine::start(
        client.handle().clone(),
        rt.handle().clone(),
        phone_dir.path().to_path_buf(),
        phone_key.clone(),
        "live test phone".into(),
        texts(),
    );
    let phone = Person {
        client,
        engine,
        _dir: tempfile::tempdir().unwrap(),
        _updates: updates,
    };
    wait_until(&phone.client, WAIT, "the phone set up", |w| {
        w.e2ee.device.ready()
    });
    let carol = person(&rt, &b, &nc);
    let at_alice = direct(&rt, &phone, &nc);
    let at_carol = direct_from(&carol, &na);
    start_encrypted(&phone, &at_alice);
    wait_until(&carol.client, WAIT, "carol's side on", |w| {
        w.e2ee.is_on(&at_carol)
    });
    carol.engine.send(&at_carol, "before the passkey", None);
    wait_until(&phone.client, WAIT, "the phone reads it", |w| {
        has_text(w, &at_alice, "before the passkey")
    });

    // The passkey, turned on: a wrap of the identity key under its secret.
    let (passkey, credential, _) =
        rt.block_on(register_passkey(&a, &cookie, &password, "Test key"));
    let prf: [u8; 32] = rand::random();
    let storage = Vault::device_storage_in(phone_dir.path(), phone_key.clone());
    let wrap = Device::open(storage)
        .unwrap()
        .seal_passkey_wrap(&credential, &prf)
        .unwrap();
    let generation = rt
        .block_on(phone.client.api().e2ee_directory())
        .unwrap()
        .identity
        .unwrap()
        .generation;
    let stored = rt.block_on(async {
        reqwest::Client::new()
            .put(a.join(&format!("/api/v1/e2ee/passkey-wraps/{passkey}")))
            .header("Origin", a.origin())
            .header("Cookie", &cookie)
            .json(&serde_json::json!({
                "generation": generation,
                "wrap": ircord_client::api::e2ee::encode(&wrap),
            }))
            .send()
            .await
            .unwrap()
            .status()
    });
    assert_eq!(stored, 204, "the wrap is stored");
    // The phone sees that a passkey can add devices and writes the record.
    let deadline = std::time::Instant::now() + WAIT;
    while rt.block_on(phone.client.api().e2ee_record()).is_err() {
        assert!(std::time::Instant::now() < deadline, "the account record");
        phone.engine.poke();
        std::thread::sleep(Duration::from_millis(300));
    }
    drop(phone);

    // The new device, signed in by password: nobody is there to approve it.
    let api = Api::new(a.clone());
    rt.block_on(api.login(&na, &password)).expect("sign in");
    let laptop = start(&rt, api, &na);
    wait_until(&laptop.client, WAIT, "the laptop to wait", |w| {
        matches!(w.e2ee.device, DeviceState::Waiting { .. })
            && w.e2ee.passkeys.as_ref().is_some_and(|p| p.len() == 1)
    });
    let key = HandoffKey::generate().unwrap();
    let sealed = seal_handoff(&key.public_key(), &credential, &prf).unwrap();
    laptop.engine.add_with_handoff(key.open(&sealed).unwrap());
    wait_until(
        &laptop.client,
        WAIT,
        "the laptop added with the passkey",
        |w| w.e2ee.device == DeviceState::Ready { approver: true } && w.e2ee.added_with_passkey,
    );
    let at_laptop = direct_from(&laptop, &nc);
    wait_until(&laptop.client, WAIT, "the record carried the chat", |w| {
        w.e2ee.is_on(&at_laptop)
    });

    // Carol's client lets it in after its minute's wait.
    let deadline = std::time::Instant::now() + 3 * WAIT;
    while laptop.client.read().e2ee.let_in.contains_key(&at_laptop) {
        assert!(
            std::time::Instant::now() < deadline,
            "carol lets the laptop in"
        );
        carol.engine.poke();
        laptop.engine.poke();
        std::thread::sleep(Duration::from_millis(500));
    }
    carol.engine.send(&at_carol, "after the passkey", None);
    wait_until(&laptop.client, WAIT, "the laptop reads it", |w| {
        has_text(w, &at_laptop, "after the passkey")
    });
    assert!(!has_text(
        &laptop.client.read(),
        &at_laptop,
        "before the passkey"
    ));
}

/// Alice's only encrypted device is this app, in an encrypted direct chat
/// with carol on server B. She turns a passkey on from the app: it asks its
/// server for a hand-off, the browser page (played here, with its own
/// session) takes the hand-off's secret with an assertion of that passkey
/// and seals the passkey's output with it, and the app seals and stores the
/// wrap and the account record. No browser is in the chats. Then her app
/// stops, and a new device of hers joins with that passkey alone and reads
/// what carol sends.
#[test]
fn a_passkey_turned_on_in_this_app_adds_a_device() {
    let Some((server, _)) = environment() else {
        return;
    };
    let (Ok(server_b), Some(_)) = (
        std::env::var("IRCORD_IT_SERVER_B"),
        std::env::var_os("IRCORD_IT_E2EE"),
    ) else {
        eprintln!("skipped: needs two backends with encryption (IRCORD_IT_E2EE=1)");
        return;
    };
    use base64::Engine as _;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use ircord_client::browser_sign_in::{BrowserTurnOn, ReturnPage};
    use ircord_client::e2ee::core::{HandoffKey, seal_handoff, seal_handoff_with_secret};
    use ircord_client::store::e2ee::TurningOn;
    let rt = ircord_client::client::runtime().unwrap();
    let a = ServerAddress::parse(&server).unwrap();
    let b = ServerAddress::parse(&server_b).unwrap();
    wait_for_backend(&rt, &a);
    wait_for_backend(&rt, &b);
    let (na, nc) = (unique("ta"), unique("tc"));
    let password = ircord_client::client::random_id();
    let cookie = rt.block_on(signup(&a, &na, &password));
    let api = Api::new(a.clone());
    api.set_cookie(Some(cookie.clone()));
    let app = start(&rt, api, &na);
    wait_until(&app.client, WAIT, "the app set up", |w| {
        w.e2ee.device == DeviceState::Ready { approver: true }
    });
    let carol = person(&rt, &b, &nc);
    let at_alice = direct(&rt, &app, &nc);
    let at_carol = direct_from(&carol, &na);
    start_encrypted(&app, &at_alice);
    wait_until(&carol.client, WAIT, "carol's side on", |w| {
        w.e2ee.is_on(&at_carol)
    });
    carol.engine.send(&at_carol, "before the passkey", None);
    wait_until(&app.client, WAIT, "the app reads it", |w| {
        has_text(w, &at_alice, "before the passkey")
    });

    let (passkey, credential, key) =
        rt.block_on(register_passkey(&a, &cookie, &password, "Test key"));
    let deadline = std::time::Instant::now() + WAIT;
    while !app
        .client
        .read()
        .e2ee
        .account_passkeys
        .as_ref()
        .is_some_and(|p| p.iter().any(|k| k.id == passkey))
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the app lists the passkey"
        );
        // As Settings asks while it shows the passkeys.
        app.engine.want_passkeys();
        std::thread::sleep(Duration::from_millis(300));
    }

    // The app opens the page with the hand-off; the browser, signed in on
    // its own, makes the prompt and comes back.
    let turn_on = rt
        .block_on(BrowserTurnOn::start(app.client.api(), &passkey))
        .expect("a hand-off");
    let page = url::Url::parse(turn_on.page()).unwrap();
    assert_eq!(page.path(), "/desktop/unlock");
    let query: std::collections::HashMap<_, _> = page.query_pairs().into_owned().collect();
    assert_eq!(query["passkey"], passkey);
    let done = ReturnPage {
        title: "Return to IRCord".into(),
        body: "You can close this tab.".into(),
    };
    let waiting = rt.spawn(async move { turn_on.finish(&done).await });
    let browser = Api::new(a.clone());
    rt.block_on(browser.login(&na, &password))
        .expect("the browser signs in");
    let browser_cookie = browser.cookie().expect("the browser's session");
    let secret = rt.block_on(assert_handoff(
        &a,
        &browser_cookie,
        &query["handoff"],
        &credential,
        &key,
    ));
    let prf: [u8; 32] = rand::random();
    let app_key: [u8; 32] = URL_SAFE_NO_PAD
        .decode(&query["unlock"])
        .unwrap()
        .try_into()
        .unwrap();
    let sealed = seal_handoff_with_secret(&app_key, &credential, &prf, &secret).unwrap();
    let port = &query["port"];
    let status = rt.block_on(async {
        reqwest::get(format!(
            "http://127.0.0.1:{port}/callback?unlock={}",
            URL_SAFE_NO_PAD.encode(sealed)
        ))
        .await
        .unwrap()
        .status()
    });
    assert_eq!(status, 200);
    let result = rt.block_on(waiting).unwrap().expect("the page's answer");
    app.engine.turn_on_passkey(result);
    wait_until(&app.client, WAIT, "the passkey turned on", |w| {
        w.e2ee.turning_on
            == TurningOn::Done {
                passkey: passkey.clone(),
            }
            && w.e2ee.passkeys.as_ref().is_some_and(|p| p.len() == 1)
    });
    let deadline = std::time::Instant::now() + WAIT;
    while rt.block_on(app.client.api().e2ee_record()).is_err() {
        assert!(std::time::Instant::now() < deadline, "the account record");
        app.engine.poke();
        std::thread::sleep(Duration::from_millis(300));
    }
    drop(app);

    // A new device, signed in by password: nobody is there to approve it.
    let api = Api::new(a.clone());
    rt.block_on(api.login(&na, &password)).expect("sign in");
    let laptop = start(&rt, api, &na);
    wait_until(&laptop.client, WAIT, "the laptop to wait", |w| {
        matches!(w.e2ee.device, DeviceState::Waiting { .. })
            && w.e2ee.passkeys.as_ref().is_some_and(|p| p.len() == 1)
    });
    let one_time = HandoffKey::generate().unwrap();
    let sealed = seal_handoff(&one_time.public_key(), &credential, &prf).unwrap();
    laptop
        .engine
        .add_with_handoff(one_time.open(&sealed).unwrap());
    wait_until(
        &laptop.client,
        WAIT,
        "the laptop added with the passkey",
        |w| w.e2ee.device == DeviceState::Ready { approver: true } && w.e2ee.added_with_passkey,
    );
    let at_laptop = direct_from(&laptop, &nc);
    wait_until(&laptop.client, WAIT, "the record carried the chat", |w| {
        w.e2ee.is_on(&at_laptop)
    });
    let deadline = std::time::Instant::now() + 3 * WAIT;
    while laptop.client.read().e2ee.let_in.contains_key(&at_laptop) {
        assert!(
            std::time::Instant::now() < deadline,
            "carol lets the laptop in"
        );
        carol.engine.poke();
        laptop.engine.poke();
        std::thread::sleep(Duration::from_millis(500));
    }
    carol.engine.send(&at_carol, "after the passkey", None);
    wait_until(&laptop.client, WAIT, "the laptop reads it", |w| {
        has_text(w, &at_laptop, "after the passkey")
    });
}
