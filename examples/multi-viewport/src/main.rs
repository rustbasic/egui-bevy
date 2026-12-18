use bevy::{
    camera::visibility::RenderLayers,
    input::mouse::{AccumulatedMouseMotion, MouseWheel},
    prelude::*,
};
#[cfg(not(target_arch = "wasm32"))]
use egui_bevy::EguiViewport;
use egui_bevy::{EguiBevyPlugin, EguiBevySet, RenderBackend, render_plugin_with_backend};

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
    let mapped = mapped_viewport();
    let automatic = automatic_viewport();
    let embedded = embedded_viewport();
    let plugin = EguiBevyPlugin::new(move |ctx| show_ui(ctx, mapped, automatic, embedded))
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
        .add_systems(Startup, setup)
        // Run gameplay input after egui-bevy applies pointer, scroll, and touch blocking.
        .add_systems(
            Update,
            (drag_boxes, orbit_cameras, resize_boxes).after(EguiBevySet::RunUi),
        )
        .add_systems(
            Update,
            ensure_native_viewport_scenes.after(EguiBevySet::RunUi),
        )
        .run();
}

fn show_viewport_window(
    ctx: &egui::Context,
    title: &str,
    id: egui::Id,
    description: &str,
    hint: &str,
) {
    egui::Window::new(title).show(ctx, |ui| {
        show_viewport_contents(ui, id, description, hint);
    });
}

fn show_inspector_contents(ui: &mut egui::Ui, id: egui::Id) {
    ui.label("Mapped deferred viewport contents.");
    show_viewport_contents(
        ui,
        id,
        "Orange 3D box: left-drag to move, right-drag to orbit, and scroll to resize.",
        "Enter inspector notes...",
    );
}

fn show_preview_contents(ui: &mut egui::Ui, id: egui::Id) {
    ui.label("Automatically generated deferred viewport contents.");
    show_viewport_contents(
        ui,
        id,
        "Green 3D box: left-drag to move, right-drag to orbit, and scroll to resize.",
        "Enter preview notes...",
    );
}

fn show_ui(
    ctx: &egui::Context,
    mapped: egui::ViewportId,
    automatic: egui::ViewportId,
    embedded: egui::ViewportId,
) {
    show_viewport_window(
        ctx,
        "Primary viewport",
        egui::Id::unique("primary_text_edit"),
        "Blue 3D box: left-drag to move, right-drag to orbit, and scroll to resize.",
        "Enter primary notes...",
    );

    ctx.show_viewport_deferred(
        mapped,
        egui::ViewportBuilder::default().with_title("Mapped Inspector viewport"),
        |ui, class| {
            let id = egui::Id::unique("mapped_inspector_text_edit");
            if class == egui::ViewportClass::EmbeddedWindow {
                show_inspector_contents(ui, id);
            } else {
                egui::Window::new("Mapped Inspector UI").show(ui.ctx(), |ui| {
                    show_inspector_contents(ui, id);
                });
            }
        },
    );

    ctx.show_viewport_deferred(
        automatic,
        egui::ViewportBuilder::default().with_title("Automatic Preview viewport"),
        |ui, class| {
            let id = egui::Id::unique("automatic_preview_text_edit");
            if class == egui::ViewportClass::EmbeddedWindow {
                show_preview_contents(ui, id);
            } else {
                egui::Window::new("Automatic Preview UI").show(ui.ctx(), |ui| {
                    show_preview_contents(ui, id);
                });
            }
        },
    );

    ctx.show_viewport_deferred(
        embedded,
        egui::ViewportBuilder::default().with_title("Window from_viewport() demo"),
        move |ui, class| {
            if class == egui::ViewportClass::EmbeddedWindow {
                // The fallback already wraps this viewport in a Window, so the demo needs a distinct ID for its nested Window.
                let inner_viewport = egui::ViewportId::from_hash_of("embedded-window-demo-inner");
                let open_id = egui::Id::from(inner_viewport).with("window_open");
                let contents_id = egui::Id::from(inner_viewport).with("window_contents");
                let mut open = ui.ctx().data_mut(|data| {
                    (*data.get_persisted_mut_or_default::<Option<bool>>(open_id)).unwrap_or(true)
                });
                egui::Window::from_viewport(
                    inner_viewport,
                    egui::ViewportBuilder::default().with_title("Window from_viewport()"),
                )
                .open(&mut open)
                .show(ui.ctx(), |ui| {
                    ui.label("This egui Window follows the embedded viewport.");
                    show_viewport_contents(
                        ui,
                        contents_id,
                        "Purple 3D box: scroll to resize it (WASM shares the canvas scene).",
                        "Enter notes...",
                    );
                });
                if !open && ui.button("Reopen window").clicked() {
                    open = true;
                }
                ui.ctx()
                    .data_mut(|data| data.insert_persisted(open_id, Some(open)));
            } else {
                let contents_id = egui::Id::from(embedded).with("window_contents");
                egui::Window::new("Window from_viewport() demo").show(ui.ctx(), |ui| {
                    ui.label("The from_viewport() demo uses this native viewport path.");

                    show_viewport_contents(
                        ui,
                        contents_id,
                        "Purple 3D box: scroll to resize it.",
                        "Enter notes...",
                    );
                });
            }
        },
    );
}

