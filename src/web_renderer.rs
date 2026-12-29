use bevy::render::{
    RenderPlugin,
    renderer::{RenderAdapter, RenderAdapterInfo, RenderInstance, RenderQueue},
    settings::RenderCreation,
};
use wasm_bindgen::JsCast;
use web_sys::HtmlCanvasElement;
use wgpu::{Backends, DeviceDescriptor, Instance, InstanceDescriptor};

/// Browser graphics backend to try first when calling [`web_render_plugin`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WebRenderBackend {
    #[default]
    WebGpu,
    WebGl2,
}

impl WebRenderBackend {
    /// Returns the browser context name for this backend.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WebGpu => "webgpu",
            Self::WebGl2 => "webgl2",
        }
    }
}

/// Prepares Bevy's renderer in the browser, trying the other backend if the preferred one fails.
///
/// Call before running the app and pass the same CSS selector to `Window::canvas`. This function
/// may replace that canvas with a fresh copy of its HTML element so the fallback can bind a different
/// context. Attach any app-specific canvas event listeners after this call.
///
/// For apps that use Bevy rendering plugins such as PBR, enable Bevy's `webgl2` support and leave
/// its `webgpu` feature disabled so the plugins compile their WebGL2-compatible paths. egui-bevy
/// enables both wgpu backends on WebAssembly and hands Bevy the selected render device.
///
/// The returned backend is the one that initialized. A failure includes the initialization errors
/// for both attempted backends, or the canvas error if a backend could not be attempted.
pub async fn web_render_plugin(
    canvas_selector: &str,
    preferred: WebRenderBackend,
) -> Result<(RenderPlugin, WebRenderBackend), String> {
    let document = web_sys::window()
        .and_then(|window| window.document())
        .ok_or_else(|| "The browser document is unavailable.".to_owned())?;
    let canvas = document
        .query_selector(canvas_selector)
        .map_err(|_| format!("Invalid canvas selector {canvas_selector:?}."))?
        .and_then(|element| element.dyn_into::<HtmlCanvasElement>().ok())
        .ok_or_else(|| format!("No canvas matches {canvas_selector:?}."))?;

    let first_error = match create_renderer(&canvas, preferred).await {
        Ok(plugin) => return Ok((plugin, preferred)),
        Err(error) => error,
    };

    let fallback = match preferred {
        WebRenderBackend::WebGpu => WebRenderBackend::WebGl2,
        WebRenderBackend::WebGl2 => WebRenderBackend::WebGpu,
    };
    // A canvas that has acquired a context cannot change its context type.
    let replacement = canvas
        .clone_node()
        .and_then(|node| node.dyn_into::<HtmlCanvasElement>().map_err(Into::into))
        .and_then(|replacement| {
            canvas.replace_with_with_node_1(&replacement)?;
            Ok(replacement)
        })
        .map_err(|_| {
            format!(
                "{}: {first_error}. Could not replace the canvas for {}.",
                preferred.as_str(),
                fallback.as_str(),
            )
        })?;
    create_renderer(&replacement, fallback)
        .await
        .map(|plugin| (plugin, fallback))
        .map_err(|error| {
            format!(
                "{}: {first_error}. {}: {error}",
                preferred.as_str(),
                fallback.as_str(),
            )
        })
}

async fn create_renderer(
    canvas: &HtmlCanvasElement,
    backend: WebRenderBackend,
) -> Result<RenderPlugin, String> {
    let mut descriptor = InstanceDescriptor::new_without_display_handle();
    descriptor.backends = match backend {
        WebRenderBackend::WebGpu => Backends::BROWSER_WEBGPU,
        WebRenderBackend::WebGl2 => Backends::GL,
    };
    let instance = Instance::new(descriptor);
    let surface = instance
        .create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone()))
        .map_err(|error| error.to_string())?;
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        })
        .await
        .map_err(|error| error.to_string())?;
    let info = adapter.get_info();
    let mut features = adapter.features() - wgpu::Features::all_experimental_mask();
    if info.device_type == wgpu::DeviceType::DiscreteGpu {
        features.remove(wgpu::Features::MAPPABLE_PRIMARY_BUFFERS);
    }
    let (device, queue) = adapter
        .request_device(&DeviceDescriptor {
            required_features: features,
            required_limits: adapter.limits(),
            ..Default::default()
        })
        .await
        .map_err(|error| error.to_string())?;

    // Bevy creates its presentation surface on this same canvas with the prepared instance.
    Ok(RenderPlugin {
        render_creation: RenderCreation::manual(
            device.into(),
            RenderQueue::new(queue),
            RenderAdapterInfo::new(info),
            RenderAdapter::new(adapter),
            RenderInstance::new(instance),
        ),
        ..Default::default()
    })
}
