//! Settings → Voice: the microphone and speaker voice channels use, the
//! microphone's processing (noise suppression, echo cancellation, automatic
//! gain, gain) and the microphone test, as the web client's
//! `VoiceVideoSettings.vue`. They are kept on this device
//! (`ircord_client::voice::AudioSettings`) and apply at once, to a call
//! under way too.
//!
//! The devices are read from the media layer when the section is drawn,
//! off the UI thread (opening the system's sound devices can take a
//! moment), and read again when it is next drawn after five seconds.

use std::time::{Duration, Instant};

use gpui_kit::TestSupportExt;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;
use ircord_client::voice::{
    AudioSettings, Device, Devices, MAX_LEVEL, NoiseSuppression, TestBlock, TestError, TestState,
};

use super::row;
use crate::features::channel_settings::choices;
use crate::features::voice;
use crate::registry::{self, SettingsCtx, SettingsGroup, SettingsRow, SettingsSection};
use crate::theme::{self, Theme};

pub fn init(cx: &mut App) {
    registry::register(cx, |r| {
        r.settings_sections.add(
            SettingsSection::new("voice", t!("voice-settings-title"), render)
                .group(SettingsGroup::App)
                // After Notifications and before This device, as the web's
                // "Voice & video".
                .order(33)
                .keywords(t!("voice-settings-keywords").split(", "))
                .row(
                    SettingsRow::new("voice-microphone", t!("voice-microphone"))
                        .description(t!("voice-microphone-help"))
                        .keywords(t!("voice-microphone-keywords")),
                )
                .row(
                    SettingsRow::new("voice-speaker", t!("voice-speaker"))
                        .description(t!("voice-speaker-help"))
                        .keywords(t!("voice-speaker-keywords")),
                )
                .row(
                    SettingsRow::new("voice-echo-cancellation", t!("voice-echo-cancellation"))
                        .description(t!("voice-echo-cancellation-help"))
                        .keywords(t!("voice-echo-cancellation-keywords")),
                )
                .row(
                    SettingsRow::new("voice-noise-suppression", t!("voice-noise-suppression"))
                        .description(t!("voice-noise-suppression-help"))
                        .keywords(t!("voice-noise-suppression-keywords")),
                )
                .row(
                    SettingsRow::new("voice-auto-gain", t!("voice-auto-gain"))
                        .description(t!("voice-auto-gain-help"))
                        .keywords(t!("voice-auto-gain-keywords")),
                )
                .row(
                    SettingsRow::new("voice-gain", t!("voice-gain"))
                        .description(t!("voice-gain-help"))
                        .keywords(t!("voice-gain-keywords")),
                )
                .row(
                    SettingsRow::new("voice-test", t!("voice-test"))
                        .description(t!("voice-test-help"))
                        .keywords(t!("voice-test-keywords")),
                ),
        );
    });
}

/// The devices last read and when, and whether a read is under way.
#[derive(Default)]
struct DeviceList {
    devices: Option<Devices>,
    read_at: Option<Instant>,
    reading: bool,
}
impl Global for DeviceList {}

/// How long a read of the devices holds: a headset plugged in meanwhile
/// appears the next time the section is drawn after that.
const DEVICES_FRESH: Duration = Duration::from_secs(5);

fn read_devices(ctx: &SettingsCtx, cx: &mut App) {
    let list = cx.default_global::<DeviceList>();
    if list.reading || list.read_at.is_some_and(|at| at.elapsed() < DEVICES_FRESH) {
        return;
    }
    list.reading = true;
    let connector = voice::connector(&ctx.session, cx);
    let task = cx.background_spawn(async move { connector.devices() });
    cx.spawn(async move |cx| {
        let devices = task.await;
        cx.update(|cx| {
            let list = cx.global_mut::<DeviceList>();
            list.reading = false;
            list.read_at = Some(Instant::now());
            list.devices = Some(devices);
            cx.refresh_windows();
        });
    })
    .detach();
}