fn show_viewport_contents(ui: &mut egui::Ui, id: egui::Id, description: &str, hint: &str) {
    let mut text = ui
        .ctx()
        .data_mut(|data| data.get_persisted_mut_or_default::<String>(id).clone());
    ui.label(description);
    ui.add(egui::TextEdit::singleline(&mut text).hint_text(hint));
    ui.ctx().data_mut(|data| data.insert_persisted(id, text));
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    spawn_demo_scene(
        &mut commands,
        &mut meshes,
        &mut materials,
        None,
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
            None,
            0,
            color,
            Vec3::new(x, 0.0, 0.0),
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    commands.spawn((
        Window {
            title: "Mapped Inspector Bevy window".into(),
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

fn embedded_viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("embedded-window-demo")
}

#[derive(Component)]
struct DemoBox {
    window: Option<Entity>,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Component)]
struct DemoViewportReady;

#[derive(Component)]
struct OrbitCamera {
    window: Option<Entity>,
    yaw: f32,
    pitch: f32,
    radius: f32,
}

fn spawn_demo_scene(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    window: Option<Entity>,
    layer: usize,
    color: Color,
) {
    let orbit = OrbitCamera {
        window,
        yaw: 0.55,
        pitch: 0.4,
        radius: 6.5,
    };
    let camera = (
        Camera3d::default(),
        orbit_transform(&orbit),
        RenderLayers::layer(layer),
        orbit,
    );
    if let Some(window_entity) = window {
        commands.spawn((
            camera,
            bevy::camera::RenderTarget::Window(bevy::window::WindowRef::Entity(window_entity)),
        ));
    } else {
        commands.spawn(camera);
    }

    spawn_demo_content(commands, meshes, materials, window, layer, color);
}
fn spawn_demo_content(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    window: Option<Entity>,
    layer: usize,
    color: Color,
) {
    spawn_demo_box(
        commands,
        meshes,
        materials,
        window,
        layer,
        color,
        Vec3::ZERO,
    );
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
    window: Option<Entity>,
    layer: usize,
    color: Color,
    position: Vec3,
) {
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(1.5, 1.5, 1.5))),
        MeshMaterial3d(materials.add(color)),
        Transform::from_translation(position),
        RenderLayers::layer(layer),
        DemoBox { window },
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
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    for (window, viewport) in &windows {
        if viewport.0 == mapped_viewport() {
            commands.entity(window).insert(DemoViewportReady);
            spawn_demo_scene(
                &mut commands,
                &mut meshes,
                &mut materials,
                Some(window),
                1,
                Color::srgb(0.95, 0.4, 0.15),
            );
            continue;
        }

        let (layer, color) = if viewport.0 == automatic_viewport() {
            (2, Color::srgb(0.3, 0.8, 0.4))
        } else if viewport.0 == embedded_viewport() {
            (3, Color::srgb(0.65, 0.4, 0.9))
        } else {
            commands.entity(window).insert(DemoViewportReady);
            continue;
        };
        let Some((camera, _)) = cameras.iter().find(|(_, id)| id.0 == viewport.0) else {
            continue;
        };

        let orbit = OrbitCamera {
            window: Some(window),
            yaw: 0.55,
            pitch: 0.4,
            radius: 6.5,
        };
        commands.entity(window).insert(DemoViewportReady);
        // Reuse the generated viewport camera so the window has only one egui render pass.
        commands
            .entity(camera)
            .remove::<bevy::camera::Camera2d>()
            .remove::<RenderLayers>()
            .insert((
                Camera3d::default(),
                bevy::render::camera::CameraRenderGraph::new(bevy::core_pipeline::Core3d),
                bevy::camera::Projection::Perspective(Default::default()),
                orbit_transform(&orbit),
                orbit,
                RenderLayers::layer(layer),
            ));
        spawn_demo_content(
            &mut commands,
            &mut meshes,
            &mut materials,
            Some(window),
            layer,
            color,
        );
    }
}

#[cfg(target_arch = "wasm32")]
fn ensure_native_viewport_scenes() {}

fn resize_boxes(
    mut wheel: MessageReader<MouseWheel>,
    primary: Query<Entity, With<bevy::window::PrimaryWindow>>,
    mut boxes: Query<(&DemoBox, &mut Transform)>,
) {
    for event in wheel.read() {
        let is_primary = primary.iter().any(|window| window == event.window);
        for (demo_box, mut transform) in &mut boxes {
            if demo_box.window == Some(event.window) || (demo_box.window.is_none() && is_primary) {
                let factor = (event.y * 0.1).exp();
                transform.scale =
                    (transform.scale * factor).clamp(Vec3::splat(0.3), Vec3::splat(3.0));
            }
        }
    }
}

fn drag_boxes(
    buttons: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    windows: Query<(Entity, &Window, Option<&bevy::window::PrimaryWindow>)>,
    mut boxes: Query<(&DemoBox, &mut Transform)>,
) {
    if !buttons.pressed(MouseButton::Left) || motion.delta == Vec2::ZERO {
        return;
    }
    let Some((window, _, primary)) = windows
        .iter()
        .find(|(_, window, _)| window.focused && window.cursor_position().is_some())
    else {
        return;
    };
    for (demo_box, mut transform) in &mut boxes {
        if demo_box.window == Some(window) || (demo_box.window.is_none() && primary.is_some()) {
            transform.translation.x += motion.delta.x * 0.01;
            transform.translation.y -= motion.delta.y * 0.01;
        }
    }
}

fn orbit_cameras(
    buttons: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    windows: Query<(Entity, &Window, Option<&bevy::window::PrimaryWindow>)>,
    mut cameras: Query<(&mut OrbitCamera, &mut Transform)>,
) {
    if !buttons.pressed(MouseButton::Right) || motion.delta == Vec2::ZERO {
        return;
    }
    let Some((window, _, primary)) = windows
        .iter()
        .find(|(_, window, _)| window.focused && window.cursor_position().is_some())
    else {
        return;
    };
    for (mut orbit, mut transform) in &mut cameras {
        if orbit.window == Some(window) || (orbit.window.is_none() && primary.is_some()) {
            orbit.yaw -= motion.delta.x * 0.01;
            orbit.pitch = (orbit.pitch + motion.delta.y * 0.01).clamp(-1.4, 1.4);
            *transform = orbit_transform(&orbit);
        }
    }
}
