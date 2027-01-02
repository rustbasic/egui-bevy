//! Integration between egui and Bevy Core2d and Core3d.
use bevy::{
    app::{App, Plugin, PluginGroupBuilder},
    camera::NormalizedRenderTarget,
    clipboard::Clipboard,
    core_pipeline::{Core2d, Core2dSystems, Core3d, Core3dSystems, upscaling::upscaling},
    ecs::entity::ContainsEntity,
    prelude::*,
    render::{
        Render, RenderApp, RenderStartup, RenderSystems,
        camera::ExtractedCamera,
        error_handler::{ErrorType, RenderError, RenderErrorHandler, RenderErrorPolicy},
        extract_resource::{ExtractResource, ExtractResourcePlugin},
        render_asset::RenderAssets,
        render_resource::RenderPassDescriptor,
        renderer::{RenderContext, RenderDevice, ViewQuery},
        settings::{RenderCreation, WgpuSettings},
        sync_world::MainEntity,
        texture::GpuImage,
        view::{
            ViewTarget,
            window::{ExtractedWindow, SurfaceData, create_surfaces},
        },
    },
    time::Real,
};
use egui_wgpu::{Renderer, RendererOptions, ScreenDescriptor};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, Mutex, atomic::AtomicBool},
};

mod cursor;
mod ez_storage;
pub use ez_storage::EzStorage;
mod file_input;
#[cfg(not(target_arch = "wasm32"))]
mod gl_pbr;
#[cfg(all(feature = "gl-pbr", not(target_arch = "wasm32")))]
pub use gl_pbr::EguiBevyGlPbrPlugin;
mod image_target;
mod input;
mod keyboard;
pub use keyboard::EguiWindowKeyboardInputs;
mod platform_output;
mod pointer;
pub use pointer::{EguiImagePointerInput, EguiWindowPointerInput, EguiWindowPointerInputs};
#[cfg(not(target_arch = "wasm32"))]
mod render_log;
mod screenshots;
#[cfg(not(target_arch = "wasm32"))]
pub use render_log::{gl_shadow_view_log_layer, render_log_layer};
#[cfg(not(target_arch = "wasm32"))]
mod transparent_viewport;
mod ui;
mod ui_persistence;
#[cfg(all(feature = "winit", not(target_arch = "wasm32")))]
mod update_mode;
#[cfg(all(feature = "winit", not(target_arch = "wasm32")))]
pub use update_mode::UpdateMode;
mod viewport_chrome;
#[cfg(not(target_arch = "wasm32"))]
mod viewport_commands;
pub use viewport_chrome::show_switchable_viewport;
#[cfg(target_arch = "wasm32")]
mod web_canvas_glyphs;
#[cfg(target_arch = "wasm32")]
mod web_clipboard;
#[cfg(target_arch = "wasm32")]
mod web_input;
#[cfg(target_arch = "wasm32")]
mod web_renderer;
#[cfg(all(feature = "winit", target_arch = "wasm32"))]
mod web_repaint;
#[cfg(target_arch = "wasm32")]
pub use web_renderer::{WebRenderBackend, web_render_plugin};
#[cfg(not(target_arch = "wasm32"))]
mod window_close;
mod window_layout;
#[cfg(all(feature = "winit", not(target_arch = "wasm32")))]
mod window_persistence;
#[cfg(target_os = "windows")]
mod windows_gl;
#[cfg(feature = "world-asset-validation")]
mod world_asset_validation;
#[cfg(feature = "world-asset-validation")]
pub use world_asset_validation::{
    CheckedWorldAssetRoot, WorldAssetSpawnFailed, WorldAssetSpawnFailure,
};

/// Builds Bevy's [`DefaultPlugins`] with egui-bevy's console log filter on native platforms.
///
/// Add this group before [`EguiBevyPlugin`]. It accepts the same plugin overrides
/// as Bevy's default group, such as setting a window or renderer plugin.
pub fn default_plugins() -> PluginGroupBuilder {
    let plugins = DefaultPlugins.build();
    #[cfg(not(target_arch = "wasm32"))]
    let plugins = plugins.set(bevy::log::LogPlugin {
        fmt_layer: render_log_layer,
        ..default()
    });
    plugins
}

/// Creates Bevy's default render plugin, preferring DX12 on Windows Native.
///
/// Apply this to `DefaultPlugins` before adding `EguiBevyPlugin`. `WGPU_BACKEND` takes
/// precedence; other platforms retain Bevy's default WGPU settings.
pub fn default_render_plugin() -> bevy::render::RenderPlugin {
    #[cfg(all(target_os = "windows", not(target_arch = "wasm32")))]
    let settings = {
        let mut settings = WgpuSettings::default();
        settings.backends = Some(
            bevy::render::settings::Backends::from_env()
                .unwrap_or(bevy::render::settings::Backends::DX12),
        );
        settings
    };

    #[cfg(not(all(target_os = "windows", not(target_arch = "wasm32"))))]
    let settings = WgpuSettings::default();

    render_plugin_with_settings(settings)
}

/// Graphics backend selection for [`render_plugin_with_backend`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RenderBackend {
    /// Use the platform default, while honoring `WGPU_BACKEND` when it is set.
    #[default]
    Default,
    Dx12,
    Vulkan,
    Metal,
    Gl,
}

