use bevy::{camera::visibility::RenderLayers, prelude::*, render::render_resource::TextureFormat};
use egui_bevy::{
    EguiBevyPlugin, EguiBevySet, EguiViewport, EguiWindowPointerInputs, RenderBackend,
    ViewportDisplayMode, render_plugin_with_backend, request_image_texture,
    show_viewport_deferred_with_mode, show_window_in_ui,
};
use std::sync::{Arc, Mutex};

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
fn wasm_start() {
    run_app();
}

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    run_app();
}

fn run_app() {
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
    let plugin = EguiBevyPlugin::new(move |ctx| {
        show_ui(
            ctx,
            viewport_ids,
            &ui_image_input,
            ui_image_targets.clone(),
            ui_viewport_texts.clone(),
            ui_mapped_visibility.clone(),
        )
    })
    .with_shared_viewports();

    App::new()
        .add_plugins(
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
        .add_plugins(plugin)
        .insert_resource(ImageTargetHandle(image_targets))
        .insert_resource(image_input)
        .insert_resource(MappedViewportVisibility(mapped_visibility))
        .add_systems(Startup, setup)
        .add_systems(
            Update,
            (
                ensure_native_viewport_scenes,
                control_scenes,
                sync_deferred_cameras,
            )
                .chain()
                .after(EguiBevySet::RunUi),
        )
        .add_systems(
            Update,
            sync_mapped_viewport_visibility.after(EguiBevySet::RunUi),
        )
        .run();
}

fn show_viewport_window(
    ctx: &egui::Context,
    title: &str,
    id: egui::Id,
    description: &str,
    hint: &str,
    deferred_viewport_open: &mut [bool; 3],
    image_target_open: &mut [bool; 3],
) {
    egui::Window::new(title).show(ctx, |ui| {
        show_viewport_contents(ui, id, description, hint);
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
            });
        }
    });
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
    ui.add(egui::Button::new(
        egui::RichText::new(label).color(egui::Color32::from_rgb(128, 255, 0)),
    ))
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
    input: impl Fn(SceneAction) + Send + Sync + 'static,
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
            collect_image_input(&response, &input);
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
    image_targets: Arc<Mutex<Option<Vec<Handle<Image>>>>>,
    viewport_texts: ViewportTexts,
    mapped_visibility: Arc<Mutex<SharedViewportVisibility>>,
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
    show_viewport_window(
        ctx,
        "Root Viewport",
        egui::Id::unique("primary_text_edit"),
        "Blue 3D box: left-drag to move, right-drag to orbit, and scroll to resize.",
        "Enter primary notes...",
        &mut deferred_viewport_open,
        &mut image_target_open,
    );
    {
        let mut visibility = mapped_visibility.lock().unwrap();
        visibility.deferred_open = deferred_viewport_open;
        visibility.image_target_open = image_target_open;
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
    let images = image_targets.lock().unwrap().clone();
    for (index, (deferred_title, image_title, panel_title, text, contents)) in
        panels.into_iter().enumerate()
    {
        let visibility = mapped_visibility.clone();
        let panel = move |ui: &mut egui::Ui| {
            show_viewport_panel(ui, &visibility, index, |ui| contents(ui, &text));
        };
        let image = images
            .as_ref()
            .and_then(|images| images.get(index))
            .cloned();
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
                move |action| input.0.lock().unwrap().push((viewport, action)),
            );
        }
        if deferred_viewport_open[index] {
            show_viewport_deferred_with_mode(
                ctx,
                viewport_ids[index],
                egui::ViewportBuilder::default().with_title(deferred_title),
                ViewportDisplayMode::Deferred,
                move |ui, class| {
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
                            #[cfg(not(target_arch = "wasm32"))]
                            show_native_window_controls(ui, deferred_title);
                        });
                    }
                },
            );
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn show_native_window_controls(ui: &mut egui::Ui, title: &str) {
    ui.collapsing("Window controls", |ui| {
        if ui.button("Change window title").clicked() {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Title(format!("{title} — Renamed")));
        }
        if ui.button("Set window size to 640 × 480").clicked() {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(640.0, 480.0)));
        }
        if ui.button("Focus Root Viewport").clicked() {
            ui.ctx()
                .send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
        }
    });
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
    initialized: bool,
}

#[derive(Resource, Clone)]
struct ImageTargetHandle(Arc<Mutex<Option<Vec<Handle<Image>>>>>);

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
fn sync_mapped_viewport_visibility(_visibility: Res<MappedViewportVisibility>) {
    // WASM renders this viewport in the root canvas, so there is no secondary Bevy window to toggle.
}