fn render(ctx: &SettingsCtx, window: &mut Window, cx: &mut App) -> AnyElement {
    read_devices(ctx, cx);
    let theme = theme::get(cx).clone();
    let model = voice::model(&ctx.session, cx);
    let settings = model.read(cx).settings.clone();
    let devices = cx.global::<DeviceList>().devices.clone();
    let update = |change: fn(&mut AudioSettings, Option<String>, bool)| {
        let model = model.clone();
        move |value: Option<String>, on: bool, cx: &mut App| {
            model.update(cx, |m, cx| {
                let mut settings = m.settings.clone();
                change(&mut settings, value, on);
                m.set_settings(settings, cx);
            });
            super::saved(cx);
            cx.refresh_windows();
        }
    };
    let set_microphone = update(|s, id, _| s.microphone = id);
    let set_speaker = update(|s, id, _| s.speaker = id);
    let set_echo = update(|s, _, on| s.echo_cancellation = on);
    let set_auto_gain = update(|s, _, on| s.auto_gain = on);
    let noise = {
        let model = model.clone();
        choices(
            "voice-noise-suppression-choice",
            t!("voice-noise-suppression"),
            vec![
                (NoiseSuppression::Off, t!("voice-noise-off").into()),
                (
                    NoiseSuppression::Standard,
                    t!("voice-noise-standard").into(),
                ),
                (
                    NoiseSuppression::Enhanced,
                    t!("voice-noise-enhanced").into(),
                ),
            ],
            settings.noise_suppression,
            true,
            move |mode, _, cx| {
                model.update(cx, |m, cx| {
                    let mut settings = m.settings.clone();
                    settings.noise_suppression = mode;
                    m.set_settings(settings, cx);
                });
                super::saved(cx);
                cx.refresh_windows();
            },
        )
    };
    let gain = gain_slider(&model, settings.gain, window, cx);
    let test = test_control(&model, &theme, cx);
    div()
        .id("voice-settings-page")
        .test_support()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .text_sm()
                .text_color(theme.muted)
                .child(t!("voice-applies-now")),
        )
        .child(row(
            ctx,
            "voice-microphone",
            t!("voice-microphone"),
            Some(t!("voice-microphone-help").into()),
            device_choice(
                "voice-microphone-choice",
                t!("voice-microphone"),
                devices.as_ref().map(|d| d.microphones.as_slice()),
                settings.microphone.clone(),
                &theme,
                set_microphone,
            ),
            &theme,
        ))
        .child(row(
            ctx,
            "voice-speaker",
            t!("voice-speaker"),
            Some(t!("voice-speaker-help").into()),
            device_choice(
                "voice-speaker-choice",
                t!("voice-speaker"),
                devices.as_ref().map(|d| d.speakers.as_slice()),
                settings.speaker.clone(),
                &theme,
                set_speaker,
            ),
            &theme,
        ))
        .child(row(
            ctx,
            "voice-noise-suppression",
            t!("voice-noise-suppression"),
            Some(t!("voice-noise-suppression-help").into()),
            noise,
            &theme,
        ))
        .child(switch_row(
            ctx,
            "voice-echo-cancellation",
            t!("voice-echo-cancellation"),
            t!("voice-echo-cancellation-help"),
            settings.echo_cancellation,
            &theme,
            set_echo,
        ))
        .child(switch_row(
            ctx,
            "voice-auto-gain",
            t!("voice-auto-gain"),
            t!("voice-auto-gain-help"),
            settings.auto_gain,
            &theme,
            set_auto_gain,
        ))
        .child(row(
            ctx,
            "voice-gain",
            t!("voice-gain"),
            Some(t!("voice-gain-help").into()),
            gain,
            &theme,
        ))
        .child(row(
            ctx,
            "voice-test",
            t!("voice-test"),
            Some(test.description),
            test.control,
            &theme,
        ))
        .children(test.status)
        .into_any_element()
}