/// Creates Bevy's render plugin with the requested graphics backend.
///
/// `Default` honors `WGPU_BACKEND`; otherwise it selects DX12 on Windows, Metal on Apple
/// platforms, and Vulkan on other native platforms. On WebAssembly, Bevy's defaults are kept.
/// Explicit selections override `WGPU_BACKEND`. The selected backend must be enabled by the
/// application's Bevy features; native GL may also require a compatible ANGLE setup.
/// Windows GL uses synchronous pipeline compilation to limit contention on the WGL context.
pub fn render_plugin_with_backend(backend: RenderBackend) -> bevy::render::RenderPlugin {
    use bevy::render::settings::Backends;

    let mut settings = WgpuSettings::default();
    match backend {
        RenderBackend::Default => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                settings.backends = Some(Backends::from_env().unwrap_or_else(|| {
                    #[cfg(target_os = "windows")]
                    {
                        Backends::DX12
                    }
                    #[cfg(target_vendor = "apple")]
                    {
                        Backends::METAL
                    }
                    #[cfg(not(any(target_os = "windows", target_vendor = "apple")))]
                    {
                        Backends::VULKAN
                    }
                }));
            }
        }
        RenderBackend::Dx12 => settings.backends = Some(Backends::DX12),
        RenderBackend::Vulkan => settings.backends = Some(Backends::VULKAN),
        RenderBackend::Metal => settings.backends = Some(Backends::METAL),
        RenderBackend::Gl => settings.backends = Some(Backends::GL),
    }

    render_plugin_with_settings(settings)
}

fn render_plugin_with_settings(settings: WgpuSettings) -> bevy::render::RenderPlugin {
    // WGL has a shared context with a short lock timeout. Avoid compiling
    // pipelines on background workers while the render thread uses it.
    let synchronous_pipeline_compilation = cfg!(target_os = "windows")
        && settings.backends == Some(bevy::render::settings::Backends::GL);
    bevy::render::RenderPlugin {
        render_creation: RenderCreation::Automatic(Box::new(settings)),
        synchronous_pipeline_compilation,
        ..default()
    }
}

const IMAGE_TEXTURE_STATE_ID: &str = "egui-bevy-image-textures";
type ImageAssetId = bevy::asset::AssetId<bevy::image::Image>;
type ImageRequests = HashMap<ImageAssetId, ImageRequest>;
type ImageTextureIds = Arc<Mutex<HashMap<ImageAssetId, egui::TextureId>>>;

#[derive(Clone)]
struct ImageRequest {
    // Keep the asset alive between the UI pass and the renderer consuming this request.
    _image: Handle<bevy::image::Image>,
    texture_id: Option<egui::TextureId>,
}

#[derive(Clone, Default)]
struct ImageTextureState {
    requested: ImageRequests,
    texture_ids: HashMap<ImageAssetId, egui::TextureId>,
}

fn run_image_texture_frame(
    context: &egui::Context,
    texture_ids: &ImageTextureIds,
    pixels_per_point: f32,
    run_ui: impl FnOnce() -> egui::FullOutput,
) -> FramePacket {
    let key = egui::Id::unique(IMAGE_TEXTURE_STATE_ID);
    let texture_ids = texture_ids
        .lock()
        .map(|ids| ids.clone())
        .unwrap_or_default();
    context.data_mut(|data| {
        data.insert_temp(
            key,
            ImageTextureState {
                texture_ids,
                ..Default::default()
            },
        );
    });
    let output = run_ui();
    let requested_images = context.data_mut(|data| {
        let requested = std::mem::take(
            &mut data
                .get_temp_mut_or_default::<ImageTextureState>(key)
                .requested,
        );
        data.remove::<ImageTextureState>(key);
        requested
    });
    FramePacket {
        output,
        pixels_per_point,
        requested_images,
    }
}

/// Requests a Bevy image for display in egui and returns its texture ID when ready.
///
/// Call this during each UI frame that displays the image. The current window or
/// camera renderer registers it on a subsequent render frame. IDs are local to
/// that renderer, so request the image inside each viewport that displays it.
/// A bounded cache keeps recent registrations ready for reuse as images scroll out of view.
///
/// Images use `Rgba8Unorm` or `Rgba8UnormSrgb` and store sRGB-encoded RGB values.
/// A camera can render to an `Rgba8Unorm` image through an `Rgba8UnormSrgb` view
/// to encode the colors as it writes them. On GL backends without alternate view
/// formats, including WebGL2, the plugin uses `Rgba8UnormSrgb` as the camera image's base format.
pub fn request_image_texture(
    context: &egui::Context,
    image: &Handle<bevy::image::Image>,
) -> Option<egui::TextureId> {
    let image_id = image.id();
    context.data_mut(|data| {
        let state = data
            .get_temp_mut_or_default::<ImageTextureState>(egui::Id::unique(IMAGE_TEXTURE_STATE_ID));
        let texture_id = state.texture_ids.get(&image_id).copied();
        state.requested.insert(
            image_id,
            ImageRequest {
                _image: image.clone(),
                texture_id,
            },
        );
        texture_id
    })
}

type UiCallback = dyn Fn(&egui::Context) + Send + Sync + 'static;

