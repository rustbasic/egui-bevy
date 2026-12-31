use bevy::{camera::visibility::RenderLayers, prelude::*, render::render_resource::TextureFormat};
#[cfg(not(target_arch = "wasm32"))]
use egui_bevy::show_switchable_viewport;
use egui_bevy::{
    EguiBevyPlugin, EguiBevySet, EguiImagePointerInput, EguiViewport, EguiWindowKeyboardInputs,
    EguiWindowPointerInputs, EzStorage, RenderBackend, ViewportDisplayMode,
    render_plugin_with_backend, request_image_texture, show_viewport_deferred_with_mode,
    show_window_in_ui,
};
use std::sync::{Arc, Mutex};

#[path = "../../common/scene_material.rs"]
mod scene_material;
use scene_material::SceneMaterial;
#[cfg(not(target_arch = "wasm32"))]
mod update_controls;

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
fn wasm_start() {
    run_app();
}

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), &'static str> {
    use egui_bevy::UpdateMode;

    let mode = match std::env::args().nth(1).as_deref() {
        None | Some("--update-mode=inherit") => UpdateMode::Inherit,
        Some("--update-mode=continuous") => UpdateMode::Continuous,
        Some("--update-mode=reactive") => UpdateMode::Reactive,
        Some("--update-mode=low-power") => UpdateMode::LowPower,
        Some(_) => {
            return Err("Use --update-mode=inherit|continuous|reactive|low-power");
        }
    };
    run_app(mode);
    Ok(())
}

fn run_app(#[cfg(not(target_arch = "wasm32"))] mode: egui_bevy::UpdateMode) {
    let viewport_ids = [
        mapped_viewport(),
        automatic_viewport(),
        scene_controls_viewport(),
    ];
    let mapped_visibility = Arc::new(Mutex::new(SharedViewportVisibility::default()));
    let ui_mapped_visibility = mapped_visibility.clone();
    let image_targets = Arc::new(Mutex::new(None));
    let ui_image_targets = image_targets.clone();
    let image_input = ImageSceneInput::default();
    let ui_image_input = image_input.clone();

    let viewport_texts = ViewportTexts::default();
    let ui_viewport_texts = viewport_texts.clone();
    #[cfg(not(target_arch = "wasm32"))]
    let update_controls = update_controls::UpdateControls::new(mode);
    #[cfg(not(target_arch = "wasm32"))]
    let ui_update_controls = update_controls.clone();
    let plugin = EguiBevyPlugin::new(move |ctx| {
        show_ui(
            ctx,
            viewport_ids,
            &ui_image_input,
            ui_image_targets.clone(),
            ui_viewport_texts.clone(),
            ui_mapped_visibility.clone(),
            #[cfg(not(target_arch = "wasm32"))]
            &ui_update_controls,
        )
    })
    .with_shared_viewports()
    .with_persistence("egui-bevy-multi-viewport");
    #[cfg(not(target_arch = "wasm32"))]
    let plugin = plugin.with_update_mode(mode);

    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(render_plugin_with_backend(RenderBackend::Default))
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "egui-bevy multi-viewport root".into(),
                    #[cfg(target_arch = "wasm32")]
                    canvas: Some("#bevy-canvas".into()),
                    #[cfg(target_arch = "wasm32")]
                    fit_canvas_to_parent: true,
                    #[cfg(target_arch = "wasm32")]
                    prevent_default_event_handling: false,
                    ..default()
                }),
                ..default()
            }),
    )
    .add_plugins((scene_material::plugin, plugin))
    .insert_resource(ImageTargetHandle(image_targets))
    .insert_resource(image_input)
    .insert_resource(MappedViewportVisibility(mapped_visibility))
    .add_systems(Startup, setup)
    .add_systems(
        Update,
        (
            ensure_native_viewport_scenes,
            control_scenes,
            rotate_demo_boxes,
            sync_deferred_cameras,
        )
            .chain()
            .after(EguiBevySet::RunUi),
    )
    .add_systems(Update, sync_viewport_visibility.after(EguiBevySet::RunUi));
    #[cfg(not(target_arch = "wasm32"))]
    update_controls.install(&mut app);
    app.run();
}

