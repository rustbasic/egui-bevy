use std::collections::BTreeMap;

use bevy::{
    app::OnAppExitSystems,
    ecs::system::NonSendMarker,
    math::I64Vec2,
    platform::time::Instant,
    prelude::*,
    window::{Monitor, PrimaryMonitor, PrimaryWindow, WindowMode, WindowPosition},
};
use bevy_winit::WINIT_WINDOWS;
use serde::{Deserialize, Serialize};

use super::{EzStorage, UiStates, ez_storage::flush_on_exit, ui_persistence::SAVE_INTERVAL};

const LAYOUT_KEY: &str = "window-layout";

#[derive(Resource)]
pub(super) struct WindowLayouts {
    placements: BTreeMap<egui::ViewportId, WindowPlacement>,
    primary: Option<Entity>,
    last_save: Instant,
    dirty: bool,
}

pub(super) fn install(app: &mut App, storage: &EzStorage) {
    let placements = storage.load_value(LAYOUT_KEY).unwrap_or_else(|error| {
        warn!("egui-bevy could not restore native window layout: {error}");
        None
    });
    app.insert_resource(WindowLayouts {
        placements: placements.unwrap_or_default(),
        primary: None,
        last_save: Instant::now(),
        dirty: false,
    })
    .add_systems(PreUpdate, restore_and_track_windows)
    .add_systems(Last, save.in_set(OnAppExitSystems).before(flush_on_exit));
}

impl WindowLayouts {
    pub(super) fn restore<'a>(
        &self,
        id: egui::ViewportId,
        window: &mut Window,
        monitors: impl IntoIterator<Item = (&'a Monitor, bool)>,
        window_created: bool,
    ) {
        if window.mode == WindowMode::Windowed
            && let Some(placement) = self.placements.get(&id)
        {
            placement.apply(window, monitors, window_created);
        }
    }

    fn track(&mut self, id: egui::ViewportId, entity: Entity, window: &Window) {
        if window.mode != WindowMode::Windowed {
            return;
        }
        let placement = WINIT_WINDOWS.with_borrow(|windows| {
            let native = windows.get_window(entity)?;
            if native.is_minimized() == Some(true) || native.is_maximized() {
                return None;
            }
            let inner_size = native.inner_size();
            let scale = window
                .resolution
                .scale_factor_override()
                .unwrap_or(native.scale_factor() as f32);
            let logical_size = Vec2::new(inner_size.width as f32, inner_size.height as f32) / scale;
            if !logical_size.is_finite() || logical_size.min_element() <= 0.0 {
                return None;
            }
            Some(WindowPlacement {
                position: native.outer_position().ok().map(|p| [p.x, p.y]),
                size: logical_size.to_array(),
            })
        });
        if let Some(placement) = placement
            && self.placements.get(&id) != Some(&placement)
        {
            self.placements.insert(id, placement);
            self.dirty = true;
        }
    }

