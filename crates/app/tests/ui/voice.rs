//! Voice channels: the rooms in the sidebar, joining silent, the microphone,
//! deafening, leaving, the roster following `voice.updated`, each person's
//! volume, owners creating, editing and deleting rooms, and Settings →
//! Voice with the microphone test. The media server is `FakeConnector`; the
//! call's rules are tested without a window in `ircord_client::voice`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::test::{TestEventExt, TestQueryExt, TestWindowExt};
use gpui_kit::{AppContext, MouseButton, TestAppContext, Window};
use ircord_app::features::voice;
use ircord_client::config::ConfigDir;
use ircord_client::testing::voice::{Asked, FakeConnector};
use ircord_client::testing::{CannedServer, Reply, ephemeral};
use ircord_client::voice::{
    AccountVolumes, AudioSettings, Device, Devices, MediaEvent, NoiseSuppression, Participant,
    Recording, SECTION, TestEvent, VOLUMES_SECTION,
};
use serde_json::{Value, json};

use crate::fixture::{Fixture, bootstrap, open, open_with, snapshot, wait};

const WAIT: Duration = crate::fixture::HANG_GUARD;

fn room(id: &str, name: &str, people: &[&str], capacity: i64) -> Value {
    json!({"id": id, "name": name, "bitrateKbps": 64, "participants": people,
           "capacity": capacity, "available": true})
}

fn person(identity: &str, name: &str, local: bool) -> Participant {
    Participant {
        identity: identity.into(),
        name: name.into(),
        local,
    }
}

/// Signed in to a server that offers voice, with two rooms: Lounge (ann in
/// it) and Studio (full), and `fake` as the media server.
fn with_voice(cx: &mut TestAppContext, fake: &FakeConnector) -> Fixture {
    with_voice_and(cx, fake, |_| {})
}

fn with_voice_and(
    cx: &mut TestAppContext,
    fake: &FakeConnector,
    setup: impl FnOnce(&CannedServer),
) -> Fixture {
    let f = open_with(cx, true, |server| {
        let mut snapshot = snapshot();
        snapshot.capabilities.voice = Some(true);
        server.snapshot(&snapshot);
        server.route(
            "GET",
            "/api/v1/voice/rooms",
            200,
            json!([
                room("r1", "Lounge", &["ann"], 8),
                room("r2", "Studio", &["a", "b"], 2)
            ]),
        );
        server.route(
            "POST",
            "/api/v1/voice/rooms/r1/join",
            200,
            json!({"id": "cred1", "url": "wss://chat.example/voice", "token": "jwt"}),
        );
        server.route_reply("DELETE", "/api/v1/voice/sessions/cred1", Reply::empty());
        setup(server);
    });
    let connector: Arc<dyn ircord_client::voice::Connector> = Arc::new(fake.clone());
    cx.update(|cx| voice::use_connector(cx, connector));
    bootstrap(&f, cx);
    f
}

fn frame_do(
    f: &Fixture,
    cx: &mut TestAppContext,
    act: impl FnOnce(&mut Window, &mut gpui_kit::App),
) {
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        act(window, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn click(f: &Fixture, cx: &mut TestAppContext, id: &'static str) {
    frame_do(f, cx, |window, cx| window.click(id, cx));
}

/// Wait until the element `id` is drawn with `label`.
fn labelled(f: &Fixture, cx: &mut TestAppContext, id: &'static str, label: &str) {
    let window = f.window;
    let label = label.to_string();
    wait(cx, &format!("{id} to read {label:?}"), move |cx| {
        window
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                window
                    .try_find(id)
                    .and_then(|e| e.label().map(|l| l.to_string()))
                    .is_some_and(|l| l == label)
            })
            .unwrap_or(false)
    });
}

fn drawn(f: &Fixture, cx: &mut TestAppContext, id: &'static str) -> bool {
    let mut found = false;
    frame_do(f, cx, |window, _| found = window.try_find(id).is_some());
    found
}

fn wait_drawn(f: &Fixture, cx: &mut TestAppContext, id: &'static str) {
    let window = f.window;
    wait(cx, &format!("{id} to be drawn"), move |cx| {
        window
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                window.try_find(id).is_some()
            })
            .unwrap_or(false)
    });
}