/// Handle for sending egui input events to an [`EguiCameraUi`].
#[derive(Clone, Default)]
pub struct EguiCameraUiInput {
    events: Arc<Mutex<Vec<egui::Event>>>,
}

impl EguiCameraUiInput {
    /// Queues an event for the next camera UI frame.
    /// Pointer positions must be in logical points relative to the camera target.
    pub fn push_event(&self, event: egui::Event) {
        if let Ok(mut events) = self.events.lock() {
            events.push(event);
        }
    }

    fn take_events(&self) -> Vec<egui::Event> {
        self.events
            .lock()
            .map(|mut events| std::mem::take(&mut *events))
            .unwrap_or_default()
    }
}

/// Builds an independent egui UI frame for a camera target.
///
/// Attach this component to a camera rendering to an image to composite its UI over that target.
#[derive(Component)]
pub struct EguiCameraUi {
    context: egui::Context,
    ui: Arc<UiCallback>,
    input: EguiCameraUiInput,
    image_texture_ids: ImageTextureIds,
    pending_frame: Arc<Mutex<Option<FramePacket>>>,
    texture_snapshot: HashMap<egui::TextureId, Vec<egui::epaint::ImageDelta>>,
}

impl EguiCameraUi {
    /// Creates a camera UI with its own egui context.
    pub fn new(ui: impl Fn(&egui::Context) + Send + Sync + 'static) -> Self {
        Self {
            context: create_context(false),
            ui: Arc::new(ui),
            input: EguiCameraUiInput::default(),
            image_texture_ids: ImageTextureIds::default(),
            pending_frame: Arc::new(Mutex::new(None)),
            texture_snapshot: HashMap::new(),
        }
    }

    /// Returns a handle that can queue input events for this camera UI.
    pub fn input(&self) -> EguiCameraUiInput {
        self.input.clone()
    }
}

/// Runs an egui UI callback on Bevy's main thread and composites it over Core2d or Core3d output.
///
/// Add this plugin after Bevy's renderer plugins. Device-lost render errors trigger renderer
/// recovery by default; other render errors use Bevy's default handler. Each Bevy window gets an
/// independent egui context and UI frame, composited over its Core2d or Core3d view. The callback
/// runs on the main thread, so it may safely access game resources captured through thread-safe
/// shared state. egui's cursor requests apply to each window and restore the application's cursor
/// when egui returns to its default icon.
/// On Windows, the GL backend runs Bevy's render and built-in camera schedules on one thread
/// to limit context lock contention.
pub struct EguiBevyPlugin {
    ui: Arc<UiCallback>,
    shared_viewports: bool,
    persistence_app_id: Option<String>,
    pointer_button_input_blocking: bool,
    scroll_input_blocking: bool,
    touch_input_blocking: bool,
    #[cfg(all(feature = "winit", not(target_arch = "wasm32")))]
    update_mode: UpdateMode,
}

impl EguiBevyPlugin {
    /// Creates the plugin with a callback that builds one egui frame.
    pub fn new(ui: impl Fn(&egui::Context) + Send + Sync + 'static) -> Self {
        Self {
            ui: Arc::new(ui),
            shared_viewports: false,
            persistence_app_id: None,
            pointer_button_input_blocking: true,
            scroll_input_blocking: true,
            touch_input_blocking: true,
            #[cfg(all(feature = "winit", not(target_arch = "wasm32")))]
            update_mode: UpdateMode::Inherit,
        }
    }

    /// Uses one egui context for the primary window and deferred child viewports.
    ///
    /// Existing secondary windows can be mapped with [`EguiViewport`]; on native platforms,
    /// unmapped deferred viewports get their own Bevy window and camera. WASM viewports remain embedded.
    pub fn with_shared_viewports(mut self) -> Self {
        self.shared_viewports = true;
        self
    }

    /// Saves and restores egui UI state under a stable application ID.
    ///
    /// This includes the portrait and landscape layouts of managed windows on mobile browsers.
    ///
    /// Access [`EzStorage`] as a Bevy resource or call [`EzStorage::from_context`] in an egui
    /// callback to save additional app data.
    pub fn with_persistence(mut self, app_id: impl Into<String>) -> Self {
        self.persistence_app_id = Some(app_id.into());
        self
    }

    /// Sets the initial native update cadence. Requires the `winit` feature and `WinitPlugin`.
    /// Change the [`UpdateMode`] resource to select a different preset at runtime.
    ///
    /// Every preset except [`UpdateMode::Inherit`] uses a low-power wait while all displayed
    /// native windows are minimized, and resumes the chosen cadence when any window is restored.
    #[cfg(all(feature = "winit", not(target_arch = "wasm32")))]
    pub fn with_update_mode(mut self, mode: UpdateMode) -> Self {
        self.update_mode = mode;
        self
    }

    /// Blocks presses over egui in [`EguiWindowPointerInputs`].
    ///
    /// For a single window, this also clears Bevy's global `ButtonInput<MouseButton>`
    /// while egui is using the pointer. Raw mouse button messages remain available.
    pub fn with_pointer_button_input_blocking(mut self, enabled: bool) -> Self {
        self.pointer_button_input_blocking = enabled;
        self
    }

    /// Blocks scroll over egui in [`EguiWindowPointerInputs`].
    ///
    /// For a single window, the accumulated scroll is also reset before the
    /// fixed loop and raw scroll messages are cleared after egui reads them.
    pub fn with_scroll_input_blocking(mut self, enabled: bool) -> Self {
        self.scroll_input_blocking = enabled;
        self
    }

