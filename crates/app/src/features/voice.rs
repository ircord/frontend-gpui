//! Voice channels: the server's rooms at the end of the sidebar's list, and
//! the call's controls at its foot, as the web client's `VoiceChannels.vue`
//! and `VoiceControls.vue` show them.
//!
//! - Shown when the server offers voice (`capabilities.voice`). The rooms
//!   are read when the workspace arrives and again on every `voice.updated`.
//! - A room lists who is in it; your own call lists the media server's view
//!   instead, with who is speaking. Clicking a room joins it, silent.
//! - The controls open and close the microphone, deafen, open Settings →
//!   Voice and leave.
//! - Each other person in your call plays at the volume you set for them
//!   (click them), kept on this device for your account.
//! - Server owners create rooms (the heading's plus) and edit or delete
//!   them (a room's menu: its "…" button, or a right click).
//!
//! The rules live in `ircord_client::voice::Voice`; this file runs the HTTP
//! calls and the media connection they ask for. The media layer is
//! `ircord_call::LiveKit` unless a test installs another with
//! [`use_connector`]. Device settings and the microphone test are
//! `settings::voice`.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::TestSupportExt;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::{Disableable, WindowExt};
use gpui_kit::component::{Icon, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;
use ircord_client::contract::Room;
use ircord_client::store::topic;
use ircord_client::voice::{
    self as rules, AccountVolumes, AudioSettings, BITRATES, Block, Call, CallState, Connect,
    Connector, Hangup, Joined, MediaEvent, Quality, SECTION, Test, TestEvent, TestRequest,
    VOLUMES_SECTION, Voice, VoiceError, Volumes,
};

use crate::features::channel_settings::choices;
use crate::registry::{self, SidebarCtx, Slot};
use crate::session::{Session, SessionEvent};
use crate::theme::{self, Theme};
use crate::ui;
use crate::ui::focus::Reachable;
use crate::ui::icon::{IconName, LucideIcon};

pub fn init(cx: &mut App) {
    registry::register(cx, |r| {
        r.sidebar_list
            .add(Slot::new("voice-channels", |ctx: &SidebarCtx, _, cx| {
                let model = model(&ctx.session, cx);
                let shown = {
                    let m = model.read(cx);
                    m.enabled(cx) && (!m.voice.rooms.is_empty() || m.can_manage(cx))
                };
                shown.then(|| rooms(&model, cx).into_any_element())
            }));
        // Above the connection indicator.
        r.sidebar_footer.add(
            Slot::new("voice-call", |ctx: &SidebarCtx, _, cx| {
                let model = model(&ctx.session, cx);
                model
                    .read(cx)
                    .voice
                    .active
                    .is_some()
                    .then(|| controls(&model, cx).into_any_element())
            })
            .order(-10)
            .at_bottom(),
        );
    });
}

/// The media layer calls go through.
struct Media(Arc<dyn Connector>);
impl Global for Media {}

/// Use `connector` for calls from now on (tests use a fake).
pub fn use_connector(cx: &mut App, connector: Arc<dyn Connector>) {
    cx.set_global(Media(connector));
}

/// The media layer: LiveKit on the session's runtime unless another was set.
pub(crate) fn connector(session: &Entity<Session>, cx: &mut App) -> Arc<dyn Connector> {
    if let Some(Media(connector)) = cx.try_global::<Media>() {
        return connector.clone();
    }
    let runtime = session.read(cx).runtime.handle().clone();
    let connector: Arc<dyn Connector> = Arc::new(ircord_call::LiveKit::new(runtime));
    cx.set_global(Media(connector.clone()));
    connector
}

// ---- The model ----

/// The one model, kept for the session it serves.
struct Current(Entity<VoiceModel>);
impl Global for Current {}

/// The voice model of `session`.
pub fn model(session: &Entity<Session>, cx: &mut App) -> Entity<VoiceModel> {
    if let Some(Current(model)) = cx.try_global::<Current>()
        && model.read(cx).session == *session
    {
        return model.clone();
    }
    let model = cx.new(|cx| VoiceModel::new(session.clone(), cx));
    cx.set_global(Current(model.clone()));
    model
}

pub struct VoiceModel {
    session: Entity<Session>,
    pub voice: Voice,
    pub settings: AudioSettings,
    /// How loud each person plays for this account.
    pub volumes: Volumes,
    /// What a room change or deletion by an owner failed with.
    pub manage_error: Option<String>,
    call: Option<Box<dyn Call>>,
    /// Reads the open call's events.
    _events: Option<Task<()>>,
    /// The microphone test under way, and the task reading its events.
    test: Option<Box<dyn Test>>,
    _test_events: Option<Task<()>>,
    /// Counts room list requests, so only the newest answer is used.
    rooms_asked: u64,
    _subscription: Subscription,
}

impl VoiceModel {
    fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event: &SessionEvent, cx| {
            match event {
                SessionEvent::Changed(changes)
                    if changes.reset || changes.touches(topic::VOICE) =>
                {
                    this.load_rooms(cx)
                }
                SessionEvent::Phase => {
                    // Signed out, or signed in again: no call carries over.
                    this.leave(cx);
                    this.cancel_test(cx);
                    this.voice.recording = None;
                    this.voice.rooms.clear();
                    this.volumes = this.read_volumes(cx);
                    this.load_rooms(cx);
                }
                _ => {}
            }
        });
        let settings = session.read(cx).config.section::<AudioSettings>(SECTION);
        let mut model = Self {
            session,
            voice: Voice::default(),
            settings,
            volumes: Volumes::default(),
            manage_error: None,
            call: None,
            _events: None,
            test: None,
            _test_events: None,
            rooms_asked: 0,
            _subscription: subscription,
        };
        model.volumes = model.read_volumes(cx);
        model.load_rooms(cx);
        model
    }

    /// Who the volumes are kept for: this account on this server.
    fn account_key(&self, cx: &App) -> Option<String> {
        let session = self.session.read(cx);
        let server = session.server()?.url().to_string();
        let account = session.client()?.read().user.account.clone();
        (!account.is_empty()).then(|| format!("{server}#{account}"))
    }

    fn read_volumes(&self, cx: &App) -> Volumes {
        let Some(key) = self.account_key(cx) else {
            return Volumes::default();
        };
        let mut all = self
            .session
            .read(cx)
            .config
            .section::<AccountVolumes>(VOLUMES_SECTION);
        all.remove(&key).unwrap_or_default()
    }

    /// `name`'s volume in your calls.
    pub fn volume(&self, name: &str) -> u16 {
        self.volumes.get(name)
    }

    /// Play `name` at `volume` percent from now on; `keep` writes it down
    /// (at the end of a drag, not at every step).
    pub fn set_volume(&mut self, name: &str, volume: i64, keep: bool, cx: &mut Context<Self>) {
        self.volumes.set(name, volume);
        if let Some(call) = &self.call {
            call.set_volumes(&self.volumes.map());
        }
        if keep && let Some(key) = self.account_key(cx) {
            let config = &self.session.read(cx).config;
            let mut all = config.section::<AccountVolumes>(VOLUMES_SECTION);
            all.insert(key, self.volumes.clone());
            if let Err(e) = config.save_section(VOLUMES_SECTION, &all) {
                log::warn!("voice volumes: {e}");
            }
        }
        cx.notify();
    }

    /// Whether this account may create, edit and delete rooms.
    pub fn can_manage(&self, cx: &App) -> bool {
        rules::can_manage(
            self.enabled(cx),
            crate::features::admin::is_owner(&self.session, cx),
        )
    }

    /// Create a room, or change `room`, as an owner entered it. The list
    /// follows on the server's `voice.updated`, and is read again here too.
    pub fn save_room(
        &mut self,
        room: Option<String>,
        name: &str,
        bitrate: i64,
        cx: &mut Context<Self>,
    ) {
        let (Some(client), Some(settings)) = (self.client(cx), rules::room_settings(name, bitrate))
        else {
            return;
        };
        self.manage_error = None;
        let task = client.request(move |api| async move {
            match room {
                Some(id) => api.update_voice_room(&id, &settings).await,
                None => api.create_voice_room(&settings).await,
            }
        });
        self.after_change(task, cx);
    }

    /// Delete the room `id` (its call ends).
    pub fn delete_room(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(client) = self.client(cx) else {
            return;
        };
        self.manage_error = None;
        let task = client.request(move |api| async move { api.delete_voice_room(&id).await });
        self.after_change(task, cx);
    }

    fn after_change<T: Send + 'static>(
        &mut self,
        task: tokio::task::JoinHandle<Result<T, ircord_client::api::ApiError>>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let answer = task.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(Ok(_)) => {}
                    Ok(Err(e)) => {
                        if let Some(client) = this.client(cx) {
                            crate::features::admin::refused(&client, &e, cx);
                        }
                        this.manage_error = Some(e.to_string());
                    }
                    Err(e) => this.manage_error = Some(e.to_string()),
                }
                this.load_rooms(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Start the microphone test, privately, in the first available room.
    pub fn start_test(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client(cx) else {
            return;
        };
        let Some((attempt, room)) = self.voice.start_test() else {
            return;
        };
        cx.notify();
        let id = room.id.clone();
        let task = client.request(move |api| async move { api.test_voice_room(&id).await });
        cx.spawn(async move |this, cx| {
            let answer = match task.await {
                Ok(answer) => answer,
                Err(e) => Err(ircord_client::api::ApiError::Network(e.to_string())),
            };
            let _ = this.update(cx, |this, cx| {
                match this.voice.test_joined(attempt, answer) {
                    Some(credential) => this.record(attempt, room.bitrate_kbps, credential, cx),
                    None => {
                        if let Some(late) = this.voice.test_release() {
                            this.release(late, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn record(
        &mut self,
        attempt: u64,
        bitrate_kbps: i64,
        credential: ircord_client::contract::Credential,
        cx: &mut Context<Self>,
    ) {
        let connector = connector(&self.session, cx);
        let (events, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let request = TestRequest {
            url: credential.url,
            token: credential.token,
            playback_token: credential.playback_token.unwrap_or_default(),
            bitrate_kbps,
            settings: self.settings.clone(),
        };
        self.test = Some(connector.test(request, events));
        self._test_events = Some(cx.spawn(async move |this, cx| {
            while let Some(event) = receiver.recv().await {
                let alive = this.update(cx, |this, cx| this.test_event(attempt, event, cx));
                if alive.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.test_event(attempt, TestEvent::Failed, cx)
            });
        }));
    }

    fn test_event(&mut self, attempt: u64, event: TestEvent, cx: &mut Context<Self>) {
        if let Some(credential) = self.voice.test_event(attempt, event) {
            self.test = None;
            self._test_events = None;
            if let Some(credential) = credential {
                self.release(credential, cx);
            }
            if let Some(recording) = self.voice.recording.clone() {
                connector(&self.session, cx).play(&recording, &self.settings);
            }
        }
        cx.notify();
    }

    /// Stop the microphone test, if one is running.
    pub fn cancel_test(&mut self, cx: &mut Context<Self>) {
        if let Some(credential) = self.voice.cancel_test() {
            if let Some(test) = self.test.take() {
                test.cancel();
            }
            self._test_events = None;
            if let Some(credential) = credential {
                self.release(credential, cx);
            }
            cx.notify();
        }
    }

    fn client(&self, cx: &App) -> Option<std::rc::Rc<ircord_client::Client>> {
        self.session.read(cx).client().cloned()
    }

    /// Whether the server offers voice to this account.
    pub fn enabled(&self, cx: &App) -> bool {
        self.client(cx)
            .is_some_and(|c| c.read().capabilities.voice == Some(true))
    }

    fn load_rooms(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client(cx) else {
            return;
        };
        if client.read().capabilities.voice != Some(true) {
            if let Some(hangup) = self.voice.set_rooms(Vec::new()) {
                self.hang_up(hangup, cx);
            }
            return;
        }
        // Answers can overtake each other; only the newest request's counts.
        self.rooms_asked += 1;
        let asked = self.rooms_asked;
        let task = client.request(|api| async move { api.voice_rooms().await });
        cx.spawn(async move |this, cx| {
            let rooms = task.await;
            let _ = this.update(cx, |this, cx| {
                if asked != this.rooms_asked {
                    return;
                }
                match rooms {
                    Ok(Ok(rooms)) => {
                        if let Some(hangup) = this.voice.set_rooms(rooms) {
                            this.hang_up(hangup, cx);
                        }
                    }
                    Ok(Err(e)) => log::warn!("voice rooms: {e}"),
                    Err(e) => log::warn!("voice rooms: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Join the room `id`, silent.
    pub fn join(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(room) = self.voice.rooms.iter().find(|r| r.id == id).cloned() else {
            return;
        };
        let Some(client) = self.client(cx) else {
            return;
        };
        let Some(attempt) = self.voice.join(&room) else {
            return;
        };
        cx.notify();
        let id = room.id.clone();
        let task = client.request(move |api| async move { api.join_voice_room(&id).await });
        cx.spawn(async move |this, cx| {
            let answer = match task.await {
                Ok(answer) => answer,
                Err(e) => Err(ircord_client::api::ApiError::Network(e.to_string())),
            };
            let _ = this.update(cx, |this, cx| {
                match this.voice.joined(attempt, answer) {
                    Joined::Connect(credential) => {
                        this.connect(attempt, room.bitrate_kbps, credential, cx)
                    }
                    Joined::Release(credential) => this.release(credential, cx),
                    Joined::Refused => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn connect(
        &mut self,
        attempt: u64,
        bitrate_kbps: i64,
        credential: ircord_client::contract::Credential,
        cx: &mut Context<Self>,
    ) {
        let connector = connector(&self.session, cx);
        let (events, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let request = Connect {
            url: credential.url,
            token: credential.token,
            bitrate_kbps,
            settings: self.settings.clone(),
            volumes: self.volumes.map(),
        };
        self.call = Some(connector.connect(request, events));
        self._events = Some(cx.spawn(async move |this, cx| {
            while let Some(event) = receiver.recv().await {
                let alive = this.update(cx, |this, cx| this.media(attempt, event, cx));
                if alive.is_err() {
                    return;
                }
            }
            // The media layer went away without a word (its task ended):
            // the call is over. After a hangup this task is dropped first,
            // and a call that already ended ignores it.
            let _ = this.update(cx, |this, cx| this.media(attempt, MediaEvent::Ended, cx));
        }));
    }

    fn media(&mut self, attempt: u64, event: MediaEvent, cx: &mut Context<Self>) {
        if let Some(hangup) = self.voice.media(attempt, event) {
            self.hang_up(hangup, cx);
        }
        cx.notify();
    }

    /// Leave the call, if there is one.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        if let Some(hangup) = self.voice.leave() {
            self.hang_up(hangup, cx);
            cx.notify();
        }
    }

    fn hang_up(&mut self, hangup: Hangup, cx: &mut Context<Self>) {
        if let Some(call) = self.call.take() {
            call.leave();
        }
        self._events = None;
        if let Some(credential) = hangup.credential {
            self.release(credential, cx);
        }
    }

    /// Give a reservation back; the server ends it on its own if this fails.
    fn release(&self, credential: String, cx: &App) {
        if let Some(client) = self.client(cx) {
            drop(client.request(move |api| async move { api.leave_voice_room(&credential).await }));
        }
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = self.voice.toggle_mute() {
            match &self.call {
                Some(call) => call.set_microphone(open),
                None => self.voice.changing_microphone = false,
            }
            cx.notify();
        }
    }

    pub fn toggle_deafen(&mut self, cx: &mut Context<Self>) {
        if let Some(deafen) = self.voice.toggle_deafen() {
            if let Some(call) = &self.call {
                if deafen.close_microphone {
                    call.set_microphone(false);
                }
                call.set_deafened(deafen.deafened);
            }
            cx.notify();
        }
    }

    /// Use `settings` from now on, in the call too, and keep them on this device.
    pub fn set_settings(&mut self, settings: AudioSettings, cx: &mut Context<Self>) {
        if settings == self.settings {
            return;
        }
        if let Some(call) = &self.call {
            call.apply(&settings);
        }
        if let Err(e) = self
            .session
            .read(cx)
            .config
            .save_section(SECTION, &settings)
        {
            log::warn!("voice settings: {e}");
        }
        self.settings = settings;
        cx.notify();
    }
}

/// Play the last microphone test's recording again.
pub fn play_recording(model: &Entity<VoiceModel>, cx: &mut App) {
    let (session, recording, settings) = {
        let m = model.read(cx);
        (
            m.session.clone(),
            m.voice.recording.clone(),
            m.settings.clone(),
        )
    };
    if let Some(recording) = recording {
        connector(&session, cx).play(&recording, &settings);
    }
}

// ---- The rooms ----

fn rooms(model: &Entity<VoiceModel>, cx: &mut App) -> impl IntoElement + use<> {
    let theme = theme::get(cx).clone();
    let manage = model.read(cx).can_manage(cx);
    let m = model.read(cx);
    let voice = &m.voice;
    let heading = div()
        .pt_3()
        .pb_1()
        .px_1()
        .flex()
        .items_center()
        .justify_between()
        .gap_1()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.muted)
                .truncate()
                .child(t!("voice-channels")),
        )
        .when(manage, |d| {
            let model = model.clone();
            d.child(ui::icon::button(
                "voice-create",
                IconName::Plus,
                t!("voice-create-room"),
                &theme,
                move |_, window, cx| open_editor(&model, None, window, cx),
            ))
        });
    let mut list = div()
        .id("voice-channels")
        .test_support()
        .role(Role::Group)
        .aria_label(t!("voice-channels"))
        .flex()
        .flex_col()
        .gap_0p5()
        .child(heading);
    for room in &voice.rooms {
        list = list.child(room_row(model, voice, room, manage, &theme));
        if voice.is_active(&room.id) {
            let people = voice
                .participants
                .iter()
                .map(|p| Person {
                    name: p.name.clone(),
                    speaking: voice.speaking(&p.identity),
                    volume: (!p.local).then(|| m.volume(&p.name)),
                })
                .collect::<Vec<_>>();
            if !people.is_empty() {
                list = list.child(roster(model, &room.id, &room.name, people, &theme));
            }
        } else if !room.participants.is_empty() {
            let people = room
                .participants
                .iter()
                .map(|name| Person {
                    name: name.clone(),
                    speaking: false,
                    volume: None,
                })
                .collect();
            list = list.child(roster(model, &room.id, &room.name, people, &theme));
        }
    }
    if manage && voice.rooms.is_empty() {
        list = list.child(
            div()
                .id("voice-no-rooms")
                .test_support()
                .role(Role::Note)
                .aria_label(t!("voice-no-rooms"))
                .px_2()
                .py_1()
                .text_xs()
                .text_color(theme.muted)
                .child(t!("voice-no-rooms")),
        );
    }
    if let Some(error) = m.manage_error.clone() {
        list = list.child(
            div()
                .id("voice-manage-error")
                .test_support()
                .role(Role::Status)
                .aria_label(SharedString::from(error.clone()))
                .px_2()
                .py_1()
                .text_xs()
                .text_color(theme.danger)
                .child(error),
        );
    }
    if let Some(error) = voice.error.as_ref().filter(|_| voice.active.is_none()) {
        list = list.child(error_line("voice-join-error", error, &theme));
    }
    list
}

fn room_row(
    model: &Entity<VoiceModel>,
    voice: &Voice,
    room: &Room,
    manage: bool,
    theme: &Theme,
) -> AnyElement {
    let active = voice.is_active(&room.id);
    let block = (!active).then(|| voice.block(room)).flatten();
    let reason = block.map(|b| match b {
        Block::Full => t!("voice-full-reason"),
        Block::Unavailable => t!("voice-unavailable-reason"),
        Block::OtherCall => t!("voice-other-call-reason"),
        Block::Testing => t!("voice-testing-reason"),
    });
    let tag = match block {
        Some(Block::Full) => Some(t!("voice-full")),
        Some(Block::Unavailable) => Some(t!("voice-unavailable")),
        _ => None,
    };
    let label: SharedString = if active {
        t!("voice-in-room", room = room.name).into()
    } else {
        t!("voice-join", room = room.name).into()
    };
    let (model2, id) = (model.clone(), room.id.clone());
    let button = div()
        .id(ElementId::Name(format!("voice-room-{}", room.id).into()))
        .test_support()
        .role(Role::Button)
        .reachable(theme)
        .aria_label(label)
        .when_some(reason, |d, reason| {
            d.aria_description(reason)
                .tooltip(ui::tooltip::text(reason))
        })
        .when(active, |d| d.aria_selected(true))
        .flex_1()
        .min_w_0()
        .px_2()
        .py_1()
        .rounded_md()
        .flex()
        .items_center()
        .gap_2()
        .text_sm()
        .text_color(if active { theme.text } else { theme.muted })
        .when(active, |d| {
            d.bg(theme.selected).font_weight(FontWeight::MEDIUM)
        })
        .when(!active && block.is_none(), |d| {
            d.cursor_pointer().hover({
                let (hover, text) = (theme.hover, theme.text);
                move |d| d.bg(hover).text_color(text)
            })
        })
        .child(ui::icon::icon(
            LucideIcon::Volume2,
            if active { theme.online } else { theme.faint },
        ))
        .child(div().flex_1().min_w_0().truncate().child(room.name.clone()))
        .children(tag.map(|tag| {
            div()
                .id(ElementId::Name(
                    format!("voice-room-{}-tag", room.id).into(),
                ))
                .test_support()
                .aria_label(tag)
                .flex_none()
                .text_xs()
                .text_color(theme.faint)
                .child(tag)
        }))
        .on_click(move |_, _, cx| {
            if block.is_none() && !active {
                model2.update(cx, |m, cx| m.join(&id, cx));
            }
        });
    let row = div()
        .id(ElementId::Name(
            format!("voice-room-row-{}", room.id).into(),
        ))
        .flex()
        .items_center()
        .gap_0p5()
        .child(button);
    if !manage {
        return row.into_any_element();
    }
    let menu = {
        let (model, room) = (model.clone(), room.clone());
        move |menu: PopupMenu, _: &mut Window, cx: &mut Context<PopupMenu>| {
            room_menu(menu, &model, &room, cx)
        }
    };
    let actions = Button::new(ElementId::Name(
        format!("voice-room-{}-actions", room.id).into(),
    ))
    .ghost()
    .xsmall()
    .icon(IconName::Ellipsis)
    .accessibility_label(SharedString::from(t!(
        "voice-room-actions",
        room = room.name
    )))
    .tooltip(SharedString::from(t!(
        "voice-room-actions",
        room = room.name
    )))
    .dropdown_menu(menu.clone());
    row.child(actions).context_menu(menu).into_any_element()
}

/// A room's menu for server owners: edit it, or delete it.
fn room_menu(
    menu: PopupMenu,
    model: &Entity<VoiceModel>,
    room: &Room,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let danger = theme::get(cx).danger;
    let (edit_model, edit_room) = (model.clone(), room.clone());
    let (delete_model, delete_room) = (model.clone(), room.clone());
    let delete_label: SharedString = t!("voice-delete-room").into();
    menu.item(PopupMenuItem::label(room.name.clone()))
        .separator()
        .item(
            PopupMenuItem::element(move |_, _| {
                div()
                    .id("voice-edit-room")
                    .test_support()
                    .role(Role::MenuItem)
                    .aria_label(t!("voice-edit-room"))
                    .child(t!("voice-edit-room"))
            })
            .icon(Icon::from(LucideIcon::Pencil))
            .on_click(move |_, window, cx| {
                open_editor(&edit_model, Some(edit_room.clone()), window, cx)
            }),
        )
        .item(
            PopupMenuItem::element(move |_, _| {
                div()
                    .id("voice-delete-room")
                    .test_support()
                    .role(Role::MenuItem)
                    .aria_label(delete_label.clone())
                    .text_color(danger)
                    .child(delete_label.clone())
            })
            .icon(Icon::new(IconName::Delete).xsmall().text_color(danger))
            .on_click(move |_, window, cx| confirm_delete(&delete_model, &delete_room, window, cx)),
        )
}

fn confirm_delete(model: &Entity<VoiceModel>, room: &Room, window: &mut Window, cx: &mut App) {
    let (model, id) = (model.clone(), room.id.clone());
    ui::confirm::confirm(
        window,
        cx,
        ui::confirm::Confirm {
            title: t!("voice-delete-title", room = room.name).into(),
            body: t!("voice-delete-body").into(),
            ok: t!("voice-delete-room").into(),
            danger: true,
        },
        move |_, cx| model.update(cx, |m, cx| m.delete_room(id.clone(), cx)),
    );
}

/// The room editor: a new room when `room` is `None`.
fn open_editor(model: &Entity<VoiceModel>, room: Option<Room>, window: &mut Window, cx: &mut App) {
    let input = cx.new(|cx| {
        let mut state = InputState::new(window, cx);
        if let Some(room) = &room {
            state.set_value(room.name.clone(), window, cx);
        }
        state
    });
    let bitrate = Rc::new(Cell::new(rules::editor_bitrate(room.as_ref())));
    let focus = Cell::new(true);
    let (title, ok) = match room {
        Some(_) => (t!("voice-edit-room"), t!("voice-save-room")),
        None => (t!("voice-create-room"), t!("voice-create-action")),
    };
    let model = model.clone();
    let id = room.map(|r| r.id);
    window.open_alert_dialog(cx, move |dialog, window, cx| {
        if focus.replace(false) {
            input.focus_handle(cx).focus(window, cx);
        }
        let theme = theme::get(cx).clone();
        let options: Vec<(i64, SharedString)> = BITRATES
            .iter()
            .map(|b| (*b, SharedString::from(t!("voice-bitrate", bitrate = *b))))
            .collect();
        let picker = {
            let bitrate = bitrate.clone();
            choices(
                "voice-room-bitrate",
                t!("voice-bitrate-label"),
                options,
                bitrate.get(),
                true,
                move |b, window, _| {
                    bitrate.set(b);
                    window.refresh();
                },
            )
        };
        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted)
                    .child(t!("voice-room-access")),
            )
            .child(ui::field::field(
                t!("voice-room-name"),
                Input::new(&input)
                    .id("voice-room-name")
                    .aria_label(t!("voice-room-name")),
                &theme,
            ))
            .child(ui::field::field(t!("voice-bitrate-label"), picker, &theme))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted)
                    .child(t!("voice-bitrate-help")),
            );
        let (input, bitrate, model, id) =
            (input.clone(), bitrate.clone(), model.clone(), id.clone());
        dialog
            .title(title)
            .description(body)
            .ok_text(ok)
            .cancel_text(t!("core-cancel"))
            .show_cancel(true)
            .on_ok(move |_, _, cx| {
                let name = input.read(&*cx).value().to_string();
                if rules::room_settings(&name, bitrate.get()).is_none() {
                    // Nothing to save yet: the dialog stays.
                    return false;
                }
                model.update(cx, |m, cx| {
                    m.save_room(id.clone(), &name, bitrate.get(), cx)
                });
                true
            })
    });
}

/// Someone listed under a room.
struct Person {
    name: String,
    speaking: bool,
    /// Their volume, for someone else in your own call.
    volume: Option<u16>,
}

/// Who is in a room, under it. In your call, clicking someone else sets
/// how loud they play.
fn roster(
    model: &Entity<VoiceModel>,
    room: &str,
    name: &str,
    people: Vec<Person>,
    theme: &Theme,
) -> impl IntoElement + use<> {
    let mut list = div()
        .id(ElementId::Name(format!("voice-roster-{room}").into()))
        .test_support()
        .role(Role::List)
        .aria_label(SharedString::from(t!("voice-people", room = name)))
        .ml_5()
        .pl_3()
        .border_l_1()
        .border_color(theme.border)
        .flex()
        .flex_col()
        .gap_0p5()
        .py_0p5();
    for (i, person) in people.into_iter().enumerate() {
        let label: SharedString = if person.speaking {
            t!("voice-speaking", name = person.name.as_str()).into()
        } else {
            person.name.clone().into()
        };
        let mut row = div()
            .id(ElementId::Name(format!("voice-person-{room}-{i}").into()))
            .test_support()
            .role(Role::ListItem)
            .aria_label(label)
            .flex()
            .items_center()
            .gap_2()
            .text_xs()
            .text_color(if person.speaking {
                theme.text
            } else {
                theme.muted
            })
            .child(
                div()
                    .rounded_full()
                    .border_1()
                    .border_color(if person.speaking {
                        theme.online
                    } else {
                        hsla(0., 0., 0., 0.)
                    })
                    .child(ui::avatar::avatar(&person.name, None, px(18.), theme)),
            )
            .child(div().min_w_0().truncate().child(person.name.clone()));
        if let Some(volume) = person.volume {
            let title: SharedString = t!("voice-volume-title", name = person.name.as_str()).into();
            let (model, who) = (model.clone(), person.name.clone());
            row = row.child(
                div()
                    .id(ElementId::Name(format!("voice-volume-{room}-{i}").into()))
                    .test_support()
                    .role(Role::Button)
                    .reachable(theme)
                    .aria_label(title.clone())
                    .tooltip(ui::tooltip::text(title))
                    .ml_auto()
                    .px_1()
                    .rounded_md()
                    .flex()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .hover({
                        let hover = theme.hover;
                        move |d| d.bg(hover)
                    })
                    .when(volume != 100, |d| {
                        d.child(t!("voice-percent", value = volume as i64))
                    })
                    .child(ui::icon::icon(LucideIcon::Volume2, theme.faint))
                    .on_click(move |_, window, cx| open_volume(&model, who.clone(), window, cx)),
            );
        }
        list = list.child(row);
    }
    list
}

/// How loud `name` plays: a slider from silent to twice as loud, and back
/// to 100%.
fn open_volume(model: &Entity<VoiceModel>, name: String, window: &mut Window, cx: &mut App) {
    let value = model.read(cx).volume(&name);
    let state = cx.new(|_| {
        SliderState::new()
            .min(0.)
            .max(rules::MAX_LEVEL as f32)
            .step(1.)
            .default_value(value as f32)
    });
    let events = {
        let (model, name) = (model.clone(), name.clone());
        cx.subscribe(&state, move |_, event: &SliderEvent, cx| {
            let (at, keep) = match event {
                SliderEvent::Change(at) => (at, false),
                SliderEvent::Release(at) => (at, true),
            };
            let level = at.end().round() as i64;
            model.update(cx, |m, cx| m.set_volume(&name, level, keep, cx));
        })
    };
    let title: SharedString = t!("voice-volume-title", name = name.as_str()).into();
    let model = model.clone();
    ui::dialog::open(window, cx, title.clone(), move |dialog, _, cx| {
        let _ = &events;
        let theme = theme::get(cx).clone();
        let shown = model.read(cx).volume(&name);
        let reset = {
            let (model, name, state) = (model.clone(), name.clone(), state.clone());
            Button::new("voice-volume-reset")
                .ghost()
                .small()
                .label(t!("voice-reset-volume"))
                .accessibility_label(t!("voice-reset-volume"))
                .disabled(shown == 100)
                .on_click(move |_, window, cx| {
                    state.update(cx, |s, cx| s.set_value(100., window, cx));
                    model.update(cx, |m, cx| m.set_volume(&name, 100, true, cx));
                })
        };
        dialog.w(px(360.)).child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .id("voice-volume-track")
                                .test_support()
                                .flex_1()
                                .child(
                                    Slider::new(&state)
                                        .accessibility_label(title.clone())
                                        .bg(theme.accent)
                                        .text_color(theme.main),
                                ),
                        )
                        .child(
                            div()
                                .id("voice-volume-value")
                                .test_support()
                                .role(Role::Status)
                                .aria_label(SharedString::from(t!(
                                    "voice-percent",
                                    value = shown as i64
                                )))
                                .min_w(px(44.))
                                .text_sm()
                                .text_color(theme.muted)
                                .child(t!("voice-percent", value = shown as i64)),
                        ),
                )
                .child(div().flex().child(reset)),
        )
    });
}

fn error_text(error: &VoiceError) -> SharedString {
    match error {
        VoiceError::Join(detail) => detail.clone().into(),
        VoiceError::ConnectFailed => t!("voice-connect-failed").into(),
        VoiceError::ConnectionEnded => t!("voice-connection-ended").into(),
        VoiceError::MicrophoneFailed => t!("voice-microphone-failed").into(),
        VoiceError::AudioUnavailable => t!("voice-audio-unavailable").into(),
    }
}

fn error_line(id: &'static str, error: &VoiceError, theme: &Theme) -> impl IntoElement + use<> {
    let text = error_text(error);
    let calm = matches!(error, VoiceError::ConnectionEnded);
    div()
        .id(id)
        .test_support()
        .role(Role::Status)
        .aria_label(text.clone())
        .px_2()
        .py_1()
        .text_xs()
        .text_color(if calm { theme.muted } else { theme.danger })
        .child(text)
}

// ---- The call ----

fn controls(model: &Entity<VoiceModel>, cx: &mut App) -> impl IntoElement + use<> {
    let theme = theme::get(cx).clone();
    let m = model.read(cx);
    let voice = &m.voice;
    let room = voice
        .active
        .as_ref()
        .map(|r| r.name.clone())
        .unwrap_or_default();
    let status: SharedString = match voice.state {
        CallState::Joining | CallState::Idle => t!("voice-joining").into(),
        CallState::Reconnecting => t!("voice-reconnecting").into(),
        CallState::Connected if voice.deafened => t!("voice-deafened-status").into(),
        CallState::Connected => t!("voice-connected").into(),
    };
    let connected = voice.state == CallState::Connected;
    let quality: SharedString = t!(
        "voice-quality-detail",
        quality = match voice.quality {
            Some(Quality::Excellent) => t!("voice-quality-excellent"),
            Some(Quality::Good) => t!("voice-quality-good"),
            Some(Quality::Poor) => t!("voice-quality-poor"),
            Some(Quality::Lost) => t!("voice-quality-lost"),
            None => t!("voice-quality-unknown"),
        },
        bitrate = voice
            .active
            .as_ref()
            .map_or(rules::DEFAULT_BITRATE, |r| r.bitrate_kbps)
    )
    .into();
    let weak = matches!(voice.quality, Some(Quality::Poor | Quality::Lost));
    let can_mute = connected && !voice.changing_microphone && !voice.deafened;
    let can_deafen = connected && !voice.changing_microphone;
    let error = voice.error.clone();
    let (muted, deafened) = (voice.muted, voice.deafened);
    let session = m.session.clone();
    let row = div()
        .flex()
        .items_center()
        .justify_between()
        .gap_0p5()
        .child(toggle(
            "voice-mute",
            if muted {
                LucideIcon::MicOff
            } else {
                LucideIcon::Mic
            },
            if muted {
                t!("voice-unmute")
            } else {
                t!("voice-mute")
            },
            muted,
            can_mute,
            &theme,
            {
                let model = model.clone();
                move |cx| model.update(cx, |m, cx| m.toggle_mute(cx))
            },
        ))
        .child(toggle(
            "voice-deafen",
            if deafened {
                LucideIcon::HeadphoneOff
            } else {
                LucideIcon::Headphones
            },
            if deafened {
                t!("voice-undeafen")
            } else {
                t!("voice-deafen")
            },
            deafened,
            can_deafen,
            &theme,
            {
                let model = model.clone();
                move |cx| model.update(cx, |m, cx| m.toggle_deafen(cx))
            },
        ))
        .child(ui::icon::button(
            "voice-settings",
            IconName::Settings,
            t!("voice-settings"),
            &theme,
            move |_, _, cx| crate::settings::open(&session, Some("voice-microphone"), cx),
        ))
        .child(
            div()
                .id("voice-leave")
                .test_support()
                .role(Role::Button)
                .reachable(&theme)
                .aria_label(t!("voice-leave"))
                .tooltip(ui::tooltip::text(t!("voice-leave")))
                .p_1()
                .rounded_md()
                .cursor_pointer()
                .hover({
                    let hover = theme.hover;
                    move |d| d.bg(hover)
                })
                .child(ui::icon::icon(LucideIcon::PhoneOff, theme.danger))
                .on_click({
                    let model = model.clone();
                    move |_, _, cx| model.update(cx, |m, cx| m.leave(cx))
                }),
        );
    div()
        .id("voice-call")
        .test_support()
        .role(Role::Group)
        .aria_label(t!("voice-call-controls"))
        .mx_2()
        .mb_1()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .bg(theme.main)
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(ui::icon::icon(
                    LucideIcon::AudioLines,
                    if connected {
                        theme.online
                    } else {
                        theme.warning
                    },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .id("voice-status")
                                .test_support()
                                .role(Role::Status)
                                .aria_label(status.clone())
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .truncate()
                                .child(status),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted)
                                .truncate()
                                .child(room),
                        ),
                )
                .child(
                    div()
                        .id("voice-quality")
                        .test_support()
                        .role(Role::Image)
                        .aria_label(quality.clone())
                        .tooltip(ui::tooltip::text(quality))
                        .flex_none()
                        .child(ui::icon::icon(
                            if weak {
                                LucideIcon::SignalLow
                            } else {
                                LucideIcon::Signal
                            },
                            if weak { theme.warning } else { theme.muted },
                        )),
                ),
        )
        .child(row)
        .children(error.map(|e| error_line("voice-call-error", &e, &theme)))
}

/// A button that is on or off (mute, deafen).
#[allow(clippy::too_many_arguments)]
fn toggle(
    id: &'static str,
    icon: LucideIcon,
    label: &'static str,
    on: bool,
    enabled: bool,
    theme: &Theme,
    run: impl Fn(&mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .reachable(theme)
        .aria_label(label)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .tooltip(ui::tooltip::text(label))
        .p_1()
        .rounded_md()
        .when(on, |d| d.border_1().border_color(theme.control_border))
        .when(enabled, |d| {
            d.cursor_pointer().hover({
                let hover = theme.hover;
                move |d| d.bg(hover)
            })
        })
        .child(ui::icon::icon(
            icon,
            if !enabled {
                theme.faint
            } else if on {
                theme.warning
            } else {
                theme.text
            },
        ))
        .on_click(move |_, _, cx| {
            if enabled {
                run(cx)
            }
        })
}
