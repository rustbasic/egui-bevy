use bevy::prelude::*;
use serde::{Serialize, de::DeserializeOwned};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;
use std::{fmt::Write, io};

#[cfg(not(target_arch = "wasm32"))]
mod native;

/// App-scoped storage for values supplied by the app.
///
/// Configure it with [`crate::EguiBevyPlugin::with_persistence`]. Bevy systems can read the
/// `EzStorage` resource, and egui callbacks can retrieve it with [`Self::from_context`].
/// Values are stored as RON files on native platforms and as `localStorage` entries on the web.
#[derive(Clone, Resource)]
pub struct EzStorage {
    #[cfg(not(target_arch = "wasm32"))]
    files: Arc<native::FileStorage>,
    #[cfg(target_arch = "wasm32")]
    namespace: String,
}

impl EzStorage {
    fn new(app_id: &str) -> io::Result<Self> {
        let namespace = storage_component(app_id)?;
        Ok(Self {
            #[cfg(not(target_arch = "wasm32"))]
            files: Arc::new(native::FileStorage::new(native::app_directory(&namespace)?)),
            #[cfg(target_arch = "wasm32")]
            namespace,
        })
    }

    /// Gets the configured app storage from an egui-bevy UI context.
    pub fn from_context(context: &egui::Context) -> Option<Self> {
        context.data(|data| data.get_temp(egui::Id::unique("egui-bevy-ez-storage")))
    }

    /// Reads and deserializes the stored value, returning `Ok(None)` for a missing key.
    /// On desktop, this read is ordered after earlier saves submitted through this storage handle.
    pub fn load<T: DeserializeOwned>(&self, key: &str) -> io::Result<Option<T>> {
        self.load_value(&storage_component(key)?)
    }

    // Internal state keys live alongside app data. App keys always have an "s-" prefix.
    pub(super) fn load_value<T: DeserializeOwned>(&self, key: &str) -> io::Result<Option<T>> {
        #[cfg(not(target_arch = "wasm32"))]
        let text = self.files.read(key.to_owned())?;
        #[cfg(target_arch = "wasm32")]
        let text = local_storage()?
            .get_item(&self.web_key(key))
            .map_err(js_error)?;

        text.map(|text| {
            ron::from_str(&text).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
        })
        .transpose()
    }

    /// Saves an owned value under `key`.
    ///
    /// On desktop, this queues RON serialization and file writing on a worker. Saves run in
    /// submission order. Use [`Self::flush`] to wait for completion and check write errors.
    /// In a browser, this writes to `localStorage` synchronously and returns any error directly.
    pub fn save_async<T: Serialize + Send + 'static>(&self, key: &str, value: T) -> io::Result<()> {
        self.save_value(&storage_component(key)?, value)
    }

    pub(super) fn save_value<T: Serialize + Send + 'static>(
        &self,
        key: &str,
        value: T,
    ) -> io::Result<()> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.files.save(key.to_owned(), move || {
                ron::to_string(&value).map_err(io::Error::other)
            })
        }
        #[cfg(target_arch = "wasm32")]
        {
            let text = ron::to_string(&value).map_err(io::Error::other)?;
            local_storage()?
                .set_item(&self.web_key(key), &text)
                .map_err(js_error)
        }
    }

    /// Waits for queued saves and returns the first save error since the last flush.
    /// egui-bevy calls this on normal app exit. Browser writes finish within `save_async`.
    pub fn flush(&self) -> io::Result<()> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.files.flush()
        }
        #[cfg(target_arch = "wasm32")]
        Ok(())
    }

    pub(super) fn attach(&self, context: &egui::Context) {
        context.data_mut(|data| {
            data.get_temp_mut_or_insert_with(egui::Id::unique("egui-bevy-ez-storage"), || {
                self.clone()
            });
        });
    }

    #[cfg(target_arch = "wasm32")]
    fn web_key(&self, key: &str) -> String {
        format!("egui-bevy:{}:{key}", self.namespace)
    }
}