    /// Blocks touches that start over egui in [`EguiWindowPointerInputs`].
    ///
    /// For a single window, Bevy's global `Touches` and touch messages are also
    /// cleared while the pointer is over egui, using the most recent UI frame.
    pub fn with_touch_input_blocking(mut self, enabled: bool) -> Self {
        self.touch_input_blocking = enabled;
        self
    }
}

#[derive(Resource)]
struct InputBlockingSettings {
    pointer_button: bool,
    scroll: bool,
    touch: bool,
}

/// Associates an existing Bevy window with an egui deferred child viewport.
///
/// In shared viewport mode, add this component to each secondary window and use the same ID
/// with `egui::Context::show_viewport_deferred` in the UI callback.
#[derive(Component, Clone, Copy, Debug)]
pub struct EguiViewport(pub egui::ViewportId);
/// Whether a deferred egui viewport is embedded in its parent or shown in a native window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewportDisplayMode {
    Embedded,
    Deferred,
}

/// Shows a deferred viewport using the requested display mode for this call.
///
/// The Context-wide embed setting is restored after registering the viewport. On WebAssembly,
/// viewports are always embedded because separate native windows are unavailable.
/// For a library-created native window, use `ViewportBuilder::with_transparent(true)` to
/// opt into per-pixel alpha compositing. On Windows, surfaces without an alpha mode use a
/// layered window fed by the viewport camera and its egui overlay. With decorations enabled,
/// egui-bevy draws a title bar on the layered window and hands dragging to the window manager.
/// Native Bevy windows handle `ViewportCommand::Title`, `Decorations`, `Resizable`, `InnerSize`,
/// `OuterPosition`, `Minimized`, `Maximized`, and `Focus`, subject to window manager support.
pub fn show_viewport_deferred_with_mode(
    context: &egui::Context,
    viewport_id: egui::ViewportId,
    builder: egui::ViewportBuilder,
    mode: ViewportDisplayMode,
    callback: impl Fn(&mut egui::Ui, egui::ViewportClass) + Send + Sync + 'static,
) {
    struct EmbedViewportsGuard(egui::Context, bool);

    impl Drop for EmbedViewportsGuard {
        fn drop(&mut self) {
            self.0.set_embed_viewports(self.1);
        }
    }

    let previous = context.embed_viewports();
    let _restore = EmbedViewportsGuard(context.clone(), previous);
    #[cfg(not(target_arch = "wasm32"))]
    context.set_embed_viewports(mode == ViewportDisplayMode::Embedded);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = mode;
        context.set_embed_viewports(true);
    }
    if context.embed_viewports() {
        show_window(
            context,
            egui::Id::unique(viewport_id),
            egui::Window::from_viewport(viewport_id, builder),
            |ui| callback(ui, egui::ViewportClass::EmbeddedWindow),
        );
    } else {
        context.show_viewport_deferred(viewport_id, builder, callback);
    }
}

/// Shows an egui window with a stable ID for its layout and widgets.
///
/// On mobile browsers, the window remembers its position and expanded size in portrait
/// and landscape. Use [`EguiBevyPlugin::with_persistence`] to restore both layouts on
/// the next run. The supplied ID replaces the window builder's ID and is shared by both layouts.
pub fn show_window<R>(
    context: &egui::Context,
    id: egui::Id,
    window: egui::Window<'_>,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<egui::InnerResponse<Option<R>>> {
    window_layout::show(context, id, window, None, true, add_contents)
}

/// Shows an egui window inside a rectangle in its parent UI.
///
/// Use this in an embedded viewport callback to keep a floating window with its parent.
/// `bounds` uses the parent UI's coordinates and is clipped by the parent UI.
/// Window positions use coordinates relative to `bounds.min`.
/// `id_salt` identifies the child within its parent UI. This function sets the window ID and layer order.
/// Pressing the child window also raises its parent layer within the same egui order.
///
/// egui supports one level of sublayers. The parent must not itself be a sublayer.
pub fn show_window_in_ui<R>(
    ui: &egui::Ui,
    bounds: egui::Rect,
    id_salt: impl egui::AsIdSalt,
    window: egui::Window<'_>,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<egui::InnerResponse<Option<R>>> {
    let visible_bounds = bounds.intersect(ui.clip_rect());
    if !ui.is_visible() || !visible_bounds.is_positive() {
        return None;
    }

    let ctx = ui.ctx();
    let parent_layer = ui.layer_id();
    let id = ui.make_persistent_id(id_salt);
    let child_layer = egui::LayerId::new(parent_layer.order, id);
    let offset = bounds.min.to_vec2();
    let parent_transform = ctx
        .layer_transform_to_global(parent_layer)
        .unwrap_or_default();

    ctx.set_sublayer(parent_layer, child_layer);
    ctx.set_transform_layer(
        child_layer,
        parent_transform * egui::emath::TSTransform::from_translation(offset),
    );
    let child_bounds = visible_bounds.translate(-offset);
    let pressed_child = ctx.input(|input| input.pointer.any_pressed())
        && ctx.rect_contains_pointer(child_layer, child_bounds);
    let response = window_layout::show(
        ctx,
        id,
        window.order(parent_layer.order).constrain_to(child_bounds),
        Some(child_bounds),
        true,
        add_contents,
    );
    if response.is_some() && pressed_child {
        // Raise the parent so egui moves the whole group above other windows.
        ctx.move_to_top(parent_layer);
        ctx.request_repaint();
    }
    response
}

