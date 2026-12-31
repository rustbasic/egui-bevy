use bevy::prelude::*;
use egui_bevy::{EguiBevySet, UpdateMode};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

const MODES: [(UpdateMode, &str, &str); 4] = [
    (UpdateMode::Inherit, "Inherit", "inherit"),
    (UpdateMode::Continuous, "Continuous", "continuous"),
    (UpdateMode::Reactive, "Reactive", "reactive"),
    (UpdateMode::LowPower, "LowPower", "low-power"),
];

#[derive(Clone, Resource)]
pub(super) struct UpdateControls(Arc<Mutex<UpdateDisplay>>);

struct UpdateDisplay {
    selected: UpdateMode,
    updates_per_second: Option<f64>,
}

#[derive(Default)]
struct UpdateSample {
    started_at: Option<Duration>,
    updates: u32,
}

impl UpdateControls {
    pub(super) fn new(selected: UpdateMode) -> Self {
        Self(Arc::new(Mutex::new(UpdateDisplay {
            selected,
            updates_per_second: None,
        })))
    }

    pub(super) fn install(self, app: &mut App) {
        app.insert_resource(self)
            .add_systems(Update, sync_update_controls.after(EguiBevySet::RunUi));
    }

    pub(super) fn parse_mode(argument: &str) -> Option<UpdateMode> {
        MODES
            .iter()
            .find(|(_, _, name)| *name == argument)
            .map(|(mode, _, _)| *mode)
    }

    pub(super) fn selected(&self) -> UpdateMode {
        self.0.lock().unwrap().selected
    }

    pub(super) fn argument(&self) -> &'static str {
        let selected = self.selected();
        MODES
            .iter()
            .find(|(mode, _, _)| *mode == selected)
            .map_or("inherit", |(_, _, name)| *name)
    }

    pub(super) fn show(&self, ui: &mut egui::Ui) {
        let mut display = self.0.lock().unwrap();
        ui.horizontal_wrapped(|ui| {
            ui.label("Update mode");
            let selected_label = MODES
                .iter()
                .find(|(mode, _, _)| *mode == display.selected)
                .map_or("Inherit", |(_, label, _)| *label);
            let previous = display.selected;
            egui::ComboBox::from_id_salt("update-mode")
                .selected_text(selected_label)
                .show_ui(ui, |ui| {
                    for (mode, label, _) in MODES {
                        ui.selectable_value(&mut display.selected, mode, label);
                    }
                });
            if display.selected != previous {
                display.updates_per_second = None;
            }
            match display.updates_per_second {
                Some(rate) => ui.label(format!("{rate:.1} updates/s")),
                None => ui.label("— updates/s"),
            };
        });
    }
}

fn sync_update_controls(
    controls: Res<UpdateControls>,
    mut mode: ResMut<UpdateMode>,
    time: Res<Time<Real>>,
    mut sample: Local<UpdateSample>,
) {
    let mut display = controls.0.lock().unwrap();
    let changed = mode.set_if_neq(display.selected);
    let now = time.elapsed();
    let Some(started_at) = sample.started_at.filter(|_| !changed) else {
        sample.started_at = Some(now);
        sample.updates = 0;
        display.updates_per_second = None;
        return;
    };

    sample.updates += 1;
    let elapsed = now - started_at;
    if elapsed >= Duration::from_secs(1) {
        display.updates_per_second = Some(f64::from(sample.updates) / elapsed.as_secs_f64());
        sample.started_at = Some(now);
        sample.updates = 0;
    }
}
