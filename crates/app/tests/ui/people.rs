//! Tests for package P1 against the canned server: the member list (counts,
//! filter, status under names, bot marks, hiding it), the profile card
//! with its server lookup and "ask their client", the member menu
//! (mention, message, ignore), ignored people hidden from the timeline,
//! your status from your own menu, an empty direct conversation and the
//! people picker.

use std::time::Duration;

use gpui_kit::test::{TestEventExt, TestQueryExt, TestWindowExt};
use gpui_kit::{AppContext, Entity, MouseButton, ScrollDelta, TestAppContext, point, px, size};
use ircord_app::Screen;
use ircord_app::composer::ComposerView;
use ircord_app::timeline::rows::Row;
use ircord_client::contract::*;
use ircord_client::testing::{CannedServer, Reply};
use serde_json::{Value, json};

use crate::fixture::{Fixture, open_with, snapshot, wait};

const WAIT: Duration = crate::fixture::HANG_GUARD;

fn settings(ignore: &[&str]) -> Value {
    json!({"allDevicesDelay": 0, "autoAwayDelay": 0, "channelDefault": "all",
        "directDefault": "all", "lastDeviceDelay": 0, "levels": {}, "ignore": ignore,
        "quietHours": {"enabled": false, "start": "22:00", "end": "07:00", "timezone": "UTC"}})
}

/// The fixture's workspace; bob has a status and a known address, eve is
/// a bot on a phone.
fn workspace() -> Snapshot {
    let mut s = snapshot();
    for m in &mut s.members {
        if m.id == "m-bob" {
            m.status_emoji = Some("🌴".into());
            m.status_text = Some("On holiday".into());
            m.username = Some("b".into());
            m.host = Some("example.org".into());
            m.bio = "Sails a lot.".into();
        }
        if m.id == "m-eve" {
            m.role = MemberRole::Bot;
            m.device = Some(MemberDevice::Phone);
        }
    }
    s
}

fn open(cx: &mut TestAppContext, s: Snapshot, setup: impl FnOnce(&CannedServer)) -> Fixture {
    let f = open_with(cx, true, |server| {
        server.snapshot(&s);
        // Kept like the server keeps them: a read after a reconnect gets
        // what was saved.
        let stored = std::sync::Arc::new(std::sync::Mutex::new(settings(&[])));
        let read = stored.clone();
        server.route_fn("GET", "/api/v1/notifications/settings", move |_| {
            Reply::json(200, read.lock().unwrap().clone())
        });
        server.route_fn("PUT", "/api/v1/notifications/settings", move |r| {
            *stored.lock().unwrap() = r.json();
            Reply::json(200, r.json())
        });
        server.route(
            "POST",
            "/api/v1/networks/*/commands",
            202,
            json!({"clientId": "x"}),
        );
        setup(server);
    });
    wait(cx, "#general and the ignore list", |cx| {
        let session = f.session.read(cx);
        let Some(client) = session.client() else {
            return false;
        };
        let w = client.read();
        session.conversation.as_deref() == Some("c-general")
            && w.timelines.get("c-general").is_some_and(|t| t.loaded)
            && w.documents.notification_settings.is_loaded()
    });
    f
}

