use bevy::{
    ecs::system::NonSendMarker,
    prelude::*,
    render::{
        RenderApp, RenderStartup,
        renderer::{RenderAdapter, RenderInstance},
    },
    window::{CompositeAlphaMode, CursorOptions, RawHandleWrapper, WindowLevel},
};
use std::sync::{Arc, Mutex};

#[cfg(target_os = "windows")]
mod layered;
#[cfg(target_os = "windows")]
pub(super) use layered::LayeredTarget;

#[cfg(target_os = "windows")]
pub(super) const TITLE_BAR_HEIGHT: f32 = 28.0;

#[cfg(target_os = "windows")]
pub(super) fn show_title_bar(context: &egui::Context, title: &str, height: f32) {
    let viewport = context.viewport_rect();
    egui::Area::new(egui::Id::unique("egui-bevy-layered-title-bar"))
        .order(egui::Order::Foreground)
        .fixed_pos(viewport.min)
        .constrain_to(viewport)
        .fade_in(false)
        .show(context, |ui| {
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(viewport.width(), height), egui::Sense::hover());
            // Fully transparent pixels do not receive mouse input on a layered window.
            ui.painter()
                .rect_filled(rect, 0.0, ui.visuals().window_fill().to_opaque());
            let text_rect = rect.shrink2(egui::vec2(8.0_f32.min(rect.width() / 2.0), 0.0));
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(text_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                |ui| {
                    ui.shrink_clip_rect(text_rect);
                    ui.add(egui::Label::new(title).truncate().selectable(false));
                },
            );
        });
}

#[derive(Resource, Clone, Default)]
struct SurfaceInstance(Arc<Mutex<Option<RenderInstance>>>);

#[derive(Component)]
pub(super) struct PendingTransparentViewport {
    #[cfg(target_os = "windows")]
    camera: Entity,
    visible: bool,
    handle: Option<RawHandleWrapper>,
}

impl PendingTransparentViewport {
    pub(super) fn new(_camera: Entity, visible: bool) -> Self {
        Self {
            #[cfg(target_os = "windows")]
            camera: _camera,
            visible,
            handle: None,
        }
    }
}

pub(super) fn configure_window(
    window: &mut Window,
    cursor: &mut CursorOptions,
    builder: &egui::ViewportBuilder,
) {
    window.transparent = true;
    // Keep the window hidden until its presentation path is ready.
    window.visible = false;
    window.decorations = builder.decorations.unwrap_or(false);
    window.resizable = builder.resizable.unwrap_or(false);
    window.focused = builder.active.unwrap_or(window.focused);
    window.skip_taskbar = !builder.taskbar.unwrap_or(true);
    window.window_level = match builder.window_level.unwrap_or_default() {
        egui::WindowLevel::Normal => WindowLevel::Normal,
        egui::WindowLevel::AlwaysOnBottom => WindowLevel::AlwaysOnBottom,
        egui::WindowLevel::AlwaysOnTop => WindowLevel::AlwaysOnTop,
    };
    cursor.hit_test = !builder.mouse_passthrough.unwrap_or(false);
}

pub(super) fn install(app: &mut App) {
    let instance = SurfaceInstance::default();
    app.insert_resource(instance.clone());
    app.sub_app_mut(RenderApp)
        .insert_resource(instance)
        .add_systems(RenderStartup, share_surface_instance);

    #[cfg(target_os = "windows")]
    {
        app.add_plugins(bevy::render::extract_component::ExtractComponentPlugin::<
            super::AutoViewportCamera,
        >::default());
        layered::install(app);
        app.add_systems(
            PostUpdate,
            (resolve_transparency, layered::resize_targets)
                .chain()
                .before(bevy::asset::AssetEventSystems)
                .before(bevy::camera::CameraUpdateSystems),
        );
    }
    #[cfg(not(target_os = "windows"))]
    app.add_systems(PostUpdate, resolve_transparency);
}

fn share_surface_instance(instance: Res<RenderInstance>, surface_instance: Res<SurfaceInstance>) {
    *surface_instance.0.lock().unwrap() = Some(instance.clone());
}