#[derive(Component, Clone)]
#[cfg_attr(
    target_os = "windows",
    derive(bevy::render::extract_component::ExtractComponent)
)]
#[cfg_attr(target_os = "windows", extract_app(RenderApp))]
pub(crate) struct AutoViewportCamera(Entity);

fn create_context(shared_viewports: bool) -> egui::Context {
    let context = egui::Context::default();
    if shared_viewports {
        #[cfg(not(target_arch = "wasm32"))]
        {
            // Native deferred viewports must be rendered in Bevy windows, not embedded in the root UI.
            context.set_embed_viewports(false);
        }
    }

    #[cfg(target_arch = "wasm32")]
    context.add_glyph_rasterizer(web_canvas_glyphs::glyph_rasterizer());

    // This provider uses thread-only APIs and is unavailable on WASM.
    #[cfg(not(target_arch = "wasm32"))]
    context.add_font_provider(Arc::new(
        egui_system_font_provider::SystemFontProvider::new(),
    ));

    context
}

/// Schedule set for egui input collection and UI processing in `Update`.
/// Systems that read filtered input, such as [`EguiWindowKeyboardInputs`] or
/// [`EguiWindowPointerInputs`], should run after this set.
#[derive(SystemSet, Clone, Debug, PartialEq, Eq, Hash)]
pub enum EguiBevySet {
    RunUi,
}

/// Reports whether egui is interacting with the pointer in the most recently processed frame.
#[derive(Resource, Clone, Copy, Debug, Default)]
pub struct EguiPointerState {
    /// Whether the pointer is over an egui area.
    pub pointer_over_egui: bool,
    /// Whether egui is actively using the pointer, such as dragging a window or widget.
    pub is_using_pointer: bool,
}

#[derive(Component)]
struct UiState {
    context: egui::Context,
    viewport_id: egui::ViewportId,
    ui: Arc<UiCallback>,
    events: Vec<egui::Event>,
    files: file_input::FileInput,
    cursor: Option<egui::Pos2>,
    cursor_icon: egui::CursorIcon,
    last_mouse_cursor: Option<egui::Pos2>,
    image_texture_ids: ImageTextureIds,
    focused: bool,
    window_theme: Option<bevy::window::WindowTheme>,
    system_theme: Option<egui::Theme>,
    keyboard_capture: keyboard::KeyboardCapture,
    active_touches: BTreeSet<u64>,
    pointer_touch_id: Option<u64>,
    size_in_pixels: [u32; 2],
    pixels_per_point: f32,
}

struct FramePacket {
    output: egui::FullOutput,
    pixels_per_point: f32,
    requested_images: ImageRequests,
}

impl FramePacket {
    fn append(&mut self, mut newer: Self) {
        // Keep incremental managed texture deltas, with the latest shapes and image requests.
        self.output.append(std::mem::take(&mut newer.output));
        self.pixels_per_point = newer.pixels_per_point;
        self.requested_images = std::mem::take(&mut newer.requested_images);
    }
}

impl Drop for FramePacket {
    fn drop(&mut self) {
        // A closed or hidden viewport can be dropped before its final frame is rendered.
        self.output.textures_delta.clear();
    }
}

#[derive(Clone)]
struct RenderState {
    context: egui::Context,
    image_texture_ids: ImageTextureIds,
    pending_frame: Arc<Mutex<Option<FramePacket>>>,
    initial_textures: Arc<HashMap<egui::TextureId, Vec<egui::epaint::ImageDelta>>>,
    ime_enabled: Arc<AtomicBool>,
    ime_position: Arc<Mutex<Vec2>>,
}

#[derive(Resource, Default)]
struct UiStates {
    frame_time: Time<Real>,
    callback: Option<Arc<UiCallback>>,
    shared_viewports: bool,
    // Distinguish startup before the primary window exists from the root being closed.
    root_window_seen: bool,
    shared_context: Option<egui::Context>,
    storage: Option<EzStorage>,
    #[cfg(all(feature = "winit", not(target_arch = "wasm32")))]
    repaint: Option<update_mode::RepaintSignal>,
    #[cfg(all(feature = "winit", target_arch = "wasm32"))]
    repaint: Option<web_repaint::RepaintSignal>,
    windows: BTreeMap<Entity, UiState>,
    texture_snapshot: HashMap<egui::TextureId, Vec<egui::epaint::ImageDelta>>,
    window_texture_snapshots:
        BTreeMap<Entity, HashMap<egui::TextureId, Vec<egui::epaint::ImageDelta>>>,
    auto_viewports: BTreeMap<egui::ViewportId, Entity>,
    closed_viewports: BTreeSet<egui::ViewportId>,
}

#[derive(Resource, Default, Clone)]
struct RenderStates(BTreeMap<Entity, RenderState>);

#[derive(Resource, Default, Clone)]
struct CameraRenderStates(BTreeMap<Entity, RenderState>);
#[derive(Resource, Default)]
struct RenderDeviceEpoch(u64);

