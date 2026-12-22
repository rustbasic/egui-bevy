use bevy::{
    log::{
        BoxedFmtLayer,
        tracing::{Event, Level, Metadata, Subscriber, field::Visit},
        tracing_subscriber::{
            fmt,
            layer::{Context, Filter, Layer},
        },
    },
    prelude::App,
};
use std::{
    fmt::Debug,
    sync::atomic::{AtomicBool, Ordering},
};

/// Use as Bevy's [`LogPlugin::fmt_layer`](bevy::log::LogPlugin::fmt_layer) on native platforms.
///
/// The console keeps the first occurrence of each known GL shadow texture view
/// mismatch and each egui sRGB framebuffer warning for the common RGBA8 and BGRA8
/// formats. Other diagnostics are passed through. This only changes console logging.
pub fn render_log_layer(_: &mut App) -> Option<BoxedFmtLayer> {
    Some(Box::new(
        fmt::layer()
            .with_writer(std::io::stderr)
            .with_filter(RenderMessages::default()),
    ))
}

/// Compatibility name for [`render_log_layer`].
pub fn gl_shadow_view_log_layer(app: &mut App) -> Option<BoxedFmtLayer> {
    render_log_layer(app)
}

#[derive(Default)]
struct RenderMessages {
    cube_array: AtomicBool,
    depth_array: AtomicBool,
    rgba_srgb: AtomicBool,
    bgra_srgb: AtomicBool,
}

impl<S: Subscriber> Filter<S> for RenderMessages {
    fn enabled(&self, _: &Metadata<'_>, _: &Context<'_, S>) -> bool {
        true
    }

    fn event_enabled(&self, event: &Event<'_>, _: &Context<'_, S>) -> bool {
        let metadata = event.metadata();
        let level = *metadata.level();
        if !matches!(
            (level, metadata.target()),
            (Level::ERROR, "log" | "wgpu_hal::gles") | (Level::WARN, "log" | "egui_wgpu::renderer")
        ) {
            return true;
        }
        let mut fields = RenderLogFields {
            source: RenderLogSource::from_target(metadata.target()),
            message: None,
        };
        event.record(&mut fields);
        let seen = match (level, fields.source, fields.message) {
            (Level::ERROR, Some(RenderLogSource::Gles), Some(RenderMessage::CubeArray)) => {
                &self.cube_array
            }
            (Level::ERROR, Some(RenderLogSource::Gles), Some(RenderMessage::DepthArray)) => {
                &self.depth_array
            }
            (Level::WARN, Some(RenderLogSource::Egui), Some(RenderMessage::RgbaSrgb)) => {
                &self.rgba_srgb
            }
            (Level::WARN, Some(RenderLogSource::Egui), Some(RenderMessage::BgraSrgb)) => {
                &self.bgra_srgb
            }
            _ => return true,
        };
        !seen.swap(true, Ordering::Relaxed)
    }
}

enum RenderLogSource {
    Gles,
    Egui,
}

impl RenderLogSource {
    fn from_target(target: &str) -> Option<Self> {
        match target {
            "wgpu_hal::gles" => Some(Self::Gles),
            "egui_wgpu::renderer" => Some(Self::Egui),
            _ => None,
        }
    }
}

enum RenderMessage {
    CubeArray,
    DepthArray,
    RgbaSrgb,
    BgraSrgb,
}

struct RenderLogFields {
    source: Option<RenderLogSource>,
    message: Option<RenderMessage>,
}

impl Visit for RenderLogFields {
    fn record_str(&mut self, field: &bevy::log::tracing::field::Field, value: &str) {
        match field.name() {
            "log.target" => self.source = RenderLogSource::from_target(value),
            "message" => self.record_message(value),
            _ => {}
        }
    }

    fn record_debug(&mut self, field: &bevy::log::tracing::field::Field, value: &dyn Debug) {
        if field.name() == "message" {
            self.record_message(&format!("{value:?}"));
        }
    }
}

impl RenderLogFields {
    fn record_message(&mut self, message: &str) {
        let prefix = "wgpu-hal heuristics assumed that the view dimension will be equal to ";
        self.message = match message
            .strip_prefix(prefix)
            .and_then(|text| text.lines().next())
        {
            Some("`Cube` rather than `CubeArray`.") => Some(RenderMessage::CubeArray),
            Some("`D2` rather than `D2Array`.") => Some(RenderMessage::DepthArray),
            _ => match message
                .strip_prefix("Detected a linear (sRGBA aware) framebuffer ")
                .and_then(|text| text.strip_suffix(". egui prefers Rgba8Unorm or Bgra8Unorm"))
            {
                Some("Rgba8UnormSrgb") => Some(RenderMessage::RgbaSrgb),
                Some("Bgra8UnormSrgb") => Some(RenderMessage::BgraSrgb),
                _ => None,
            },
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::log::{
        tracing,
        tracing_subscriber::{self, prelude::*},
    };
    use std::sync::{Arc, atomic::AtomicUsize};

    #[test]
    fn logs_each_known_render_diagnostic_once_and_preserves_other_messages() {
        struct Count(Arc<AtomicUsize>);

        impl<S: Subscriber> Layer<S> for Count {
            fn on_event(&self, _: &Event<'_>, _: Context<'_, S>) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }

        const CUBE: &str = "wgpu-hal heuristics assumed that the view dimension will be equal to `Cube` rather than `CubeArray`.\nDetails";
        const DEPTH: &str = "wgpu-hal heuristics assumed that the view dimension will be equal to `D2` rather than `D2Array`.\nDetails";
        const OTHER_VIEW: &str = "wgpu-hal heuristics assumed that the view dimension will be equal to `D2Array` rather than `D2`.\nDetails";
        const BGRA: &str = "Detected a linear (sRGBA aware) framebuffer Bgra8UnormSrgb. egui prefers Rgba8Unorm or Bgra8Unorm";
        const RGBA: &str = "Detected a linear (sRGBA aware) framebuffer Rgba8UnormSrgb. egui prefers Rgba8Unorm or Bgra8Unorm";

        let count = Arc::new(AtomicUsize::new(0));
        let subscriber = tracing_subscriber::registry()
            .with(Count(count.clone()).with_filter(RenderMessages::default()));

        tracing::subscriber::with_default(subscriber, || {
            for _ in 0..3 {
                tracing::error!(target: "log", { "log.target" = "wgpu_hal::gles" }, "{CUBE}");
                tracing::error!(target: "wgpu_hal::gles", message = DEPTH);
                tracing::warn!(target: "log", { "log.target" = "egui_wgpu::renderer" }, "{BGRA}");
                tracing::warn!(target: "egui_wgpu::renderer", message = RGBA);
            }
            assert_eq!(count.load(Ordering::Relaxed), 4);

            for _ in 0..2 {
                tracing::error!(target: "wgpu_hal::gles", "{OTHER_VIEW}");
                tracing::error!(target: "wgpu_hal::gles", "A different GLES error");
                tracing::error!(target: "log", { "log.target" = "another_crate" }, "{CUBE}");
                tracing::error!(target: "egui_wgpu::renderer", "{BGRA}");
                tracing::warn!(target: "egui_wgpu::renderer", "Another renderer warning");
                tracing::warn!(target: "log", { "log.target" = "another_crate" }, "{BGRA}");
            }
            assert_eq!(count.load(Ordering::Relaxed), 16);
        });
    }
}
