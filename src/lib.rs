//! Integration between egui and Bevy Core2d and Core3d.
use bevy::{
    app::{App, Plugin},
    camera::NormalizedRenderTarget,
    clipboard::Clipboard,
    core_pipeline::{Core2d, Core2dSystems, Core3d, Core3dSystems},
    ecs::entity::ContainsEntity,
    prelude::*,
    render::{
        RenderApp, RenderStartup,
        camera::ExtractedCamera,
        error_handler::{ErrorType, RenderError, RenderErrorHandler, RenderErrorPolicy},
        extract_resource::{ExtractResource, ExtractResourcePlugin},
        render_asset::RenderAssets,
        render_resource::{
            FilterMode, RenderPassDescriptor, TextureFormat, TextureViewDescriptor, TextureViewId,
        },
        renderer::{RenderContext, RenderDevice, ViewQuery},
        settings::{RenderCreation, WgpuSettings},
        sync_world::MainEntity,
        texture::GpuImage,
        view::{
            ViewTarget,
            window::{ExtractedWindow, SurfaceData},
        },
    },
};
use egui_wgpu::{Renderer, RendererOptions, ScreenDescriptor};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, Mutex, atomic::AtomicBool},
};

mod input;
mod ui;
#[cfg(target_arch = "wasm32")]
mod web_canvas_glyphs;
#[cfg(target_arch = "wasm32")]
mod web_input;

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

    bevy::render::RenderPlugin {
        render_creation: RenderCreation::Automatic(Box::new(settings)),
        ..default()
    }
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

    bevy::render::RenderPlugin {
        render_creation: RenderCreation::Automatic(Box::new(settings)),
        ..default()
    }
}

// All image texture state accesses in a Context must use this stable key across frames.
const IMAGE_TEXTURE_STATE_ID: &str = "egui-bevy-image-textures";
#[derive(Clone, Default)]
struct ImageTextureState {
    requested: HashMap<bevy::asset::AssetId<bevy::image::Image>, Handle<bevy::image::Image>>,
    texture_ids: HashMap<bevy::asset::AssetId<bevy::image::Image>, egui::TextureId>,
}

fn prepare_image_texture_frame(context: &egui::Context) {
    context.data_mut(|data| {
        data.get_temp_mut_or_default::<ImageTextureState>(egui::Id::unique(IMAGE_TEXTURE_STATE_ID))
            .requested
            .clear();
    });
}

/// Requests a Bevy image for display in egui and returns its texture ID when ready.
///
/// Call this during each UI frame that displays the image. The root viewport renderer
/// registers the texture on a subsequent render frame.
///
/// Images use the `Rgba8Unorm` base format and must store sRGB-encoded RGB values.
/// For a camera render target, use `Rgba8UnormSrgb` as its view format to encode
/// colors when Bevy writes the image. egui reads the stored values through an
/// unorm view without decoding them again.
pub fn request_image_texture(
    context: &egui::Context,
    image: &Handle<bevy::image::Image>,
) -> Option<egui::TextureId> {
    let image_id = image.id();
    context.data_mut(|data| {
        let state = data
            .get_temp_mut_or_default::<ImageTextureState>(egui::Id::unique(IMAGE_TEXTURE_STATE_ID));
        state.requested.insert(image_id, image.clone());
        state.texture_ids.get(&image_id).copied()
    })
}

