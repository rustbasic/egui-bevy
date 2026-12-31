use bevy::{camera::Viewport, prelude::*, window::PrimaryWindow};
use egui_bevy::EguiBevyPlugin;
use std::sync::{Arc, Mutex};

#[path = "../../common/scene_material.rs"]
mod scene_material;
use scene_material::SceneMaterial;

#[derive(Clone, Copy)]
struct CameraControls {
    yaw: f32,
    pitch: f32,
    distance: f32,
}

struct SplitScreenControls {
    left: CameraControls,
    right: CameraControls,
    rotate_scene: bool,
    rotation_speed: f32,
}

#[derive(Resource, Clone)]
struct SharedControls(Arc<Mutex<SplitScreenControls>>);

#[derive(Component)]
struct SplitCamera {
    right_half: bool,
}

#[derive(Component)]
struct RotatingObject(f32);

fn main() {
    let controls = Arc::new(Mutex::new(SplitScreenControls {
        left: CameraControls {
            yaw: 0.45,
            pitch: 0.35,
            distance: 13.0,
        },
        right: CameraControls {
            yaw: 1.35,
            pitch: 0.8,
            distance: 16.0,
        },
        rotate_scene: true,
        rotation_speed: 0.7,
    }));

    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "egui-bevy split-screen 3D comparison".into(),
                resolution: (1200, 700).into(),
                ..default()
            }),
            ..default()
        }))
        .add_plugins(scene_material::plugin)
        .insert_resource(SharedControls(controls.clone()))
        .add_plugins(EguiBevyPlugin::new(move |context| {
            context.set_theme(egui::Theme::Dark);
            show_ui(context, &controls)
        }))
        .add_systems(Startup, setup)
        .add_systems(Update, (animate_scene, update_cameras).chain())
        .run();
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SceneMaterial>>,
) {
    commands.spawn((Camera3d::default(), SplitCamera { right_half: false }));
    commands.spawn((Camera3d::default(), SplitCamera { right_half: true }));

    // Both views use the diffuse material with point-light shadows enabled.
    let cube = meshes.add(Cuboid::new(1.6, 1.6, 1.6));
    let colors = [
        Color::srgb(0.15, 0.55, 0.95),
        Color::srgb(0.95, 0.28, 0.16),
        Color::srgb(0.25, 0.8, 0.45),
        Color::srgb(0.95, 0.72, 0.2),
    ];
    for (index, (position, color)) in [
        (Vec3::new(-2.0, 0.0, 0.0), colors[0]),
        (Vec3::new(0.0, 0.0, 0.0), colors[1]),
        (Vec3::new(2.0, 0.0, 0.0), colors[2]),
        (Vec3::new(0.0, 2.0, 0.0), colors[3]),
    ]
    .into_iter()
    .enumerate()
    {
        commands.spawn((
            Mesh3d(cube.clone()),
            MeshMaterial3d(materials.add(SceneMaterial::new(color, true))),
            Transform::from_translation(position),
            RotatingObject(0.35 + index as f32 * 0.12),
        ));
    }

    commands.spawn((
        PointLight {
            intensity: 1_500_000.0,
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_xyz(4.0, 8.0, 6.0),
    ));
}

fn animate_scene(
    time: Res<Time>,
    controls: Res<SharedControls>,
    mut objects: Query<(&mut Transform, &RotatingObject)>,
) {
    let Ok(controls) = controls.0.lock() else {
        return;
    };
    if !controls.rotate_scene {
        return;
    }
    for (mut transform, object) in &mut objects {
        transform.rotate_y(time.delta_secs() * controls.rotation_speed * object.0);
        transform.rotate_x(time.delta_secs() * controls.rotation_speed * 0.25);
    }
}

fn update_cameras(
    windows: Query<&Window, With<PrimaryWindow>>,
    controls: Res<SharedControls>,
    mut cameras: Query<(&SplitCamera, &mut Camera, &mut Transform)>,
) {
    let Ok(window) = windows.single() else {
        return;
    };
    let size = window.physical_size();
    if size.x == 0 || size.y == 0 {
        return;
    }
    let Ok(controls) = controls.0.lock() else {
        return;
    };

    let left_width = size.x / 2;
    for (split, mut camera, mut transform) in &mut cameras {
        let (x, width, orbit) = if split.right_half {
            (left_width, size.x - left_width, controls.right)
        } else {
            (0, left_width, controls.left)
        };
        let viewport = Viewport {
            physical_position: UVec2::new(x, 0),
            physical_size: UVec2::new(width, size.y),
            ..default()
        };
        let unchanged = camera.viewport.as_ref().is_some_and(|current| {
            current.physical_position == viewport.physical_position
                && current.physical_size == viewport.physical_size
        });
        if !unchanged {
            camera.viewport = Some(viewport);
        }

        let horizontal = orbit.distance * orbit.pitch.cos();
        transform.translation = Vec3::new(
            horizontal * orbit.yaw.sin(),
            orbit.distance * orbit.pitch.sin(),
            horizontal * orbit.yaw.cos(),
        );
        transform.look_at(Vec3::new(0.0, 0.7, 0.0), Vec3::Y);
    }
}

fn show_ui(context: &egui::Context, controls: &Arc<Mutex<SplitScreenControls>>) {
    let content_rect = context.content_rect();
    let half_width = content_rect.width() * 0.5;
    let divider_painter = context.layer_painter(egui::LayerId::new(
        egui::Order::Background,
        egui::Id::unique("split-screen-divider"),
    ));
    // Keep the divider non-interactive and behind the movable egui windows.
    divider_painter.line_segment(
        [
            egui::pos2(content_rect.center().x, content_rect.top()),
            egui::pos2(content_rect.center().x, content_rect.bottom()),
        ],
        egui::Stroke::new(2.0, egui::Color32::from_gray(120)),
    );
    egui::Window::new("Left camera controls")
        .default_pos(egui::pos2(16.0, 16.0))
        .default_width(260.0)
        .show(context, |ui| {
            ui.label("Shared 3D scene — left viewpoint");
            if let Ok(mut controls) = controls.lock() {
                camera_controls_ui(ui, &mut controls.left);
            }
        });

    egui::Window::new("Right camera controls")
        .default_pos(egui::pos2(half_width + 16.0, 16.0))
        .default_width(260.0)
        .show(context, |ui| {
            ui.label("Shared 3D scene — right viewpoint");
            if let Ok(mut controls) = controls.lock() {
                camera_controls_ui(ui, &mut controls.right);
            }
        });

    egui::Window::new("Scene controls")
        .default_pos(egui::pos2(16.0, 190.0))
        .default_width(260.0)
        .show(context, |ui| {
            if let Ok(mut controls) = controls.lock() {
                ui.checkbox(&mut controls.rotate_scene, "Rotate the scene");
                ui.add(
                    egui::Slider::new(&mut controls.rotation_speed, 0.0..=2.0)
                        .text("Rotation speed"),
                );
            }
        });
}

fn camera_controls_ui(ui: &mut egui::Ui, controls: &mut CameraControls) {
    ui.add(egui::Slider::new(&mut controls.yaw, -3.14..=3.14).text("Horizontal angle"));
    ui.add(egui::Slider::new(&mut controls.pitch, -0.1..=1.3).text("Vertical angle"));
    ui.add(egui::Slider::new(&mut controls.distance, 7.0..=26.0).text("Distance"));
}
