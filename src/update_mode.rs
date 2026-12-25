use bevy::{
    ecs::{
        schedule::common_conditions::{resource_changed, resource_exists},
        system::NonSendMarker,
    },
    prelude::*,
};
use bevy_winit::{
    EventLoopProxyWrapper, UpdateMode as WinitUpdateMode, WINIT_WINDOWS, WinitSettings,
    WinitUserEvent,
};
use std::{
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::{EguiBevySet, EguiCameraUi, UiStates};

const SHORT_WAIT: Duration = Duration::from_millis(100);
const LOW_POWER_WAIT: Duration = Duration::from_millis(500);

/// Native app update presets for [`crate::EguiBevyPlugin::with_update_mode`].
///
/// Change this resource at runtime to select a preset for the next app update.
/// Switching to [`Self::Inherit`] restores the app's Bevy settings from before the override.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpdateMode {
    /// Use the app's existing Bevy `WinitSettings`.
    #[default]
    Inherit,
    /// Update continuously while a displayed window is available, even without focus.
    Continuous,
    /// Wake for window input and egui repaints. Update about every 100 ms when idle.
    Reactive,
    /// Wake for window input and egui repaint requests, with a 500 ms idle timeout.
    LowPower,
}

impl UpdateMode {
    fn wakes_for_repaint(self) -> bool {
        matches!(self, Self::Reactive | Self::LowPower)
    }

    fn settings(self, all_minimized: bool) -> Option<WinitSettings> {
        let low_power = WinitUpdateMode::reactive_low_power(LOW_POWER_WAIT);
        let visible_mode = match self {
            Self::Inherit => return None,
            Self::Continuous => WinitUpdateMode::Continuous,
            Self::Reactive => WinitUpdateMode::reactive(SHORT_WAIT),
            Self::LowPower => low_power,
        };

        Some(if all_minimized {
            WinitSettings {
                focused_mode: low_power,
                unfocused_mode: low_power,
            }
        } else {
            WinitSettings {
                focused_mode: visible_mode,
                unfocused_mode: if self == Self::Reactive {
                    WinitUpdateMode::reactive_low_power(SHORT_WAIT)
                } else {
                    visible_mode
                },
            }
        })
    }
}

pub(super) fn install(app: &mut App, mode: UpdateMode) {
    app.world_mut().get_resource_or_insert_with(|| mode);
    app.add_systems(
        PreUpdate,
        (
            start_repaint_timer.run_if(resource_changed::<UpdateMode>),
            apply_update_mode,
        )
            .chain(),
    )
    .add_systems(
        Update,
        attach_camera_repaints
            .run_if(resource_exists::<RepaintTimer>)
            .before(EguiBevySet::RunUi),
    );
}

fn start_repaint_timer(world: &mut World) {
    if !world.resource::<UpdateMode>().wakes_for_repaint()
        || world.contains_resource::<RepaintTimer>()
    {
        return;
    }

    let Some(proxy) = world.get_resource::<EventLoopProxyWrapper>() else {
        return;
    };
    let proxy = (**proxy).clone();
    match RepaintTimer::new(move || proxy.send_event(WinitUserEvent::WakeUp).is_ok()) {
        Ok(timer) => {
            let mut states = world.resource_mut::<UiStates>();
            if let Some(context) = &states.shared_context {
                timer.signal.attach(context);
            } else {
                for window in states.windows.values() {
                    timer.signal.attach(&window.context);
                }
            }
            states.repaint = Some(timer.signal.clone());
            world.insert_resource(timer);
        }
        Err(error) => bevy::log::warn!("egui-bevy could not start the repaint timer: {error}"),
    }
}

