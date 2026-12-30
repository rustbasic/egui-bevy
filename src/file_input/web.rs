use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    pin::Pin,
    rc::Rc,
    sync::Arc,
};

use bevy::{
    ecs::system::NonSendMarker,
    prelude::*,
    window::{PrimaryWindow, RawHandleWrapper},
};
use raw_window_handle::RawWindowHandle;
use send_wrapper::SendWrapper;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{DragEvent, File, HtmlCanvasElement};

use super::{FileInput, UiStates};

const EVENTS: [&str; 4] = ["dragenter", "dragover", "dragleave", "drop"];

pub(crate) fn collect(
    _main_thread: NonSendMarker,
    primary: Query<(Entity, &RawHandleWrapper), With<PrimaryWindow>>,
    mut states: ResMut<UiStates>,
    mut listener: Local<Option<SendWrapper<CanvasFileInput>>>,
) {
    let Some((ui, canvas)) = primary.single().ok().and_then(|(window, handle)| {
        Some((states.windows.get_mut(&window)?, window_canvas(handle)?))
    }) else {
        *listener = None;
        return;
    };
    if listener
        .as_ref()
        .is_none_or(|current| current.canvas != canvas)
    {
        *listener = CanvasFileInput::new(canvas, ui.context.clone()).map(SendWrapper::new);
    }
    if let Some(listener) = listener.as_ref() {
        let mut pending = listener.files.borrow_mut();
        ui.files.hovered.clone_from(&pending.hovered);
        ui.files.dropped.append(&mut pending.dropped);
    }
}

fn window_canvas(handle: &RawHandleWrapper) -> Option<HtmlCanvasElement> {
    match handle.get_window_handle() {
        RawWindowHandle::WebCanvas(handle) => {
            // Winit's web handle points to a wasm-bindgen JsValue. Bevy's wrapper keeps the
            // window alive for this borrow, and the system runs on the browser thread.
            let value = unsafe { handle.obj.cast::<JsValue>().as_ref() };
            value.clone().dyn_into().ok()
        }
        RawWindowHandle::Web(handle) => web_sys::window()?
            .document()?
            .query_selector(&format!("canvas[data-raw-handle=\"{}\"]", handle.id))
            .ok()??
            .dyn_into()
            .ok(),
        _ => None,
    }
}

pub(crate) struct CanvasFileInput {
    canvas: HtmlCanvasElement,
    files: Rc<RefCell<FileInput>>,
    listener: Closure<dyn FnMut(DragEvent)>,
}

impl CanvasFileInput {
    fn new(canvas: HtmlCanvasElement, context: egui::Context) -> Option<Self> {
        let files = Rc::new(RefCell::new(FileInput::default()));
        let pending = files.clone();
        let listener = Closure::wrap(Box::new(move |event: DragEvent| {
            let mut pending = pending.borrow_mut();
            let kind = event.type_();
            if kind == "dragleave" {
                if !pending.hovered.is_empty() {
                    pending.hovered.clear();
                    context.request_repaint();
                }
                return;
            }
            let Some(transfer) = event.data_transfer() else {
                return;
            };
            if !transfer.types().includes(&JsValue::from_str("Files"), 0) {
                return;
            }
            event.prevent_default();
            if kind == "drop" {
                pending.hovered.clear();
                if let Some(files) = transfer.files() {
                    pending.dropped.extend(
                        (0..files.length())
                            .filter_map(|index| files.get(index))
                            .map(|file| Arc::new(WebFile::new(file)) as egui::DroppedFileHandle),
                    );
                }
            } else {
                let items = transfer.items();
                pending.hovered = (0..items.length())
                    .filter_map(|index| items.get(index))
                    .filter(|item| item.kind() == "file")
                    .map(|item| egui::HoveredFile {
                        mime: item.type_(),
                        ..Default::default()
                    })
                    .collect();
                if pending.hovered.is_empty() {
                    pending.hovered.push(egui::HoveredFile::default());
                }
            }
            context.request_repaint();
        }) as Box<dyn FnMut(DragEvent)>);
        let input = Self {
            canvas,
            files,
            listener,
        };
        for event in EVENTS {
            input
                .canvas
                .add_event_listener_with_callback(event, input.listener.as_ref().unchecked_ref())
                .ok()?;
        }
        Some(input)
    }
}

impl Drop for CanvasFileInput {
    fn drop(&mut self) {
        for event in EVENTS {
            let _ = self
                .canvas
                .remove_event_listener_with_callback(event, self.listener.as_ref().unchecked_ref());
        }
    }
}

struct WebFile {
    path: PathBuf,
    file: SendWrapper<File>,
}

impl std::fmt::Debug for WebFile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_tuple("WebFile").field(&self.path).finish()
    }
}

impl WebFile {
    fn new(file: File) -> Self {
        Self {
            path: PathBuf::from(file.name()),
            file: SendWrapper::new(file),
        }
    }
}

impl egui::DroppedFile for WebFile {
    fn path(&self) -> &Path {
        &self.path
    }

    fn bytes_async(&self) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, String>> + '_>> {
        Box::pin(async move {
            if !self.file.valid() {
                return Err("Read browser files on the thread that received the drop.".into());
            }
            let buffer = wasm_bindgen_futures::JsFuture::from(self.file.array_buffer())
                .await
                .map_err(|error| format!("Could not read browser file: {error:?}"))?;
            Ok(wasm_bindgen_futures::js_sys::Uint8Array::new(&buffer).to_vec())
        })
    }
}