pub(super) fn install(app: &mut App, app_id: &str) -> Option<EzStorage> {
    match EzStorage::new(app_id) {
        Ok(storage) => {
            app.insert_resource(storage.clone());
            #[cfg(not(target_arch = "wasm32"))]
            app.add_systems(Last, flush_on_exit.in_set(bevy::app::OnAppExitSystems));
            Some(storage)
        }
        Err(error) => {
            bevy::log::warn!("Could not configure EzStorage for {app_id:?}: {error}");
            None
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn flush_on_exit(storage: Res<EzStorage>, mut exits: MessageReader<AppExit>) {
    if exits.read().next().is_some()
        && let Err(error) = storage.flush()
    {
        bevy::log::warn!("EzStorage could not finish saving on exit: {error}");
    }
}

fn storage_component(name: &str) -> io::Result<String> {
    if name.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "storage ID or key is empty",
        ));
    }
    // Keep names distinct on case-insensitive filesystems and escape separators and reserved names.
    let mut component = String::from("s-");
    for byte in name.bytes() {
        if byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_') {
            component.push(char::from(byte));
        } else {
            write!(component, "~{byte:02x}").expect("writing to a String cannot fail");
        }
    }
    Ok(component)
}

#[cfg(target_arch = "wasm32")]
fn local_storage() -> io::Result<web_sys::Storage> {
    web_sys::window()
        .ok_or_else(|| io::Error::other("browser window is unavailable"))?
        .local_storage()
        .map_err(js_error)?
        .ok_or_else(|| io::Error::other("browser localStorage is unavailable"))
}