fn show_root_viewport(
    ctx: &egui::Context,
    #[cfg(not(target_arch = "wasm32"))] viewport_ids: [egui::ViewportId; 3],
    deferred_viewport_open: &mut [bool; 3],
    image_target_open: &mut [bool; 3],
    #[cfg(not(target_arch = "wasm32"))] update_controls: &update_controls::UpdateControls,
) {
    let storage = EzStorage::from_context(ctx);
    restore_theme(ctx, storage.as_ref());
    egui::Window::new("Root Viewport").show(ctx, |ui| {
        egui::ScrollArea::both()
            .id_salt("root-viewport-controls")
            .show(ui, |ui| {
                #[cfg(not(target_arch = "wasm32"))]
                update_controls.show(ui);
                let previous_theme = ctx.options(|options| options.theme_preference);
                ui.horizontal(|ui| {
                    ui.label("Theme");
                    egui::widgets::global_theme_preference_buttons(ui);
                });
                let theme = ctx.options(|options| options.theme_preference);
                if let Some(storage) = &storage
                    && theme != previous_theme
                {
                    let value = match theme {
                        egui::ThemePreference::Dark => "dark",
                        egui::ThemePreference::Light => "light",
                        egui::ThemePreference::System => "system",
                    };
                    if let Err(error) = storage.save_async("theme", value) {
                        warn!("Could not save the theme preference: {error}");
                    }
                }
                ui.separator();
                show_viewport_contents(
                    ui,
                    egui::Id::unique("primary_text_edit"),
                    "Blue 3D box: left-drag to move, right-drag to orbit, and scroll to resize.",
                    "Enter primary notes...",
                );
                ui.label("A / D: move the box left or right.");
                ui.separator();
                for (index, name) in ["Mapped Inspector", "Automatic Preview", "Scene Controls"]
                    .into_iter()
                    .enumerate()
                {
                    ui.group(|ui| {
                        ui.label(name);
                        show_viewport_mode_control(
                            ui,
                            &mut deferred_viewport_open[index],
                            &mut image_target_open[index],
                        );
                        #[cfg(not(target_arch = "wasm32"))]
                        if deferred_viewport_open[index]
                            && ui.button("Restore Deferred Viewport").clicked()
                        {
                            restore_native_viewport(ctx, viewport_ids[index]);
                        }
                        #[cfg(not(target_arch = "wasm32"))]
                        if index == 1 && deferred_viewport_open[index] {
                            show_title_bar_settings(ui, viewport_ids[index]);
                            show_resizable_setting(
                                ui,
                                viewport_ids[index],
                                "Automatic Preview resizable",
                            );
                        }
                    });
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let viewport = transparent_viewport();
                    let id = egui::Id::from(viewport).with("open");
                    let open = ctx
                        .data(|data| data.get_temp::<bool>(id))
                        .unwrap_or_default();
                    let label = if open {
                        "Close Transparent Preview"
                    } else {
                        "Open Transparent Preview"
                    };
                    if show_green_button(ui, label).clicked() {
                        ctx.data_mut(|data| data.insert_temp(id, !open));
                    }
                    if open {
                        show_title_bar_settings(ui, viewport);
                        let decorations_id = egui::Id::from(viewport).with("decorations");
                        let mut decorations = ctx
                            .data(|data| data.get_temp::<bool>(decorations_id))
                            .unwrap_or(true);
                        if ui
                            .checkbox(&mut decorations, "Transparent Preview title bar")
                            .changed()
                        {
                            ctx.data_mut(|data| data.insert_temp(decorations_id, decorations));
                            ctx.send_viewport_cmd_to(
                                viewport,
                                egui::ViewportCommand::Decorations(decorations),
                            );
                        }
                        show_resizable_setting(ui, viewport, "Transparent Preview resizable");
                        if ui.button("Restore Transparent Preview").clicked() {
                            restore_native_viewport(ctx, viewport);
                        }
                    }
                }
            });
    });
}

