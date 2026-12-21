use bevy::{prelude::*, window::Window};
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
                        | ViewportCommand::InnerSize(_)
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
            let Some(mut window) = world.get_mut::<Window>(entity) else {
                return;
            };
            for command in updates {
                match command {
                    ViewportCommand::Title(title) => window.title = title,
                    ViewportCommand::InnerSize(size) => {
                        // egui points include its zoom; Bevy logical pixels already account for DPI.
                        let size = size * zoom_factor;
                        if size.is_finite() && size.x > 0.0 && size.y > 0.0 {
                            window.resolution.set(size.x.max(1.0), size.y.max(1.0));
                        }
                    }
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

        let inspector = world.get::<Window>(child).unwrap();
        assert_eq!(inspector.title, "Inspector");
        assert_eq!(inspector.resolution.size(), Vec2::new(600.0, 400.0));
        assert!(!inspector.focused);
        assert!(world.get::<Window>(root).unwrap().focused);
        assert_eq!(
            world.get::<Window>(unrelated).unwrap().title,
            unrelated_title
        );
    }
}
