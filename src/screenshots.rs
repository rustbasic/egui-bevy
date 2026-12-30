use std::{collections::BTreeMap, sync::Arc};

use bevy::{
    camera::{NormalizedRenderTarget, RenderTarget},
    prelude::*,
    render::view::screenshot::{Capturing, Screenshot, ScreenshotCaptured},
    window::PrimaryWindow,
};

#[derive(Resource, Default)]
pub(super) struct ScreenshotRequests(BTreeMap<NormalizedRenderTarget, CaptureRequest>);

struct CaptureRequest {
    target: RenderTarget,
    callbacks: Vec<egui::ScreenshotCallback>,
}

impl ScreenshotRequests {
    pub(super) fn collect(
        &mut self,
        viewports: &egui::OrderedViewportIdMap<egui::ViewportOutput>,
        primary: Option<Entity>,
        target_for_viewport: impl Fn(egui::ViewportId) -> Option<RenderTarget>,
    ) {
        for (&id, viewport) in viewports {
            let mut callbacks = viewport
                .commands
                .iter()
                .filter_map(|command| match command {
                    egui::ViewportCommand::Screenshot(callback) => Some(callback.clone()),
                    _ => None,
                })
                .peekable();
            if callbacks.peek().is_none() {
                continue;
            }
            let mut target_id = id;
            // An embedded viewport is drawn into the target of its nearest native ancestor.
            for _ in 0..viewports.len() {
                let Some(viewport) = viewports.get(&target_id) else {
                    break;
                };
                if viewport.class != egui::ViewportClass::EmbeddedWindow {
                    break;
                }
                target_id = viewport.parent;
            }
            let Some(target) = target_for_viewport(target_id) else {
                continue;
            };
            let Some(normalized) = target.normalize(primary) else {
                continue;
            };
            if matches!(normalized, NormalizedRenderTarget::None { .. }) {
                continue;
            }
            self.0
                .entry(normalized)
                .or_insert_with(|| CaptureRequest {
                    target,
                    callbacks: Vec::new(),
                })
                .callbacks
                .extend(callbacks);
        }
    }
}

pub(super) fn capture_requested_targets(
    mut commands: Commands,
    mut requests: ResMut<ScreenshotRequests>,
    primary: Query<Entity, With<PrimaryWindow>>,
    pending: Query<(Entity, &Screenshot), Without<Capturing>>,
) {
    let primary = primary.single().ok();
    for (normalized, request) in std::mem::take(&mut requests.0) {
        // Bevy captures each render target once per frame. Reuse a pending capture from the app.
        let mut entity = if let Some((entity, _)) = pending
            .iter()
            .find(|(_, capture)| capture.0.normalize(primary).as_ref() == Some(&normalized))
        {
            commands.entity(entity)
        } else {
            commands.spawn(Screenshot(request.target))
        };
        let mut callbacks = request.callbacks;
        entity.observe(move |capture: On<ScreenshotCaptured>| {
            let image = match capture.image.clone().try_into_dynamic() {
                Ok(image) => image.into_rgba8(),
                Err(error) => {
                    bevy::log::warn!(
                        "egui-bevy could not convert the captured screenshot: {error}"
                    );
                    return;
                }
            };
            let size = [image.width() as usize, image.height() as usize];
            let image = Arc::new(egui::ColorImage::from_rgba_unmultiplied(
                size,
                image.as_raw(),
            ));
            for callback in callbacks.drain(..) {
                callback.complete(image.clone());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::{render::render_resource::TextureFormat, window::WindowRef};
    use std::sync::Mutex;

    #[test]
    fn screenshot_callbacks_share_the_apps_pending_capture() {
        let mut app = App::new();
        app.init_resource::<ScreenshotRequests>()
            .add_systems(Update, capture_requested_targets);
        let window = app.world_mut().spawn(PrimaryWindow).id();
        let capture = app.world_mut().spawn(Screenshot::window(window)).id();
        let received = Arc::new(Mutex::new(Vec::new()));
        let context = egui::Context::default();
        let output = context.run_pass(egui::RawInput::default(), |ctx| {
            for _ in 0..2 {
                let received = received.clone();
                ctx.request_screenshot(move |image| received.lock().unwrap().push(image));
            }
        });
        app.world_mut()
            .resource_mut::<ScreenshotRequests>()
            .collect(&output.viewport_output, Some(window), |_| {
                Some(RenderTarget::Window(WindowRef::Primary))
            });
        output.drop_without_applying_deltas();
        app.update();

        let mut captures = app.world_mut().query_filtered::<Entity, With<Screenshot>>();
        assert_eq!(captures.single(app.world()).unwrap(), capture);
        let mut image = Image::new_target_texture(1, 1, TextureFormat::Rgba8UnormSrgb, None);
        image.data = Some(vec![10, 20, 30, 255]);
        app.world_mut().trigger(ScreenshotCaptured {
            entity: capture,
            image,
        });

        let received = received.lock().unwrap();
        assert_eq!(received.len(), 2);
        assert!(Arc::ptr_eq(&received[0], &received[1]));
        assert_eq!(received[0].pixels(), [egui::Color32::from_rgb(10, 20, 30)]);
    }
}