fn restore_theme(ctx: &egui::Context, storage: Option<&EzStorage>) {
    let loaded = ctx.data_mut(|data| {
        std::mem::replace(
            data.get_temp_mut_or_default::<bool>(egui::Id::unique("theme-preference-loaded")),
            true,
        )
    });
    if loaded {
        return;
    }
    ctx.set_theme(egui::Theme::Dark);
    let Some(storage) = storage else { return };
    match storage.load::<String>("theme") {
        Ok(Some(preference)) => match preference.as_str() {
            "dark" => ctx.set_theme(egui::ThemePreference::Dark),
            "light" => ctx.set_theme(egui::ThemePreference::Light),
            "system" => ctx.set_theme(egui::ThemePreference::System),
            _ => warn!("Unknown saved theme preference"),
        },
        Ok(None) => {}
        Err(error) => warn!("Could not restore the theme preference: {error}"),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn title_bar_option(context: &egui::Context, viewport: egui::ViewportId, key: &str) -> bool {
    context
        .data(|data| data.get_temp(egui::Id::from(viewport).with(key)))
        .unwrap_or(true)
}

#[cfg(not(target_arch = "wasm32"))]
fn show_title_bar_settings(ui: &mut egui::Ui, viewport: egui::ViewportId) {
    for (key, label) in [
        ("show_minimize_button", "Title bar collapse/minimize button"),
        ("show_mode_switch", "Title bar mode switch"),
        ("show_close_button", "Title bar close button"),
    ] {
        let mut enabled = title_bar_option(ui.ctx(), viewport, key);
        if ui.checkbox(&mut enabled, label).changed() {
            ui.ctx()
                .data_mut(|data| data.insert_temp(egui::Id::from(viewport).with(key), enabled));
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn show_resizable_setting(ui: &mut egui::Ui, viewport: egui::ViewportId, label: &str) {
    let mut resizable = title_bar_option(ui.ctx(), viewport, "resizable");
    if ui.checkbox(&mut resizable, label).changed() {
        ui.ctx().data_mut(|data| {
            data.insert_temp(egui::Id::from(viewport).with("resizable"), resizable);
        });
        ui.ctx()
            .send_viewport_cmd_to(viewport, egui::ViewportCommand::Resizable(resizable));
    }
}

fn show_inspector_contents(ui: &mut egui::Ui, text: &Arc<Mutex<String>>) {
    show_shared_viewport_contents(
        ui,
        text,
        "Orange 3D box: left-drag to move, right-drag to orbit, and scroll to resize.",
        "Enter inspector notes...",
    );
}

fn show_green_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let color = if ui.visuals().dark_mode {
        egui::Color32::from_rgb(128, 255, 0)
    } else {
        egui::Color32::from_rgb(30, 92, 0)
    };
    ui.add(egui::Button::new(egui::RichText::new(label).color(color)))
}

fn show_deferred_viewport_button(ui: &mut egui::Ui, open: &mut bool) {
    let label = if *open {
        "Hide Deferred Viewport"
    } else {
        "Show Deferred Viewport"
    };
    if show_green_button(ui, label).clicked() {
        *open = !*open;
    }
}

fn show_viewport_mode_control(
    ui: &mut egui::Ui,
    deferred_viewport_open: &mut bool,
    image_target_open: &mut bool,
) {
    show_deferred_viewport_button(ui, deferred_viewport_open);
    let image_label = if *image_target_open {
        "Hide Image target"
    } else {
        "Show Image target"
    };
    if show_green_button(ui, image_label).clicked() {
        *image_target_open = !*image_target_open;
    }
}

fn show_hide_viewport_button(
    ui: &mut egui::Ui,
    visibility: &Arc<Mutex<SharedViewportVisibility>>,
    index: usize,
) {
    let mut visibility = visibility.lock().unwrap();
    show_deferred_viewport_button(ui, &mut visibility.deferred_open[index]);
}

fn show_image_target_viewport(
    ctx: &egui::Context,
    viewport_id: egui::ViewportId,
    title: &'static str,
    image: &Handle<Image>,
    panel_title: &'static str,
    panel: impl Fn(&mut egui::Ui) + Send + Sync + 'static,
    input: impl Fn(EguiImagePointerInput) + Send + Sync + 'static,
) {
    let image = image.clone();
    show_viewport_deferred_with_mode(
        ctx,
        viewport_id,
        egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([420.0, 340.0])
            .with_resizable(true),
        ViewportDisplayMode::Embedded,
        move |ui, _class| {
            let size = egui::vec2(320.0, 240.0);
            let available = ui.available_size();
            let scale = (available.x / size.x).min(available.y / size.y);
            let (rect, response) = ui.allocate_exact_size(size * scale, egui::Sense::drag());
            let painter = ui.painter_at(rect);

            if let Some(texture_id) = request_image_texture(ui.ctx(), &image) {
                let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                painter.image(texture_id, rect, uv, egui::Color32::WHITE);
            } else {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "Waiting for camera image...",
                    egui::TextStyle::Body.resolve(ui.style()),
                    ui.visuals().text_color(),
                );
            }

            show_window_in_ui(
                ui,
                rect.shrink(4.0),
                "image-target-panel",
                egui::Window::new(panel_title)
                    .default_pos(egui::Pos2::ZERO)
                    .default_width(228.0),
                &panel,
            );
            input(EguiImagePointerInput::from_response(&response));
        },
    );
}

fn show_preview_contents(ui: &mut egui::Ui, text: &Arc<Mutex<String>>) {
    show_shared_viewport_contents(
        ui,
        text,
        "Green 3D box: left-drag to move, right-drag to orbit, and scroll to resize.",
        "Enter preview notes...",
    );
}

fn show_ui(
    ctx: &egui::Context,
    viewport_ids: [egui::ViewportId; 3],
    image_input: &ImageSceneInput,
    image_targets: Arc<Mutex<Option<ImageTargets>>>,
    viewport_texts: ViewportTexts,
    mapped_visibility: Arc<Mutex<SharedViewportVisibility>>,
    #[cfg(not(target_arch = "wasm32"))] update_controls: &update_controls::UpdateControls,
) {
    let mut deferred_viewport_open = viewport_ids.map(|viewport_id| {
        let open_id = egui::Id::from(viewport_id).with("deferred_viewport_open");
        ctx.data_mut(|data| {
            let stored = data.get_persisted_mut_or_default::<Option<bool>>(open_id);
            *stored.get_or_insert(true)
        })
    });
    let mut image_target_open = viewport_ids.map(|viewport_id| {
        let open_id = egui::Id::from(viewport_id).with("image_target_open");
        ctx.data_mut(|data| {
            let stored = data.get_persisted_mut_or_default::<Option<bool>>(open_id);
            *stored.get_or_insert(true)
        })
    });
    {
        let mut visibility = mapped_visibility.lock().unwrap();
        if !visibility.initialized {
            visibility.deferred_open = deferred_viewport_open;
            visibility.image_target_open = image_target_open;
            visibility.initialized = true;
        } else {
            deferred_viewport_open = visibility.deferred_open;
            image_target_open = visibility.image_target_open;
        }
    }
    let image_viewport_ids = [
        egui::ViewportId::from_hash_of("mapped-image-target"),
        egui::ViewportId::from_hash_of("automatic-image-target"),
        egui::ViewportId::from_hash_of("embedded-image-target"),
    ];
    show_root_viewport(
        ctx,
        #[cfg(not(target_arch = "wasm32"))]
        viewport_ids,
        &mut deferred_viewport_open,
        &mut image_target_open,
        #[cfg(not(target_arch = "wasm32"))]
        update_controls,
    );
    let targets = image_targets.lock().unwrap().clone();
    #[cfg(not(target_arch = "wasm32"))]
    let transparent_preview_embedded = show_transparent_preview(
        ctx,
        targets
            .as_ref()
            .map(|targets| targets.transparent_preview.clone()),
    );
    let images = targets.as_ref().map(|targets| &targets.scenes);
    {
        let mut visibility = mapped_visibility.lock().unwrap();
        visibility.deferred_open = deferred_viewport_open;
        visibility.image_target_open = image_target_open;
        #[cfg(not(target_arch = "wasm32"))]
        {
            visibility.transparent_preview_embedded = transparent_preview_embedded;
        }
    }
    for ((viewport_id, viewport_open), image_open) in viewport_ids
        .into_iter()
        .zip(deferred_viewport_open)
        .zip(image_target_open)
    {
        ctx.data_mut(|data| {
            data.insert_persisted(
                egui::Id::from(viewport_id).with("deferred_viewport_open"),
                Some(viewport_open),
            );
            data.insert_persisted(
                egui::Id::from(viewport_id).with("image_target_open"),
                Some(image_open),
            );
        });
    }
    type PanelContents = fn(&mut egui::Ui, &Arc<Mutex<String>>);
    let panels = [
        (
            "Mapped Inspector (Deferred Viewport)",
            "Mapped Inspector Image target",
            "Mapped Inspector UI",
            viewport_texts.mapped,
            show_inspector_contents as PanelContents,
        ),
        (
            "Automatic Preview (Deferred Viewport)",
            "Automatic Preview Image target",
            "Automatic Preview UI",
            viewport_texts.preview,
            show_preview_contents as PanelContents,
        ),
        (
            "Scene Controls (Deferred Viewport)",
            "Scene Controls Image target",
            "Scene Controls",
            viewport_texts.scene_controls,
            show_scene_controls_contents as PanelContents,
        ),
    ];
    for (index, (deferred_title, image_title, panel_title, text, contents)) in
        panels.into_iter().enumerate()
    {
        let visibility = mapped_visibility.clone();
        let panel = move |ui: &mut egui::Ui| {
            show_viewport_panel(ui, &visibility, index, |ui| contents(ui, &text));
        };
        let image = images.and_then(|images| images.get(index)).cloned();
        if image_target_open[index]
            && let Some(image) = &image
        {
            let input = image_input.clone();
            let viewport = viewport_ids[index];
            show_image_target_viewport(
                ctx,
                image_viewport_ids[index],
                image_title,
                image,
                panel_title,
                panel.clone(),
                move |pointer| {
                    let movement = pointer.drag_motion(egui::PointerButton::Primary);
                    let orbit = pointer.drag_motion(egui::PointerButton::Secondary);
                    if movement == egui::Vec2::ZERO
                        && orbit == egui::Vec2::ZERO
                        && pointer.wheel.is_empty()
                    {
                        return;
                    }
                    let mut actions = input.0.lock().unwrap();
                    if movement != egui::Vec2::ZERO {
                        actions.push((
                            viewport,
                            SceneAction::Move(Vec2::new(movement.x, movement.y)),
                        ));
                    }
                    if orbit != egui::Vec2::ZERO {
                        actions.push((viewport, SceneAction::Orbit(Vec2::new(orbit.x, orbit.y))));
                    }
                    actions.extend(
                        pointer
                            .wheel
                            .into_iter()
                            .map(|(_, delta)| (viewport, SceneAction::Resize(delta.y))),
                    );
                },
            );
        }
        if deferred_viewport_open[index] || index == 1 {
            let viewport = viewport_ids[index];
            let builder = egui::ViewportBuilder::default().with_title(deferred_title);
            let draw = move |ui: &mut egui::Ui, class| {
                let contents = |ui: &mut egui::Ui| {
                    panel(ui);
                    if let Some(image) = &image {
                        ui.collapsing("Camera preview", |ui| {
                            if let Some(texture) = request_image_texture(ui.ctx(), image) {
                                ui.add(egui::Image::new(egui::load::SizedTexture::new(
                                    texture,
                                    egui::vec2(160.0, 120.0),
                                )));
                            } else {
                                ui.label("Waiting for camera image...");
                            }
                        });
                    }
                };
                if class == egui::ViewportClass::EmbeddedWindow {
                    contents(ui);
                } else {
                    egui::Window::new(panel_title).show(ui.ctx(), |ui| {
                        contents(ui);
                        ui.label("A / D: move the box left or right.");
                        #[cfg(not(target_arch = "wasm32"))]
                        show_native_window_controls(ui, deferred_title);
                    });
                }
            };
            #[cfg(not(target_arch = "wasm32"))]
            if index == 1 {
                let mode_id = egui::Id::from(viewport).with("display_mode");
                let mut mode = ctx
                    .data(|data| data.get_temp(mode_id))
                    .unwrap_or(ViewportDisplayMode::Deferred);
                let mut open = deferred_viewport_open[index];
                show_switchable_viewport(
                    ctx,
                    viewport,
                    builder
                        .with_title("Automatic Preview")
                        .with_resizable(title_bar_option(ctx, viewport, "resizable"))
                        .with_minimize_button(title_bar_option(
                            ctx,
                            viewport,
                            "show_minimize_button",
                        ))
                        .with_close_button(title_bar_option(ctx, viewport, "show_close_button")),
                    &mut mode,
                    &mut open,
                    title_bar_option(ctx, viewport, "show_mode_switch"),
                    draw,
                );
                ctx.data_mut(|data| data.insert_temp(mode_id, mode));
                if !open && deferred_viewport_open[index] {
                    mapped_visibility.lock().unwrap().deferred_open[index] = false;
                }
                continue;
            }
            if deferred_viewport_open[index] {
                show_viewport_deferred_with_mode(
                    ctx,
                    viewport,
                    builder,
                    ViewportDisplayMode::Deferred,
                    draw,
                );
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn show_transparent_preview(context: &egui::Context, image: Option<Handle<Image>>) -> bool {
    let viewport = transparent_viewport();
    let open_id = egui::Id::from(viewport).with("open");
    let mut open = context
        .data(|data| data.get_temp::<bool>(open_id))
        .unwrap_or_default();
    let mode_id = egui::Id::from(viewport).with("display_mode");
    let mut mode = context
        .data(|data| data.get_temp(mode_id))
        .unwrap_or(ViewportDisplayMode::Deferred);
    const TITLE: &str = "Transparent Preview";
    let decorations = context
        .data(|data| data.get_temp::<bool>(egui::Id::from(viewport).with("decorations")))
        .unwrap_or(true);
    let resizable = title_bar_option(context, viewport, "resizable");
    let previously_open = open;
    show_switchable_viewport(
        context,
        viewport,
        egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_inner_size([420.0, 340.0])
            .with_transparent(true)
            .with_decorations(decorations)
            .with_minimize_button(title_bar_option(context, viewport, "show_minimize_button"))
            .with_close_button(title_bar_option(context, viewport, "show_close_button"))
            .with_resizable(resizable)
            .with_always_on_top(),
        &mut mode,
        &mut open,
        title_bar_option(context, viewport, "show_mode_switch"),
        move |ui, class| {
            if class == egui::ViewportClass::EmbeddedWindow {
                if let Some(texture) = image
                    .as_ref()
                    .and_then(|image| request_image_texture(ui.ctx(), image))
                {
                    ui.add(egui::Image::new(egui::load::SizedTexture::new(
                        texture,
                        egui::vec2(280.0, 210.0),
                    )));
                }
                return;
            }
            egui::Window::new("Preview controls").show(ui.ctx(), |ui| {
                if ui.button("Close preview").clicked() {
                    ui.ctx().data_mut(|data| data.insert_temp(open_id, false));
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
                show_native_window_controls(ui, TITLE);
            });
        },
    );
    context.data_mut(|data| {
        data.insert_temp(mode_id, mode);
        if open != previously_open {
            data.insert_temp(open_id, open);
        }
    });
    open && mode == ViewportDisplayMode::Embedded
}

#[cfg(not(target_arch = "wasm32"))]
fn show_native_window_controls(ui: &mut egui::Ui, title: &str) {
    ui.collapsing("Window controls", |ui| {
        use egui::ViewportCommand;

        if ui.button("Change window title").clicked() {
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::Title(format!("{title} — Renamed")));
        }
        if ui.button("Set window size to 640 × 480").clicked() {
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::InnerSize(egui::vec2(640.0, 480.0)));
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Minimize").clicked() {
                ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
            }
            if ui.button("Maximize").clicked() {
                ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(true));
            }
            if ui.button("Restore").clicked() {
                restore_native_viewport(ui.ctx(), ui.ctx().viewport_id());
            }
        });

        let position_id = ui.make_persistent_id("window-position");
        let mut position = ui
            .ctx()
            .data(|data| data.get_temp::<[i32; 2]>(position_id))
            .unwrap_or([100, 100]);
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::DragValue::new(&mut position[0]).prefix("X "));
            ui.add(egui::DragValue::new(&mut position[1]).prefix("Y "));
            if ui.button("Move window").clicked() {
                ui.ctx()
                    .send_viewport_cmd(ViewportCommand::OuterPosition(egui::pos2(
                        position[0] as f32,
                        position[1] as f32,
                    )));
            }
        });
        ui.ctx()
            .data_mut(|data| data.insert_temp(position_id, position));

        if ui.button("Focus Root Viewport").clicked() {
            ui.ctx()
                .send_viewport_cmd_to(egui::ViewportId::ROOT, ViewportCommand::Focus);
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn restore_native_viewport(context: &egui::Context, viewport: egui::ViewportId) {
    context.send_viewport_cmd_to(viewport, egui::ViewportCommand::Minimized(false));
    context.send_viewport_cmd_to(viewport, egui::ViewportCommand::Maximized(false));
}

fn show_viewport_contents(ui: &mut egui::Ui, id: egui::Id, description: &str, hint: &str) {
    let mut text = ui
        .ctx()
        .data_mut(|data| data.get_persisted_mut_or_default::<String>(id).clone());
    ui.label(description);
    ui.add(egui::TextEdit::singleline(&mut text).hint_text(hint));
    ui.ctx().data_mut(|data| data.insert_persisted(id, text));
}

fn show_shared_viewport_contents(
    ui: &mut egui::Ui,
    shared_text: &Arc<Mutex<String>>,
    description: &str,
    hint: &str,
) {
    let mut text = shared_text.lock().unwrap().clone();
    ui.label(description);
    ui.add(egui::TextEdit::singleline(&mut text).hint_text(hint));
    *shared_text.lock().unwrap() = text;
}

#[derive(Resource, Clone)]
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
struct MappedViewportVisibility(Arc<Mutex<SharedViewportVisibility>>);

#[derive(Default)]
struct SharedViewportVisibility {
    deferred_open: [bool; 3],
    image_target_open: [bool; 3],
    #[cfg(not(target_arch = "wasm32"))]
    transparent_preview_embedded: bool,
    initialized: bool,
}

#[derive(Resource, Clone)]
struct ImageTargetHandle(Arc<Mutex<Option<ImageTargets>>>);

#[derive(Clone)]
struct ImageTargets {
    scenes: [Handle<Image>; 3],
    #[cfg(not(target_arch = "wasm32"))]
    transparent_preview: Handle<Image>,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Component)]
struct TransparentPreviewCamera;

#[derive(Clone, Default)]
struct ViewportTexts {
    mapped: Arc<Mutex<String>>,
    preview: Arc<Mutex<String>>,
    scene_controls: Arc<Mutex<String>>,
}

#[derive(Resource, Clone, Default)]
struct ImageSceneInput(Arc<Mutex<Vec<(egui::ViewportId, SceneAction)>>>);

enum SceneAction {
    Move(Vec2),
    Orbit(Vec2),
    Resize(f32),
}

#[derive(Component)]
struct SceneCamera(egui::ViewportId);

#[cfg(target_arch = "wasm32")]
fn sync_viewport_visibility(_visibility: Res<MappedViewportVisibility>) {
    // WASM renders this viewport in the root canvas, so there is no secondary Bevy window to toggle.
}

#[cfg(not(target_arch = "wasm32"))]
fn sync_viewport_visibility(
    visibility: Res<MappedViewportVisibility>,
    mut windows: Query<(&EguiViewport, &mut Window)>,
    mut preview_cameras: Query<&mut Camera, With<TransparentPreviewCamera>>,
) {
    let visibility = visibility.0.lock().unwrap();
    for (viewport, mut window) in &mut windows {
        if viewport.0 == mapped_viewport() {
            window.visible = visibility.deferred_open[0];
        }
    }
    for mut camera in &mut preview_cameras {
        if camera.is_active != visibility.transparent_preview_embedded {
            camera.is_active = visibility.transparent_preview_embedded;
        }
    }
}

fn show_viewport_panel(
    ui: &mut egui::Ui,
    visibility: &Arc<Mutex<SharedViewportVisibility>>,
    index: usize,
    contents: impl FnOnce(&mut egui::Ui),
) {
    show_hide_viewport_button(ui, visibility, index);
    contents(ui);
}

fn show_scene_controls_contents(ui: &mut egui::Ui, text: &Arc<Mutex<String>>) {
    show_shared_viewport_contents(
        ui,
        text,
        "Purple 3D box: left-drag to move, right-drag to orbit, and scroll to resize.",
        "Enter notes...",
    );
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    mut images: ResMut<Assets<Image>>,
    image_target: Res<ImageTargetHandle>,
) {
    let mut create_target = || {
        images.add(Image::new_target_texture(
            320,
            240,
            TextureFormat::Rgba8Unorm,
            Some(TextureFormat::Rgba8UnormSrgb),
        ))
    };
    let targets = ImageTargets {
        scenes: std::array::from_fn(|_| create_target()),
        #[cfg(not(target_arch = "wasm32"))]
        transparent_preview: create_target(),
    };
    for (index, (target, color)) in targets
        .scenes
        .iter()
        .zip([
            Color::srgb(0.95, 0.45, 0.2),
            Color::srgb(0.3, 0.8, 0.4),
            Color::srgb(0.65, 0.4, 0.9),
        ])
        .enumerate()
    {
        let layer = index + 1;
        let viewport = viewport_for_layer(layer);
        let orbit = OrbitCamera::default();

        commands.spawn((
            Camera3d::default(),
            orbit_transform(&orbit),
            orbit,
            RenderLayers::layer(layer),
            bevy::camera::RenderTarget::Image(target.clone().into()),
            SceneCamera(viewport),
        ));
        spawn_demo_box(
            &mut commands,
            &mut meshes,
            &mut materials,
            layer,
            color,
            Vec3::ZERO,
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let orbit = OrbitCamera::default();
        // Match the transparent Deferred window's alpha while using the same green cube.
        commands.spawn((
            Camera3d::default(),
            Camera {
                clear_color: bevy::camera::ClearColorConfig::Custom(Color::NONE),
                is_active: false,
                ..default()
            },
            orbit_transform(&orbit),
            orbit,
            RenderLayers::layer(2),
            bevy::camera::RenderTarget::Image(targets.transparent_preview.clone().into()),
            SceneCamera(automatic_viewport()),
            TransparentPreviewCamera,
        ));
    }
    *image_target.0.lock().unwrap() = Some(targets);

    let orbit = OrbitCamera::default();
    commands.spawn((
        Camera3d::default(),
        orbit_transform(&orbit),
        orbit,
        SceneCamera(egui::ViewportId::ROOT),
    ));
    spawn_demo_box(
        &mut commands,
        &mut meshes,
        &mut materials,
        0,
        Color::srgb(0.2, 0.65, 0.95),
        Vec3::ZERO,
    );
    #[cfg(target_arch = "wasm32")]
    for (x, color) in [
        (-3.2, Color::srgb(0.95, 0.4, 0.15)),
        (-1.6, Color::srgb(0.3, 0.8, 0.4)),
        (1.6, Color::srgb(0.65, 0.4, 0.9)),
    ] {
        spawn_demo_box(
            &mut commands,
            &mut meshes,
            &mut materials,
            0,
            color,
            Vec3::new(x, 0.0, 0.0),
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    commands.spawn((
        Window {
            title: "Mapped Inspector (Deferred Viewport)".into(),
            ..default()
        },
        EguiViewport(mapped_viewport()),
    ));
}

fn mapped_viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("mapped-inspector")
}

fn automatic_viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("automatic-preview")
}

#[cfg(not(target_arch = "wasm32"))]
fn transparent_viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("transparent-preview")
}

fn scene_controls_viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("embedded-window-demo")
}

fn viewport_for_layer(layer: usize) -> egui::ViewportId {
    match layer {
        1 => mapped_viewport(),
        2 => automatic_viewport(),
        3 => scene_controls_viewport(),
        _ => egui::ViewportId::ROOT,
    }
}

#[derive(Component)]
struct DemoBox(egui::ViewportId);

#[cfg(not(target_arch = "wasm32"))]
#[derive(Component)]
#[relationship(relationship_target = WindowScene)]
struct SceneWindow(Entity);

#[cfg(not(target_arch = "wasm32"))]
#[derive(Component)]
#[relationship_target(relationship = SceneWindow, linked_spawn)]
struct WindowScene(Vec<Entity>);

#[cfg(not(target_arch = "wasm32"))]
#[derive(Component)]
struct DemoViewportReady;

#[derive(Component)]
struct OrbitCamera {
    yaw: f32,
    pitch: f32,
    radius: f32,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            yaw: 0.55,
            pitch: 0.4,
            radius: 6.5,
        }
    }
}