    fn save(&mut self, storage: &EzStorage) {
        if self.dirty {
            match storage.save_value(LAYOUT_KEY, self.placements.clone()) {
                Ok(()) => self.dirty = false,
                Err(error) => warn!("egui-bevy could not save native window layout: {error}"),
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
struct WindowPlacement {
    position: Option<[i32; 2]>,
    size: [f32; 2],
}

impl WindowPlacement {
    fn apply<'a>(
        self,
        window: &mut Window,
        monitors: impl IntoIterator<Item = (&'a Monitor, bool)>,
        window_created: bool,
    ) {
        let mut size = Vec2::from_array(self.size);
        if !size.is_finite() || size.min_element() <= 0.0 {
            return;
        }
        let position = self
            .position
            .map(|position| IVec2::from_array(position).as_i64vec2());
        let monitor = monitors
            .into_iter()
            .filter(|(monitor, _)| {
                monitor.physical_size().min_element() != 0
                    && monitor.scale_factor.is_finite()
                    && monitor.scale_factor > 0.0
            })
            .max_by_key(|(monitor, primary)| {
                let contains_position = position.is_some_and(|position| {
                    let relative = position - monitor.physical_position.as_i64vec2();
                    relative.min_element() >= 0
                        && relative.cmplt(monitor.physical_size().as_i64vec2()).all()
                });
                (contains_position, *primary)
            })
            .map(|(monitor, _)| monitor);
        if let Some(monitor) = monitor {
            let scale = window
                .resolution
                .scale_factor_override()
                .unwrap_or(monitor.scale_factor as f32);
            size = size.min((monitor.physical_size().as_vec2() / scale).max(Vec2::ONE));
            if let Some(position) = position {
                let origin = monitor.physical_position.as_i64vec2();
                let max = origin
                    + (monitor.physical_size().as_i64vec2() - (size * scale).ceil().as_i64vec2())
                        .max(I64Vec2::ZERO);
                window.position = WindowPosition::At(position.clamp(origin, max).as_ivec2());
                if window_created {
                    window
                        .resolution
                        .set_scale_factor(monitor.scale_factor as f32);
                }
            }
        }
        window.resolution.set(size.x, size.y);
    }
}

fn restore_and_track_windows(
    _main_thread: NonSendMarker,
    states: Res<UiStates>,
    mut layouts: ResMut<WindowLayouts>,
    mut windows: Query<&mut Window>,
    primary: Query<Entity, With<PrimaryWindow>>,
    monitors: Query<(&Monitor, Has<PrimaryMonitor>)>,
) {
    if let Ok(entity) = primary.single()
        && let Ok(mut window) = windows.get_mut(entity)
    {
        if layouts.primary == Some(entity) {
            if window.is_changed() {
                layouts.track(egui::ViewportId::ROOT, entity, &window);
            }
        } else if WINIT_WINDOWS.with_borrow(|windows| windows.get_window(entity).is_some()) {
            let root_id = egui::ViewportId::ROOT;
            if let Some(placement) = layouts.placements.get(&root_id) {
                // Winit creates the initial window before reporting the available monitors.
                if placement.position.is_none() || !monitors.is_empty() {
                    layouts.restore(root_id, &mut window, &monitors, true);
                    layouts.primary = Some(entity);
                }
            } else {
                layouts.track(root_id, entity, &window);
                layouts.primary = Some(entity);
            }
        }
    }
    for (&id, &entity) in &states.auto_viewports {
        if let Ok(window) = windows.get_mut(entity)
            && window.is_changed()
        {
            layouts.track(id, entity, &window);
        }
    }
}

fn save(
    storage: Res<EzStorage>,
    mut layouts: ResMut<WindowLayouts>,
    mut exits: MessageReader<AppExit>,
) {
    let now = Instant::now();
    let exiting = exits.read().next().is_some();
    if layouts.dirty && (exiting || now.duration_since(layouts.last_save) >= SAVE_INTERVAL) {
        layouts.save(&storage);
        layouts.last_save = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(position: IVec2, size: UVec2, scale: f64) -> Monitor {
        Monitor {
            name: None,
            physical_height: size.y,
            physical_width: size.x,
            physical_position: position,
            refresh_rate_millihertz: None,
            scale_factor: scale,
            video_modes: Vec::new(),
        }
    }

    #[test]
    fn uses_a_present_secondary_monitor_and_fits_the_window_to_the_remaining_display() {
        let primary = monitor(IVec2::ZERO, UVec2::new(1920, 1080), 1.0);
        let secondary = monitor(IVec2::new(-2560, 0), UVec2::new(2560, 1440), 2.0);
        let placement = WindowPlacement {
            position: Some([-1400, 110]),
            size: [600.0, 400.0],
        };
        let mut window = Window::default();
        placement.apply(&mut window, [(&primary, true), (&secondary, false)], true);
        assert_eq!(window.position, WindowPosition::At(IVec2::new(-1400, 110)));
        assert_eq!(window.resolution.physical_size(), UVec2::new(1200, 800));

        let mut window = Window::default();
        placement.apply(&mut window, [(&primary, true)], true);
        assert_eq!(window.position, WindowPosition::At(IVec2::new(0, 110)));
        assert_eq!(window.resolution.physical_size(), UVec2::new(600, 400));

        let mut window = Window::default();
        WindowPlacement {
            position: Some([1910, 1070]),
            size: [1100.0, 1800.0],
        }
        .apply(&mut window, [(&primary, true)], true);
        assert_eq!(window.position, WindowPosition::At(IVec2::new(820, 0)));
        assert_eq!(window.resolution.physical_size(), UVec2::new(1100, 1080));
    }
}