fn resolve_transparency(
    _main_thread: NonSendMarker,
    mut commands: Commands,
    instance: Res<SurfaceInstance>,
    adapter: Option<Res<RenderAdapter>>,
    mut windows: Query<(
        Entity,
        &mut Window,
        &mut PendingTransparentViewport,
        Option<&RawHandleWrapper>,
    )>,
    #[cfg(target_os = "windows")] mut layers: NonSendMut<layered::LayeredWindows>,
) {
    if windows.is_empty() {
        return;
    }
    let instance = instance.0.lock().unwrap().clone();
    for (entity, mut window, mut pending, raw_handle) in &mut windows {
        if let Some(handle) = raw_handle {
            pending.handle = Some(handle.clone());
        }
        let Some(handle) = pending.handle.as_ref() else {
            continue;
        };
        let (Some(instance), Some(adapter)) = (&instance, adapter.as_deref()) else {
            // Do not let Bevy configure an opaque surface while the renderer starts.
            commands.entity(entity).remove::<RawHandleWrapper>();
            continue;
        };
        let surface_target = wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(handle.get_display_handle()),
            raw_window_handle: handle.get_window_handle(),
        };
        // This runs on the window thread. The wrapper owns a reference to the live window
        // until the unconfigured probe surface is dropped.
        let alpha_mode = unsafe { instance.create_surface_unsafe(surface_target) }
            .ok()
            .and_then(|surface| choose_alpha_mode(&surface.get_capabilities(adapter).alpha_modes));

        #[cfg(target_os = "windows")]
        if alpha_mode.is_none() {
            match layers.add(entity, handle.clone()) {
                Ok(()) => {
                    // UpdateLayeredWindow takes the entire window bitmap. Draw the requested
                    // title bar inside it while keeping the OS frame disabled.
                    let decorations = std::mem::replace(&mut window.decorations, false);
                    commands
                        .entity(entity)
                        .remove::<(RawHandleWrapper, PendingTransparentViewport)>()
                        .insert(layered::LayeredTarget::new(
                            pending.camera,
                            pending.visible,
                            decorations,
                        ));
                    info!("egui-bevy: using layered presentation for {}", window.title);
                    continue;
                }
                Err(error) => warn!("egui-bevy: could not layer {}: {error}", window.title),
            }
        }

        window.composite_alpha_mode = alpha_mode.unwrap_or_default();
        window.visible = pending.visible;
        if alpha_mode.is_none() {
            warn!(
                "egui-bevy: no transparent surface available for {}",
                window.title
            );
        }
        commands
            .entity(entity)
            .remove::<PendingTransparentViewport>()
            .insert(handle.clone());
    }
}

fn choose_alpha_mode(modes: &[wgpu::CompositeAlphaMode]) -> Option<CompositeAlphaMode> {
    if modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied) {
        Some(CompositeAlphaMode::PreMultiplied)
    } else if modes.contains(&wgpu::CompositeAlphaMode::PostMultiplied) {
        Some(CompositeAlphaMode::PostMultiplied)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    #[test]
    fn layered_decorations_toggle_the_drawn_title_bar() {
        let mut world = World::new();
        let camera = world.spawn_empty().id();
        let window = world
            .spawn((
                Window {
                    decorations: false,
                    ..default()
                },
                LayeredTarget::new(camera, true, true),
            ))
            .id();
        let ctx = egui::Context::default();
        for decorations in [false, true] {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Decorations(decorations));
            });
            output.textures_delta.clear();
            crate::viewport_commands::queue_viewport_commands(
                &mut world.commands(),
                &output.viewport_output,
                1.0,
                |_| Some(window),
            );
            world.flush();
            assert_eq!(
                world.get::<LayeredTarget>(window).unwrap().decorations,
                decorations
            );
            assert!(!world.get::<Window>(window).unwrap().decorations);
        }
    }

    #[test]
    fn prefers_explicit_surface_alpha_and_detects_opaque_surfaces() {
        use wgpu::CompositeAlphaMode::{Inherit, Opaque, PostMultiplied, PreMultiplied};
        assert_eq!(choose_alpha_mode(&[Opaque, Inherit]), None);
        assert_eq!(
            choose_alpha_mode(&[Opaque, PostMultiplied]),
            Some(CompositeAlphaMode::PostMultiplied)
        );
        assert_eq!(
            choose_alpha_mode(&[PostMultiplied, PreMultiplied]),
            Some(CompositeAlphaMode::PreMultiplied)
        );
    }
}