fn spawn_demo_box(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<SceneMaterial>,
    layer: usize,
    color: Color,
    position: Vec3,
) {
    // Use lightweight shading for the cubes shown in both viewport modes.
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(1.5, 1.5, 1.5))),
        MeshMaterial3d(materials.add(color)),
        Transform::from_translation(position),
        RenderLayers::layer(layer),
        DemoBox(viewport_for_layer(layer)),
    ));
}

fn orbit_transform(orbit: &OrbitCamera) -> Transform {
    let horizontal = orbit.radius * orbit.pitch.cos();
    let position = Vec3::new(
        horizontal * orbit.yaw.sin(),
        orbit.radius * orbit.pitch.sin(),
        horizontal * orbit.yaw.cos(),
    );
    Transform::from_translation(position).looking_at(Vec3::ZERO, Vec3::Y)
}

#[cfg(not(target_arch = "wasm32"))]
fn ensure_native_viewport_scenes(
    mut commands: Commands,
    windows: Query<(Entity, &EguiViewport), (With<Window>, Without<DemoViewportReady>)>,
    cameras: Query<(Entity, &EguiViewport), With<Camera>>,
) {
    for (window, viewport) in &windows {
        let scene_id = if viewport.0 == transparent_viewport() {
            automatic_viewport()
        } else {
            viewport.0
        };
        let Some(layer) = (1..=3).find(|&layer| viewport_for_layer(layer) == scene_id) else {
            continue;
        };
        // Both cameras see the same cube. The native camera follows the window's lifetime.
        let scene = (RenderLayers::layer(layer), SceneCamera(scene_id));
        if viewport.0 == mapped_viewport() {
            commands.spawn((
                Camera3d::default(),
                bevy::camera::RenderTarget::Window(bevy::window::WindowRef::Entity(window)),
                SceneWindow(window),
                scene,
            ));
        } else {
            let Some((camera, _)) = cameras.iter().find(|(_, id)| id.0 == viewport.0) else {
                continue;
            };
            commands.entity(camera).insert(scene);
        }
        commands.entity(window).insert(DemoViewportReady);
    }
}