fn wait_asked(cx: &mut TestAppContext, fake: &FakeConnector, asked: Asked) {
    let fake = fake.clone();
    wait(cx, &format!("the call to be asked {asked:?}"), move |_| {
        fake.asked().contains(&asked)
    });
}

#[gpui_kit::test]
fn a_server_without_voice_shows_no_rooms_and_is_not_asked(cx: &mut TestAppContext) {
    let f = open(cx, true);
    bootstrap(&f, cx);
    assert!(!drawn(&f, cx, "voice-channels"));
    assert!(
        f.server
            .requests_to("GET", "/api/v1/voice/rooms")
            .is_empty()
    );
}

#[gpui_kit::test]
fn the_rooms_list_who_is_in_them_and_a_full_one_says_so(cx: &mut TestAppContext) {
    let fake = FakeConnector::default();
    let f = with_voice(cx, &fake);
    labelled(&f, cx, "voice-room-r1", "Join voice in Lounge");
    labelled(&f, cx, "voice-person-r1-0", "ann");
    // A full room does not join when clicked.
    click(&f, cx, "voice-room-r2");
    assert!(
        f.server
            .requests_to("POST", "/api/v1/voice/rooms/r2/join")
            .is_empty()
    );
    labelled(&f, cx, "voice-room-r2-tag", "Full");
}

#[gpui_kit::test]
fn joining_connects_silent_and_the_controls_mute_deafen_and_leave(cx: &mut TestAppContext) {
    let fake = FakeConnector::automatic(vec![
        person("i-ann", "ann", false),
        person("i-me", "me", true),
    ]);
    let f = with_voice(cx, &fake);
    wait_drawn(&f, cx, "voice-room-r1");
    click(&f, cx, "voice-room-r1");
    f.server
        .wait_for_nth("POST", "/api/v1/voice/rooms/r1/join", 1, WAIT);
    labelled(&f, cx, "voice-status", "Voice connected");
    let Some(Asked::Connect(request)) = fake.asked().first().cloned() else {
        panic!("connected first: {:?}", fake.asked())
    };
    assert_eq!(request.url, "wss://chat.example/voice");
    assert_eq!(request.token, "jwt");
    assert_eq!(request.bitrate_kbps, 64);
    assert!(
        !fake.asked().contains(&Asked::Microphone(true)),
        "joining never opens the microphone"
    );
    // Your call lists the media server's view, you first.
    labelled(&f, cx, "voice-room-r1", "Lounge, your call");
    labelled(&f, cx, "voice-person-r1-0", "me");
    labelled(&f, cx, "voice-person-r1-1", "ann");
    fake.report(MediaEvent::Speakers(vec!["i-ann".into()]));
    labelled(&f, cx, "voice-person-r1-1", "ann, speaking");

    labelled(&f, cx, "voice-mute", "Unmute microphone");
    click(&f, cx, "voice-mute");
    wait_asked(cx, &fake, Asked::Microphone(true));
    labelled(&f, cx, "voice-mute", "Mute microphone");

    // Deafening closes the microphone as well.
    click(&f, cx, "voice-deafen");
    wait_asked(cx, &fake, Asked::Deafened(true));
    wait_asked(cx, &fake, Asked::Microphone(false));
    labelled(&f, cx, "voice-status", "Deafened");
    labelled(&f, cx, "voice-mute", "Unmute microphone");

    click(&f, cx, "voice-leave");
    wait_asked(cx, &fake, Asked::Leave);
    f.server
        .wait_for_nth("DELETE", "/api/v1/voice/sessions/cred1", 1, WAIT);
    let window = f.window;
    wait(cx, "the controls to go", move |cx| {
        window
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                window.try_find("voice-call").is_none()
            })
            .unwrap_or(false)
    });
    labelled(&f, cx, "voice-room-r1", "Join voice in Lounge");
}