/// Pointer interaction state for each Bevy window.
#[derive(Resource, Default)]
pub struct EguiWindowPointerStates(BTreeMap<Entity, EguiPointerState>);

impl EguiWindowPointerStates {
    /// Returns the most recently processed pointer state for a Bevy window.
    pub fn get(&self, window: Entity) -> Option<EguiPointerState> {
        self.0.get(&window).copied()
    }
}
fn recover_device_lost(
    error: &RenderError,
    main_world: &mut World,
    render_world: &mut World,
) -> RenderErrorPolicy {
    if matches!(error.ty, ErrorType::DeviceLost) {
        #[cfg(not(target_arch = "wasm32"))]
        bevy::log::warn!(
            "egui-bevy detected a DeviceLost render error; requesting renderer recovery"
        );
        RenderErrorPolicy::Recover(RenderCreation::default())
    } else {
        (RenderErrorHandler::default().0)(error, main_world, render_world)
    }
}

impl ExtractResource<RenderApp> for RenderStates {
    type Source = Self;

    fn extract_resource(source: &Self::Source) -> Self {
        source.clone()
    }
}
impl ExtractResource<RenderApp> for CameraRenderStates {
    type Source = Self;

    fn extract_resource(source: &Self::Source) -> Self {
        source.clone()
    }
}

impl Plugin for EguiBevyPlugin {
    fn build(&self, app: &mut App) {
        #[cfg(feature = "world-asset-validation")]
        world_asset_validation::install(app);

        #[cfg(not(target_arch = "wasm32"))]
        gl_pbr::install(app);
        image_target::install_fallback(app);

        let storage = self
            .persistence_app_id
            .as_deref()
            .and_then(|app_id| ez_storage::install(app, app_id));
        if storage.is_some() {
            ui_persistence::install(app);
        }
        #[cfg(all(feature = "winit", not(target_arch = "wasm32")))]
        if let Some(storage) = &storage {
            window_persistence::install(app, storage);
        }
        app.insert_resource(RenderErrorHandler(recover_device_lost));
        app.init_resource::<Clipboard>()
            .insert_resource(EguiPointerState::default())
            .insert_resource(EguiWindowPointerStates::default())
            .init_resource::<EguiWindowPointerInputs>()
            .init_resource::<EguiWindowKeyboardInputs>()
            .insert_resource(InputBlockingSettings {
                pointer_button: self.pointer_button_input_blocking,
                scroll: self.scroll_input_blocking,
                touch: self.touch_input_blocking,
            })
            .insert_resource(UiStates {
                frame_time: Time::default(),
                callback: Some(self.ui.clone()),
                shared_viewports: self.shared_viewports,
                root_window_seen: false,
                shared_context: self.shared_viewports.then(|| create_context(true)),
                storage,
                #[cfg(feature = "winit")]
                repaint: None,
                windows: BTreeMap::new(),
                texture_snapshot: HashMap::new(),
                window_texture_snapshots: BTreeMap::new(),
                auto_viewports: BTreeMap::new(),
                closed_viewports: BTreeSet::new(),
            })
            .insert_resource(RenderStates::default())
            .insert_resource(CameraRenderStates::default())
            .init_resource::<screenshots::ScreenshotRequests>()
            .add_plugins(ExtractResourcePlugin::<RenderStates>::default())
            .add_plugins(ExtractResourcePlugin::<CameraRenderStates>::default())
            .add_systems(Update, ui::cleanup_auto_viewport_cameras);

        #[cfg(all(feature = "winit", not(target_arch = "wasm32")))]
        update_mode::install(app, self.update_mode);
        #[cfg(all(feature = "winit", target_arch = "wasm32"))]
        web_repaint::install(app);

        app.add_systems(
            Update,
            (
                input::collect_input,
                file_input::collect,
                ui::sync_window_themes,
                ui::run_ui,
                ui::run_camera_ui,
                pointer::route_window_pointer_input,
                keyboard::route_window_keyboard_input,
                input::block_pointer_input,
            )
                .chain()
                .in_set(EguiBevySet::RunUi),
        );
        app.add_message::<bevy::window::WindowThemeChanged>();
        #[cfg(not(target_arch = "wasm32"))]
        app.add_message::<bevy::window::FileDragAndDrop>();
        #[cfg(not(target_arch = "wasm32"))]
        window_close::install(app);
        app.add_systems(
            PreUpdate,
            input::block_pre_update_input.after(bevy::input::InputSystems),
        );
        app.add_systems(PostUpdate, cursor::apply_window_cursors);
        app.add_systems(Last, screenshots::capture_requested_targets);

        let render_app = app
            .get_sub_app_mut(RenderApp)
            .expect("EguiBevyPlugin requires Bevy's render plugins");
        render_app
            .init_resource::<RenderDeviceEpoch>()
            .add_systems(
                RenderStartup,
                (advance_render_device_epoch, reset_window_surfaces),
            )
            .add_systems(
                Render,
                drop_stale_view_targets
                    .in_set(RenderSystems::PrepareViews)
                    .before(create_surfaces),
            );

        #[cfg(target_os = "windows")]
        render_app.add_systems(RenderStartup, windows_gl::configure_render_executors);
        #[cfg(target_arch = "wasm32")]
        web_input::install();
        // Upscaling writes the camera image to the same output that egui overlays.
        render_app.add_systems(
            Core2d,
            render_egui
                .after(Core2dSystems::PostProcess)
                .after(upscaling),
        );
        render_app.add_systems(
            Core3d,
            render_egui
                .after(Core3dSystems::PostProcess)
                .after(upscaling),
        );

        #[cfg(not(target_arch = "wasm32"))]
        transparent_viewport::install(app);
    }
}

