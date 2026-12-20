#[cfg(not(target_arch = "wasm32"))]
use super::EguiViewport;
#[cfg(target_arch = "wasm32")]
use super::web_input;
use super::{
    AutoViewportCamera, CameraRenderStates, EguiCameraUi, EguiPointerState,
    EguiWindowPointerStates, FramePacket, RenderState, RenderStates, UiState, UiStates,
};
#[cfg(not(target_arch = "wasm32"))]
use bevy::camera::{Camera3d, RenderTarget, visibility::RenderLayers};
#[cfg(not(target_arch = "wasm32"))]
use bevy::window::WindowRef;
use bevy::{
    clipboard::Clipboard,
    prelude::*,
    window::{PrimaryWindow, Window},
};
use std::collections::{BTreeMap, HashMap};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

fn make_raw_input(
    ui: &mut UiState,
    viewports: egui::ViewportIdMap<egui::ViewportInfo>,
) -> egui::RawInput {
    let scale = ui.pixels_per_point.max(f32::EPSILON);
    let logical_size = egui::vec2(
        ui.size_in_pixels[0] as f32 / scale,
        ui.size_in_pixels[1] as f32 / scale,
    );
    egui::RawInput {
        viewport_id: ui.viewport_id,
        viewports,
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, logical_size)),
        events: std::mem::take(&mut ui.events),
        ..Default::default()
    }
}

fn update_texture_snapshot(
    snapshot: &mut HashMap<egui::TextureId, Vec<egui::epaint::ImageDelta>>,
    textures_delta: &egui::TexturesDelta,
) {
    for (id, deltas) in &textures_delta.set {
        let history = snapshot.entry(*id).or_default();
        for delta in deltas {
            if delta.pos.is_none() {
                history.clear();
            }
            history.push(delta.clone());
        }
    }
    for id in &textures_delta.free {
        snapshot.remove(id);
    }
}
fn finish_output(
    entity: Entity,
    output: egui::FullOutput,
    pixels_per_point: f32,
    pointer: EguiPointerState,
    render_states: &RenderStates,
    pointer_states: &mut EguiWindowPointerStates,
    primary_pointer: &mut EguiPointerState,
    primary: Option<Entity>,
    clipboard: &mut Clipboard,
    windows: &mut Query<&mut Window>,
) {
    #[cfg(target_arch = "wasm32")]
    if Some(entity) == primary {
        web_input::update_focus(output.platform_output.ime.is_some());
    }

    pointer_states.0.insert(entity, pointer);
    if Some(entity) == primary {
        *primary_pointer = pointer;
    }

    for command in &output.platform_output.commands {
        if let egui::OutputCommand::CopyText(text) = command {
            let _ = clipboard.set_text(text.clone());
        }
    }

    let Some(render) = render_states.0.get(&entity) else {
        return;
    };
    if let Some(ime) = output.platform_output.ime.as_ref() {
        render.ime_enabled.store(true, Ordering::Relaxed);
        if let Ok(mut pos) = render.ime_position.lock() {
            *pos = Vec2::new(ime.cursor_rect.min.x, ime.cursor_rect.min.y);
        }
    } else {
        render.ime_enabled.store(false, Ordering::Relaxed);
    }
    if let Ok(mut window) = windows.get_mut(entity) {
        window.ime_enabled = render.ime_enabled.load(Ordering::Relaxed);
        if let Ok(pos) = render.ime_position.lock() {
            window.ime_position = *pos;
        }
    }

    let packet = FramePacket {
        output,
        pixels_per_point,
    };
    if let Ok(mut pending) = render.pending_frame.lock() {
        if let Some(previous) = pending.as_mut() {
            // Preserve incremental texture updates if rendering falls behind UI frames.
            previous.output.append(packet.output);
            previous.pixels_per_point = packet.pixels_per_point;
        } else {
            *pending = Some(packet);
        }
    }
}

