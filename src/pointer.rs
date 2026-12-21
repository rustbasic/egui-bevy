use super::{EguiWindowPointerStates, InputBlockingSettings};
use bevy::{
    input::{
        ButtonState,
        mouse::{AccumulatedMouseMotion, MouseButton, MouseButtonInput, MouseWheel},
        touch::{TouchInput, TouchPhase},
    },
    prelude::*,
    window::{Window, WindowFocused},
};
use std::collections::BTreeMap;

/// Mouse and touch input routed to the application for one Bevy window.
#[derive(Default)]
pub struct EguiWindowPointerInput {
    /// Button state for presses that started outside egui or with blocking disabled.
    pub buttons: ButtonInput<MouseButton>,
    /// Raw mouse movement for the focused window during this frame.
    pub motion: Vec2,
    /// Scroll events for this window that were not blocked.
    pub wheel: Vec<MouseWheel>,
    /// Touch events for gestures that started outside egui or with blocking disabled.
    pub touches: Vec<TouchInput>,
    active_touches: BTreeMap<u64, TouchInput>,
}

/// Application pointer input grouped by the receiving Bevy window.
///
/// Read this after [`crate::EguiBevySet::RunUi`] in `Update`. An accepted press or touch
/// keeps its window until release or cancellation, even if it crosses an egui area.
/// When multiple windows exist, Bevy's global input resources and raw messages
/// are left intact. Read this resource for egui filtering in that case.
#[derive(Resource, Default)]
pub struct EguiWindowPointerInputs(BTreeMap<Entity, EguiWindowPointerInput>);

impl EguiWindowPointerInputs {
    /// Returns the routed input for a window.
    pub fn get(&self, window: Entity) -> Option<&EguiWindowPointerInput> {
        self.0.get(&window)
    }
}

