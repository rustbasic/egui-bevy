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

// wgpu 30 reports these two shadow-map view mismatches every frame. Keep the
// first occurrence in this example's console and continue logging other errors.
pub(super) fn console_layer(_: &mut App) -> Option<BoxedFmtLayer> {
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
        if field.name() == "log.target" {
            self.gles_target = value == "wgpu_hal::gles";
        }
    }

    fn record_debug(&mut self, field: &bevy::log::tracing::field::Field, value: &dyn Debug) {
        if field.name() == "message" {
            let message = format!("{value:?}");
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
}
