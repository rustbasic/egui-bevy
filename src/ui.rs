mod resize_tooltips;

#[cfg(not(target_arch = "wasm32"))]
use super::EguiViewport;
#[cfg(not(target_arch = "wasm32"))]
use super::viewport_chrome::{self, NativeTitleBar};
#[cfg(target_arch = "wasm32")]
use super::web_input;
use super::{
    AutoViewportCamera, CameraRenderStates, EguiCameraUi, EguiPointerState,
    EguiWindowPointerStates, FramePacket, RenderState, RenderStates, UiState, UiStates,
    run_image_texture_frame, screenshots::ScreenshotRequests,
};
#[cfg(not(target_arch = "wasm32"))]
use bevy::camera::{Camera3d, visibility::RenderLayers};
use bevy::{
    camera::RenderTarget,
    clipboard::Clipboard,
    prelude::*,
    window::{PrimaryWindow, Window, WindowRef, WindowTheme, WindowThemeChanged},
};
use std::collections::{BTreeMap, HashMap};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

fn screen_rect(size_in_pixels: [u32; 2], pixels_per_point: f32) -> Option<egui::Rect> {
    if size_in_pixels.contains(&0) {
        // Minimized windows can report zero size. Leave the rect unset so egui
        // reuses this viewport's last rect and keeps its window layout.
        return None;
    }
    let scale = pixels_per_point.max(f32::EPSILON);
    let logical_size = egui::vec2(
        size_in_pixels[0] as f32 / scale,
        size_in_pixels[1] as f32 / scale,
    );
    Some(egui::Rect::from_min_size(egui::Pos2::ZERO, logical_size))
}

fn make_raw_input(
    ui: &mut UiState,
    viewports: egui::ViewportIdMap<egui::ViewportInfo>,
) -> egui::RawInput {
    egui::RawInput {
        viewport_id: ui.viewport_id,
        focused: ui.focused,
        system_theme: ui.system_theme,
        viewports,
        screen_rect: screen_rect(ui.size_in_pixels, ui.pixels_per_point),
        events: std::mem::take(&mut ui.events),
        hovered_files: ui.files.hovered.clone(),
        dropped_files: std::mem::take(&mut ui.files.dropped),
        ..Default::default()
    }
}

pub(super) fn sync_window_themes(
    mut states: ResMut<UiStates>,
    windows: Query<&Window>,
    mut theme_changes: MessageReader<WindowThemeChanged>,
) {
    let to_egui = |theme| match theme {
        WindowTheme::Light => egui::Theme::Light,
        WindowTheme::Dark => egui::Theme::Dark,
    };
    for (&entity, ui) in &mut states.windows {
        let window_theme = windows
            .get(entity)
            .ok()
            .and_then(|window| window.window_theme);
        if ui.window_theme != window_theme {
            ui.window_theme = window_theme;
            ui.system_theme = window_theme.map(to_egui);
        }
    }
    // Bevy reports system changes separately from the window component's theme setting.
    for change in theme_changes.read() {
        if let Some(ui) = states.windows.get_mut(&change.window) {
            ui.system_theme = Some(to_egui(change.theme));
        }
    }
}

fn run_egui_pass(
    context: &egui::Context,
    mut input: egui::RawInput,
    frame_time: f64,
    mut draw: impl FnMut(&egui::Context),
) -> egui::FullOutput {
    // Caret blinking and animations follow elapsed time even when Bevy updates infrequently.
    input.time = Some(frame_time);
    context.run_pass(input, |ctx| {
        let previous_theme = ctx.theme();
        let was_dark = ctx.global_style().visuals.dark_mode;
        draw(ctx);
        resize_tooltips::hide_during_window_resize(ctx);
        if ctx.theme() != previous_theme || ctx.global_style().visuals.dark_mode != was_dark {
            // Existing Uis still hold the previous style. Rebuild them with the new palette.
            ctx.request_discard("egui-bevy theme changed");
            ctx.request_repaint();
        }
    })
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
    packet: FramePacket,
    pointer: EguiPointerState,
    render_states: &RenderStates,
    pointer_states: &mut EguiWindowPointerStates,
    primary_pointer: &mut EguiPointerState,
    primary: Option<Entity>,
    clipboard: &mut Clipboard,
    windows: &mut Query<&mut Window>,
) {
    let output = &packet.output;
    #[cfg(target_arch = "wasm32")]
    if Some(entity) == primary {
        let canvas_focused = windows.get(entity).is_ok_and(|window| window.focused);
        web_input::update_focus(output.platform_output.ime.is_some(), canvas_focused);
    }

    pointer_states.0.insert(entity, pointer);
    if Some(entity) == primary {
        *primary_pointer = pointer;
    }

    super::platform_output::handle(clipboard, &output.platform_output.commands);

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

    if let Ok(mut pending) = render.pending_frame.lock() {
        if let Some(previous) = pending.as_mut() {
            previous.append(packet);
        } else {
            *pending = Some(packet);
        }
    }
}