fn advance_render_device_epoch(mut epoch: ResMut<RenderDeviceEpoch>) {
    epoch.0 = epoch.0.wrapping_add(1);
    #[cfg(not(target_arch = "wasm32"))]
    bevy::log::info!(
        "egui-bevy RenderStartup entered; renderer device epoch is {}",
        epoch.0
    );
}

fn reset_window_surfaces(
    mut commands: Commands,
    mut windows: Query<(Entity, &mut ExtractedWindow)>,
) {
    for (entity, mut window) in &mut windows {
        // Drop old-device swap-chain references before Bevy creates surfaces for the new device.
        drop(window.swap_chain_texture.take());
        drop(window.swap_chain_texture_view.take());
        window.swap_chain_texture_format = None;
        window.swap_chain_texture_view_format = None;
        commands.entity(entity).remove::<SurfaceData>();
    }
}

fn drop_stale_view_targets(
    mut commands: Commands,
    views: Query<Entity, (With<ViewTarget>, Without<ExtractedCamera>)>,
) {
    // Bevy removes ExtractedCamera when a minimized window reaches zero size.
    // Its resize cleanup then misses the old ViewTarget, which still holds the
    // swap-chain view and prevents DX12 from resizing the buffers.
    for entity in &views {
        commands.entity(entity).remove::<ViewTarget>();
    }
}

#[derive(Default)]
struct WindowRenderCache {
    renderer: Option<Renderer>,
    image_textures: image_target::ImageTextureCache,
    paint_jobs: Option<Vec<egui::ClippedPrimitive>>,
    pixels_per_point: f32,
}

#[derive(Default)]
struct EguiRenderCache {
    windows: BTreeMap<Entity, WindowRenderCache>,
    device_epoch: Option<u64>,
    srgb_pipeline: Option<image_target::SrgbCopyPipeline>,
}

fn render_egui(
    view: ViewQuery<(
        &ViewTarget,
        &ExtractedCamera,
        &MainEntity,
        Option<&AutoViewportCamera>,
    )>,
    mut render_context: RenderContext,
    render_device: Res<RenderDevice>,
    render_queue: Res<bevy::render::renderer::RenderQueue>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    render_states: Res<RenderStates>,
    camera_render_states: Res<CameraRenderStates>,
    device_epoch: Res<RenderDeviceEpoch>,
    mut render_cache: Local<EguiRenderCache>,
) {
    // A RenderStartup run means GPU-backed renderer caches belong to the previous device.
    if render_cache.device_epoch != Some(device_epoch.0) {
        *render_cache = EguiRenderCache {
            device_epoch: Some(device_epoch.0),
            ..Default::default()
        };
    }
    let EguiRenderCache {
        windows,
        srgb_pipeline,
        ..
    } = &mut *render_cache;
    windows.retain(|entity, _| {
        render_states.0.contains_key(entity) || camera_render_states.0.contains_key(entity)
    });

    let (target, camera, main_entity, auto_viewport) = view.into_inner();
    let (target_entity, state, image_size) = match camera.target.as_ref() {
        Some(NormalizedRenderTarget::Window(window)) => {
            let entity = window.entity();
            let Some(state) = render_states.0.get(&entity) else {
                return;
            };
            (entity, state, None)
        }
        Some(NormalizedRenderTarget::Image(_)) => {
            if let Some(AutoViewportCamera(window)) = auto_viewport {
                let Some(state) = render_states.0.get(window) else {
                    return;
                };
                (*window, state, None)
            } else {
                let entity = main_entity.id();
                let Some(state) = camera_render_states.0.get(&entity) else {
                    return;
                };
                let Some(size) = camera.physical_target_size else {
                    return;
                };
                (entity, state, Some([size.x, size.y]))
            }
        }
        _ => return,
    };
    let Some(format) = target.out_texture_view_format() else {
        return;
    };
    let Some(output_view) = target.out_texture() else {
        return;
    };
    let size_in_pixels = image_size.unwrap_or_else(|| {
        // During a window resize, the swapchain can get its new size before the camera.
        // egui's viewport and scissor must fit the texture used for this frame.
        let size = output_view.texture().size();
        [size.width, size.height]
    });
    let mut packet = state
        .pending_frame
        .lock()
        .ok()
        .and_then(|mut pending| pending.take());
    let cache = windows.entry(target_entity).or_default();

    if let Some(packet) = packet.as_mut() {
        let device = render_device.wgpu_device();
        let renderer = cache.renderer.get_or_insert_with(|| {
            let mut renderer = Renderer::new(device, format, RendererOptions::default());
            // A late viewport renderer must replay live texture allocations before partial updates.
            for (id, deltas) in state.initial_textures.iter() {
                for delta in deltas {
                    renderer.update_texture(device, &render_queue, *id, delta);
                }
            }
            renderer
        });
        let mut paint_jobs = state.context.tessellate(
            std::mem::take(&mut packet.output.shapes),
            packet.output.pixels_per_point,
        );
        cache.image_textures.prepare_frame(
            renderer,
            device,
            &gpu_images,
            srgb_pipeline,
            &packet.requested_images,
            &mut paint_jobs,
        );
        if let Ok(mut ids) = state.image_texture_ids.lock() {
            cache.image_textures.write_ids(&mut ids);
        }
        for (id, deltas) in packet.output.textures_delta.set.drain() {
            for delta in deltas {
                renderer.update_texture(device, &render_queue, id, &delta);
            }
        }
        cache.paint_jobs = Some(paint_jobs);
        cache.pixels_per_point = packet.pixels_per_point;
    }

    let Some(paint_jobs) = cache.paint_jobs.as_ref() else {
        return;
    };
    let Some(renderer) = cache.renderer.as_mut() else {
        return;
    };
    if let Some(pipeline) = srgb_pipeline.as_ref() {
        cache
            .image_textures
            .update_visible_copies(render_context.command_encoder(), pipeline);
    }
    let screen = ScreenDescriptor {
        size_in_pixels,
        pixels_per_point: cache.pixels_per_point,
    };
    let device = render_device.wgpu_device();
    let command_buffers = renderer.update_buffers(
        device,
        &render_queue,
        render_context.command_encoder(),
        paint_jobs,
        &screen,
    );

    for buffer in command_buffers {
        render_context.add_command_buffer(buffer);
    }

    let Some(attachment) = target.out_texture_color_attachment(None) else {
        return;
    };
    let descriptor = RenderPassDescriptor {
        label: Some("egui-bevy overlay"),
        color_attachments: &[Some(attachment)],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    };
    let mut pass = render_context
        .command_encoder()
        .begin_render_pass(&descriptor)
        .forget_lifetime();
    renderer.render(&mut pass, paint_jobs, &screen);
    drop(pass);

    if let Some(packet) = packet.as_mut() {
        for id in packet.output.textures_delta.free.drain() {
            renderer.free_texture(&id);
        }
    }
}