#[gpui_kit::test]
fn the_call_ending_on_its_own_says_so_and_gives_the_place_back(cx: &mut TestAppContext) {
    let fake = FakeConnector::automatic(vec![person("i-me", "me", true)]);
    let f = with_voice(cx, &fake);
    wait_drawn(&f, cx, "voice-room-r1");
    click(&f, cx, "voice-room-r1");
    labelled(&f, cx, "voice-status", "Voice connected");
    fake.report(MediaEvent::Ended);
    labelled(&f, cx, "voice-join-error", "Voice disconnected.");
    f.server
        .wait_for_nth("DELETE", "/api/v1/voice/sessions/cred1", 1, WAIT);
}

#[gpui_kit::test]
fn a_call_without_sound_devices_says_so_and_stays(cx: &mut TestAppContext) {
    let fake = FakeConnector::automatic(vec![person("i-me", "me", true)]);
    let f = with_voice(cx, &fake);
    wait_drawn(&f, cx, "voice-room-r1");
    click(&f, cx, "voice-room-r1");
    labelled(&f, cx, "voice-status", "Voice connected");
    fake.report(MediaEvent::AudioUnavailable);
    labelled(
        &f,
        cx,
        "voice-call-error",
        "No sound device could be opened: you cannot hear or be heard in this call.",
    );
    labelled(&f, cx, "voice-status", "Voice connected");
}

#[gpui_kit::test]
fn a_refused_join_shows_the_servers_reason(cx: &mut TestAppContext) {
    let fake = FakeConnector::default();
    let f = with_voice_and(cx, &fake, |server| {
        server.route_reply(
            "POST",
            "/api/v1/voice/rooms/r1/join",
            Reply::problem(
                409,
                "Leave your current voice session before joining another.",
            ),
        );
    });
    wait_drawn(&f, cx, "voice-room-r1");
    click(&f, cx, "voice-room-r1");
    labelled(
        &f,
        cx,
        "voice-join-error",
        "Leave your current voice session before joining another.",
    );
    assert!(fake.asked().is_empty(), "nothing to connect to");
}

#[gpui_kit::test]
fn voice_updated_reads_the_rooms_again(cx: &mut TestAppContext) {
    let fake = FakeConnector::default();
    let f = with_voice(cx, &fake);
    labelled(&f, cx, "voice-person-r1-0", "ann");
    f.server.route(
        "GET",
        "/api/v1/voice/rooms",
        200,
        json!([room("r1", "Lounge", &["ann", "bob"], 8)]),
    );
    f.server.push(ephemeral("voice.updated", &json!({})));
    labelled(&f, cx, "voice-person-r1-1", "bob");
    assert!(!drawn(&f, cx, "voice-room-r2"), "Studio was deleted");
}

#[gpui_kit::test]
fn settings_choose_the_devices_and_processing_and_keep_them(cx: &mut TestAppContext) {
    let fake = FakeConnector::automatic(vec![person("i-me", "me", true)]).with_devices(Devices {
        microphones: vec![
            Device {
                id: "mic-a".into(),
                name: "Desk microphone".into(),
            },
            Device {
                id: "mic-b".into(),
                name: "Headset".into(),
            },
        ],
        speakers: vec![Device {
            id: "spk-a".into(),
            name: "Speakers".into(),
        }],
    });
    let f = with_voice(cx, &fake);
    // In a call, so the change reaches it at once.
    wait_drawn(&f, cx, "voice-room-r1");
    click(&f, cx, "voice-room-r1");
    labelled(&f, cx, "voice-status", "Voice connected");
    click(&f, cx, "voice-settings");
    wait_drawn(&f, cx, "voice-microphone-choice-2");
    // System default, then the two microphones.
    click(&f, cx, "voice-microphone-choice-2");
    let expected = AudioSettings {
        microphone: Some("mic-b".into()),
        ..AudioSettings::default()
    };
    wait_asked(cx, &fake, Asked::Apply(expected.clone()));
    click(&f, cx, "voice-echo-cancellation-switch");
    let expected = AudioSettings {
        echo_cancellation: false,
        ..expected
    };
    wait_asked(cx, &fake, Asked::Apply(expected.clone()));
    let config: ConfigDir = cx.update(|cx| f.session.read(cx).config.clone());
    assert_eq!(config.section::<AudioSettings>(SECTION), expected);
}