#[cfg(not(target_arch = "wasm32"))]
fn sync_mapped_viewport_visibility(
    visibility: Res<MappedViewportVisibility>,
    mut windows: Query<(&EguiViewport, &mut Window)>,
) {
    let visible = visibility.0.lock().unwrap().deferred_open[0];
    for (viewport, mut window) in &mut windows {
        if viewport.0 == mapped_viewport() {
            window.visible = visible;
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
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    image_target: Res<ImageTargetHandle>,
) {
    let targets: Vec<_> = (0..3)
        .map(|_| {
            images.add(Image::new_target_texture(
                320,
                240,
                TextureFormat::Rgba8Unorm,
                Some(TextureFormat::Rgba8UnormSrgb),
            ))
        })
        .collect();
    *image_target.0.lock().unwrap() = Some(targets.clone());
    for (index, (target, color)) in targets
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
        spawn_demo_content(&mut commands, &mut meshes, &mut materials, layer, color);
    }

    let orbit = OrbitCamera::default();
    commands.spawn((
        Camera3d::default(),
        orbit_transform(&orbit),
        orbit,
        SceneCamera(egui::ViewportId::ROOT),
    ));
    spawn_demo_content(
        &mut commands,
        &mut meshes,
        &mut materials,
        0,
        Color::srgb(0.2, 0.65, 0.95),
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

fn spawn_demo_content(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    layer: usize,
    color: Color,
) {
    spawn_demo_box(commands, meshes, materials, layer, color, Vec3::ZERO);
    commands.spawn((
        PointLight::default(),
        Transform::from_xyz(4.0, 6.0, 4.0),
        RenderLayers::layer(layer),
    ));
}

fn spawn_demo_box(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    layer: usize,
    color: Color,
    position: Vec3,
) {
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
        let Some(layer) = (1..=3).find(|&layer| viewport_for_layer(layer) == viewport.0) else {
            continue;
        };
        // Both cameras see the same cube and light. Only the native camera follows the window's lifetime.
        let scene = (RenderLayers::layer(layer), SceneCamera(viewport.0));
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

fn collect_image_input(response: &egui::Response, emit: impl Fn(SceneAction)) {
    if response.ctx.current_pass_index() != 0 {
        return;
    }
    let motion = response.drag_motion();
    if motion != egui::Vec2::ZERO {
        let delta = Vec2::new(motion.x, motion.y);
        if response.dragged_by(egui::PointerButton::Primary) {
            emit(SceneAction::Move(delta));
        }
        if response.dragged_by(egui::PointerButton::Secondary) {
            emit(SceneAction::Orbit(delta));
        }
    }

    if response.hovered() {
        response.ctx.input(|input| {
            for event in &input.events {
                if let egui::Event::MouseWheel { delta, .. } = event {
                    emit(SceneAction::Resize(delta.y));
                }
            }
        });
    }
}

fn control_scenes(
    image_input: Res<ImageSceneInput>,
    pointer_inputs: Res<EguiWindowPointerInputs>,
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
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<Image>>()
            .insert_resource(ImageTargetHandle(Arc::new(Mutex::new(None))))
            .init_resource::<ImageSceneInput>()
            .init_resource::<EguiWindowPointerInputs>()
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

    #[test]
    fn image_input_reaches_the_scene_only_outside_the_menu() {
        use egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
        use std::cell::RefCell;

        let context = egui::Context::default();
        let actions = RefCell::new(Vec::new());
        let mut bounds = Rect::NOTHING;
        let mut frame = |events: Vec<Event>| {
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 500.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::Window::new("Image target")
                        .fixed_pos(pos2(20.0, 20.0))
                        .show(ui.ctx(), |ui| {
                            let (rect, response) =
                                ui.allocate_exact_size(vec2(320.0, 240.0), egui::Sense::drag());
                            bounds = rect;
                            show_window_in_ui(
                                ui,
                                rect,
                                "menu",
                                egui::Window::new("Menu")
                                    .fixed_pos(Pos2::ZERO)
                                    .fixed_size(vec2(120.0, 80.0)),
                                |ui| {
                                    ui.label("Menu content");
                                },
                            );
                            collect_image_input(&response, |input| {
                                actions.borrow_mut().push(input)
                            });
                        });
                },
            );
            output.textures_delta.clear();
            (bounds, actions.take())
        };

        let mut canvas = Rect::NOTHING;
        for _ in 0..4 {
            canvas = frame(vec![]).0;
        }
        let image = canvas.max - vec2(35.0, 40.0);
        let menu = canvas.min + vec2(30.0, 50.0);
        let wheel = || Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, 2.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        };
        let button = |pos, button, pressed| Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        };

        frame(vec![Event::PointerMoved(menu)]);
        assert!(frame(vec![wheel()]).1.is_empty());
        frame(vec![button(menu, PointerButton::Primary, true)]);
        assert!(
            frame(vec![Event::PointerMoved(menu + vec2(8.0, 3.0))])
                .1
                .is_empty()
        );
        frame(vec![button(menu, PointerButton::Primary, false)]);

        frame(vec![Event::PointerMoved(image)]);
        assert!(matches!(
            frame(vec![wheel()]).1.as_slice(),
            [SceneAction::Resize(2.0)]
        ));
        for mouse_button in [PointerButton::Primary, PointerButton::Secondary] {
            frame(vec![button(image, mouse_button, true)]);
            let delta = vec2(20.0, 15.0);
            let inputs = frame(vec![
                Event::PointerMoved(image + vec2(5.0, 3.0)),
                Event::MouseMoved(delta),
            ])
            .1;
            assert!(matches!(
                (mouse_button, inputs.as_slice()),
                (PointerButton::Primary, [SceneAction::Move(delta)]) |
                (PointerButton::Secondary, [SceneAction::Orbit(delta)])
                    if *delta == Vec2::new(20.0, 15.0)
            ));
            frame(vec![
                button(image, mouse_button, false),
                Event::PointerMoved(image),
            ]);
        }
    }
}