fn frame(
    f: &Fixture,
    cx: &mut TestAppContext,
    run: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App),
) {
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        run(window, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn click(f: &Fixture, cx: &mut TestAppContext, id: &'static str) {
    frame(f, cx, |window, cx| window.click(id, cx));
}

fn click_label(f: &Fixture, cx: &mut TestAppContext, label: &str) {
    frame(f, cx, |window, cx| {
        let at = window.find_by_label(label).bounds().center();
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
    });
}

/// Right-click `id` and pick the menu entry labelled `label`.
fn menu(f: &Fixture, cx: &mut TestAppContext, id: &'static str, label: &str) {
    frame(f, cx, |window, cx| {
        window.hover(id, cx);
        window.right_click(id, cx);
    });
    click_label(f, cx, label);
}

fn type_text(f: &Fixture, cx: &mut TestAppContext, text: &str) {
    frame(f, cx, |window, cx| window.input(text, cx));
}

fn shows(f: &Fixture, cx: &mut TestAppContext, id: &'static str) -> bool {
    let mut found = false;
    frame(f, cx, |window, _| found = window.try_find(id).is_some());
    found
}

fn label(f: &Fixture, cx: &mut TestAppContext, id: &'static str) -> String {
    let mut text = String::new();
    frame(f, cx, |window, _| {
        text = window.find(id).label().unwrap_or_default().to_string()
    });
    text
}

/// Wait until `id` draws.
fn wait_for(f: &Fixture, cx: &mut TestAppContext, id: &'static str) {
    let deadline = std::time::Instant::now() + WAIT;
    while !shows(f, cx, id) {
        assert!(std::time::Instant::now() < deadline, "{id} never showed");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn composer(f: &Fixture, cx: &mut TestAppContext) -> Entity<ComposerView> {
    cx.update(|cx| match f.view.read(cx).screen() {
        Screen::Workspace(w) => w.read(cx).composer.clone(),
        _ => panic!("the workspace is not showing"),
    })
}

fn messages_shown(f: &Fixture, cx: &mut TestAppContext) -> usize {
    cx.update(|cx| match f.view.read(cx).screen() {
        Screen::Workspace(w) => w
            .read(cx)
            .timeline
            .read(cx)
            .rows()
            .iter()
            .filter(|r| matches!(r, Row::Message(_)))
            .count(),
        _ => 0,
    })
}

#[gpui_kit::test]
fn the_member_list_counts_filters_marks_and_hides(cx: &mut TestAppContext) {
    let mut s = workspace();
    // A long list gets a filter field.
    for i in 0..12 {
        let mut m = s.members[1].clone();
        m.id = format!("m-x{i}");
        m.nick = format!("extra{i}");
        m.role = MemberRole::Member;
        m.device = None;
        s.conversations[0].member_ids.push(m.id.clone());
        s.members.push(m);
    }
    let f = open(cx, s, |_| {});
    frame(&f, cx, |window, _| {
        assert_eq!(
            window.find("member-list").description(),
            Some("1 of 14 online")
        );
    });
    assert_eq!(label(&f, cx, "member-status-m-bob"), "🌴 On holiday");
    assert!(shows(&f, cx, "member-bot-m-eve"));
    assert!(shows(&f, cx, "member-device-m-eve"));

    click(&f, cx, "member-filter");
    type_text(&f, cx, "extra1");
    assert!(shows(&f, cx, "member-m-x1"));
    assert!(!shows(&f, cx, "member-m-bob"));
    type_text(&f, cx, "zzz");
    assert!(shows(&f, cx, "member-no-matches"));

    click(&f, cx, "members-toggle");
    assert!(!shows(&f, cx, "member-list"));
    click(&f, cx, "members-toggle");
    assert!(shows(&f, cx, "member-list"));
}

#[gpui_kit::test]
fn members_open_over_chat_below_the_docking_width(cx: &mut TestAppContext) {
    let f = open(cx, workspace(), |_| {});
    assert!(shows(&f, cx, "resize-panel"));
    cx.simulate_window_resize(f.window, size(px(1000.), px(720.)));
    assert!(!shows(&f, cx, "member-list"));
    let mut chat_width = px(0.);
    frame(&f, cx, |window, _| {
        chat_width = window.find("timeline").bounds().size.width;
    });

    click(&f, cx, "members-toggle");
    frame(&f, cx, |window, _| {
        assert!(window.find("members-drawer").visible());
        assert!(window.find("member-list").visible());
        assert_eq!(window.find("hide-members").focused(), Some(true));
        assert_eq!(window.find("timeline").bounds().size.width, chat_width);
        assert!(window.try_find("resize-panel").is_none());
    });
    frame(&f, cx, |window, cx| window.press("tab", cx));
    frame(&f, cx, |window, _| {
        assert_eq!(window.find("member-m-bob").focused(), Some(true));
    });
    frame(&f, cx, |window, cx| window.press("escape", cx));
    assert!(!shows(&f, cx, "members-drawer"));
    frame(&f, cx, |window, _| {
        assert_eq!(window.find("members-toggle").focused(), Some(true))
    });

    click(&f, cx, "members-toggle");
    click(&f, cx, "members-scrim");
    assert!(!shows(&f, cx, "members-drawer"));
    click(&f, cx, "members-toggle");
    cx.simulate_window_resize(f.window, size(px(1200.), px(720.)));
    assert!(!shows(&f, cx, "members-drawer"));
    assert!(shows(&f, cx, "resize-panel"));

    click(&f, cx, "members-toggle");
    cx.simulate_window_resize(f.window, size(px(1000.), px(720.)));
    click(&f, cx, "members-toggle");
    click(&f, cx, "hide-members");
    cx.simulate_window_resize(f.window, size(px(1200.), px(720.)));
    assert!(!shows(&f, cx, "member-list"));
}

#[gpui_kit::test]
fn a_long_member_list_draws_only_the_rows_on_screen(cx: &mut TestAppContext) {
    // Seventy more members make the list a virtual one (package P2).
    let mut s = workspace();
    for i in 0..70 {
        let mut m = s.members[1].clone();
        m.id = format!("m-x{i:02}");
        m.nick = format!("extra{i:02}");
        m.role = MemberRole::Member;
        m.device = None;
        s.conversations[0].member_ids.push(m.id.clone());
        s.members.push(m);
    }
    let f = open(cx, s, |_| {});
    assert!(shows(&f, cx, "member-m-bob"));
    assert!(!shows(&f, cx, "member-m-x69"));
}

#[gpui_kit::test]
fn the_card_looks_them_up_and_asks_their_client(cx: &mut TestAppContext) {
    let f = open(cx, workspace(), |server| {
        server.route(
            "GET",
            "/api/v1/networks/n1/whois",
            200,
            json!({"found": true, "nickname": "bob", "channels": ["@#general"], "secure": true,
                   "operator": true, "username": "b", "host": "example.org",
                   "server": "irc.example.org", "idleSeconds": 120}),
        );
        server.route_fn("POST", "/api/v1/networks/n1/ctcp", |r| {
            let command = r.json()["command"].as_str().unwrap_or_default().to_string();
            Reply::json(
                200,
                json!({"command": command, "answered": command != "TIME",
                       "reply": "HexChat 2.16", "latencyMs": 42}),
            )
        });
    });
    click(&f, cx, "member-m-bob");
    let whois = f.server.wait_for("GET", "/api/v1/networks/n1/whois", WAIT);
    assert_eq!(whois.query_param("nick").as_deref(), Some("bob"));
    wait_for(&f, cx, "profile-whois-0");
    assert_eq!(label(&f, cx, "profile-whois-0"), "Address: b@example.org");
    assert_eq!(label(&f, cx, "profile-whois-2"), "Last active: 2 min ago");
    assert!(shows(&f, cx, "profile-badge-irc-operator"));
    assert_eq!(label(&f, cx, "profile-status"), "🌴 On holiday");
    assert_eq!(label(&f, cx, "profile-bio"), "Sails a lot.");
    assert!(shows(&f, cx, "profile-channel-c-general"));

    // The card scrolls under its banner and picture.
    frame(&f, cx, |window, cx| {
        window.scroll(
            "profile-card",
            ScrollDelta::Pixels(point(px(0.), px(-800.))),
            cx,
        )
    });
    click(&f, cx, "profile-ask-client");
    wait_for(&f, cx, "profile-ctcp-2");
    assert_eq!(
        f.server
            .requests_to("POST", "/api/v1/networks/n1/ctcp")
            .len(),
        3
    );
    assert_eq!(label(&f, cx, "profile-ctcp-0"), "Client: HexChat 2.16");
    assert_eq!(label(&f, cx, "profile-ctcp-1"), "Their time: No reply");
    assert_eq!(label(&f, cx, "profile-ctcp-2"), "Ping: 42 ms");
}

/// The server's WHOIS: bob is a bot that zed manages, and zed is nobody the
/// workspace has met.
fn serve_managed_bot(server: &CannedServer, owner_member: bool) {
    server.route_fn("GET", "/api/v1/networks/n1/whois", move |r| {
        let nick = r.query_param("nick").unwrap_or_default();
        let mut found = json!({"found": true, "nickname": nick, "channels": [], "secure": false});
        if nick == "bob" {
            let mut manager = json!({"username": "zed"});
            if owner_member {
                manager["member"] = json!({
                    "id": "m-zed", "account": "zed", "nick": "zed", "displayName": "Zed",
                    "nameSource": "profile", "bio": "", "color": "", "role": "member",
                    "status": "online"});
            }
            found["managedBy"] = manager;
        }
        Reply::json(200, found)
    });
}

#[gpui_kit::test]
fn a_bots_card_links_to_its_owner(cx: &mut TestAppContext) {
    let mut s = workspace();
    for m in &mut s.members {
        if m.id == "m-bob" {
            m.role = MemberRole::Bot;
        }
    }
    let f = open(cx, s, |server| serve_managed_bot(server, true));
    click(&f, cx, "member-m-bob");
    wait_for(&f, cx, "profile-managed-by");
    assert_eq!(
        label(&f, cx, "profile-managed-by"),
        "Open the profile of Zed, who manages this bot"
    );
    // The owner opens as a card of their own, though nobody had met them.
    click(&f, cx, "profile-managed-by");
    wait(cx, "the owner's card", |cx| {
        let session = f.session.read(cx);
        session
            .client()
            .is_some_and(|c| c.read().members.contains_key("m-zed"))
    });
    wait_for(&f, cx, "profile-card");
    assert!(!shows(&f, cx, "profile-missing"));
    // The card that is open is Zed's: the bot's card closed.
    wait_for(&f, cx, "profile-name");
    assert_eq!(label(&f, cx, "profile-name"), "Zed");
    assert!(
        !shows(&f, cx, "profile-managed-by"),
        "the owner is not a bot, and the bot's card is closed"
    );
}

#[gpui_kit::test]
fn an_owner_the_server_could_not_name_is_shown_as_text(cx: &mut TestAppContext) {
    let f = open(cx, workspace(), |server| serve_managed_bot(server, false));
    click(&f, cx, "member-m-bob");
    wait_for(&f, cx, "profile-managed-by");
    assert_eq!(label(&f, cx, "profile-managed-by"), "@zed");
    // The text is drawn, not only named: an empty one has no width.
    frame(&f, cx, |window, _| {
        let width = window.find("profile-managed-by").bounds().size.width;
        assert!(width > px(20.), "the owner's name takes {width:?}");
    });
}

#[gpui_kit::test]
fn a_card_without_an_owner_has_no_owner_row(cx: &mut TestAppContext) {
    let f = open(cx, workspace(), |server| {
        server.route(
            "GET",
            "/api/v1/networks/n1/whois",
            200,
            json!({"found": true, "nickname": "bob", "channels": [], "secure": false,
                   "username": "b", "host": "example.org"}),
        );
    });
    click(&f, cx, "member-m-bob");
    f.server.wait_for("GET", "/api/v1/networks/n1/whois", WAIT);
    wait_for(&f, cx, "profile-whois-0");
    assert!(!shows(&f, cx, "profile-managed-by"));
    assert!(!shows(&f, cx, "profile-managed-by-row"));
}

#[gpui_kit::test]
fn a_cached_copy_shows_a_picture_hosted_elsewhere(cx: &mut TestAppContext) {
    let mut s = workspace();
    for m in &mut s.members {
        if m.id == "m-bob" {
            m.avatar_url = Some("https://other.example/files/a/b/avatar".into());
            m.avatar_src = Some("/media/remote/k1".into());
        }
        if m.id == "m-eve" {
            m.avatar_url = Some("https://other.example/avatars/defaults/avatar-003.png".into());
        }
    }
    let f = open(cx, s, |_| {});
    wait_for(&f, cx, "sender-avatar-1");
    assert!(
        shows(&f, cx, "avatar-picture-member-m-bob"),
        "the server's copy"
    );
    assert!(
        shows(&f, cx, "avatar-picture-member-m-eve"),
        "another server's default, from this one"
    );
}

#[gpui_kit::test]
fn pictures_show_from_this_server_and_you_by_your_nick(cx: &mut TestAppContext) {
    let mut s = workspace();
    for m in &mut s.members {
        if m.id == "m-bob" {
            m.avatar_url = Some("/files/bob/avatar.png".into());
        }
        if m.id == "m-eve" {
            // Somewhere else: loading it would tell that host who looks.
            m.avatar_url = Some("https://tracker.example/eve.png".into());
        }
    }
    // Your own record still carries the backend's placeholder nick.
    let mut me = s.members[0].clone();
    me.id = "u-me".into();
    me.nick = "ircord".into();
    me.account = "me".into();
    me.avatar_url = None;
    s.members.push(me);
    s.conversations[0].member_ids.push("u-me".into());
    s.networks[0].nick = "captain".into();
    let f = open(cx, s, |_| {});
    wait_for(&f, cx, "sender-avatar-1");
    assert!(shows(&f, cx, "avatar-picture-message-1"), "bob's message");
    assert!(
        shows(&f, cx, "avatar-picture-member-m-bob"),
        "bob's member row"
    );
    assert!(
        !shows(&f, cx, "avatar-picture-member-m-eve"),
        "an address elsewhere"
    );
    assert!(shows(&f, cx, "member-m-eve"));
    assert_eq!(label(&f, cx, "member-u-me"), "captain");

    // The card follows the same rule.
    click(&f, cx, "member-m-eve");
    wait_for(&f, cx, "profile-card");
    assert!(!shows(&f, cx, "avatar-picture-profile"));
    frame(&f, cx, |window, cx| window.press("escape", cx));
    click(&f, cx, "member-m-bob");
    wait_for(&f, cx, "avatar-picture-profile");
}

#[gpui_kit::test]
fn the_card_frames_their_picture_in_their_accent(cx: &mut TestAppContext) {
    let mut s = workspace();
    for m in &mut s.members {
        if m.id == "m-bob" {
            m.avatar_frame = Some("glow".into());
            m.profile_accent_color = Some("#22d3ee".into());
        }
        if m.id == "m-eve" {
            m.avatar_frame = Some("none".into());
        }
    }
    let bob = s.members.iter().find(|m| m.id == "m-bob").unwrap().clone();
    let f = open(cx, s, |_| {});
    // The colour is their accent, not their name colour or the theme's.
    cx.update(|cx| {
        let theme = ircord_app::theme::get(cx);
        assert_eq!(
            ircord_app::ui::avatar::tint(&bob, true, theme),
            Some(ircord_app::theme::hex(0x22d3ee))
        );
    });
    click(&f, cx, "member-m-bob");
    wait_for(&f, cx, "avatar-frame-profile-glow");
    // The frame is a band 5 px wide around the 80 px picture.
    let mut size = px(0.);
    frame(&f, cx, |window, _| {
        size = window.find("avatar-frame-profile-glow").bounds().size.width
    });
    assert_eq!(size, px(90.));

    // "none" is no frame.
    frame(&f, cx, |window, cx| {
        ircord_app::ui::dialog::close(window, cx)
    });
    click(&f, cx, "member-m-eve");
    wait_for(&f, cx, "avatar-frame-profile-none");
}

#[gpui_kit::test]
fn the_member_list_draws_the_frame_they_picked_without_moving_the_row(cx: &mut TestAppContext) {
    let mut s = workspace();
    for m in &mut s.members {
        if m.id == "m-bob" {
            m.avatar_frame = Some("ring".into());
            m.status_text = None;
            m.status_emoji = None;
        }
        if m.id == "m-eve" {
            m.device = None;
        }
    }
    let f = open(cx, s, |_| {});
    let (mut band, mut framed_row, mut plain_row) = (px(0.), px(0.), px(0.));
    frame(&f, cx, |window, _| {
        band = window
            .find("avatar-frame-member-m-bob-ring")
            .bounds()
            .size
            .width;
        framed_row = window.find("member-m-bob").bounds().size.height;
        plain_row = window.find("member-m-eve").bounds().size.height;
    });
    // The band is 5 px wide around the 28 px picture, and overflows its slot:
    // a framed row is as tall as any other.
    assert_eq!(band, px(38.));
    assert_eq!(framed_row, plain_row);
    assert!(!shows(&f, cx, "avatar-frame-member-m-eve-none"));
}

#[gpui_kit::test]
fn you_are_your_network_profile_in_the_member_list(cx: &mut TestAppContext) {
    let mut s = workspace();
    // The roster copy of you has no frame; your profile on the network does.
    let mut me = s.members[0].clone();
    me.id = "u-me".into();
    me.nick = "ircord".into();
    me.account = "me".into();
    me.avatar_url = None;
    me.avatar_frame = None;
    me.name_color = None;
    let mut profile = me.clone();
    profile.avatar_frame = Some("ring".into());
    profile.name_color = Some("#ff8800".into());
    s.members.push(me);
    s.conversations[0].member_ids.push("u-me".into());
    s.networks[0].profile = Some(profile.clone());
    let f = open(cx, s, |_| {});
    wait_for(&f, cx, "avatar-frame-member-u-me-ring");
    cx.update(|cx| {
        let theme = ircord_app::theme::get(cx);
        let look = ircord_app::members::look(&profile, false, false, theme);
        let chosen = ircord_app::theme::hex(
            ircord_app::ui::avatar::name_color(&profile, false, theme).unwrap(),
        );
        assert_eq!(look.name, chosen);
        assert_ne!(look.name, theme.text);
    });
}

#[gpui_kit::test]
fn the_member_list_looks_as_the_timeline_does(cx: &mut TestAppContext) {
    use ircord_app::members::look;
    use ircord_app::ui::avatar::name_color as timeline;
    use ircord_client::store::people::AvatarFrame;
    let mut s = workspace();
    for m in &mut s.members {
        if m.id == "m-bob" {
            m.name_color = Some("#ff8800".into());
            m.avatar_frame = Some("gold".into());
            m.profile_accent_color = Some("#22d3ee".into());
        }
        if m.id == "m-eve" {
            m.status = MemberStatus::Offline;
        }
    }
    let members = s.members.clone();
    let f = open(cx, s, |_| {});
    wait_for(&f, cx, "member-m-eve");
    cx.update(|cx| {
        let theme = ircord_app::theme::get(cx);
        let find = |id: &str| members.iter().find(|m| m.id == id).unwrap();
        let (bob, eve) = (find("m-bob"), find("m-eve"));
        // Online, a name has the colour the timeline gives it, with coloured
        // names on or off when they chose one.
        let hex = ircord_app::theme::hex;
        assert_eq!(
            look(bob, false, false, theme).name,
            hex(timeline(bob, false, theme).unwrap())
        );
        assert_eq!(
            look(bob, true, false, theme).name,
            hex(timeline(bob, true, theme).unwrap())
        );
        // As on the web, offline and ignored names are faint.
        assert_eq!(look(eve, true, false, theme).name, theme.faint);
        assert_eq!(look(bob, true, true, theme).name, theme.faint);
        // The frame they picked, in their accent.
        let (kind, color) = look(bob, true, false, theme).frame.unwrap();
        assert_eq!(kind, AvatarFrame::Gold);
        assert_eq!(color, hex(0x22d3ee));
        assert!(look(eve, true, false, theme).frame.is_none());
    });
}

#[gpui_kit::test]
fn a_name_in_the_timeline_opens_the_card(cx: &mut TestAppContext) {
    let f = open(cx, workspace(), |server| {
        server.route(
            "GET",
            "/api/v1/networks/n1/whois",
            200,
            json!({"found": false, "nickname": "bob", "channels": [], "secure": false,
                   "operator": false}),
        );
    });
    click(&f, cx, "sender-1");
    wait_for(&f, cx, "profile-whois-absent");
    assert_eq!(label(&f, cx, "profile-name"), "bob");
}

#[gpui_kit::test]
fn the_member_menu_mentions_messages_and_ignores(cx: &mut TestAppContext) {
    let f = open(cx, workspace(), |server| {
        server.route_fn("POST", "/api/v1/conversations", |r| {
            assert_eq!(r.json()["memberId"], "m-bob");
            Reply::json(
                200,
                json!({"id": "d-bob", "networkId": "n1", "kind": "direct", "name": "bob",
                       "favorite": false, "joined": true, "memberIds": ["m-bob"],
                       "memberModes": {}, "modes": "", "topic": "",
                       "unreadCount": 0, "mentionCount": 0}),
            )
        });
    });
    menu(&f, cx, "member-m-bob", "Mention");
    let composer = composer(&f, cx);
    assert_eq!(cx.update(|cx| composer.read(cx).text(cx)), "@bob ");

    assert_eq!(messages_shown(&f, cx), 2);
    menu(&f, cx, "member-m-bob", "Ignore");
    let put = f
        .server
        .wait_for("PUT", "/api/v1/notifications/settings", WAIT);
    assert_eq!(put.json()["ignore"], json!(["bob"]));
    wait(cx, "bob's messages hidden", |cx| {
        match f.view.read(cx).screen() {
            Screen::Workspace(w) => w
                .read(cx)
                .timeline
                .read(cx)
                .rows()
                .iter()
                .all(|r| !matches!(r, Row::Message(_))),
            _ => false,
        }
    });
    menu(&f, cx, "member-m-bob", "Stop ignoring");
    let put = f
        .server
        .wait_for_nth("PUT", "/api/v1/notifications/settings", 2, WAIT);
    assert_eq!(put.json()["ignore"], json!([]));

    menu(&f, cx, "member-m-bob", "Message");
    wait(cx, "the direct conversation", |cx| {
        f.session.read(cx).conversation.as_deref() == Some("d-bob")
    });
}

#[gpui_kit::test]
fn your_status_from_your_own_menu(cx: &mut TestAppContext) {
    let f = open(cx, workspace(), |server| {
        server.route_fn("PATCH", "/api/v1/networks/n1/profile", |r| {
            let body = r.json();
            Reply::json(
                200,
                json!({"id": "u-me", "account": "me", "nick": "me", "displayName": "",
                       "bio": "", "color": "", "role": "member", "status": "online",
                       "statusText": body["statusText"], "statusEmoji": body["statusEmoji"]}),
            )
        });
        server.route(
            "PATCH",
            "/api/v1/networks/n1/self",
            200,
            serde_json::to_value(&snapshot().networks[0]).unwrap(),
        );
    });
    assert_eq!(label(&f, cx, "self-status"), "Online");
    click(&f, cx, "self-menu");
    click_label(&f, cx, "Set a status…");
    wait_for(&f, cx, "status-editor");
    click(&f, cx, "status-text");
    type_text(&f, cx, "Lunch");
    click(&f, cx, "status-expiry-1h");
    click(&f, cx, "status-save");
    let patch = f
        .server
        .wait_for("PATCH", "/api/v1/networks/n1/profile", WAIT);
    let body = patch.json();
    assert_eq!(body["statusText"], "Lunch");
    assert!(
        body["statusExpiresAt"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    wait(cx, "your status", |cx| {
        let session = f.session.read(cx);
        let w = session.client().unwrap().read();
        w.user.status_text.as_deref() == Some("Lunch")
    });
    assert_eq!(label(&f, cx, "self-status"), "Online · Lunch");

    click(&f, cx, "self-menu");
    click_label(&f, cx, "Set yourself away");
    let away = f.server.wait_for("PATCH", "/api/v1/networks/n1/self", WAIT);
    assert_eq!(away.json(), json!({"away": "Away"}));
}

#[gpui_kit::test]
fn an_empty_direct_conversation_shows_the_person(cx: &mut TestAppContext) {
    let mut s = workspace();
    let mut direct = s.conversations[1].clone();
    direct.id = "d-bob".into();
    direct.name = "bob".into();
    direct.kind = ConversationKind::Direct;
    s.conversations.push(direct);
    let f = open(cx, s, |_| {});
    cx.update(|cx| {
        f.session
            .update(cx, |s, cx| s.select_conversation("d-bob", cx))
    });
    wait_for(&f, cx, "direct-intro");
    assert_eq!(label(&f, cx, "direct-intro"), "Your conversation with bob");
}

#[gpui_kit::test]
fn invite_someone_leaves_out_the_people_already_in_the_channel(cx: &mut TestAppContext) {
    let f = open(cx, workspace(), |server| {
        server.route(
            "GET",
            "/api/v1/people",
            200,
            json!({"items": [{"key": "k-zed", "networkId": "n1", "displayName": "Zed",
                              "nickname": "zed", "presence": "online", "eligible": true}],
                   "more": false, "source": "known", "status": "ready"}),
        );
    });
    menu(&f, cx, "conversation-c-general", "Invite someone…");
    wait_for(&f, cx, "people-picker");
    // eve is in #general already: typed, she is not offered; the server's zed is.
    type_text(&f, cx, "eve");
    let deadline = std::time::Instant::now() + WAIT;
    while !shows(&f, cx, "people-picker-option-0")
        || label(&f, cx, "people-picker-option-0") != "Zed, zed"
    {
        assert!(std::time::Instant::now() < deadline, "zed never showed");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        !shows(&f, cx, "people-picker-option-1"),
        "eve is not offered"
    );
}

#[gpui_kit::test]
fn the_people_picker_finds_people_here_and_on_the_server(cx: &mut TestAppContext) {
    let f = open(cx, workspace(), |server| {
        server.route(
            "GET",
            "/api/v1/people",
            200,
            json!({"items": [{"key": "k-zed", "networkId": "n1", "displayName": "Zed",
                              "nickname": "zed", "presence": "online", "eligible": true}],
                   "more": false, "source": "known", "status": "ready"}),
        );
        server.route_fn("POST", "/api/v1/conversations", |r| {
            assert_eq!(r.json()["nickname"], "zed");
            Reply::json(
                200,
                json!({"id": "d-zed", "networkId": "n1", "kind": "direct", "name": "zed",
                       "favorite": false, "joined": true, "memberIds": [],
                       "memberModes": {}, "modes": "", "topic": "",
                       "unreadCount": 0, "mentionCount": 0}),
            )
        });
    });
    menu(&f, cx, "network-n1", "Message someone…");
    wait_for(&f, cx, "people-picker");
    type_text(&f, cx, "e");
    assert_eq!(label(&f, cx, "people-picker-option-0"), "eve");
    frame(&f, cx, |window, cx| {
        window.press("backspace", cx);
        window.input("z", cx);
    });
    let lookup = f.server.wait_for("GET", "/api/v1/people", WAIT);
    assert_eq!(lookup.query_param("purpose").as_deref(), Some("dm"));
    let deadline = std::time::Instant::now() + WAIT;
    loop {
        let shown = label(&f, cx, "people-picker-option-0");
        if shown == "Zed, zed" {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "zed never showed: {shown}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    frame(&f, cx, |window, cx| window.press("enter", cx));
    wait(cx, "the direct conversation", |cx| {
        f.session.read(cx).conversation.as_deref() == Some("d-zed")
    });
}
