use bevy::{math::CompassOctant, prelude::*, window::Window};
use egui::{OrderedViewportIdMap, ViewportClass, ViewportCommand, ViewportId, ViewportOutput};

pub(super) fn queue_viewport_commands(
    commands: &mut Commands,
    viewports: &OrderedViewportIdMap<ViewportOutput>,
    zoom_factor: f32,
    window_for_viewport: impl Fn(ViewportId) -> Option<Entity>,
) {
    for (&viewport_id, viewport) in viewports {
        if viewport.class == ViewportClass::EmbeddedWindow {
            continue;
        }
        let Some(entity) = window_for_viewport(viewport_id) else {
            continue;
        };
        let updates: Vec<_> = viewport
            .commands
            .iter()
            .filter(|command| {
                matches!(
                    command,
                    ViewportCommand::Title(_)
                        | ViewportCommand::Decorations(_)
                        | ViewportCommand::Resizable(_)
                        | ViewportCommand::StartDrag
                        | ViewportCommand::BeginResize(_)
                        | ViewportCommand::InnerSize(_)
                        | ViewportCommand::OuterPosition(_)
                        | ViewportCommand::Minimized(_)
                        | ViewportCommand::Maximized(_)
                        | ViewportCommand::Focus
                )
            })
            .cloned()
            .collect();
        if updates.is_empty() {
            continue;
        }

        // A native viewport may have been created with deferred commands this frame.
        commands.queue(move |world: &mut World| {
            let Ok(mut entity) = world.get_entity_mut(entity) else {
                return;
            };
            for command in updates {
                if let ViewportCommand::Decorations(visible) = command
                    && let Some(mut title) =
                        entity.get_mut::<super::viewport_chrome::NativeTitleBar>()
                {
                    title.visible = visible;
                    continue;
                }
                #[cfg(target_os = "windows")]
                if let ViewportCommand::Decorations(decorations) = command
                    && let Some(mut target) =
                        entity.get_mut::<super::transparent_viewport::LayeredTarget>()
                {
                    target.decorations = decorations;
                    continue;
                }
                let Some(mut window) = entity.get_mut::<Window>() else {
                    return;
                };
                match command {
                    ViewportCommand::Title(title) => window.title = title,
                    ViewportCommand::Decorations(decorations) => window.decorations = decorations,
                    ViewportCommand::Resizable(resizable) => window.resizable = resizable,
                    ViewportCommand::StartDrag if window.visible => window.start_drag_move(),
                    ViewportCommand::BeginResize(direction)
                        if window.visible && window.resizable =>
                    {
                        use egui::ResizeDirection as Direction;
                        window.start_drag_resize(match direction {
                            Direction::North => CompassOctant::North,
                            Direction::NorthEast => CompassOctant::NorthEast,
                            Direction::East => CompassOctant::East,
                            Direction::SouthEast => CompassOctant::SouthEast,
                            Direction::South => CompassOctant::South,
                            Direction::SouthWest => CompassOctant::SouthWest,
                            Direction::West => CompassOctant::West,
                            Direction::NorthWest => CompassOctant::NorthWest,
                        });
                    }
                    ViewportCommand::InnerSize(size) => {
                        // egui points include its zoom; Bevy logical pixels already account for DPI.
                        let size = size * zoom_factor;
                        if size.is_finite() && size.x > 0.0 && size.y > 0.0 {
                            window.resolution.set(size.x.max(1.0), size.y.max(1.0));
                        }
                    }
                    ViewportCommand::OuterPosition(position) => {
                        // Unlike resolution, Bevy's window position uses physical pixels.
                        let position = position.to_vec2() * (zoom_factor * window.scale_factor());
                        if position.is_finite() {
                            window.position.set(IVec2::new(
                                position.x.round() as i32,
                                position.y.round() as i32,
                            ));
                        }
                    }
                    ViewportCommand::Minimized(minimized) => window.set_minimized(minimized),
                    ViewportCommand::Maximized(maximized) => window.set_maximized(maximized),
                    ViewportCommand::Focus if window.visible => window.focused = true,
                    _ => {}
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_and_child_commands_update_only_their_target_windows() {
        let mut world = World::new();
        let root = world
            .spawn(Window {
                focused: false,
                ..Default::default()
            })
            .id();
        let child = world
            .spawn(Window {
                focused: false,
                resolution: bevy::window::WindowResolution::default()
                    .with_scale_factor_override(1.5),
                ..Default::default()
            })
            .id();
        let unrelated = world.spawn(Window::default()).id();
        let unrelated_title = world.get::<Window>(unrelated).unwrap().title.clone();
        let child_id = ViewportId::from_hash_of("child");
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);

        let mut root_output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.ctx()
                .show_viewport_deferred(child_id, egui::ViewportBuilder::default(), |_, _| {});
            ui.ctx()
                .send_viewport_cmd_to(child_id, ViewportCommand::Title("Inspector".to_owned()));
            ui.ctx().send_viewport_cmd_to(
                child_id,
                ViewportCommand::InnerSize(egui::vec2(480.0, 320.0)),
            );
            ui.ctx().send_viewport_cmd_to(
                child_id,
                ViewportCommand::OuterPosition(egui::pos2(-120.0, 81.0)),
            );
            ui.ctx()
                .send_viewport_cmd_to(child_id, ViewportCommand::Maximized(true));
            ui.ctx()
                .send_viewport_cmd_to(child_id, ViewportCommand::Resizable(false));
            ui.ctx().send_viewport_cmd_to(
                child_id,
                ViewportCommand::BeginResize(egui::ResizeDirection::SouthEast),
            );
        });
        let mut input = egui::RawInput {
            viewport_id: child_id,
            ..Default::default()
        };
        input
            .viewports
            .insert(child_id, egui::ViewportInfo::default());
        let mut child_output = ctx.run_ui(input, |ui| {
            ui.ctx()
                .send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::InnerSize(egui::vec2(f32::NAN, 200.0)));
            ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
        });

        root_output.textures_delta.clear();
        child_output.textures_delta.clear();
        let target = |id| {
            if id == ViewportId::ROOT {
                Some(root)
            } else if id == child_id {
                Some(child)
            } else {
                None
            }
        };
        queue_viewport_commands(
            &mut world.commands(),
            &root_output.viewport_output,
            1.25,
            target,
        );
        queue_viewport_commands(
            &mut world.commands(),
            &child_output.viewport_output,
            1.25,
            target,
        );
        world.flush();

        let mut inspector = world.get_mut::<Window>(child).unwrap();
        assert_eq!(inspector.title, "Inspector");
        assert!(!inspector.resizable);
        assert_eq!(inspector.internal.take_resize_request(), None);
        assert_eq!(inspector.resolution.size(), Vec2::new(600.0, 400.0));
        let position = bevy::window::WindowPosition::At(IVec2::new(-225, 152));
        assert_eq!(inspector.position, position);
        assert_eq!(inspector.internal.take_maximize_request(), Some(true));
        assert_eq!(inspector.internal.take_minimize_request(), Some(true));
        assert!(!inspector.focused);
        assert!(world.get::<Window>(root).unwrap().focused);
        assert_eq!(
            world.get::<Window>(unrelated).unwrap().title,
            unrelated_title
        );

        let mut restore_output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.ctx()
                .show_viewport_deferred(child_id, egui::ViewportBuilder::default(), |_, _| {});
            ui.ctx()
                .send_viewport_cmd_to(child_id, ViewportCommand::Minimized(false));
            ui.ctx()
                .send_viewport_cmd_to(child_id, ViewportCommand::Maximized(false));
            ui.ctx()
                .send_viewport_cmd_to(child_id, ViewportCommand::Resizable(true));
            ui.ctx().send_viewport_cmd_to(
                child_id,
                ViewportCommand::BeginResize(egui::ResizeDirection::SouthEast),
            );
            ui.ctx().send_viewport_cmd_to(
                child_id,
                ViewportCommand::OuterPosition(egui::pos2(f32::INFINITY, 81.0)),
            );
        });
        restore_output.textures_delta.clear();
        queue_viewport_commands(
            &mut world.commands(),
            &restore_output.viewport_output,
            1.25,
            target,
        );
        world.flush();

        let mut inspector = world.get_mut::<Window>(child).unwrap();
        assert_eq!(inspector.position, position);
        assert_eq!(inspector.internal.take_minimize_request(), Some(false));
        assert_eq!(inspector.internal.take_maximize_request(), Some(false));
        assert!(inspector.resizable);
        assert_eq!(
            inspector.internal.take_resize_request(),
            Some(CompassOctant::SouthEast)
        );
        for entity in [root, unrelated] {
            let mut window = world.get_mut::<Window>(entity).unwrap();
            assert_eq!(window.position, bevy::window::WindowPosition::Automatic);
            assert_eq!(window.internal.take_minimize_request(), None);
            assert_eq!(window.internal.take_maximize_request(), None);
            assert_eq!(window.internal.take_resize_request(), None);
        }
    }
}