#[gpui_kit::test]
fn the_rooms_and_the_call_pass_the_audit(cx: &mut TestAppContext) {
    let fake = FakeConnector::automatic(vec![
        person("i-ann", "ann", false),
        person("i-me", "me", true),
    ]);
    let f = with_voice(cx, &fake);
    wait_drawn(&f, cx, "voice-room-r1");
    click(&f, cx, "voice-room-r1");
    labelled(&f, cx, "voice-status", "Voice connected");
    let problems = cx
        .update_window(f.window, |_, window, cx| {
            crate::audit::audit("voice", window, cx)
        })
        .unwrap();
    assert!(problems.is_empty(), "{problems:#?}");
}

/// Click the element whose accessible name is `label`.
fn click_label(f: &Fixture, cx: &mut TestAppContext, label: &'static str) {
    frame_do(f, cx, |window, cx| {
        let at = window.find_by_label(label).bounds().center();
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
    });
}

fn type_into(f: &Fixture, cx: &mut TestAppContext, id: &'static str, text: &str) {
    click(f, cx, id);
    frame_do(f, cx, |window, cx| {
        window.press("ctrl-a", cx);
        window.press("backspace", cx);
        window.input(text, cx);
    });
}

fn as_owner(server: &CannedServer) {
    server.route(
        "GET",
        "/api/v1/administration/access",
        200,
        json!({"owner": true}),
    );
}

#[gpui_kit::test]
fn people_who_are_not_owners_get_no_room_management(cx: &mut TestAppContext) {
    let fake = FakeConnector::default();
    let f = with_voice_and(cx, &fake, |server| {
        server.route(
            "GET",
            "/api/v1/administration/access",
            200,
            json!({"owner": false}),
        );
    });
    labelled(&f, cx, "voice-room-r1", "Join voice in Lounge");
    f.server
        .wait_for_nth("GET", "/api/v1/administration/access", 1, WAIT);
    assert!(!drawn(&f, cx, "voice-create"));
    assert!(!drawn(&f, cx, "voice-room-r1-actions"));
}

#[gpui_kit::test]
fn an_owner_creates_a_room_with_a_name_and_bitrate(cx: &mut TestAppContext) {
    let fake = FakeConnector::default();
    let f = with_voice_and(cx, &fake, |server| {
        as_owner(server);
        server.route(
            "POST",
            "/api/v1/voice/rooms",
            201,
            room("r3", "Studio B", &[], 8),
        );
    });
    wait_drawn(&f, cx, "voice-create");
    click(&f, cx, "voice-create");
    wait_drawn(&f, cx, "voice-room-name");
    // Nothing to save without a name: the dialog stays.
    click_label(&f, cx, "Create channel");
    assert!(drawn(&f, cx, "voice-room-name"));
    type_into(&f, cx, "voice-room-name", "  Studio B ");
    // 24, 32, 48, 64, 96, 128, 160, 192 kbps: the highest.
    click(&f, cx, "voice-room-bitrate-7");
    click_label(&f, cx, "Create channel");
    f.server
        .wait_for_nth("POST", "/api/v1/voice/rooms", 1, WAIT);
    let body = f.server.requests_to("POST", "/api/v1/voice/rooms")[0].json();
    assert_eq!(body, json!({"name": "Studio B", "bitrateKbps": 192}));
    // The list is read again.
    f.server.wait_for_nth("GET", "/api/v1/voice/rooms", 2, WAIT);
}