#[cfg(target_arch = "wasm32")]
fn ensure_native_viewport_scenes() {}

fn control_scenes(
    image_input: Res<ImageSceneInput>,
    pointer_inputs: Res<EguiWindowPointerInputs>,
    keyboard_inputs: Res<EguiWindowKeyboardInputs>,
    windows: Query<
        (
            Entity,
            Option<&EguiViewport>,
            Has<bevy::window::PrimaryWindow>,
        ),
        With<Window>,
    >,
    mut boxes: Query<(&DemoBox, &mut Transform), Without<OrbitCamera>>,
    mut cameras: Query<(&SceneCamera, &mut OrbitCamera, &mut Transform)>,
) {
    let mut actions = std::mem::take(&mut *image_input.0.lock().unwrap());
    for (window, viewport, primary) in &windows {
        let viewport = if primary {
            egui::ViewportId::ROOT
        } else if let Some(viewport) = viewport {
            viewport.0
        } else {
            continue;
        };
        #[cfg(not(target_arch = "wasm32"))]
        let viewport = if viewport == transparent_viewport() {
            automatic_viewport()
        } else {
            viewport
        };
        if let Some(keys) = keyboard_inputs.get(window) {
            for (key, step) in [(KeyCode::KeyA, -25.0), (KeyCode::KeyD, 25.0)] {
                if keys.just_pressed(key) {
                    actions.push((viewport, SceneAction::Move(Vec2::new(step, 0.0))));
                }
            }
        }
        let Some(input) = pointer_inputs.get(window) else {
            continue;
        };
        if input.motion != Vec2::ZERO {
            if input.buttons.pressed(MouseButton::Left) {
                actions.push((viewport, SceneAction::Move(input.motion)));
            }
            if input.buttons.pressed(MouseButton::Right) {
                actions.push((viewport, SceneAction::Orbit(input.motion)));
            }
        }
        actions.extend(
            input
                .wheel
                .iter()
                .map(|event| (viewport, SceneAction::Resize(event.y))),
        );
    }

    for (viewport, action) in actions {
        match action {
            SceneAction::Move(delta) => {
                for (cube, mut transform) in &mut boxes {
                    if cube.0 == viewport {
                        transform.translation += Vec3::new(delta.x, -delta.y, 0.0) * 0.01;
                    }
                }
            }
            SceneAction::Orbit(delta) => {
                for (camera, mut orbit, mut transform) in &mut cameras {
                    if camera.0 == viewport {
                        orbit.yaw -= delta.x * 0.01;
                        orbit.pitch = (orbit.pitch + delta.y * 0.01).clamp(-1.4, 1.4);
                        *transform = orbit_transform(&orbit);
                    }
                }
            }
            SceneAction::Resize(delta) => {
                let factor = (delta * 0.1).exp();
                for (cube, mut transform) in &mut boxes {
                    if cube.0 == viewport {
                        transform.scale =
                            (transform.scale * factor).clamp(Vec3::splat(0.3), Vec3::splat(3.0));
                    }
                }
            }
        }
    }
}

