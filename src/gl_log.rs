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
/// The console keeps the first GL `Cube`/`CubeArray` and `D2`/`D2Array` mismatch
/// reported by wgpu, which Bevy can emit for shadow maps on every frame. Other
/// diagnostics are passed through. This only changes console logging.
pub fn gl_shadow_view_log_layer(_: &mut App) -> Option<BoxedFmtLayer> {
    Some(Box::new(
        fmt::layer()
            .with_writer(std::io::stderr)
            .with_filter(ShadowViewMessages::default()),
    ))
}

#[derive(Default)]
struct ShadowViewMessages {
    cube_array: AtomicBool,
    depth_array: AtomicBool,
}

impl<S: Subscriber> Filter<S> for ShadowViewMessages {
    fn enabled(&self, _: &Metadata<'_>, _: &Context<'_, S>) -> bool {
        true
    }

    fn event_enabled(&self, event: &Event<'_>, _: &Context<'_, S>) -> bool {
        let metadata = event.metadata();
        if *metadata.level() != Level::ERROR
            || !matches!(metadata.target(), "log" | "wgpu_hal::gles")
        {
            return true;
        }
        let mut fields = ShadowViewFields {
            gles_target: metadata.target() == "wgpu_hal::gles",
            seen: None,
            filter: self,
        };
        event.record(&mut fields);
        match (fields.gles_target, fields.seen) {
            (true, Some(seen)) => !seen.swap(true, Ordering::Relaxed),
            _ => true,
        }
    }
}

struct ShadowViewFields<'a> {
    gles_target: bool,
    seen: Option<&'a AtomicBool>,
    filter: &'a ShadowViewMessages,
}

impl Visit for ShadowViewFields<'_> {
    fn record_str(&mut self, field: &bevy::log::tracing::field::Field, value: &str) {
        match field.name() {
            "log.target" => self.gles_target = value == "wgpu_hal::gles",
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

impl ShadowViewFields<'_> {
    fn record_message(&mut self, message: &str) {
        let prefix = "wgpu-hal heuristics assumed that the view dimension will be equal to ";
        self.seen = match message
            .strip_prefix(prefix)
            .and_then(|text| text.lines().next())
        {
            Some("`Cube` rather than `CubeArray`.") => Some(&self.filter.cube_array),
            Some("`D2` rather than `D2Array`.") => Some(&self.filter.depth_array),
            _ => None,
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
    fn logs_each_known_gl_mismatch_once_and_preserves_other_errors() {
        struct Count(Arc<AtomicUsize>);

        impl<S: Subscriber> Layer<S> for Count {
            fn on_event(&self, _: &Event<'_>, _: Context<'_, S>) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }

        const CUBE: &str = "wgpu-hal heuristics assumed that the view dimension will be equal to `Cube` rather than `CubeArray`.\nDetails";
        const DEPTH: &str = "wgpu-hal heuristics assumed that the view dimension will be equal to `D2` rather than `D2Array`.\nDetails";
        const OTHER_VIEW: &str = "wgpu-hal heuristics assumed that the view dimension will be equal to `D2Array` rather than `D2`.\nDetails";

        let count = Arc::new(AtomicUsize::new(0));
        let subscriber = tracing_subscriber::registry()
            .with(Count(count.clone()).with_filter(ShadowViewMessages::default()));

        tracing::subscriber::with_default(subscriber, || {
            for _ in 0..3 {
                tracing::error!(target: "log", { "log.target" = "wgpu_hal::gles" }, "{CUBE}");
                tracing::error!(target: "wgpu_hal::gles", message = DEPTH);
            }
            assert_eq!(count.load(Ordering::Relaxed), 2);

            for _ in 0..2 {
                tracing::error!(target: "wgpu_hal::gles", "{OTHER_VIEW}");
                tracing::error!(target: "wgpu_hal::gles", "A different GLES error");
                tracing::error!(target: "log", { "log.target" = "another_crate" }, "{CUBE}");
            }
            assert_eq!(count.load(Ordering::Relaxed), 8);
        });
    }
}
