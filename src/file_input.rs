#[cfg(not(target_arch = "wasm32"))]
use bevy::prelude::*;

use super::UiStates;

#[derive(Default)]
pub(super) struct FileInput {
    pub(super) hovered: Vec<egui::HoveredFile>,
    pub(super) dropped: Vec<egui::DroppedFileHandle>,
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn collect(
    mut states: ResMut<UiStates>,
    mut events: MessageReader<bevy::window::FileDragAndDrop>,
) {
    use bevy::window::FileDragAndDrop;
    use std::sync::Arc;

    for event in events.read() {
        match event {
            FileDragAndDrop::HoveredFile { window, path_buf } => {
                if let Some(ui) = states.windows.get_mut(window) {
                    ui.files.hovered.push(egui::HoveredFile {
                        path: Some(path_buf.clone()),
                        ..Default::default()
                    });
                }
            }
            FileDragAndDrop::HoveredFileCanceled { window } => {
                if let Some(ui) = states.windows.get_mut(window) {
                    ui.files.hovered.clear();
                }
            }
            FileDragAndDrop::DroppedFile { window, path_buf } => {
                if let Some(ui) = states.windows.get_mut(window) {
                    ui.files.hovered.clear();
                    ui.files
                        .dropped
                        .push(Arc::new(NativeFile(path_buf.clone())));
                }
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
struct NativeFile(std::path::PathBuf);

#[cfg(not(target_arch = "wasm32"))]
impl egui::DroppedFile for NativeFile {
    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|error| error.to_string())
    }
}

#[cfg(target_arch = "wasm32")]
#[path = "file_input/web.rs"]
mod web;

#[cfg(target_arch = "wasm32")]
pub(super) use web::collect;