/// The system default, then each device; a chosen device that is not
/// connected stays listed, so it can be seen and changed.
fn device_choice(
    id: &'static str,
    label: &'static str,
    devices: Option<&[Device]>,
    chosen: Option<String>,
    theme: &Theme,
    pick: impl Fn(Option<String>, bool, &mut App) + 'static,
) -> AnyElement {
    let Some(devices) = devices else {
        return note(t!("voice-devices-loading"), theme);
    };
    let mut ids: Vec<Option<String>> = vec![None];
    let mut options = vec![(0usize, SharedString::from(t!("voice-system-default")))];
    for device in devices {
        ids.push(Some(device.id.clone()));
        options.push((options.len(), SharedString::from(device.name.clone())));
    }
    if let Some(missing) = chosen
        .as_ref()
        .filter(|c| !devices.iter().any(|d| &d.id == *c))
    {
        ids.push(Some(missing.clone()));
        options.push((
            options.len(),
            t!("voice-missing-device", device = missing.as_str()).into(),
        ));
    }
    let picked = ids.iter().position(|i| *i == chosen).unwrap_or(0);
    let column = div()
        .max_w(px(320.))
        .flex()
        .flex_col()
        .items_end()
        .gap_1()
        .child(choices(
            id,
            label,
            options,
            picked,
            true,
            move |i, _, cx| pick(ids.get(i).cloned().flatten(), true, cx),
        ));
    if devices.is_empty() {
        column
            .child(note(t!("voice-no-devices"), theme))
            .into_any_element()
    } else {
        column.into_any_element()
    }
}

fn note(text: &'static str, theme: &Theme) -> AnyElement {
    div()
        .text_sm()
        .text_color(theme.muted)
        .child(text)
        .into_any_element()
}

fn switch_row(
    ctx: &SettingsCtx,
    id: &'static str,
    label: &'static str,
    help: &'static str,
    on: bool,
    theme: &Theme,
    set: impl Fn(Option<String>, bool, &mut App) + 'static,
) -> impl IntoElement {
    row(
        ctx,
        id,
        label,
        Some(help.into()),
        Switch::new(SharedString::from(format!("{id}-switch")))
            .checked(on)
            .accessibility_label(label)
            .on_click(move |on, _, cx| set(None, *on, cx)),
        theme,
    )
}

/// The gain slider's state, kept across renders so a drag survives redraws.
struct GainSlider {
    state: Entity<SliderState>,
    /// The stored gain at the last frame: the thumb follows the store only
    /// when that moves, so a drag in progress is never pulled back.
    seen: u16,
    _events: Subscription,
}
impl Global for GainSlider {}

/// How loud you sound to others, 0 to 200%: a change applies while
/// dragging and is written down on release.
fn gain_slider(
    model: &Entity<voice::VoiceModel>,
    gain: u16,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let theme = theme::get(cx).clone();
    if cx.try_global::<GainSlider>().is_none() {
        let state = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(MAX_LEVEL as f32)
                .step(1.)
                .default_value(gain as f32)
        });
        let model = model.clone();
        let events = cx.subscribe(&state, move |_, event: &SliderEvent, cx| {
            let (at, release) = match event {
                SliderEvent::Change(at) => (at, false),
                SliderEvent::Release(at) => (at, true),
            };
            let level = ircord_client::voice::level(at.end().round() as i64);
            model.update(cx, |m, cx| {
                let mut settings = m.settings.clone();
                settings.gain = level;
                m.set_settings(settings, cx);
            });
            if release {
                super::saved(cx);
            }
        });
        cx.set_global(GainSlider {
            state,
            seen: gain,
            _events: events,
        });
    }
    let slider = cx.global_mut::<GainSlider>();
    let moved = slider.seen != gain;
    slider.seen = gain;
    let state = slider.state.clone();
    if moved {
        state.update(cx, |s, cx| s.set_value(gain as f32, window, cx));
    }
    let shown = state.read(cx).value().end().round() as i64;
    let percent = t!("voice-percent", value = shown);
    div()
        .flex()
        .items_center()
        .gap_3()
        .child(
            div()
                .id("voice-gain-track")
                .test_support()
                .w(px(200.))
                .child(
                    Slider::new(&state)
                        .accessibility_label(t!("voice-gain"))
                        .bg(theme.accent)
                        .text_color(theme.main),
                ),
        )
        .child(
            div()
                .id("voice-gain-value")
                .test_support()
                .role(Role::Status)
                .aria_label(SharedString::from(percent.clone()))
                .min_w(px(44.))
                .text_sm()
                .text_color(theme.muted)
                .child(percent),
        )
}

