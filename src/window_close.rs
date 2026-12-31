use std::collections::BTreeSet;

use bevy::{
    prelude::*,
    window::{ClosingWindow, ExitSystems, WindowCloseRequested, close_when_requested},
};

use super::{EguiBevySet, ui};

#[derive(Default, Resource)]
pub(super) struct CloseRequests {
    os: BTreeSet<Entity>,
    title: BTreeSet<Entity>,
    next_title: BTreeSet<Entity>,
    explicit: BTreeSet<Entity>,
    cancelled: BTreeSet<Entity>,
}

pub(super) fn install(app: &mut App) {
    app.add_message::<WindowCloseRequested>()
        .init_resource::<CloseRequests>()
        .add_systems(
            Update,
            collect.before(ui::run_ui).in_set(EguiBevySet::RunUi),
        )
        .add_systems(Update, apply.after(ui::run_ui).in_set(EguiBevySet::RunUi))
        .add_systems(
            Last,
            cancel_os_closes
                .after(close_when_requested)
                .before(ExitSystems),
        );
}

impl CloseRequests {
    pub(super) fn events(&self, window: Entity) -> Vec<egui::ViewportEvent> {
        if self.os.contains(&window) || self.title.contains(&window) {
            vec![egui::ViewportEvent::Close]
        } else {
            Vec::new()
        }
    }

    pub(super) fn request_from_title(&mut self, window: Entity) {
        self.next_title.insert(window);
    }

    pub(super) fn record_commands(
        &mut self,
        viewports: &egui::OrderedViewportIdMap<egui::ViewportOutput>,
        window_for: impl Fn(egui::ViewportId) -> Option<Entity>,
    ) {
        for (&id, viewport) in viewports {
            let Some(window) = window_for(id) else {
                continue;
            };
            for command in &viewport.commands {
                match command {
                    egui::ViewportCommand::Close => {
                        self.explicit.insert(window);
                    }
                    egui::ViewportCommand::CancelClose => {
                        self.cancelled.insert(window);
                    }
                    _ => {}
                }
            }
        }
    }
}

fn collect(mut requests: ResMut<CloseRequests>, mut events: MessageReader<WindowCloseRequested>) {
    requests.os.clear();
    requests.os.extend(events.read().map(|event| event.window));
    let pending = std::mem::take(&mut requests.next_title);
    requests.title = pending;
    requests.explicit.clear();
    requests.cancelled.clear();
}

fn apply(requests: Res<CloseRequests>, windows: Query<(), With<Window>>, mut commands: Commands) {
    // A close request sent after the last UI update may already be marked by Bevy.
    remove_cancelled_markers(&requests, &mut commands);
    for &window in requests.explicit.union(&requests.title) {
        if !requests.cancelled.contains(&window) && windows.contains(window) {
            commands.entity(window).try_despawn();
        }
    }
}

fn cancel_os_closes(requests: Res<CloseRequests>, mut commands: Commands) {
    // Bevy marks newly requested OS closes in Last, then despawns them the next frame.
    remove_cancelled_markers(&requests, &mut commands);
}

fn remove_cancelled_markers(requests: &CloseRequests, commands: &mut Commands) {
    for &window in requests.cancelled.intersection(&requests.os) {
        commands.entity(window).try_remove::<ClosingWindow>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::window::WindowPlugin;

    #[test]
    fn cancelling_a_close_keeps_that_window_open_without_consuming_other_requests() {
        let mut app = App::new();
        app.add_plugins(WindowPlugin {
            primary_window: None,
            ..default()
        });
        install(&mut app);
        let kept = app.world_mut().spawn(Window::default()).id();
        let closed = app.world_mut().spawn(Window::default()).id();
        app.add_systems(
            Update,
            (move |mut requests: ResMut<CloseRequests>| {
                let context = egui::Context::default();
                let mut input = egui::RawInput::default();
                input
                    .viewports
                    .entry(egui::ViewportId::ROOT)
                    .or_default()
                    .events = requests.events(kept);
                let output = context.run_ui(input, |ui| {
                    if ui.input(|input| input.viewport().close_requested()) {
                        ui.ctx()
                            .send_viewport_cmd(egui::ViewportCommand::CancelClose);
                    }
                });
                requests.record_commands(&output.viewport_output, |id| {
                    (id == egui::ViewportId::ROOT).then_some(kept)
                });
                output.drop_without_applying_deltas();
            })
            .after(collect)
            .before(apply),
        );
        app.world_mut()
            .write_message(WindowCloseRequested { window: kept });
        app.world_mut()
            .write_message(WindowCloseRequested { window: closed });
        app.update();
        assert!(app.world().get::<ClosingWindow>(kept).is_none());
        assert!(app.world().get::<ClosingWindow>(closed).is_some());
        app.update();
        assert!(app.world().get::<Window>(kept).is_some());
        assert!(app.world().get::<Window>(closed).is_none());
        assert!(
            app.world()
                .resource::<CloseRequests>()
                .events(kept)
                .is_empty()
        );
    }
}
