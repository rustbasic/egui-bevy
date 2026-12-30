use crate::UiStates;
use bevy::{
    input::{ButtonState, keyboard::KeyboardInput},
    prelude::*,
    window::WindowFocused,
};
use std::collections::{BTreeMap, BTreeSet};

/// Application keyboard input grouped by the receiving Bevy window.
///
/// Read this after [`crate::EguiBevySet::RunUi`] in `Update`. When egui takes
/// keyboard focus or the window loses focus, held keys are released in this resource.
/// Hold-to-repeat events do not start a new application press.
/// Bevy's global keyboard resources and raw messages remain available.
#[derive(Resource, Default)]
pub struct EguiWindowKeyboardInputs(BTreeMap<Entity, ButtonInput<KeyCode>>);

impl EguiWindowKeyboardInputs {
    /// Returns the filtered physical key state for a window.
    pub fn get(&self, window: Entity) -> Option<&ButtonInput<KeyCode>> {
        self.0.get(&window)
    }
}

#[derive(Default)]
pub(super) struct KeyboardCapture {
    focused: bool,
    active: bool,
}

impl KeyboardCapture {
    pub(super) fn begin_frame(&mut self) {
        // Keep the key that relinquishes egui focus (for example, Escape) in the UI.
        self.active = std::mem::take(&mut self.focused);
    }

    pub(super) fn run(&mut self, context: &egui::Context, ui: impl FnOnce()) {
        self.active |= context.egui_wants_keyboard_input();
        ui();
        self.focused = context.egui_wants_keyboard_input();
        self.active |= self.focused;
    }
}