pub(super) fn route_window_pointer_input(
    settings: Res<InputBlockingSettings>,
    pointer_states: Res<EguiWindowPointerStates>,
    windows: Query<(Entity, &Window)>,
    mut routed: ResMut<EguiWindowPointerInputs>,
    mut focus_events: MessageReader<WindowFocused>,
    mut button_events: MessageReader<MouseButtonInput>,
    mut wheel_events: MessageReader<MouseWheel>,
    mut touch_events: MessageReader<TouchInput>,
    motion: Res<AccumulatedMouseMotion>,
) {
    let blocked = |window| {
        pointer_states
            .get(window)
            .is_some_and(|pointer| pointer.pointer_over_egui || pointer.is_using_pointer)
    };

    routed.0.retain(|window, _| windows.get(*window).is_ok());
    for (window, _) in &windows {
        let input = routed.0.entry(window).or_default();
        input.buttons.clear();
        input.motion = Vec2::ZERO;
        input.wheel.clear();
        input.touches.clear();
    }

    for event in focus_events.read().filter(|event| !event.focused) {
        if let Some(input) = routed.0.get_mut(&event.window) {
            input.buttons.release_all();
            input
                .touches
                .extend(
                    std::mem::take(&mut input.active_touches)
                        .into_values()
                        .map(|touch| TouchInput {
                            phase: TouchPhase::Canceled,
                            ..touch
                        }),
                );
        }
    }
    for event in button_events.read() {
        let Some(input) = routed.0.get_mut(&event.window) else {
            continue;
        };
        match event.state {
            ButtonState::Pressed if !settings.pointer_button || !blocked(event.window) => {
                input.buttons.press(event.button);
            }
            ButtonState::Released => input.buttons.release(event.button),
            _ => {}
        }
    }
    for event in wheel_events.read() {
        if (!settings.scroll || !blocked(event.window))
            && let Some(input) = routed.0.get_mut(&event.window)
        {
            input.wheel.push(*event);
        }
    }
    for event in touch_events.read() {
        let Some(input) = routed.0.get_mut(&event.window) else {
            continue;
        };
        match event.phase {
            TouchPhase::Started if !settings.touch || !blocked(event.window) => {
                input.active_touches.insert(event.id, *event);
            }
            TouchPhase::Moved => {
                let Some(active) = input.active_touches.get_mut(&event.id) else {
                    continue;
                };
                *active = *event;
            }
            TouchPhase::Ended | TouchPhase::Canceled => {
                if input.active_touches.remove(&event.id).is_none() {
                    continue;
                }
            }
            TouchPhase::Started => continue,
        }
        input.touches.push(*event);
    }
    // Bevy's raw motion has no window ID. A captured drag takes priority over hover.
    if motion.delta != Vec2::ZERO {
        let captured = windows.iter().find(|(window, state)| {
            state.focused && routed.0[window].buttons.get_pressed().len() != 0
        });
        let hovered = || {
            windows.iter().find(|(window, state)| {
                state.focused
                    && state.cursor_position().is_some()
                    && (!settings.pointer_button || !blocked(*window))
            })
        };
        if let Some((window, _)) = captured.or_else(hovered)
            && let Some(input) = routed.0.get_mut(&window)
        {
            input.motion = motion.delta;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::input::mouse::MouseScrollUnit;

    #[test]
    fn input_is_filtered_per_window_and_accepted_gestures_receive_release() {
        let mut app = App::new();
        app.insert_resource(InputBlockingSettings {
            pointer_button: true,
            scroll: true,
            touch: true,
        })
        .init_resource::<EguiWindowPointerStates>()
        .init_resource::<EguiWindowPointerInputs>()
        .init_resource::<AccumulatedMouseMotion>()
        .add_message::<WindowFocused>()
        .add_message::<MouseButtonInput>()
        .add_message::<MouseWheel>()
        .add_message::<TouchInput>()
        .add_systems(Update, route_window_pointer_input);

        let world = app.world_mut();
        let menu = world
            .spawn(Window {
                focused: false,
                ..Default::default()
            })
            .id();
        let scene = world.spawn(Window::default()).id();
        let captured = super::super::EguiPointerState {
            pointer_over_egui: true,
            is_using_pointer: true,
        };
        world
            .resource_mut::<EguiWindowPointerStates>()
            .0
            .insert(menu, captured);

        for window in [menu, scene] {
            world.write_message(MouseButtonInput {
                window,
                button: MouseButton::Left,
                state: ButtonState::Pressed,
            });
            world.write_message(MouseWheel {
                window,
                unit: MouseScrollUnit::Line,
                x: 0.0,
                y: 1.0,
                phase: TouchPhase::Moved,
            });
            world.write_message(TouchInput {
                window,
                id: 1,
                phase: TouchPhase::Started,
                position: Vec2::ZERO,
                force: None,
            });
        }
        app.update();
        let routed = app.world().resource::<EguiWindowPointerInputs>();
        let blocked = routed.get(menu).unwrap();
        assert!(!blocked.buttons.pressed(MouseButton::Left));
        assert!(blocked.wheel.is_empty() && blocked.touches.is_empty());
        let active = routed.get(scene).unwrap();
        assert!(active.buttons.just_pressed(MouseButton::Left));
        assert_eq!(active.wheel.len(), 1);
        assert_eq!(active.touches.len(), 1);

        let world = app.world_mut();
        world
            .resource_mut::<EguiWindowPointerStates>()
            .0
            .insert(scene, captured);
        world.resource_mut::<AccumulatedMouseMotion>().delta = Vec2::new(4.0, 2.0);
        world.write_message(TouchInput {
            window: scene,
            id: 1,
            phase: TouchPhase::Moved,
            position: Vec2::ONE,
            force: None,
        });
        app.update();
        let routed = app.world().resource::<EguiWindowPointerInputs>();
        let active = routed.get(scene).unwrap();
        assert!(active.buttons.pressed(MouseButton::Left));
        assert_eq!(active.motion, Vec2::new(4.0, 2.0));
        assert_eq!(active.touches[0].phase, TouchPhase::Moved);

        let world = app.world_mut();
        world.write_message(MouseButtonInput {
            window: scene,
            button: MouseButton::Left,
            state: ButtonState::Released,
        });
        world.write_message(TouchInput {
            window: scene,
            id: 1,
            phase: TouchPhase::Ended,
            position: Vec2::ONE,
            force: None,
        });
        app.update();
        let routed = app.world().resource::<EguiWindowPointerInputs>();
        let active = routed.get(scene).unwrap();
        assert!(active.buttons.just_released(MouseButton::Left));
        assert_eq!(active.touches[0].phase, TouchPhase::Ended);
        assert_eq!(active.motion, Vec2::ZERO);
    }
}