#[gpui_kit::test]
fn an_owner_edits_and_deletes_a_room_from_its_menu(cx: &mut TestAppContext) {
    let fake = FakeConnector::default();
    let f = with_voice_and(cx, &fake, |server| {
        as_owner(server);
        server.route(
            "PATCH",
            "/api/v1/voice/rooms/r1",
            200,
            room("r1", "Lobby", &["ann"], 8),
        );
        server.route_reply("DELETE", "/api/v1/voice/rooms/r1", Reply::empty());
    });
    wait_drawn(&f, cx, "voice-room-r1-actions");
    click(&f, cx, "voice-room-r1-actions");
    wait_drawn(&f, cx, "voice-edit-room");
    click(&f, cx, "voice-edit-room");
    wait_drawn(&f, cx, "voice-room-name");
    // The room's own bitrate is chosen (64 kbps).
    labelled(&f, cx, "voice-room-name", "Voice channel name");
    type_into(&f, cx, "voice-room-name", "Lobby");
    click_label(&f, cx, "Save");
    f.server
        .wait_for_nth("PATCH", "/api/v1/voice/rooms/r1", 1, WAIT);
    let body = f.server.requests_to("PATCH", "/api/v1/voice/rooms/r1")[0].json();
    assert_eq!(body, json!({"name": "Lobby", "bitrateKbps": 64}));

    click(&f, cx, "voice-room-r1-actions");
    wait_drawn(&f, cx, "voice-delete-room");
    click(&f, cx, "voice-delete-room");
    // The confirmation names the room.
    frame_do(&f, cx, |window, _| {
        assert!(window.find_by_label("Cancel").visible());
    });
    click_label(&f, cx, "Delete voice channel");
    f.server
        .wait_for_nth("DELETE", "/api/v1/voice/rooms/r1", 1, WAIT);
}

#[gpui_kit::test]
fn a_refused_room_change_says_why(cx: &mut TestAppContext) {
    let fake = FakeConnector::default();
    let f = with_voice_and(cx, &fake, |server| {
        as_owner(server);
        server.route_reply(
            "DELETE",
            "/api/v1/voice/rooms/r1",
            Reply::problem(409, "Voice channel not found."),
        );
    });
    wait_drawn(&f, cx, "voice-room-r1-actions");
    click(&f, cx, "voice-room-r1-actions");
    wait_drawn(&f, cx, "voice-delete-room");
    click(&f, cx, "voice-delete-room");
    click_label(&f, cx, "Delete voice channel");
    labelled(&f, cx, "voice-manage-error", "Voice channel not found.");
}

#[gpui_kit::test]
fn each_person_plays_at_the_volume_you_set_and_it_is_kept(cx: &mut TestAppContext) {
    let fake = FakeConnector::automatic(vec![
        person("i-ann", "ann", false),
        person("i-me", "me", true),
    ]);
    let f = with_voice(cx, &fake);
    wait_drawn(&f, cx, "voice-room-r1");
    click(&f, cx, "voice-room-r1");
    labelled(&f, cx, "voice-status", "Voice connected");
    // Nobody sets their own volume.
    assert!(!drawn(&f, cx, "voice-volume-r1-0"));
    labelled(&f, cx, "voice-volume-r1-1", "Playback volume for ann");
    click(&f, cx, "voice-volume-r1-1");
    labelled(&f, cx, "voice-volume-value", "100%");
    // What dragging the slider does.
    let model = cx.update(|cx| voice::model(&f.session, cx));
    model.update(cx, |m, cx| m.set_volume("ann", 150, true, cx));
    labelled(&f, cx, "voice-volume-value", "150%");
    wait_asked(
        cx,
        &fake,
        Asked::Volumes(HashMap::from([("ann".to_string(), 150)])),
    );
    let config: ConfigDir = cx.update(|cx| f.session.read(cx).config.clone());
    let kept = config.section::<AccountVolumes>(VOLUMES_SECTION);
    assert_eq!(kept.values().next().unwrap().get("ann"), 150);
    click(&f, cx, "voice-volume-reset");
    wait_asked(cx, &fake, Asked::Volumes(HashMap::new()));
    labelled(&f, cx, "voice-volume-value", "100%");

    // The next call starts with the volumes set.
    model.update(cx, |m, cx| m.set_volume("ann", 40, true, cx));
    frame_do(&f, cx, ircord_app::ui::dialog::close);
    wait_gone(&f, cx, "voice-volume-value");
    click(&f, cx, "voice-leave");
    wait_asked(cx, &fake, Asked::Leave);
    labelled(&f, cx, "voice-room-r1", "Join voice in Lounge");
    click(&f, cx, "voice-room-r1");
    labelled(&f, cx, "voice-status", "Voice connected");
    let connects: Vec<_> = fake
        .asked()
        .into_iter()
        .filter_map(|a| match a {
            Asked::Connect(c) => Some(c),
            _ => None,
        })
        .collect();
    assert_eq!(
        connects[1].volumes,
        HashMap::from([("ann".to_string(), 40)])
    );
}