pub(super) fn route_window_keyboard_input(
    states: Res<UiStates>,
    windows: Query<(Entity, &Window)>,
    mut routed: ResMut<EguiWindowKeyboardInputs>,
    mut focus_events: MessageReader<WindowFocused>,
    mut key_events: MessageReader<KeyboardInput>,
) {
    let mut blocked: BTreeSet<_> = focus_events
        .read()
        .filter(|event| !event.focused)
        .map(|event| event.window)
        .collect();

    routed.0.retain(|entity, _| windows.get(*entity).is_ok());
    for (entity, window) in &windows {
        let keys = routed.0.entry(entity).or_default();
        keys.clear();
        if !window.focused
            || blocked.contains(&entity)
            || states
                .windows
                .get(&entity)
                .is_some_and(|ui| ui.keyboard_capture.active)
        {
            blocked.insert(entity);
            keys.release_all();
        }
    }

    for event in key_events.read() {
        let Some(keys) = routed.0.get_mut(&event.window) else {
            continue;
        };
        match event.state {
            ButtonState::Pressed if !event.repeat && !blocked.contains(&event.window) => {
                keys.press(event.key_code);
            }
            ButtonState::Released => keys.release(event.key_code),
            _ => {}
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::{EguiPointerState, EguiViewport, EguiWindowPointerStates, RenderStates, input, ui};
    use bevy::{
        clipboard::Clipboard,
        input::{InputPlugin, keyboard::Key, touch::TouchInput},
        window::{CursorLeft, CursorMoved, Ime, PrimaryWindow},
    };
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };

    fn send_key(
        app: &mut App,
        window: Entity,
        key_code: KeyCode,
        logical_key: Key,
        state: ButtonState,
        repeat: bool,
    ) {
        let text = match (state, &logical_key) {
            (ButtonState::Pressed, Key::Character(text)) => Some(text.clone()),
            _ => None,
        };
        app.world_mut().write_message(KeyboardInput {
            key_code,
            logical_key,
            state,
            text,
            repeat,
            window,
        });
    }

    #[test]
    fn deferred_text_focus_blocks_its_scene_keys_without_blocking_the_root() {
        use ButtonState::{Pressed, Released};
        use KeyCode::{Escape, KeyA, KeyD};

        let child_id = egui::ViewportId::from_hash_of("notes");
        let notes = Arc::new(Mutex::new(String::new()));
        let request_focus = Arc::new(AtomicBool::new(false));
        let ui_notes = notes.clone();
        let ui_focus = request_focus.clone();
        let callback = Arc::new(move |ctx: &egui::Context| {
            let notes = ui_notes.clone();
            let focus = ui_focus.clone();
            ctx.show_viewport_deferred(child_id, egui::ViewportBuilder::default(), move |ui, _| {
                egui::Window::new("Notes").show(ui.ctx(), |ui| {
                    let response = ui.text_edit_singleline(&mut *notes.lock().unwrap());
                    if focus.swap(false, Ordering::Relaxed) {
                        response.request_focus();
                    }
                });
            });
        });
        let context = egui::Context::default();
        context.set_embed_viewports(false);

        let mut app = App::new();
        app.add_plugins(InputPlugin)
            .add_message::<CursorMoved>()
            .add_message::<CursorLeft>()
            .add_message::<Ime>()
            .add_message::<TouchInput>()
            .add_message::<WindowFocused>()
            .init_resource::<Clipboard>()
            .init_resource::<EguiPointerState>()
            .init_resource::<EguiWindowPointerStates>()
            .init_resource::<EguiWindowKeyboardInputs>()
            .init_resource::<RenderStates>()
            .init_resource::<crate::screenshots::ScreenshotRequests>()
            .insert_resource(UiStates {
                callback: Some(callback),
                shared_viewports: true,
                shared_context: Some(context),
                ..Default::default()
            })
            .add_systems(
                Update,
                (
                    input::collect_input,
                    ui::run_ui,
                    route_window_keyboard_input,
                    |renders: Res<RenderStates>| {
                        for render in renders.0.values() {
                            if let Some(packet) = render.pending_frame.lock().unwrap().take() {
                                packet.output.drop_without_applying_deltas();
                            }
                        }
                    },
                )
                    .chain(),
            );
        let root = app
            .world_mut()
            .spawn((Window::default(), PrimaryWindow))
            .id();
        let child = app
            .world_mut()
            .spawn((Window::default(), EguiViewport(child_id)))
            .id();
        let keys = |app: &App, window| {
            app.world()
                .resource::<EguiWindowKeyboardInputs>()
                .get(window)
                .unwrap()
                .clone()
        };
        let a = || Key::Character("a".into());
        let d = || Key::Character("d".into());
        app.update();

        send_key(&mut app, child, KeyD, d(), Pressed, false);
        app.update();
        assert!(keys(&app, child).just_pressed(KeyD));

        request_focus.store(true, Ordering::Relaxed);
        app.update();
        assert!(keys(&app, child).just_released(KeyD));

        send_key(&mut app, child, KeyA, a(), Pressed, false);
        send_key(&mut app, root, KeyA, a(), Pressed, false);
        app.update();
        assert_eq!(*notes.lock().unwrap(), "a");
        assert!(!keys(&app, child).pressed(KeyA));
        assert!(keys(&app, root).just_pressed(KeyA));
        assert!(app.world().resource::<ButtonInput<KeyCode>>().pressed(KeyA));

        send_key(&mut app, child, Escape, Key::Escape, Pressed, false);
        app.update();
        assert!(!keys(&app, child).pressed(Escape));
        send_key(&mut app, child, KeyA, a(), Pressed, true);
        send_key(&mut app, child, KeyD, d(), Released, false);
        send_key(&mut app, child, KeyD, d(), Pressed, false);
        app.update();
        assert!(!keys(&app, child).pressed(KeyA));
        assert!(keys(&app, child).just_pressed(KeyD));

        app.world_mut().write_message(WindowFocused {
            window: child,
            focused: false,
        });
        app.update();
        assert!(keys(&app, child).just_released(KeyD));
        assert!(keys(&app, root).pressed(KeyA));

        app.world_mut().despawn(child);
        app.update();
        assert!(
            app.world()
                .resource::<EguiWindowKeyboardInputs>()
                .get(child)
                .is_none()
        );
    }
}