fn apply_update_mode(
    _main_thread: NonSendMarker,
    mode: Res<UpdateMode>,
    windows: Query<(Entity, &Window)>,
    settings: Option<ResMut<WinitSettings>>,
    repaint: Option<Res<RepaintTimer>>,
    mut inherited: Local<Option<WinitSettings>>,
) {
    let Some(mut settings) = settings else {
        return;
    };
    if *mode == UpdateMode::Inherit {
        if let Some(repaint) = repaint {
            repaint.signal.begin_update(false);
        }
        if let Some(previous) = inherited.take() {
            *settings = previous;
            bevy::log::debug!("Restored inherited native update settings");
        }
        return;
    }

    // Minimize is an OS state, independent of Bevy window focus and surface availability.
    let minimized = WINIT_WINDOWS.with_borrow(|native_windows| {
        all_minimized(
            windows
                .iter()
                .filter(|(_, window)| window.visible)
                .map(|(entity, _)| {
                    native_windows
                        .get_window(entity)
                        .and_then(|window| window.is_minimized())
                }),
        )
    });
    if let Some(repaint) = repaint {
        repaint
            .signal
            .begin_update(mode.wakes_for_repaint() && !minimized);
    }
    inherited.get_or_insert_with(|| (*settings).clone());
    if let Some(next) = mode.settings(minimized)
        && (settings.focused_mode != next.focused_mode
            || settings.unfocused_mode != next.unfocused_mode)
    {
        *settings = next;
        bevy::log::debug!(
            ?mode,
            all_minimized = minimized,
            "Applied native update mode"
        );
    }
}

fn all_minimized(mut states: impl Iterator<Item = Option<bool>>) -> bool {
    states.next() == Some(Some(true)) && states.all(|state| state == Some(true))
}

fn attach_camera_repaints(camera_uis: Query<Ref<EguiCameraUi>>, repaint: Res<RepaintTimer>) {
    for camera_ui in &camera_uis {
        if repaint.is_added() || camera_ui.is_added() {
            repaint.signal.attach(&camera_ui.context);
        }
    }
}

// One deadline queue serves the shared viewport context and all independent UI contexts.
#[derive(Clone)]
pub(super) struct RepaintSignal(Arc<(Mutex<RepaintState>, Condvar)>);

struct RepaintState {
    enabled: bool,
    stopped: bool,
    deadline: Option<Instant>,
    wake_pending: bool,
}

impl RepaintSignal {
    pub(super) fn attach(&self, context: &egui::Context) {
        let queue = Arc::downgrade(&self.0);
        context.set_request_repaint_callback(move |request| {
            let Some(deadline) = Instant::now().checked_add(request.delay) else {
                return;
            };
            if let Some(queue) = queue.upgrade() {
                let (state, changed) = &*queue;
                let mut state = state.lock().unwrap();
                if state.enabled && state.deadline.is_none_or(|current| deadline < current) {
                    state.deadline = Some(deadline);
                    changed.notify_one();
                }
            }
        });
    }

    fn begin_update(&self, enable: bool) {
        let (state, changed) = &*self.0;
        let mut state = state.lock().unwrap();
        state.enabled = enable;
        if !enable {
            state.deadline = None;
        }
        if std::mem::take(&mut state.wake_pending) {
            changed.notify_one();
        }
    }
}

#[derive(Resource)]
struct RepaintTimer {
    signal: RepaintSignal,
    worker: Option<JoinHandle<()>>,
}

impl RepaintTimer {
    fn new(wake: impl Fn() -> bool + Send + 'static) -> std::io::Result<Self> {
        let signal = RepaintSignal(Arc::new((
            Mutex::new(RepaintState {
                enabled: true,
                stopped: false,
                deadline: None,
                wake_pending: false,
            }),
            Condvar::new(),
        )));
        let queue = signal.clone();
        let worker = thread::Builder::new()
            .name("egui-bevy repaint".into())
            .spawn(move || {
                let (state, changed) = &*queue.0;
                let mut pending = state.lock().unwrap();
                while !pending.stopped {
                    if let Some(deadline) = pending.deadline.filter(|_| !pending.wake_pending) {
                        let wait = deadline.saturating_duration_since(Instant::now());
                        if !wait.is_zero() {
                            (pending, _) = changed.wait_timeout(pending, wait).unwrap();
                            continue;
                        }
                        pending.deadline = None;
                        pending.wake_pending = true;
                        drop(pending);
                        if !wake() {
                            return;
                        }
                        pending = state.lock().unwrap();
                    } else {
                        pending = changed.wait(pending).unwrap();
                    }
                }
            })?;
        Ok(Self {
            signal,
            worker: Some(worker),
        })
    }
}