#[gpui_kit::test]
fn noise_suppression_and_gain_reach_the_call(cx: &mut TestAppContext) {
    let fake = FakeConnector::automatic(vec![person("i-me", "me", true)]);
    let f = with_voice(cx, &fake);
    wait_drawn(&f, cx, "voice-room-r1");
    click(&f, cx, "voice-room-r1");
    labelled(&f, cx, "voice-status", "Voice connected");
    click(&f, cx, "voice-settings");
    wait_drawn(&f, cx, "voice-noise-suppression-choice-2");
    // Off, Standard, Enhanced.
    click(&f, cx, "voice-noise-suppression-choice-2");
    let expected = AudioSettings {
        noise_suppression: NoiseSuppression::Enhanced,
        ..AudioSettings::default()
    };
    wait_asked(cx, &fake, Asked::Apply(expected.clone()));
    labelled(&f, cx, "voice-gain-value", "100%");
    let model = cx.update(|cx| voice::model(&f.session, cx));
    model.update(cx, |m, cx| {
        let settings = AudioSettings {
            gain: 180,
            ..m.settings.clone()
        };
        m.set_settings(settings, cx)
    });
    labelled(&f, cx, "voice-gain-value", "180%");
    let expected = AudioSettings {
        gain: 180,
        ..expected
    };
    wait_asked(cx, &fake, Asked::Apply(expected.clone()));
    let config: ConfigDir = cx.update(|cx| f.session.read(cx).config.clone());
    assert_eq!(config.section::<AudioSettings>(SECTION), expected);
}

#[gpui_kit::test]
fn the_microphone_test_records_privately_and_plays_back(cx: &mut TestAppContext) {
    let fake = FakeConnector::default();
    let f = with_voice_and(cx, &fake, |server| {
        server.route(
            "POST",
            "/api/v1/voice/rooms/r1/join",
            200,
            json!({"id": "echo1", "url": "wss://chat.example/voice", "token": "send",
                   "playbackToken": "listen"}),
        );
        server.route_reply("DELETE", "/api/v1/voice/sessions/echo1", Reply::empty());
    });
    wait_drawn(&f, cx, "voice-room-r1");
    let session = f.session.clone();
    cx.update(|cx| ircord_app::settings::open(&session, Some("voice-test"), cx));
    wait_drawn(&f, cx, "voice-test-start");
    click(&f, cx, "voice-test-start");
    f.server
        .wait_for_nth("POST", "/api/v1/voice/rooms/r1/join", 1, WAIT);
    let join = &f.server.requests_to("POST", "/api/v1/voice/rooms/r1/join")[0];
    assert_eq!(join.query_param("echo").as_deref(), Some("true"));
    let fake2 = fake.clone();
    wait(cx, "the test to start", move |_| {
        fake2.asked().iter().any(|a| matches!(a, Asked::Test(_)))
    });
    let Some(Asked::Test(request)) = fake.asked().first().cloned() else {
        panic!("tested first: {:?}", fake.asked())
    };
    assert_eq!(request.token, "send");
    assert_eq!(request.playback_token, "listen");
    assert_eq!(request.bitrate_kbps, 64);
    labelled(
        &f,
        cx,
        "voice-test-status",
        "Starting private microphone test…",
    );
    // A room cannot be joined meanwhile.
    labelled(&f, cx, "voice-test-cancel", "Cancel test");
    fake.report_test(TestEvent::Recording);
    labelled(
        &f,
        cx,
        "voice-test-status",
        "Speak now. Recording for four seconds…",
    );
    let recording = Recording {
        samples: Arc::new(vec![7; 480]),
        sample_rate: 48_000,
    };
    fake.report_test(TestEvent::Recorded(recording.clone()));
    wait_asked(
        cx,
        &fake,
        Asked::Play(recording.clone(), AudioSettings::default()),
    );
    f.server
        .wait_for_nth("DELETE", "/api/v1/voice/sessions/echo1", 1, WAIT);
    labelled(
        &f,
        cx,
        "voice-test-result",
        "Noise suppression was Standard. Echo cancellation was on.",
    );
    into_view(&f, cx, "voice-test-play");
    click(&f, cx, "voice-test-play");
    let fake2 = fake.clone();
    wait(cx, "a second playback", move |_| {
        fake2
            .asked()
            .iter()
            .filter(|a| matches!(a, Asked::Play(..)))
            .count()
            == 2
    });
}