/// The microphone test's row: what it says, its button, and what shows
/// under it (progress, the result, a failure).
struct TestControl {
    description: SharedString,
    control: AnyElement,
    status: Option<AnyElement>,
}

fn test_control(model: &Entity<voice::VoiceModel>, theme: &Theme, cx: &App) -> TestControl {
    let m = model.read(cx);
    let v = &m.voice;
    let description: SharedString = match v.test_block() {
        Some(TestBlock::InCall) => t!("voice-test-leave-call").into(),
        Some(TestBlock::NoRoom) if v.rooms.is_empty() => t!("voice-test-no-room").into(),
        Some(TestBlock::NoRoom) => t!("voice-test-unavailable").into(),
        _ => t!("voice-test-help").into(),
    };
    let running = v.test != TestState::Idle;
    let control = if running {
        let model = model.clone();
        Button::new("voice-test-cancel")
            .ghost()
            .small()
            .label(t!("voice-test-cancel"))
            .accessibility_label(t!("voice-test-cancel"))
            .on_click(move |_, _, cx| model.update(cx, |m, cx| m.cancel_test(cx)))
            .into_any_element()
    } else {
        let model = model.clone();
        Button::new("voice-test-start")
            .outline()
            .small()
            .label(t!("voice-test-start"))
            .accessibility_label(t!("voice-test-start"))
            .disabled(v.test_block().is_some())
            .on_click(move |_, _, cx| model.update(cx, |m, cx| m.start_test(cx)))
            .into_any_element()
    };
    let line = |id: &'static str, text: SharedString, color: Hsla| {
        div()
            .id(id)
            .test_support()
            .role(Role::Status)
            .aria_label(text.clone())
            .text_sm()
            .text_color(color)
            .child(text)
    };
    let status = match (&v.test, &v.test_error, &v.recording) {
        (TestState::Connecting, _, _) => Some(
            line(
                "voice-test-status",
                t!("voice-test-connecting").into(),
                theme.muted,
            )
            .into_any_element(),
        ),
        (TestState::Recording, _, _) => Some(
            line(
                "voice-test-status",
                t!("voice-test-recording").into(),
                theme.muted,
            )
            .into_any_element(),
        ),
        (TestState::Idle, Some(error), _) => {
            let text: SharedString = match error {
                TestError::Refused(detail) => detail.clone().into(),
                TestError::Failed => t!("voice-test-failed").into(),
            };
            Some(line("voice-test-error", text, theme.danger).into_any_element())
        }
        (TestState::Idle, None, Some(_)) => {
            let mode = match m.settings.noise_suppression {
                NoiseSuppression::Off => t!("voice-noise-off"),
                NoiseSuppression::Standard => t!("voice-noise-standard"),
                NoiseSuppression::Enhanced => t!("voice-noise-enhanced"),
            };
            let echo = if m.settings.echo_cancellation {
                t!("voice-test-echo-on")
            } else {
                t!("voice-test-echo-off")
            };
            let played: SharedString =
                format!("{} {}", t!("voice-test-played", mode = mode), echo).into();
            let model = model.clone();
            Some(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(line("voice-test-result", played, theme.muted))
                    .child(
                        Button::new("voice-test-play")
                            .ghost()
                            .small()
                            .label(t!("voice-test-play"))
                            .accessibility_label(t!("voice-test-play"))
                            .on_click(move |_, _, cx| voice::play_recording(&model, cx)),
                    )
                    .into_any_element(),
            )
        }
        _ => None,
    };
    TestControl {
        description,
        control,
        status,
    }
}
