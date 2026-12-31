use std::{
    io,
    process::Command,
    sync::{Arc, Mutex},
};

use bevy::prelude::*;
use egui_bevy::{EguiBevySet, RenderBackend, UpdateMode};

use super::update_controls::UpdateControls;

const BACKENDS: &[(RenderBackend, &str, &str)] = &[
    (RenderBackend::Default, "default", "Default"),
    #[cfg(target_os = "windows")]
    (RenderBackend::Dx12, "dx12", "DX12"),
    #[cfg(not(target_vendor = "apple"))]
    (RenderBackend::Vulkan, "vulkan", "Vulkan"),
    #[cfg(target_vendor = "apple")]
    (RenderBackend::Metal, "metal", "Metal"),
    (RenderBackend::Gl, "gl", "GL"),
];

#[derive(Clone)]
pub(super) struct NativeControls {
    pub(super) backend: RenderBackend,
    pub(super) update: UpdateControls,
    restart: Arc<Mutex<Option<&'static str>>>,
}

impl NativeControls {
    pub(super) fn from_args() -> Result<Self, &'static str> {
        let mut backend = RenderBackend::Default;
        let mut mode = UpdateMode::Inherit;
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            if arg == "--backend" {
                let value = args.next().ok_or("Missing value for --backend")?;
                backend = BACKENDS
                    .iter()
                    .find(|(_, name, _)| name.eq_ignore_ascii_case(&value))
                    .map(|(backend, _, _)| *backend)
                    .ok_or("Unsupported graphics backend on this platform")?;
            } else if let Some(value) = arg.strip_prefix("--update-mode=") {
                mode = UpdateControls::parse_mode(value)
                    .ok_or("Use --update-mode=inherit|continuous|reactive|low-power")?;
            } else {
                return Err("Use --backend <name> or --update-mode=<mode>");
            }
        }
        Ok(Self {
            backend,
            update: UpdateControls::new(mode),
            restart: Arc::default(),
        })
    }

    pub(super) fn install(&self, app: &mut App) {
        self.update.clone().install(app);
        let restart = Arc::clone(&self.restart);
        app.add_systems(
            Update,
            (move |mut exit: MessageWriter<AppExit>| {
                if restart.lock().unwrap().is_some() {
                    exit.write(AppExit::Success);
                }
            })
            .after(EguiBevySet::RunUi),
        );
    }

    pub(super) fn show(&self, ui: &mut egui::Ui) {
        self.update.show(ui);
        ui.horizontal_wrapped(|ui| {
            ui.label("Graphics backend (restart)");
            for &(backend, argument, label) in BACKENDS {
                if ui
                    .selectable_label(self.backend == backend, label)
                    .clicked()
                    && self.backend != backend
                {
                    *self.restart.lock().unwrap() = Some(argument);
                }
            }
        });
    }

    pub(super) fn restart_if_requested(&self) -> io::Result<()> {
        let Some(backend) = self.restart.lock().unwrap().take() else {
            return Ok(());
        };
        // Start the new process after Bevy's exit systems save UI and window state.
        Command::new(std::env::current_exe()?)
            .args(["--backend", backend])
            .arg(format!("--update-mode={}", self.update.argument()))
            .spawn()?;
        Ok(())
    }
}
