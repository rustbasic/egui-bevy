use std::time::Duration;

use bevy::{app::OnAppExitSystems, platform::time::Instant, prelude::*, window::PrimaryWindow};
use serde::{Deserialize, Serialize};

use super::{EzStorage, UiStates, input, ui};

const MEMORY_KEY: &str = "egui-memory";
pub(super) const SAVE_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Resource, Default)]
struct UiPersistence {
    context: Option<egui::Context>,
    last_save: Option<Instant>,
}

#[derive(Deserialize, Serialize)]
struct SavedUiState {
    memory: egui::Memory,
    viewports: Vec<egui::ViewportId>,
}

pub(super) fn install(app: &mut App) {
    app.init_resource::<UiPersistence>().add_systems(
        Update,
        restore_root_memory
            .after(input::collect_input)
            .before(ui::run_ui),
    );
    let save = save.in_set(OnAppExitSystems);
    #[cfg(not(target_arch = "wasm32"))]
    let save = save.before(super::ez_storage::flush_on_exit);
    app.add_systems(Last, save);
}

fn restore_root_memory(
    states: Res<UiStates>,
    primary: Query<Entity, With<PrimaryWindow>>,
    storage: Res<EzStorage>,
    mut persistence: ResMut<UiPersistence>,
    #[cfg(target_arch = "wasm32")] _main_thread: bevy::ecs::system::NonSendMarker,
    #[cfg(target_arch = "wasm32")] mut page_save: Local<
        Option<send_wrapper::SendWrapper<PageSave>>,
    >,
) {
    let Some(context) = primary
        .single()
        .ok()
        .and_then(|entity| states.windows.get(&entity))
        .map(|ui| &ui.context)
    else {
        return;
    };
    if persistence.context.as_ref() == Some(context) {
        return;
    }

    if let Some(previous) = &persistence.context {
        context.memory_mut(|memory| *memory = previous.memory(Clone::clone));
        storage.attach(context);
    } else {
        restore_memory(context, &storage);
    }
    persistence.context = Some(context.clone());
    persistence.last_save = Some(Instant::now());
    #[cfg(target_arch = "wasm32")]
    {
        *page_save =
            PageSave::new(context.clone(), (*storage).clone()).map(send_wrapper::SendWrapper::new);
    }
}

pub(super) fn restore_memory(context: &egui::Context, storage: &EzStorage) {
    match storage.load_value::<SavedUiState>(MEMORY_KEY) {
        Ok(Some(saved)) => {
            context.memory_mut(|memory| *memory = saved.memory);
            // Register known children before egui prunes their saved areas on the first pass.
            // A child the app no longer requests is removed at the end of that pass.
            for viewport in saved.viewports {
                context.request_repaint_of(viewport);
            }
            storage.attach(context);
        }
        Ok(None) => {}
        Err(error) => warn!("egui-bevy could not restore egui UI state: {error}"),
    }
}

pub(super) fn save_memory(context: &egui::Context, storage: &EzStorage) {
    if context.cumulative_pass_nr_for(egui::ViewportId::ROOT) == 0 {
        return;
    }
    let saved = SavedUiState {
        memory: context.memory(Clone::clone),
        viewports: context.input_for(egui::ViewportId::ROOT, |input| {
            input
                .raw
                .viewports
                .keys()
                .copied()
                .filter(|id| *id != egui::ViewportId::ROOT)
                .collect()
        }),
    };
    if let Err(error) = storage.save_value(MEMORY_KEY, saved) {
        warn!("egui-bevy could not save egui UI state: {error}");
    }
}

fn save(
    storage: Res<EzStorage>,
    mut persistence: ResMut<UiPersistence>,
    mut exits: MessageReader<AppExit>,
) {
    let now = Instant::now();
    let exiting = exits.read().next().is_some();
    let due = persistence
        .last_save
        .is_some_and(|last| now.duration_since(last) >= SAVE_INTERVAL);
    if (exiting || due)
        && let Some(context) = &persistence.context
    {
        save_memory(context, &storage);
        persistence.last_save = Some(now);
    }
}

#[cfg(target_arch = "wasm32")]
struct PageSave {
    window: web_sys::Window,
    callback: wasm_bindgen::closure::Closure<dyn FnMut()>,
}

#[cfg(target_arch = "wasm32")]
impl PageSave {
    fn new(context: egui::Context, storage: EzStorage) -> Option<Self> {
        use wasm_bindgen::{JsCast, closure::Closure};

        let window = web_sys::window()?;
        // Browser reloads and navigation can occur without a Bevy AppExit.
        let callback =
            Closure::wrap(Box::new(move || save_memory(&context, &storage)) as Box<dyn FnMut()>);
        window
            .add_event_listener_with_callback("pagehide", callback.as_ref().unchecked_ref())
            .ok()?;
        Some(Self { window, callback })
    }
}

#[cfg(target_arch = "wasm32")]
impl Drop for PageSave {
    fn drop(&mut self) {
        use wasm_bindgen::JsCast;

        let _ = self.window.remove_event_listener_with_callback(
            "pagehide",
            self.callback.as_ref().unchecked_ref(),
        );
    }
}