pub(super) fn run_ui(
    #[cfg(not(target_arch = "wasm32"))] mut commands: Commands,
    #[cfg(not(target_arch = "wasm32"))] mut close_requests: ResMut<
        super::window_close::CloseRequests,
    >,
    mut states: ResMut<UiStates>,
    #[cfg(not(target_arch = "wasm32"))] auto_cameras: Query<(Entity, &AutoViewportCamera)>,
    render_states: Res<RenderStates>,
    mut pointer_states: ResMut<EguiWindowPointerStates>,
    mut primary_pointer: ResMut<EguiPointerState>,
    mut clipboard: ResMut<Clipboard>,
    mut windows: Query<&mut Window>,
    mut screenshots: ResMut<ScreenshotRequests>,
    #[cfg(not(target_arch = "wasm32"))] native_titles: Query<&NativeTitleBar>,
    #[cfg(target_os = "windows")] mut layered_targets: Query<
        &mut super::transparent_viewport::LayeredTarget,
    >,
    #[cfg(target_os = "windows")] camera_targets: Query<&RenderTarget, With<Camera>>,
    primary_window: Query<Entity, With<PrimaryWindow>>,
    #[cfg(all(feature = "winit", not(target_arch = "wasm32")))] window_layouts: Option<
        Res<super::window_persistence::WindowLayouts>,
    >,
    #[cfg(all(feature = "winit", not(target_arch = "wasm32")))] monitors: Query<(
        &bevy::window::Monitor,
        Has<bevy::window::PrimaryMonitor>,
    )>,
) {
    states.frame_time.update();
    let frame_time = states.frame_time.elapsed_secs_f64();
    let primary = primary_window.single().ok();
    if !states.shared_viewports {
        let UiStates {
            windows: window_states,
            window_texture_snapshots: texture_snapshots,
            ..
        } = &mut *states;
        for (entity, ui) in window_states {
            #[cfg(target_arch = "wasm32")]
            if Some(*entity) == primary {
                super::window_layout::update_orientation(&ui.context, ui.size_in_pixels);
            }
            let mut viewports = egui::ViewportIdMap::default();
            let scale = ui.pixels_per_point.max(f32::EPSILON);
            viewports.insert(
                ui.viewport_id,
                egui::ViewportInfo {
                    native_pixels_per_point: Some(scale),
                    focused: Some(ui.focused),
                    #[cfg(not(target_arch = "wasm32"))]
                    events: close_requests.events(*entity),
                    ..Default::default()
                },
            );
            let input = make_raw_input(ui, viewports);
            let packet = run_image_texture_frame(
                &ui.context,
                &ui.image_texture_ids,
                ui.pixels_per_point,
                || {
                    run_egui_pass(&ui.context, input, frame_time, |ctx| {
                        ui.keyboard_capture.run(ctx, || (ui.ui)(ctx));
                    })
                },
            );
            ui.cursor_icon = packet.output.platform_output.cursor_icon;
            screenshots.collect(&packet.output.viewport_output, primary, |id| {
                (id == ui.viewport_id)
                    .then_some(*entity)
                    .and_then(|entity| {
                        screenshot_window_target(
                            entity,
                            #[cfg(target_os = "windows")]
                            &layered_targets,
                            #[cfg(target_os = "windows")]
                            &camera_targets,
                        )
                    })
            });
            #[cfg(not(target_arch = "wasm32"))]
            {
                let window_for = |id| (id == ui.viewport_id).then_some(*entity);
                close_requests.record_commands(&packet.output.viewport_output, window_for);
                super::viewport_commands::queue_viewport_commands(
                    &mut commands,
                    &packet.output.viewport_output,
                    ui.context.zoom_factor(),
                    window_for,
                );
            }
            let pointer = EguiPointerState {
                pointer_over_egui: ui.context.is_pointer_over_egui(),
                is_using_pointer: ui.context.egui_is_using_pointer(),
            };
            update_texture_snapshot(
                texture_snapshots.entry(*entity).or_default(),
                &packet.output.textures_delta,
            );
            finish_output(
                *entity,
                packet,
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
    #[cfg(target_arch = "wasm32")]
    super::window_layout::update_orientation(&context, root_ui.size_in_pixels);
    #[cfg(not(target_arch = "wasm32"))]
    viewport_chrome::begin_frame(&context, &states.closed_viewports);
    let root_texture_ids = root_ui.image_texture_ids.clone();
    let root_scale = root_ui.pixels_per_point;
    let root_id = root_ui.viewport_id;
    let root_theme = root_ui.system_theme;
    let mut viewports = egui::ViewportIdMap::default();

    for (entity, ui) in &states.windows {
        let mut info = egui::ViewportInfo {
            native_pixels_per_point: Some(ui.pixels_per_point.max(f32::EPSILON)),
            focused: Some(ui.focused),
            #[cfg(not(target_arch = "wasm32"))]
            events: close_requests.events(*entity),
            ..Default::default()
        };
        if *entity != primary {
            info.parent = Some(root_id);
        }
        viewports.insert(ui.viewport_id, info);
    }

    let root_ui = states
        .windows
        .get_mut(&primary)
        .expect("root window exists");
    let root_input = make_raw_input(root_ui, viewports);
    let root_packet = run_image_texture_frame(&context, &root_texture_ids, root_scale, || {
        run_egui_pass(&context, root_input, frame_time, |ctx| {
            root_ui.keyboard_capture.run(ctx, || (root_ui.ui)(ctx));
        })
    });
    let root_pointer = EguiPointerState {
        pointer_over_egui: context.is_pointer_over_egui(),
        is_using_pointer: context.egui_is_using_pointer(),
    };
    let mut outputs = vec![(primary, root_packet, root_pointer)];
    #[cfg(not(target_arch = "wasm32"))]
    let title_requests = viewport_chrome::native_title_requests(&context);
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Keep closed viewports suppressed while requested; dropping the request permits reopening.
        states.closed_viewports.retain(|viewport_id| {
            outputs[0]
                .1
                .output
                .viewport_output
                .contains_key(viewport_id)
        });
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        // A generated deferred viewport should exist only while the root frame requests it.
        let unrequested_viewports: Vec<_> = states
            .auto_viewports
            .iter()
            .filter(|(viewport_id, _)| {
                !outputs[0]
                    .1
                    .output
                    .viewport_output
                    .contains_key(viewport_id)
            })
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
                    .output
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
        for (&viewport_id, viewport) in &outputs[0].1.output.viewport_output {
            if viewport_id == root_id
                || viewport.viewport_ui_cb.is_none()
                || viewport.class == egui::ViewportClass::EmbeddedWindow
            {
                continue;
            }
            if states.auto_viewports.contains_key(&viewport_id)
                || states.closed_viewports.contains(&viewport_id)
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
                let size = size * context.zoom_factor();
                window.resolution.set(size.x, size.y);
            }
            if let Some(visible) = viewport.builder.visible {
                window.visible = visible;
            }
            #[cfg(feature = "winit")]
            if let Some(layouts) = &window_layouts {
                layouts.restore(viewport_id, &mut window, &monitors, false);
            }
            let transparent = viewport.builder.transparent == Some(true);
            let mut cursor = bevy::window::CursorOptions::default();
            let visible = window.visible;
            if transparent {
                super::transparent_viewport::configure_window(
                    &mut window,
                    &mut cursor,
                    &viewport.builder,
                );
            }
            let window_entity = if let Some(title_request) = title_requests.get(&viewport_id) {
                window.decorations = false;
                if let Some(resizable) = viewport.builder.resizable {
                    window.resizable = resizable;
                }
                commands
                    .spawn((
                        window,
                        cursor,
                        EguiViewport(viewport_id),
                        NativeTitleBar {
                            visible: title_request.visible,
                            #[cfg(target_os = "windows")]
                            windows_resize: None,
                        },
                    ))
                    .id()
            } else {
                commands
                    .spawn((window, cursor, EguiViewport(viewport_id)))
                    .id()
            };
            let camera = commands
                .spawn((
                    Camera3d::default(),
                    Camera {
                        clear_color: if transparent {
                            bevy::camera::ClearColorConfig::Custom(Color::NONE)
                        } else {
                            default()
                        },
                        ..default()
                    },
                    // Generated egui viewports must not render unrelated Bevy scene layers.
                    RenderLayers::none(),
                    RenderTarget::Window(WindowRef::Entity(window_entity)),
                    AutoViewportCamera(window_entity),
                    EguiViewport(viewport_id),
                ))
                .id();
            if transparent {
                commands.entity(window_entity).insert(
                    super::transparent_viewport::PendingTransparentViewport::new(camera, visible),
                );
            }
            states.auto_viewports.insert(viewport_id, window_entity);
        }
    }

    for (entity, ui) in &mut states.windows {
        if *entity == primary {
            continue;
        }
        let Some(callback) = outputs[0]
            .1
            .output
            .viewport_output
            .get(&ui.viewport_id)
            .and_then(|viewport| viewport.viewport_ui_cb.clone())
        else {
            outputs.push((
                *entity,
                FramePacket {
                    output: egui::FullOutput::default(),
                    pixels_per_point: ui.pixels_per_point,
                    requested_images: HashMap::new(),
                },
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
                focused: Some(ui.focused),
                #[cfg(not(target_arch = "wasm32"))]
                events: close_requests.events(*entity),
                ..Default::default()
            },
        );
        let mut input = make_raw_input(ui, child_viewports);
        // A shared context uses the root window's system theme in every viewport pass.
        input.system_theme = root_theme;
        #[cfg(target_os = "windows")]
        let mut layered_target = layered_targets.get_mut(*entity).ok();
        #[cfg(not(target_arch = "wasm32"))]
        let (input, title, title_bar_height, title_buttons, native_caption_drag, native_frame) = {
            let managed = native_titles.get(*entity).ok();
            let custom_visible = managed.is_some_and(|title| title.visible);
            let window = windows.get(*entity).ok();
            #[cfg(target_os = "windows")]
            let native_caption_drag = layered_target.is_some();
            #[cfg(not(target_os = "windows"))]
            let native_caption_drag = false;
            #[cfg(target_os = "windows")]
            let layered_visible = layered_target
                .as_ref()
                .is_some_and(|target| target.decorations);
            #[cfg(not(target_os = "windows"))]
            let layered_visible = false;
            let title = if custom_visible || (managed.is_none() && layered_visible) {
                window.map(|window| window.title.as_str())
            } else {
                None
            };
            let native_frame = window.and_then(|window| {
                #[cfg(target_os = "windows")]
                let native_resize = managed
                    .and_then(|title| title.windows_resize.as_ref())
                    .map(|frame| frame.resize_state());
                #[cfg(not(target_os = "windows"))]
                let native_resize = None;
                (managed.is_some()
                    && !native_caption_drag
                    && window.mode == bevy::window::WindowMode::Windowed
                    && (!window.transparent || custom_visible || window.resizable))
                    .then_some((window.resizable, native_resize))
            });
            let title_buttons = title_requests
                .get(&ui.viewport_id)
                .map(|title| title.buttons)
                .unwrap_or_default();
            let mut input = input;
            let title_bar_height = if title.is_some() {
                input
                    .screen_rect
                    .map_or(viewport_chrome::TITLE_BAR_HEIGHT, |rect| {
                        rect.height().min(viewport_chrome::TITLE_BAR_HEIGHT)
                    })
            } else {
                0.0
            };
            // Keep panels and floating windows below the title bar. Reset the inset when hidden.
            input.safe_area_insets = Some(egui::SafeAreaInsets(egui::epaint::MarginF32 {
                top: title_bar_height,
                ..Default::default()
            }));
            (
                input,
                title,
                title_bar_height,
                title_buttons,
                native_caption_drag,
                native_frame,
            )
        };
        let mut pointer = EguiPointerState::default();
        let keyboard_capture = &mut ui.keyboard_capture;
        #[cfg(not(target_arch = "wasm32"))]
        let viewport_id = ui.viewport_id;
        let packet =
            run_image_texture_frame(&context, &ui.image_texture_ids, ui.pixels_per_point, || {
                run_egui_pass(&context, input, frame_time, |ctx| {
                    #[cfg(not(target_arch = "wasm32"))]
                    let (title_actions_width, close_requested) =
                        title.map_or((0.0, false), |title| {
                            viewport_chrome::show_native_title_bar(
                                &context,
                                title,
                                viewport_id,
                                title_bar_height,
                                title_buttons,
                                native_caption_drag,
                            )
                        });
                    #[cfg(not(target_arch = "wasm32"))]
                    if close_requested {
                        close_requests.request_from_title(*entity);
                        context.request_repaint_of(root_id);
                    }
                    #[cfg(all(not(target_arch = "wasm32"), not(target_os = "windows")))]
                    let _ = title_actions_width;
                    #[cfg(target_os = "windows")]
                    if let Some(target) = layered_target.as_deref_mut() {
                        target.title_bar_height =
                            (title_bar_height * context.pixels_per_point()).round() as u32;
                        target.title_bar_actions_width =
                            (title_actions_width * context.pixels_per_point()).ceil() as u32;
                    }
                    ctx.root_ui(|ui| {
                        keyboard_capture.run(ctx, || callback(ui));
                        #[cfg(not(target_arch = "wasm32"))]
                        if let Some((resizable, native_resize)) = native_frame {
                            viewport_chrome::show_native_frame(
                                ui,
                                viewport_id,
                                resizable,
                                native_resize,
                            );
                        }
                    });
                    // run_pass restores the parent viewport afterward.
                    pointer = EguiPointerState {
                        pointer_over_egui: context.is_pointer_over_egui(),
                        is_using_pointer: context.egui_is_using_pointer(),
                    };
                })
            });
        outputs.push((*entity, packet, pointer));
    }

    {
        let mut viewport_windows: BTreeMap<_, _> = states
            .windows
            .iter()
            .map(|(entity, ui)| (ui.viewport_id, *entity))
            .collect();
        viewport_windows.extend(
            states
                .auto_viewports
                .iter()
                .map(|(id, entity)| (*id, *entity)),
        );

        // Root and deferred callbacks can both issue commands for any native viewport.
        for (_, packet, _) in &outputs {
            screenshots.collect(&packet.output.viewport_output, Some(primary), |id| {
                let entity = *viewport_windows.get(&id)?;
                screenshot_window_target(
                    entity,
                    #[cfg(target_os = "windows")]
                    &layered_targets,
                    #[cfg(target_os = "windows")]
                    &camera_targets,
                )
            });
            #[cfg(not(target_arch = "wasm32"))]
            {
                let window_for = |id| viewport_windows.get(&id).copied();
                close_requests.record_commands(&packet.output.viewport_output, window_for);
                super::viewport_commands::queue_viewport_commands(
                    &mut commands,
                    &packet.output.viewport_output,
                    context.zoom_factor(),
                    window_for,
                );
            }
        }
    }

    // egui viewports share a texture namespace, so every window renderer must receive all deltas.
    let mut shared_textures = egui::TexturesDelta::default();
    for (_, packet, _) in &mut outputs {
        shared_textures.append(std::mem::take(&mut packet.output.textures_delta));
    }

    update_texture_snapshot(&mut states.texture_snapshot, &shared_textures);
    for (entity, mut packet, pointer) in outputs {
        let Some(ui) = states.windows.get_mut(&entity) else {
            continue;
        };
        ui.cursor_icon = packet.output.platform_output.cursor_icon;
        packet.output.textures_delta = shared_textures.clone();
        finish_output(
            entity,
            packet,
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

fn screenshot_window_target(
    window: Entity,
    #[cfg(target_os = "windows")] layered_targets: &Query<
        &mut super::transparent_viewport::LayeredTarget,
    >,
    #[cfg(target_os = "windows")] camera_targets: &Query<&RenderTarget, With<Camera>>,
) -> Option<RenderTarget> {
    #[cfg(target_os = "windows")]
    if let Ok(target) = layered_targets.get(window) {
        return camera_targets.get(target.camera()).ok().cloned();
    }
    Some(RenderTarget::Window(WindowRef::Entity(window)))
}

pub(super) fn run_camera_ui(
    mut cameras: Query<(Entity, &Camera, Option<&RenderTarget>, &mut EguiCameraUi)>,
    mut camera_render_states: ResMut<CameraRenderStates>,
    mut screenshots: ResMut<ScreenshotRequests>,
    mut clipboard: ResMut<Clipboard>,
    states: Res<UiStates>,
    primary_window: Query<Entity, With<PrimaryWindow>>,
) {
    let frame_time = states.frame_time.elapsed_secs_f64();
    let primary = primary_window.single().ok();
    let system_theme = primary
        .and_then(|entity| states.windows.get(&entity))
        .and_then(|ui| ui.system_theme);
    let mut render_states = BTreeMap::new();
    for (entity, camera, target, mut camera_ui) in &mut cameras {
        let Some(size) = camera.physical_viewport_size() else {
            continue;
        };
        if let Some(storage) = &states.storage {
            storage.attach(&camera_ui.context);
        }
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
            system_theme,
            viewports,
            screen_rect: screen_rect(size.to_array(), scale),
            events: camera_ui.input.take_events(),
            ..Default::default()
        };
        let packet = run_image_texture_frame(
            &camera_ui.context,
            &camera_ui.image_texture_ids,
            scale,
            || {
                run_egui_pass(&camera_ui.context, input, frame_time, |ctx| {
                    (camera_ui.ui)(ctx)
                })
            },
        );
        super::platform_output::handle(&mut clipboard, &packet.output.platform_output.commands);
        if let Some(target) = target {
            screenshots.collect(&packet.output.viewport_output, primary, |id| {
                (id == egui::ViewportId::ROOT).then(|| target.clone())
            });
        }
        update_texture_snapshot(
            &mut camera_ui.texture_snapshot,
            &packet.output.textures_delta,
        );
        if let Ok(mut pending) = camera_ui.pending_frame.lock() {
            if let Some(previous) = pending.as_mut() {
                previous.append(packet);
            } else {
                *pending = Some(packet);
            }
        }
        render_states.insert(
            entity,
            RenderState {
                context: camera_ui.context.clone(),
                image_texture_ids: camera_ui.image_texture_ids.clone(),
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

#[cfg(test)]
mod tests {
    use super::{run_egui_pass, screen_rect};

    #[test]
    fn changing_the_theme_updates_root_slider_and_separator_in_the_same_frame() {
        let context = egui::Context::default();
        let slider_light = egui::Color32::from_rgb(180, 200, 210);
        let separator_light = egui::Color32::from_rgb(120, 130, 140);
        let slider_dark = egui::Color32::from_rgb(17, 25, 32);
        let separator_dark = egui::Color32::from_rgb(38, 41, 44);
        for (theme, slider, separator) in [
            (egui::Theme::Light, slider_light, separator_light),
            (egui::Theme::Dark, slider_dark, separator_dark),
        ] {
            context.style_mut_of(theme, |style| {
                style.visuals.widgets.inactive.bg_fill = slider;
                style.visuals.widgets.noninteractive.bg_stroke.color = separator;
            });
        }
        context.set_theme(egui::Theme::Dark);

        for (theme, slider_color, separator_color) in [
            (egui::Theme::Light, slider_light, separator_light),
            (egui::Theme::Dark, slider_dark, separator_dark),
        ] {
            let mut value = 0.5;
            let output = run_egui_pass(&context, egui::RawInput::default(), 0.0, |ctx| {
                ctx.set_theme(theme);
                ctx.root_ui(|ui| {
                    ui.add(egui::Slider::new(&mut value, 0.0..=1.0).show_value(false));
                    ui.separator();
                });
            });
            let has_slider = output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == slider_color)
            });
            let has_separator = output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::LineSegment { stroke, .. } if stroke.color == separator_color)
            });
            output.drop_without_applying_deltas();
            assert!(
                has_slider && has_separator,
                "expected the {theme:?} widget palette"
            );
        }
    }

    #[test]
    fn text_cursor_blinks_with_elapsed_time_between_sparse_frames() {
        let caret_color = egui::Color32::from_rgb(240, 20, 140);
        let id = egui::Id::unique("text cursor timing");

        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            let context = egui::Context::default();
            context.set_theme(theme);
            context.style_mut_of(theme, |style| {
                let cursor = &mut style.visuals.text_cursor;
                cursor.stroke.color = caret_color;
                cursor.blink = true;
                cursor.on_duration = 0.5;
                cursor.off_duration = 0.5;
            });
            let mut text = String::from("Edit me");

            for (time, visible) in [(0.0, true), (0.6, false), (1.1, true)] {
                let output = run_egui_pass(&context, egui::RawInput::default(), time, |ctx| {
                    if time == 0.0 {
                        ctx.memory_mut(|memory| memory.request_focus(id));
                    }
                    ctx.root_ui(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut text).id(id));
                    });
                });
                let has_caret = output.shapes.iter().any(|shape| {
                    matches!(&shape.shape, egui::Shape::LineSegment { stroke, .. } if stroke.color == caret_color)
                });
                output.drop_without_applying_deltas();
                assert_eq!(has_caret, visible, "{theme:?} caret visibility at {time}s");
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn dropped_files_reach_only_the_receiving_window_once() {
        use super::*;
        use bevy::{
            input::{InputPlugin, touch::TouchInput},
            window::{CursorLeft, CursorMoved, FileDragAndDrop, Ime},
        };

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dropped.txt");
        std::fs::write(&path, b"file contents").unwrap();
        let mut app = App::new();
        app.add_plugins(InputPlugin)
            .add_message::<CursorMoved>()
            .add_message::<CursorLeft>()
            .add_message::<Ime>()
            .add_message::<TouchInput>()
            .add_message::<FileDragAndDrop>()
            .init_resource::<Clipboard>()
            .init_resource::<EguiWindowPointerStates>()
            .init_resource::<RenderStates>()
            .insert_resource(UiStates {
                callback: Some(Arc::new(|_| {})),
                ..Default::default()
            })
            .add_systems(
                Update,
                (crate::input::collect_input, crate::file_input::collect).chain(),
            );
        let other = app
            .world_mut()
            .spawn((Window::default(), PrimaryWindow))
            .id();
        let target = app.world_mut().spawn(Window::default()).id();
        let input_for = |app: &mut App, entity| {
            let mut states = app.world_mut().resource_mut::<UiStates>();
            make_raw_input(states.windows.get_mut(&entity).unwrap(), Default::default())
        };

        app.world_mut().write_message(FileDragAndDrop::HoveredFile {
            window: target,
            path_buf: path.clone(),
        });
        app.update();
        assert_eq!(
            input_for(&mut app, target).hovered_files[0].path.as_ref(),
            Some(&path)
        );
        assert!(input_for(&mut app, other).hovered_files.is_empty());

        app.world_mut().write_message(FileDragAndDrop::DroppedFile {
            window: target,
            path_buf: path.clone(),
        });
        app.update();
        let dropped = input_for(&mut app, target);
        assert!(dropped.hovered_files.is_empty());
        assert_eq!(dropped.dropped_files[0].path(), path);
        assert_eq!(dropped.dropped_files[0].bytes().unwrap(), b"file contents");
        assert!(input_for(&mut app, target).dropped_files.is_empty());
        assert!(input_for(&mut app, other).dropped_files.is_empty());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn shared_viewports_follow_root_system_theme_and_respect_explicit_override() {
        use super::*;
        use bevy::{
            input::{InputPlugin, touch::TouchInput},
            window::{CursorLeft, CursorMoved, Ime},
        };

        let context = egui::Context::default();
        context.set_embed_viewports(false);
        context.set_theme(egui::ThemePreference::System);
        let child_id = egui::ViewportId::from_hash_of("theme child");
        let observed = Arc::new(Mutex::new(HashMap::new()));
        let root_observed = observed.clone();
        let callback = Arc::new(move |ctx: &egui::Context| {
            root_observed
                .lock()
                .unwrap()
                .insert(ctx.viewport_id(), ctx.theme());
            let child_observed = root_observed.clone();
            ctx.show_viewport_deferred(child_id, egui::ViewportBuilder::default(), move |ui, _| {
                child_observed
                    .lock()
                    .unwrap()
                    .insert(ui.ctx().viewport_id(), ui.ctx().theme());
            });
        });
        let mut app = App::new();
        app.add_plugins(InputPlugin)
            .add_message::<CursorMoved>()
            .add_message::<CursorLeft>()
            .add_message::<Ime>()
            .add_message::<TouchInput>()
            .add_message::<WindowThemeChanged>()
            .init_resource::<Clipboard>()
            .init_resource::<EguiPointerState>()
            .init_resource::<EguiWindowPointerStates>()
            .init_resource::<RenderStates>()
            .init_resource::<ScreenshotRequests>()
            .insert_resource(UiStates {
                callback: Some(callback),
                shared_viewports: true,
                shared_context: Some(context.clone()),
                ..Default::default()
            })
            .add_systems(
                Update,
                (crate::input::collect_input, sync_window_themes, run_ui).chain(),
            );
        #[cfg(not(target_arch = "wasm32"))]
        app.init_resource::<crate::window_close::CloseRequests>();
        let root = app
            .world_mut()
            .spawn((
                Window {
                    window_theme: Some(WindowTheme::Light),
                    ..Default::default()
                },
                PrimaryWindow,
            ))
            .id();
        app.world_mut().spawn((
            Window {
                window_theme: Some(WindowTheme::Dark),
                ..Default::default()
            },
            EguiViewport(child_id),
        ));

        let check = |app: &mut App, expected| {
            app.update();
            for render in app.world().resource::<RenderStates>().0.values() {
                drop(render.pending_frame.lock().unwrap().take());
            }
            let observed = observed.lock().unwrap();
            assert_eq!(observed.get(&egui::ViewportId::ROOT), Some(&expected));
            assert_eq!(observed.get(&child_id), Some(&expected));
        };
        check(&mut app, egui::Theme::Light);
        app.world_mut().write_message(WindowThemeChanged {
            window: root,
            theme: WindowTheme::Dark,
        });
        for (preference, expected) in [
            (egui::ThemePreference::System, egui::Theme::Dark),
            (egui::ThemePreference::Light, egui::Theme::Light),
            (egui::ThemePreference::System, egui::Theme::Dark),
        ] {
            context.set_theme(preference);
            check(&mut app, expected);
        }
    }

    #[test]
    fn pressing_an_embedded_menu_raises_its_parent_window() {
        use egui::{Event, Id, LayerId, Modifiers, Order, PointerButton, Pos2, pos2, vec2};

        let context = egui::Context::default();
        let embedded = LayerId::new(Order::Middle, Id::unique("embedded viewport"));
        let front = LayerId::new(Order::Middle, Id::unique("root window"));
        let frame = |events| {
            let mut menu_button = Pos2::ZERO;
            let mut button_clicked = false;
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: screen_rect([600, 500], 1.0),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::Window::new("Embedded viewport")
                        .id(embedded.id)
                        .fixed_pos(pos2(20.0, 20.0))
                        .show(ui.ctx(), |ui| {
                            let (bounds, _) =
                                ui.allocate_exact_size(vec2(320.0, 240.0), egui::Sense::hover());
                            crate::show_window_in_ui(
                                ui,
                                bounds,
                                "embedded menu",
                                egui::Window::new("Menu")
                                    .fixed_pos(Pos2::ZERO)
                                    .fixed_size(vec2(160.0, 120.0)),
                                |ui| {
                                    let button = ui.button("Select");
                                    let transform =
                                        ui.ctx().layer_transform_to_global(ui.layer_id()).unwrap();
                                    menu_button = transform * button.rect.center();
                                    button_clicked = button.clicked();
                                },
                            );
                        });
                    egui::Window::new("Root window")
                        .id(front.id)
                        .fixed_pos(pos2(110.0, 80.0))
                        .show(ui.ctx(), |ui| {
                            ui.allocate_exact_size(vec2(190.0, 140.0), egui::Sense::hover());
                        });
                },
            );
            output.drop_without_applying_deltas();
            (menu_button, button_clicked)
        };

        for _ in 0..3 {
            frame(vec![]);
        }
        context.move_to_top(front);
        let (menu_button, _) = frame(vec![]);
        let overlap_outside_menu = pos2(250.0, 170.0);
        assert_eq!(context.layer_id_at(overlap_outside_menu), Some(front));

        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let covered_menu_pos = pos2(150.0, 125.0);
        assert_eq!(context.layer_id_at(covered_menu_pos), Some(front));
        frame(vec![
            Event::PointerMoved(covered_menu_pos),
            button(covered_menu_pos, true),
        ]);
        assert_eq!(context.layer_id_at(overlap_outside_menu), Some(front));
        frame(vec![button(covered_menu_pos, false)]);

        frame(vec![
            Event::PointerMoved(menu_button),
            button(menu_button, true),
        ]);
        assert_eq!(context.layer_id_at(overlap_outside_menu), Some(embedded));
        assert!(frame(vec![button(menu_button, false)]).1);
    }

    #[test]
    fn minimized_viewports_keep_egui_window_sizes() {
        let context = egui::Context::default();
        context.set_embed_viewports(false);
        let root = egui::ViewportId::ROOT;
        let deferred = egui::ViewportId::from_hash_of("deferred");
        let run_viewport = |viewport_id, size| {
            let mut input = egui::RawInput {
                viewport_id,
                screen_rect: screen_rect(size, 1.0),
                ..Default::default()
            };
            if viewport_id == deferred {
                input.viewports.insert(
                    deferred,
                    egui::ViewportInfo {
                        parent: Some(root),
                        ..Default::default()
                    },
                );
            }
            let mut menu_size = egui::Vec2::ZERO;
            let output = context.run_ui(input, |ui| {
                let title = if viewport_id == root {
                    ui.ctx().show_viewport_deferred(
                        deferred,
                        egui::ViewportBuilder::default(),
                        |_, _| {},
                    );
                    "Root menu"
                } else {
                    "Deferred menu"
                };
                let menu = egui::Window::new(title)
                    .default_size([340.0, 220.0])
                    .show(ui.ctx(), |ui| ui.label("Menu item"))
                    .expect("menu is visible");
                menu_size = menu.response.rect.size();
            });
            output.drop_without_applying_deltas();
            menu_size
        };

        let run_frame = |root_size, deferred_size| {
            let root_menu = run_viewport(root, root_size);
            let deferred_menu = run_viewport(deferred, deferred_size);
            (root_menu, deferred_menu)
        };
        let root_size = [800, 600];
        let deferred_size = [280, 240];
        run_frame(root_size, deferred_size);
        let original_sizes = run_frame(root_size, deferred_size);
        assert!(original_sizes.0.x > original_sizes.1.x);
        assert_eq!(run_frame([0, 0], deferred_size), original_sizes);
        assert_eq!(run_frame(root_size, [0, 0]), original_sizes);
        assert_eq!(run_frame([0, 600], [280, 0]), original_sizes);
        assert_eq!(run_frame(root_size, deferred_size), original_sizes);
        let resized = run_frame([200, 160], deferred_size);
        assert!(resized.0.x < original_sizes.0.x);
        assert_eq!(resized.1, original_sizes.1);
    }
}
