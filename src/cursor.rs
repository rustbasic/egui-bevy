use bevy::{
    ecs::entity::EntityHashMap,
    prelude::*,
    window::{CursorIcon, CursorOptions, SystemCursorIcon},
};

use super::UiStates;

#[derive(Default)]
pub(super) struct CursorOverride {
    icon: Option<(CursorIcon, SystemCursorIcon)>,
    hid_cursor: bool,
}

pub(super) fn apply_window_cursors(
    mut commands: Commands,
    states: Res<UiStates>,
    mut overrides: Local<EntityHashMap<CursorOverride>>,
    mut windows: Query<(Entity, &mut CursorOptions, Option<&mut CursorIcon>), With<Window>>,
) {
    overrides.retain(|entity, _| windows.contains(*entity));
    for (entity, mut options, icon) in &mut windows {
        let requested = states
            .windows
            .get(&entity)
            .map_or(egui::CursorIcon::Default, |ui| ui.cursor_icon);
        if requested == egui::CursorIcon::Default && !overrides.contains_key(&entity) {
            continue;
        }

        let cursor = overrides.entry(entity).or_default();
        if requested == egui::CursorIcon::None {
            if options.visible {
                options.visible = false;
                cursor.hid_cursor = true;
            }
        } else if std::mem::take(&mut cursor.hid_cursor) {
            options.visible = true;
        }

        if let Some(next) = cursor.update_icon(icon.as_deref(), system_icon(requested)) {
            if let Some(mut icon) = icon {
                icon.set_if_neq(next);
            } else {
                // Bevy's window backend reads cursor changes from the component.
                commands.entity(entity).insert(next);
            }
        }
        if cursor.icon.is_none() && !cursor.hid_cursor {
            overrides.remove(&entity);
        }
    }
}

impl CursorOverride {
    fn update_icon(
        &mut self,
        current: Option<&CursorIcon>,
        requested: Option<SystemCursorIcon>,
    ) -> Option<CursorIcon> {
        let current_system = current.and_then(CursorIcon::as_system);
        // Keep any cursor the application set while egui had an active override.
        if let Some((_, applied)) = &self.icon
            && current_system != Some(applied)
        {
            self.icon = None;
        }

        let Some(requested) = requested else {
            return self.icon.take().map(|(previous, _)| previous);
        };
        if current_system == Some(&requested) {
            return None;
        }

        if let Some((_, applied)) = &mut self.icon {
            *applied = requested;
        } else {
            self.icon = Some((current.cloned().unwrap_or_default(), requested));
        }
        Some(requested.into())
    }
}

fn system_icon(icon: egui::CursorIcon) -> Option<SystemCursorIcon> {
    use SystemCursorIcon as System;
    use egui::CursorIcon as Egui;

    Some(match icon {
        Egui::Default | Egui::None => return None,
        Egui::ContextMenu => System::ContextMenu,
        Egui::Help => System::Help,
        Egui::PointingHand => System::Pointer,
        Egui::Progress => System::Progress,
        Egui::Wait => System::Wait,
        Egui::Cell => System::Cell,
        Egui::Crosshair => System::Crosshair,
        Egui::Text => System::Text,
        Egui::VerticalText => System::VerticalText,
        Egui::Alias => System::Alias,
        Egui::Copy => System::Copy,
        Egui::Move => System::Move,
        Egui::NoDrop => System::NoDrop,
        Egui::NotAllowed => System::NotAllowed,
        Egui::Grab => System::Grab,
        Egui::Grabbing => System::Grabbing,
        Egui::AllScroll => System::AllScroll,
        Egui::ResizeHorizontal => System::EwResize,
        Egui::ResizeVertical => System::NsResize,
        Egui::ResizeNeSw => System::NeswResize,
        Egui::ResizeNwSe => System::NwseResize,
        Egui::ResizeEast => System::EResize,
        Egui::ResizeSouthEast => System::SeResize,
        Egui::ResizeSouth => System::SResize,
        Egui::ResizeSouthWest => System::SwResize,
        Egui::ResizeWest => System::WResize,
        Egui::ResizeNorthWest => System::NwResize,
        Egui::ResizeNorth => System::NResize,
        Egui::ResizeNorthEast => System::NeResize,
        Egui::ResizeColumn => System::ColResize,
        Egui::ResizeRow => System::RowResize,
        Egui::ZoomIn => System::ZoomIn,
        Egui::ZoomOut => System::ZoomOut,
    })
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::{EguiPointerState, EguiViewport, EguiWindowPointerStates, RenderStates, input, ui};
    use bevy::{
        clipboard::Clipboard,
        input::{InputPlugin, touch::TouchInput},
        window::{CursorLeft, CursorMoved, Ime, PrimaryWindow},
    };
    use std::sync::{Arc, Mutex};

    #[test]
    fn deferred_window_resize_sets_only_its_cursor_and_restores_the_app_cursor() {
        let child_id = egui::ViewportId::from_hash_of("resize cursor test");
        let panel_rect = Arc::new(Mutex::new(egui::Rect::NOTHING));
        let callback_rect = panel_rect.clone();
        let callback = Arc::new(move |ctx: &egui::Context| {
            let rect = callback_rect.clone();
            ctx.show_viewport_deferred(child_id, egui::ViewportBuilder::default(), move |ui, _| {
                let panel = egui::Window::new("Resize me")
                    .default_pos([80.0, 80.0])
                    .default_size([240.0, 160.0])
                    .show(ui.ctx(), |ui| ui.label("Panel content"))
                    .unwrap();
                *rect.lock().unwrap() = panel.response.rect;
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
            .init_resource::<Clipboard>()
            .init_resource::<EguiPointerState>()
            .init_resource::<EguiWindowPointerStates>()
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
                    |renders: Res<RenderStates>| {
                        for render in renders.0.values() {
                            if let Some(packet) = render.pending_frame.lock().unwrap().take() {
                                packet.output.drop_without_applying_deltas();
                            }
                        }
                    },
                )
                    .chain(),
            )
            .add_systems(PostUpdate, apply_window_cursors);

        let root = app
            .world_mut()
            .spawn((Window::default(), PrimaryWindow))
            .id();
        let child = app
            .world_mut()
            .spawn((
                Window::default(),
                EguiViewport(child_id),
                CursorIcon::from(SystemCursorIcon::Crosshair),
            ))
            .id();
        app.update();
        app.update();
        let rect = *panel_rect.lock().unwrap();

        for (position, expected) in [
            (rect.right_center(), SystemCursorIcon::EwResize),
            (rect.right_bottom(), SystemCursorIcon::NwseResize),
            (egui::pos2(10.0, 10.0), SystemCursorIcon::Crosshair),
        ] {
            app.world_mut().write_message(CursorMoved {
                window: child,
                position: Vec2::new(position.x, position.y),
                delta: None,
            });
            app.update();
            assert_eq!(
                app.world().get::<CursorIcon>(child),
                Some(&CursorIcon::from(expected)),
            );
            assert!(app.world().get::<CursorIcon>(root).is_none());
        }
    }
}