#[cfg(test)]
mod render_order_tests {
    use super::*;
    use bevy::{
        app::SubApp,
        ecs::schedule::{IntoSystemSet, NodeId, ScheduleLabel},
    };

    #[test]
    fn egui_draws_after_upscaling_in_both_camera_schedules() {
        let mut render_app = SubApp::new();
        render_app
            .add_schedule(Core2d::base_schedule())
            .add_schedule(Core3d::base_schedule())
            .add_systems(Core2d, upscaling.after(Core2dSystems::PostProcess))
            .add_systems(Core3d, upscaling.after(Core3dSystems::PostProcess));
        let mut app = App::new();
        app.insert_sub_app(RenderApp, render_app);
        app.add_plugins(EguiBevyPlugin::new(|_| {}));

        let world = app.sub_app_mut(RenderApp).world_mut();
        for label in [Core2d.intern(), Core3d.intern()] {
            world.schedule_scope(label, |world, schedule| {
                schedule.initialize(world).unwrap();
                let graph = schedule.graph();
                let upscale = graph
                    .system_sets
                    .get_key(upscaling.into_system_set().intern())
                    .unwrap();
                let overlay = *graph
                    .systems_in_set(render_egui.into_system_set().intern())
                    .unwrap()
                    .first()
                    .unwrap();
                assert!(
                    graph
                        .dependency()
                        .graph()
                        .contains_edge(NodeId::Set(upscale), NodeId::System(overlay)),
                    "egui must draw after upscaling in {label:?}"
                );
            });
        }
    }
}

#[cfg(test)]
mod image_texture_tests {
    use super::*;

    #[test]
    fn shared_viewports_read_ids_and_queue_images_for_their_renderer() {
        let context = egui::Context::default();
        let root_ids = ImageTextureIds::default();
        let deferred_ids = ImageTextureIds::default();
        let assets = Assets::<Image>::default();
        let shared = assets.reserve_handle();
        let deferred_only = assets.reserve_handle();
        root_ids
            .lock()
            .unwrap()
            .insert(shared.id(), egui::TextureId::User(0));
        deferred_ids
            .lock()
            .unwrap()
            .insert(shared.id(), egui::TextureId::User(5));

        let root = run_image_texture_frame(&context, &root_ids, 1.0, || {
            assert_eq!(
                request_image_texture(&context, &shared),
                Some(egui::TextureId::User(0))
            );
            egui::FullOutput::default()
        });
        let deferred = run_image_texture_frame(&context, &deferred_ids, 1.0, || {
            assert_eq!(
                request_image_texture(&context, &shared),
                Some(egui::TextureId::User(5))
            );
            assert_eq!(request_image_texture(&context, &deferred_only), None);
            egui::FullOutput::default()
        });
        assert_eq!(root.requested_images.len(), 1);
        assert_eq!(
            root.requested_images[&shared.id()].texture_id,
            Some(egui::TextureId::User(0))
        );
        assert_eq!(deferred.requested_images.len(), 2);
        assert_eq!(
            deferred.requested_images[&shared.id()].texture_id,
            Some(egui::TextureId::User(5))
        );
        assert_eq!(
            deferred.requested_images[&deferred_only.id()].texture_id,
            None
        );
    }
}