#[gpui_kit::test]
fn a_cancelled_microphone_test_gives_its_place_back(cx: &mut TestAppContext) {
    let fake = FakeConnector::default();
    let f = with_voice_and(cx, &fake, |server| {
        server.route(
            "POST",
            "/api/v1/voice/rooms/r1/join",
            200,
            json!({"id": "echo1", "url": "wss://chat.example/voice", "token": "send",
                   "playbackToken": "listen"}),
        );
        server.route_reply("DELETE", "/api/v1/voice/sessions/echo1", Reply::empty());
    });
    wait_drawn(&f, cx, "voice-room-r1");
    let session = f.session.clone();
    cx.update(|cx| ircord_app::settings::open(&session, Some("voice-test"), cx));
    wait_drawn(&f, cx, "voice-test-start");
    click(&f, cx, "voice-test-start");
    let fake2 = fake.clone();
    wait(cx, "the test to start", move |_| {
        fake2.asked().iter().any(|a| matches!(a, Asked::Test(_)))
    });
    click(&f, cx, "voice-test-cancel");
    wait_asked(cx, &fake, Asked::CancelTest);
    f.server
        .wait_for_nth("DELETE", "/api/v1/voice/sessions/echo1", 1, WAIT);
    wait_drawn(&f, cx, "voice-test-start");
}

#[gpui_kit::test]
fn the_owner_controls_and_settings_pass_the_audit(cx: &mut TestAppContext) {
    let fake = FakeConnector::automatic(vec![
        person("i-ann", "ann", false),
        person("i-me", "me", true),
    ]);
    let f = with_voice_and(cx, &fake, as_owner);
    wait_drawn(&f, cx, "voice-room-r1-actions");
    let problems = cx
        .update_window(f.window, |_, window, cx| {
            crate::audit::audit("voice owner", window, cx)
        })
        .unwrap();
    assert!(problems.is_empty(), "{problems:#?}");
    let session = f.session.clone();
    cx.update(|cx| ircord_app::settings::open(&session, Some("voice-test"), cx));
    wait_drawn(&f, cx, "voice-test-start");
    let problems = cx
        .update_window(f.window, |_, window, cx| {
            crate::audit::audit("voice settings", window, cx)
        })
        .unwrap();
    assert!(problems.is_empty(), "{problems:#?}");
}

fn wait_gone(f: &Fixture, cx: &mut TestAppContext, id: &'static str) {
    let window = f.window;
    wait(cx, id, move |cx| {
        window
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                window.try_find(id).is_none()
            })
            .unwrap_or(false)
    });
}

/// Scroll the settings page until `id` sits inside it.
fn into_view(f: &Fixture, cx: &mut TestAppContext, id: &'static str) {
    for _ in 0..10 {
        let mut by = 0.0;
        frame_do(f, cx, |window, _| {
            let (Some(e), Some(pane)) = (window.try_find(id), window.try_find("settings-content"))
            else {
                return;
            };
            let (e, pane) = (e.bounds(), pane.bounds());
            if e.top() < pane.top() || e.bottom() > pane.bottom() {
                by = f32::from(pane.center().y - e.center().y);
            }
        });
        if by == 0.0 {
            return;
        }
        frame_do(f, cx, |window, cx| {
            window.scroll(
                "settings-content",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(by))),
                cx,
            )
        });
    }
}