fn rotate_demo_boxes(time: Res<Time<Real>>, mut boxes: Query<&mut Transform, With<DemoBox>>) {
    let turns = (time.elapsed_secs_f64() % 6.0 / 6.0) as f32;
    let rotation =
        Quat::from_rotation_y(turns * std::f32::consts::TAU) * Quat::from_rotation_x(0.25);
    for mut transform in &mut boxes {
        transform.rotation = rotation;
    }
}

fn sync_deferred_cameras(
    scene_cameras: Query<(&SceneCamera, &Transform), With<OrbitCamera>>,
    mut deferred_cameras: Query<(&SceneCamera, &mut Transform), Without<OrbitCamera>>,
) {
    for (camera, mut transform) in &mut deferred_cameras {
        if let Some((_, scene_transform)) =
            scene_cameras.iter().find(|(scene, _)| scene.0 == camera.0)
        {
            *transform = *scene_transform;
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn reopening_a_deferred_viewport_reuses_the_image_scene() {
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<SceneMaterial>>()
            .init_resource::<Assets<Image>>()
            .insert_resource(ImageTargetHandle(Arc::new(Mutex::new(None))))
            .init_resource::<ImageSceneInput>()
            .init_resource::<EguiWindowPointerInputs>()
            .init_resource::<EguiWindowKeyboardInputs>()
            .add_systems(Startup, setup)
            .add_systems(
                Update,
                (
                    ensure_native_viewport_scenes,
                    control_scenes,
                    sync_deferred_cameras,
                )
                    .chain(),
            );
        app.update();

        for viewport in [automatic_viewport(), scene_controls_viewport()] {
            app.world()
                .resource::<ImageSceneInput>()
                .0
                .lock()
                .unwrap()
                .extend([
                    (viewport, SceneAction::Move(Vec2::new(25.0, 0.0))),
                    (viewport, SceneAction::Orbit(Vec2::new(45.0, 10.0))),
                    (viewport, SceneAction::Resize(2.0)),
                ]);
            app.update();

            for _ in 0..2 {
                let world = app.world_mut();
                let window = world
                    .spawn((Window::default(), EguiViewport(viewport)))
                    .id();
                let camera = world
                    .spawn((Camera3d::default(), EguiViewport(viewport)))
                    .id();
                app.update();

                let world = app.world_mut();
                let mut boxes = world.query::<(&DemoBox, &Transform)>();
                let cubes: Vec<_> = boxes
                    .iter(world)
                    .filter_map(|(cube, transform)| (cube.0 == viewport).then_some(transform))
                    .collect();
                assert_eq!(cubes.len(), 1);
                assert_eq!(cubes[0].translation, Vec3::new(0.25, 0.0, 0.0));
                assert_eq!(cubes[0].scale, Vec3::splat(0.2_f32.exp()));

                let mut scene = world.query::<(&SceneCamera, &OrbitCamera, &Transform)>();
                let (_, orbit, transform) = scene
                    .iter(world)
                    .find(|(camera, _, _)| camera.0 == viewport)
                    .unwrap();
                assert_ne!(orbit.yaw, OrbitCamera::default().yaw);
                assert_eq!(world.get::<Transform>(camera), Some(transform));

                world.despawn(camera);
                world.despawn(window);
            }
        }
    }
}