/// Compatibility name for [`request_image_texture`].
#[deprecated(note = "Use request_image_texture instead")]
pub fn image_texture(
    context: &egui::Context,
    image: &Handle<bevy::image::Image>,
) -> Option<egui::TextureId> {
    request_image_texture(context, image)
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
/// shared state.
pub struct EguiBevyPlugin {
    ui: Arc<UiCallback>,
    shared_viewports: bool,
    pointer_button_input_blocking: bool,
    scroll_input_blocking: bool,
    touch_input_blocking: bool,
}

impl EguiBevyPlugin {
    /// Creates the plugin with a callback that builds one egui frame.
    pub fn new(ui: impl Fn(&egui::Context) + Send + Sync + 'static) -> Self {
        Self {
            ui: Arc::new(ui),
            shared_viewports: false,
            pointer_button_input_blocking: true,
            scroll_input_blocking: true,
            touch_input_blocking: true,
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

    /// Blocks Bevy pointer button state while egui is using the pointer.
    ///
    /// This clears `ButtonInput<MouseButton>` within [`EguiBevySet::RunUi`]; it does not filter
    /// raw mouse button messages. Game systems that need the cleared state must run after `RunUi`.
    pub fn with_pointer_button_input_blocking(mut self, enabled: bool) -> Self {
        self.pointer_button_input_blocking = enabled;
        self
    }

    /// Blocks Bevy scroll input while the pointer is over egui or egui is using the pointer.
    ///
    /// Bevy's accumulated scroll is reset after `InputSystems` in `PreUpdate`, before the fixed loop.
    /// The `MouseWheel` queue is cleared after egui reads it in [`EguiBevySet::RunUi`]. The pointer
    /// test uses the most recently processed egui frame, so the first frame entering an area may pass through.
    pub fn with_scroll_input_blocking(mut self, enabled: bool) -> Self {
        self.scroll_input_blocking = enabled;
        self
    }

    /// Blocks Bevy touch input while the pointer is over egui.
    ///
    /// Bevy's `Touches` state is reset after `InputSystems` in `PreUpdate`; the `TouchInput` queue
    /// is cleared after egui reads it in [`EguiBevySet::RunUi`]. The pointer test uses the most
    /// recently processed egui frame.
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
    context.show_viewport_deferred(viewport_id, builder, callback);
}

/// Shows an egui window inside a rectangle in its parent UI.
///
/// Use this in an embedded viewport callback to keep a floating window with its parent.
/// `bounds` uses the parent UI's coordinates and is clipped by the parent UI.
/// Window positions use coordinates relative to `bounds.min`.
/// `id_salt` identifies the child within its parent UI. This function sets the window ID and layer order.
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
    window
        .id(id)
        .order(parent_layer.order)
        .constrain_to(visible_bounds.translate(-offset))
        .show(ctx, add_contents)
}

#[derive(Component)]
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
/// Systems that read [`EguiPointerState`] should run after this set.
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
    pending_clipboard_read: Option<bevy::clipboard::ClipboardRead>,
    cursor: Option<egui::Pos2>,
    active_touches: BTreeSet<u64>,
    pointer_touch_id: Option<u64>,
    size_in_pixels: [u32; 2],
    pixels_per_point: f32,
}

struct FramePacket {
    output: egui::FullOutput,
    pixels_per_point: f32,
}

#[derive(Clone)]
struct RenderState {
    context: egui::Context,
    viewport_id: egui::ViewportId,
    pending_frame: Arc<Mutex<Option<FramePacket>>>,
    initial_textures: Arc<HashMap<egui::TextureId, Vec<egui::epaint::ImageDelta>>>,
    ime_enabled: Arc<AtomicBool>,
    ime_position: Arc<Mutex<Vec2>>,
}

#[derive(Resource, Default)]
struct UiStates {
    callback: Option<Arc<UiCallback>>,
    shared_viewports: bool,
    // Distinguish startup before the primary window exists from the root being closed.
    root_window_seen: bool,
    shared_context: Option<egui::Context>,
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
        app.insert_resource(RenderErrorHandler(recover_device_lost));
        app.init_resource::<Clipboard>()
            .insert_resource(EguiPointerState::default())
            .insert_resource(EguiWindowPointerStates::default())
            .insert_resource(InputBlockingSettings {
                pointer_button: self.pointer_button_input_blocking,
                scroll: self.scroll_input_blocking,
                touch: self.touch_input_blocking,
            })
            .insert_resource(UiStates {
                callback: Some(self.ui.clone()),
                shared_viewports: self.shared_viewports,
                root_window_seen: false,
                shared_context: self.shared_viewports.then(|| create_context(true)),
                windows: BTreeMap::new(),
                texture_snapshot: HashMap::new(),
                window_texture_snapshots: BTreeMap::new(),
                auto_viewports: BTreeMap::new(),
                closed_viewports: BTreeSet::new(),
            })
            .insert_resource(RenderStates::default())
            .insert_resource(CameraRenderStates::default())
            .add_plugins(ExtractResourcePlugin::<RenderStates>::default())
            .add_plugins(ExtractResourcePlugin::<CameraRenderStates>::default())
            .add_systems(Update, ui::cleanup_auto_viewport_cameras);

        app.add_systems(
            Update,
            (
                input::collect_input,
                ui::run_ui,
                ui::run_camera_ui,
                input::block_pointer_input,
            )
                .chain()
                .in_set(EguiBevySet::RunUi),
        );
        app.add_systems(
            PreUpdate,
            input::block_pre_update_input.after(bevy::input::InputSystems),
        );

        let render_app = app
            .get_sub_app_mut(RenderApp)
            .expect("EguiBevyPlugin requires Bevy's render plugins");
        render_app.init_resource::<RenderDeviceEpoch>().add_systems(
            RenderStartup,
            (advance_render_device_epoch, reset_window_surfaces),
        );

        #[cfg(target_arch = "wasm32")]
        web_input::install();
        render_app.add_systems(Core2d, render_egui.after(Core2dSystems::PostProcess));
        render_app.add_systems(Core3d, render_egui.after(Core3dSystems::PostProcess));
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

struct RegisteredImageTexture {
    id: egui::TextureId,
    source_view: TextureViewId,
}

#[derive(Default)]
struct WindowRenderCache {
    renderer: Option<Renderer>,
    image_textures: HashMap<bevy::asset::AssetId<bevy::image::Image>, RegisteredImageTexture>,
    paint_jobs: Option<Vec<egui::ClippedPrimitive>>,
    pixels_per_point: f32,
}

fn render_egui(
    view: ViewQuery<(&ViewTarget, &ExtractedCamera, &MainEntity)>,
    mut render_context: RenderContext,
    render_device: Res<RenderDevice>,
    render_queue: Res<bevy::render::renderer::RenderQueue>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    render_states: Res<RenderStates>,
    camera_render_states: Res<CameraRenderStates>,
    device_epoch: Res<RenderDeviceEpoch>,
    mut renderers: Local<BTreeMap<Entity, WindowRenderCache>>,
    mut cached_epoch: Local<Option<u64>>,
) {
    // A RenderStartup run means GPU-backed renderer caches belong to the previous device.
    if *cached_epoch != Some(device_epoch.0) {
        renderers.clear();
        *cached_epoch = Some(device_epoch.0);
    }
    renderers.retain(|entity, _| {
        render_states.0.contains_key(entity) || camera_render_states.0.contains_key(entity)
    });

    let (target, camera, main_entity) = view.into_inner();
    let (target_entity, state) = match camera.target.as_ref() {
        Some(NormalizedRenderTarget::Window(window)) => {
            let entity = window.entity();
            let Some(state) = render_states.0.get(&entity) else {
                return;
            };
            (entity, state)
        }
        Some(NormalizedRenderTarget::Image(_)) => {
            let entity = main_entity.id();
            let Some(state) = camera_render_states.0.get(&entity) else {
                return;
            };
            (entity, state)
        }
        _ => return,
    };
    let Some(target_size) = camera.physical_target_size else {
        return;
    };
    let Some(format) = target.out_texture_view_format() else {
        return;
    };
    let Some(attachment) = target.out_texture_color_attachment(None) else {
        return;
    };
    let mut packet = state
        .pending_frame
        .lock()
        .ok()
        .and_then(|mut pending| pending.take());
    let cache = renderers.entry(target_entity).or_default();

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
        if state.viewport_id == egui::ViewportId::ROOT {
            let requested = state.context.data_mut(|data| {
                let image_state = data.get_temp_mut_or_default::<ImageTextureState>(
                    egui::Id::unique(IMAGE_TEXTURE_STATE_ID),
                );
                // Shared viewport render callbacks may revisit ROOT within this UI frame. Keep
                // requests until the next UI frame resets them so every ROOT pass sees the same set.
                image_state.requested.clone()
            });
            let mut texture_ids = HashMap::new();
            for (image_id, _) in &requested {
                if let Some(image) = gpu_images.get(*image_id)
                    && image.texture_descriptor.format == TextureFormat::Rgba8Unorm
                {
                    let source_view = image.texture_view.id();
                    let previous = cache.image_textures.get(image_id);
                    if let Some(previous) = previous
                        && previous.source_view == source_view
                    {
                        texture_ids.insert(*image_id, previous.id);
                        continue;
                    }

                    // Bevy can render through an sRGB view. egui expects the encoded bytes.
                    let unorm_view = image.view_format().is_srgb().then(|| {
                        image.texture.create_view(&TextureViewDescriptor {
                            format: Some(TextureFormat::Rgba8Unorm),
                            ..Default::default()
                        })
                    });
                    let view = unorm_view.as_ref().unwrap_or(&image.texture_view);
                    let id = if let Some(previous) = previous {
                        renderer.update_egui_texture_from_wgpu_texture(
                            device,
                            view,
                            FilterMode::Linear,
                            previous.id,
                        );
                        previous.id
                    } else {
                        renderer.register_native_texture(device, view, FilterMode::Linear)
                    };
                    cache
                        .image_textures
                        .insert(*image_id, RegisteredImageTexture { id, source_view });
                    texture_ids.insert(*image_id, id);
                } else if let Some(previous) = cache.image_textures.get(image_id) {
                    // Keep a previously registered image alive while its asset is temporarily unavailable.
                    texture_ids.insert(*image_id, previous.id);
                }
            }
            cache.image_textures.retain(|image_id, texture| {
                if requested.contains_key(image_id) {
                    true
                } else {
                    renderer.free_texture(&texture.id);
                    false
                }
            });
            state.context.data_mut(|data| {
                data.get_temp_mut_or_default::<ImageTextureState>(egui::Id::unique(
                    IMAGE_TEXTURE_STATE_ID,
                ))
                .texture_ids = texture_ids;
            });
        }
        for (id, deltas) in packet.output.textures_delta.set.drain() {
            for delta in deltas {
                renderer.update_texture(device, &render_queue, id, &delta);
            }
        }
        cache.paint_jobs = Some(state.context.tessellate(
            std::mem::take(&mut packet.output.shapes),
            packet.output.pixels_per_point,
        ));
        cache.pixels_per_point = packet.pixels_per_point;
    }

    let Some(paint_jobs) = cache.paint_jobs.as_ref() else {
        return;
    };
    let Some(renderer) = cache.renderer.as_mut() else {
        return;
    };
    let screen = ScreenDescriptor {
        size_in_pixels: [target_size.x, target_size.y],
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