#[cfg(target_arch = "wasm32")]
fn js_error(error: wasm_bindgen::JsValue) -> io::Error {
    io::Error::other(format!("localStorage: {error:?}"))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::{path::Path, thread};

    fn storage_at(path: &Path) -> EzStorage {
        EzStorage {
            files: Arc::new(native::FileStorage::new(path.to_owned())),
        }
    }

    #[test]
    fn saves_on_the_worker_and_reads_the_latest_value_per_key() {
        struct CheckWorker(thread::ThreadId);

        impl Serialize for CheckWorker {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                if thread::current().id() == self.0 {
                    return Err(serde::ser::Error::custom("serialization ran on the caller"));
                }
                serializer.serialize_u8(3)
            }
        }

        let directory = tempfile::tempdir().unwrap();
        let storage = storage_at(directory.path());
        assert_eq!(storage.load::<String>("theme").unwrap(), None);
        storage.save_async("theme", "light").unwrap();
        storage.save_async("theme", "dark").unwrap();
        storage.save_async("layout", [640, 480]).unwrap();
        storage
            .save_async("thread", CheckWorker(thread::current().id()))
            .unwrap();

        assert_eq!(
            storage.load::<String>("theme").unwrap().as_deref(),
            Some("dark")
        );
        assert_eq!(
            storage.load::<[u32; 2]>("layout").unwrap(),
            Some([640, 480])
        );
        assert_eq!(storage.load::<u8>("thread").unwrap(), Some(3));
        storage.flush().unwrap();
    }

    #[test]
    fn reports_serialization_failure_and_keeps_the_previous_value() {
        struct InvalidValue;

        impl Serialize for InvalidValue {
            fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom("invalid value"))
            }
        }

        let directory = tempfile::tempdir().unwrap();
        let storage = storage_at(directory.path());
        storage.save_async("count", 42_u8).unwrap();
        storage.save_async("count", InvalidValue).unwrap();

        assert!(
            storage
                .flush()
                .unwrap_err()
                .to_string()
                .contains("invalid value")
        );
        assert_eq!(storage.load::<u8>("count").unwrap(), Some(42));
    }

    #[test]
    fn restores_theme_and_window_layout_without_using_app_data_keys() {
        use crate::ui_persistence::{restore_memory, save_memory};

        let directory = tempfile::tempdir().unwrap();
        let storage = storage_at(directory.path());
        let context = egui::Context::default();
        let window_id = egui::Id::unique("restored-window");
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        };
        context.set_theme(egui::Theme::Light);
        let output = context.run_pass(input.clone(), |ctx| {
            egui::Window::new("Layout")
                .id(window_id)
                .default_pos(egui::pos2(80.0, 100.0))
                .show(ctx, |ui| {
                    ui.label("Persisted window");
                });
        });
        output.drop_without_applying_deltas();
        let original = context
            .memory(|memory| memory.area_rect(window_id))
            .unwrap();
        storage.save_async("egui-memory", 42).unwrap();
        save_memory(&context, &storage);
        storage.flush().unwrap();

        let reopened = storage_at(directory.path());
        let new_context = egui::Context::default();
        restore_memory(&new_context, &reopened);
        assert_eq!(new_context.theme(), egui::Theme::Light);
        assert!(EzStorage::from_context(&new_context).is_some());
        assert_eq!(reopened.load::<i32>("egui-memory").unwrap(), Some(42));
        let output = new_context.run_pass(input, |ctx| {
            egui::Window::new("Layout")
                .id(window_id)
                .default_pos(egui::pos2(30.0, 40.0))
                .show(ctx, |ui| {
                    ui.label("Persisted window");
                });
        });
        output.drop_without_applying_deltas();
        assert_eq!(
            new_context
                .memory(|memory| memory.area_rect(window_id))
                .unwrap()
                .min,
            original.min
        );
    }

    #[test]
    fn restores_egui_window_layout_inside_a_deferred_viewport() {
        use crate::ui_persistence::{restore_memory, save_memory};

        let directory = tempfile::tempdir().unwrap();
        let storage = storage_at(directory.path());
        let viewport = egui::ViewportId::from_hash_of("deferred");
        let window = egui::Id::unique("deferred-window");
        let mut input = egui::RawInput::default();
        input.viewports.insert(
            viewport,
            egui::ViewportInfo {
                parent: Some(egui::ViewportId::ROOT),
                ..Default::default()
            },
        );
        let mut child_input = input.clone();
        child_input.viewport_id = viewport;
        let run_frame = |ctx: &egui::Context, position| {
            ctx.run_pass(input.clone(), |ctx| {
                ctx.show_viewport_deferred(viewport, egui::ViewportBuilder::default(), |_, _| {});
            })
            .drop_without_applying_deltas();
            ctx.run_pass(child_input.clone(), |ctx| {
                egui::Window::new("Deferred layout")
                    .id(window)
                    .default_pos(position)
                    .show(ctx, |ui| {
                        ui.label("Persisted window");
                    });
            })
            .drop_without_applying_deltas();
            ctx.memory(|memory| memory.area_rect(window)).unwrap().min
        };

        let context = egui::Context::default();
        context.set_embed_viewports(false);
        let original = run_frame(&context, egui::pos2(80.0, 100.0));
        save_memory(&context, &storage);
        storage.flush().unwrap();

        let reopened = egui::Context::default();
        reopened.set_embed_viewports(false);
        restore_memory(&reopened, &storage_at(directory.path()));
        assert_eq!(run_frame(&reopened, egui::pos2(30.0, 40.0)), original);
    }

    #[test]
    fn exit_flushes_context_writes_and_keeps_app_namespaces_distinct() {
        let directory = tempfile::tempdir().unwrap();
        let app_path = directory.path().join(storage_component("Avalab").unwrap());
        let other_path = directory.path().join(storage_component("avalab").unwrap());
        let storage = storage_at(&app_path);
        let mut app = App::new();
        app.insert_resource(storage.clone())
            .add_systems(Last, flush_on_exit.in_set(bevy::app::OnAppExitSystems));
        let context = egui::Context::default();
        storage.attach(&context);
        EzStorage::from_context(&context)
            .unwrap()
            .save_async("../theme", "system")
            .unwrap();
        app.world_mut().write_message(AppExit::Success);
        app.update();

        let reopened = storage_at(&app_path);
        assert_eq!(
            reopened.load::<String>("../theme").unwrap().as_deref(),
            Some("system")
        );
        assert_eq!(
            storage_at(&other_path).load::<String>("../theme").unwrap(),
            None
        );
        assert!(!directory.path().join("theme.ron").exists());
    }
}