impl Drop for RepaintTimer {
    fn drop(&mut self) {
        let (state, changed) = &*self.signal.0;
        state.lock().unwrap().stopped = true;
        changed.notify_one();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_update_modes_restores_the_inherited_winit_settings() {
        let original = WinitSettings {
            focused_mode: WinitUpdateMode::reactive(Duration::from_millis(137)),
            unfocused_mode: WinitUpdateMode::reactive_low_power(Duration::from_millis(823)),
        };
        let mut app = App::new();
        app.insert_resource(original.clone())
            .init_resource::<UpdateMode>()
            .add_systems(PreUpdate, apply_update_mode);

        for mode in [
            UpdateMode::Continuous,
            UpdateMode::Reactive,
            UpdateMode::LowPower,
        ] {
            app.insert_resource(mode);
            app.update();
            let actual = app.world().resource::<WinitSettings>();
            let expected = mode.settings(false).unwrap();
            assert_eq!(actual.focused_mode, expected.focused_mode);
            assert_eq!(actual.unfocused_mode, expected.unfocused_mode);
        }

        app.insert_resource(UpdateMode::Inherit);
        app.update();
        let restored = app.world().resource::<WinitSettings>();
        assert_eq!(restored.focused_mode, original.focused_mode);
        assert_eq!(restored.unfocused_mode, original.unfocused_mode);
    }

    #[test]
    fn every_displayed_window_must_be_minimized() {
        assert!(all_minimized([Some(true), Some(true)].into_iter()));
        assert!(!all_minimized([Some(true), Some(false)].into_iter()));
        assert!(!all_minimized([Some(true), None].into_iter()));
        assert!(!all_minimized(std::iter::empty()));
    }

    #[test]
    fn minimized_wait_applies_only_to_explicit_presets() {
        assert!(UpdateMode::Inherit.settings(false).is_none());
        assert!(UpdateMode::Inherit.settings(true).is_none());
        for mode in [
            UpdateMode::Continuous,
            UpdateMode::Reactive,
            UpdateMode::LowPower,
        ] {
            let minimized = mode.settings(true).unwrap();
            let low_power = WinitUpdateMode::reactive_low_power(LOW_POWER_WAIT);
            assert_eq!(minimized.focused_mode, low_power);
            assert_eq!(minimized.unfocused_mode, low_power);
        }
        let visible = UpdateMode::Continuous.settings(false).unwrap();
        assert_eq!(visible.unfocused_mode, WinitUpdateMode::Continuous);
    }

    #[test]
    fn reactive_presets_handle_input_between_idle_ticks() {
        let settings = UpdateMode::Reactive.settings(false).unwrap();
        for (mode, react_to_device_events) in [
            (settings.focused_mode, true),
            (settings.unfocused_mode, false),
        ] {
            assert_eq!(
                mode,
                WinitUpdateMode::Reactive {
                    wait: Duration::from_millis(100),
                    react_to_device_events,
                    react_to_user_events: true,
                    react_to_window_events: true,
                }
            );
        }

        let settings = UpdateMode::LowPower.settings(false).unwrap();
        assert_eq!(settings.focused_mode, settings.unfocused_mode);
        assert_eq!(
            settings.focused_mode,
            WinitUpdateMode::Reactive {
                wait: Duration::from_millis(500),
                react_to_device_events: false,
                react_to_user_events: true,
                react_to_window_events: true,
            }
        );
    }

    #[test]
    fn repaint_waits_for_its_deadline_after_restoring_a_window() {
        let (wakes, received) = std::sync::mpsc::channel();
        let timer = RepaintTimer::new(move || wakes.send(Instant::now()).is_ok()).unwrap();
        let minimized = egui::Context::default();
        timer.signal.attach(&minimized);
        timer.signal.begin_update(false);
        minimized.request_repaint();
        let (state, _) = &*timer.signal.0;
        assert!(state.lock().unwrap().deadline.is_none());

        timer.signal.begin_update(true);
        let restored = egui::Context::default();
        timer.signal.attach(&restored);
        let delay = Duration::from_millis(20);
        let requested_at = Instant::now();
        restored.request_repaint_after(delay);
        let woke_at = received.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(woke_at >= requested_at + delay);
    }
}