pub(super) fn run_ui(
    #[cfg(not(target_arch = "wasm32"))] mut commands: Commands,
    mut states: ResMut<UiStates>,
    #[cfg(not(target_arch = "wasm32"))] auto_cameras: Query<(Entity, &AutoViewportCamera)>,
    render_states: Res<RenderStates>,
    mut pointer_states: ResMut<EguiWindowPointerStates>,
    mut primary_pointer: ResMut<EguiPointerState>,
    mut clipboard: ResMut<Clipboard>,
    mut windows: Query<&mut Window>,
    primary_window: Query<Entity, With<PrimaryWindow>>,
) {
    let primary = primary_window.single().ok();
    if !states.shared_viewports {
        let UiStates {
            windows: window_states,
            window_texture_snapshots: texture_snapshots,
            ..
        } = &mut *states;
        for (entity, ui) in window_states {
            let mut viewports = egui::ViewportIdMap::default();
            let scale = ui.pixels_per_point.max(f32::EPSILON);
            viewports.insert(
                ui.viewport_id,
                egui::ViewportInfo {
                    native_pixels_per_point: Some(scale),
                    ..Default::default()
                },
            );
            super::prepare_image_texture_frame(&ui.context);
            let input = make_raw_input(ui, viewports);
            let output = ui.context.run_ui(input, |ctx| (ui.ui)(ctx));
            let pointer = EguiPointerState {
                pointer_over_egui: ui.context.is_pointer_over_egui(),
                is_using_pointer: ui.context.egui_is_using_pointer(),
            };
            update_texture_snapshot(
                texture_snapshots.entry(*entity).or_default(),
                &output.textures_delta,
            );
            finish_output(
                *entity,
                output,
                ui.pixels_per_point,
                pointer,
                &render_states,
                &mut pointer_states,
                &mut primary_pointer,
                primary,
                &mut clipboard,
                &mut windows,
            );
        }
        return;
    }

    let Some(primary) = primary else {
        #[cfg(not(target_arch = "wasm32"))]
        if states.root_window_seen {
            let mut viewport_entities: Vec<_> = states.windows.keys().copied().collect();
            let window_viewports: Vec<_> = states
                .windows
                .values()
                .map(|ui| ui.viewport_id)
                .filter(|viewport_id| *viewport_id != egui::ViewportId::ROOT)
                .collect();
            let auto_viewports: Vec<_> = states
                .auto_viewports
                .iter()
                .map(|(viewport_id, entity)| (*viewport_id, *entity))
                .collect();
            states.closed_viewports.extend(window_viewports);
            for (viewport_id, entity) in auto_viewports {
                states.closed_viewports.insert(viewport_id);
                if !states.windows.contains_key(&entity) {
                    viewport_entities.push(entity);
                }
            }
            for entity in viewport_entities {
                commands.entity(entity).despawn();
                for (camera, auto_camera) in &auto_cameras {
                    if auto_camera.0 == entity {
                        commands.entity(camera).despawn();
                    }
                }
            }
            states.windows.clear();
            states.window_texture_snapshots.clear();
            states.auto_viewports.clear();
        }
        return;
    };
    states.root_window_seen = true;
    let Some(root_ui) = states.windows.get(&primary) else {
        return;
    };
    let context = root_ui.context.clone();
    let root_id = root_ui.viewport_id;
    let mut viewports = egui::ViewportIdMap::default();

    for (entity, ui) in &states.windows {
        let mut info = egui::ViewportInfo {
            native_pixels_per_point: Some(ui.pixels_per_point.max(f32::EPSILON)),
            ..Default::default()
        };
        if *entity != primary {
            info.parent = Some(root_id);
        }
        viewports.insert(ui.viewport_id, info);
    }

    super::prepare_image_texture_frame(&context);
    let root_input = {
        let ui = states
            .windows
            .get_mut(&primary)
            .expect("root window exists");
        make_raw_input(ui, viewports)
    };
    let root_output = context.run_ui(root_input, |ctx| {
        let callback = states.callback.as_ref().expect("UI callback exists");
        callback(ctx);
    });
    let root_pointer = EguiPointerState {
        pointer_over_egui: context.is_pointer_over_egui(),
        is_using_pointer: context.egui_is_using_pointer(),
    };
    let mut outputs = vec![(primary, root_output, root_pointer)];
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Keep closed viewports suppressed while requested; dropping the request permits reopening.
        states
            .closed_viewports
            .retain(|viewport_id| outputs[0].1.viewport_output.contains_key(viewport_id));
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        // A generated deferred viewport should exist only while the root frame requests it.
        let unrequested_viewports: Vec<_> = states
            .auto_viewports
            .iter()
            .filter(|(viewport_id, _)| !outputs[0].1.viewport_output.contains_key(viewport_id))
            .map(|(viewport_id, entity)| (*viewport_id, *entity))
            .collect();
        for (viewport_id, window_entity) in unrequested_viewports {
            states.auto_viewports.remove(&viewport_id);
            states.windows.remove(&window_entity);
            states.window_texture_snapshots.remove(&window_entity);
            commands.entity(window_entity).despawn();
            for (camera, auto_camera) in &auto_cameras {
                if auto_camera.0 == window_entity {
                    commands.entity(camera).despawn();
                }
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let embedded_auto_viewports: Vec<_> = states
            .auto_viewports
            .iter()
            .filter_map(|(viewport_id, entity)| {
                outputs[0]
                    .1
                    .viewport_output
                    .get(viewport_id)
                    .filter(|viewport| viewport.class == egui::ViewportClass::EmbeddedWindow)
                    .map(|_| (*viewport_id, *entity))
            })
            .collect();
        for (viewport_id, window_entity) in embedded_auto_viewports {
            states.auto_viewports.remove(&viewport_id);
            states.windows.remove(&window_entity);
            states.window_texture_snapshots.remove(&window_entity);
            commands.entity(window_entity).despawn();
            for (camera, auto_camera) in &auto_cameras {
                if auto_camera.0 == window_entity {
                    commands.entity(camera).despawn();
                }
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    if states.shared_viewports {
        for (&viewport_id, viewport) in &outputs[0].1.viewport_output {
            if viewport_id == root_id
                || viewport.viewport_ui_cb.is_none()
                || viewport.class == egui::ViewportClass::EmbeddedWindow
            {
                continue;
            }
            if let Some(window_entity) = states.auto_viewports.get(&viewport_id).copied() {
                if viewport
                    .commands
                    .iter()
                    .any(|command| matches!(command, egui::ViewportCommand::Close))
                {
                    commands.entity(window_entity).despawn();
                    for (camera, auto_camera) in &auto_cameras {
                        if auto_camera.0 == window_entity {
                            commands.entity(camera).despawn();
                        }
                    }
                    states.auto_viewports.remove(&viewport_id);
                    states.closed_viewports.insert(viewport_id);
                }
                continue;
            }
            if states.closed_viewports.contains(&viewport_id)
                || states
                    .windows
                    .values()
                    .any(|ui| ui.viewport_id == viewport_id)
            {
                continue;
            }
            let mut window = Window::default();
            window.title = viewport
                .builder
                .title
                .clone()
                .unwrap_or_else(|| "egui viewport".to_owned());
            if let Some(size) = viewport.builder.inner_size {
                window.resolution.set(size.x, size.y);
            }
            if let Some(visible) = viewport.builder.visible {
                window.visible = visible;
            }
            let window_entity = commands.spawn((window, EguiViewport(viewport_id))).id();
            commands.spawn((
                Camera3d::default(),
                // Generated egui viewports must not render unrelated Bevy scene layers.
                RenderLayers::none(),
                RenderTarget::Window(WindowRef::Entity(window_entity)),
                AutoViewportCamera(window_entity),
                EguiViewport(viewport_id),
            ));
            states.auto_viewports.insert(viewport_id, window_entity);
        }
    }

    for (entity, ui) in &mut states.windows {
        if *entity == primary {
            continue;
        }
        let Some(callback) = outputs[0]
            .1
            .viewport_output
            .get(&ui.viewport_id)
            .and_then(|viewport| viewport.viewport_ui_cb.clone())
        else {
            outputs.push((
                *entity,
                egui::FullOutput::default(),
                EguiPointerState::default(),
            ));
            continue;
        };
        let mut child_viewports = egui::ViewportIdMap::default();
        child_viewports.insert(
            ui.viewport_id,
            egui::ViewportInfo {
                parent: Some(root_id),
                native_pixels_per_point: Some(ui.pixels_per_point.max(f32::EPSILON)),
                ..Default::default()
            },
        );
        let input = make_raw_input(ui, child_viewports);
        let mut pointer = EguiPointerState::default();
        let output = context.run_ui(input, |ui| {
            callback(ui);
            // Capture while this viewport is active; run_ui restores the parent viewport afterward.
            pointer = EguiPointerState {
                pointer_over_egui: context.is_pointer_over_egui(),
                is_using_pointer: context.egui_is_using_pointer(),
            };
        });
        outputs.push((*entity, output, pointer));
    }

    // egui viewports share a texture namespace, so every window renderer must receive all deltas.
    let mut shared_textures = egui::TexturesDelta::default();
    for (_, output, _) in &mut outputs {
        shared_textures.append(std::mem::take(&mut output.textures_delta));
    }

    update_texture_snapshot(&mut states.texture_snapshot, &shared_textures);
    for (entity, mut output, pointer) in outputs {
        let Some(ui) = states.windows.get(&entity) else {
            continue;
        };
        output.textures_delta = shared_textures.clone();
        finish_output(
            entity,
            output,
            ui.pixels_per_point,
            pointer,
            &render_states,
            &mut pointer_states,
            &mut primary_pointer,
            Some(primary),
            &mut clipboard,
            &mut windows,
        );
    }

    shared_textures.clear();
}

pub(super) fn run_camera_ui(
    mut cameras: Query<(Entity, &Camera, &mut EguiCameraUi)>,
    mut camera_render_states: ResMut<CameraRenderStates>,
) {
    let mut render_states = BTreeMap::new();
    for (entity, camera, mut camera_ui) in &mut cameras {
        let Some(size) = camera.physical_viewport_size() else {
            continue;
        };
        let scale = camera
            .target_scaling_factor()
            .unwrap_or(1.0)
            .max(f32::EPSILON);
        let mut viewports = egui::ViewportIdMap::default();
        viewports.insert(
            egui::ViewportId::ROOT,
            egui::ViewportInfo {
                native_pixels_per_point: Some(scale),
                ..Default::default()
            },
        );
        let input = egui::RawInput {
            viewport_id: egui::ViewportId::ROOT,
            viewports,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(size.x as f32 / scale, size.y as f32 / scale),
            )),
            events: camera_ui.input.take_events(),
            ..Default::default()
        };
        super::prepare_image_texture_frame(&camera_ui.context);
        let output = camera_ui.context.run_ui(input, |ctx| (camera_ui.ui)(ctx));
        update_texture_snapshot(&mut camera_ui.texture_snapshot, &output.textures_delta);
        if let Ok(mut pending) = camera_ui.pending_frame.lock() {
            let packet = FramePacket {
                output,
                pixels_per_point: scale,
            };
            if let Some(previous) = pending.as_mut() {
                // Preserve incremental texture updates if rendering falls behind UI frames.
                previous.output.append(packet.output);
                previous.pixels_per_point = packet.pixels_per_point;
            } else {
                *pending = Some(packet);
            }
        }
        render_states.insert(
            entity,
            RenderState {
                context: camera_ui.context.clone(),
                viewport_id: egui::ViewportId::ROOT,
                pending_frame: camera_ui.pending_frame.clone(),
                initial_textures: Arc::new(camera_ui.texture_snapshot.clone()),
                ime_enabled: Arc::new(AtomicBool::new(false)),
                ime_position: Arc::new(Mutex::new(Vec2::ZERO)),
            },
        );
    }
    camera_render_states.0 = render_states;
}

pub(super) fn cleanup_auto_viewport_cameras(
    mut commands: Commands,
    windows: Query<Entity, With<Window>>,
    cameras: Query<(Entity, &AutoViewportCamera)>,
) {
    for (camera, auto_camera) in &cameras {
        if windows.get(auto_camera.0).is_err() {
            commands.entity(camera).despawn();
        }
    }
}
