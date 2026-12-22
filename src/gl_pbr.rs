use bevy::{
    asset::AssetTrackingSystems,
    ecs::schedule::common_conditions::resource_exists,
    log::tracing::{Dispatch, dispatcher},
    pbr::ScreenSpaceAmbientOcclusion,
    prelude::*,
    render::{
        RenderApp,
        renderer::{RenderAdapterInfo, RenderDevice},
    },
    shader::{Shader, Source},
    tasks::block_on,
};

const SHADOW_SHADER: &str = "embedded://bevy_pbr/render/shadow_sampling.wesl";
const SSAO_SHADER: &str = "embedded://bevy_pbr/ssao/preprocess_depth.wesl";

/// Keeps Bevy PBR usable on native GL adapters with limited shadow or depth sampling support.
///
/// Enable the `gl-pbr` Cargo feature and add this after Bevy's default plugins.
/// It probes the active GL device and disables only the effects with unsupported shaders.
pub struct EguiBevyGlPbrPlugin;

impl Plugin for EguiBevyGlPbrPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PreUpdate,
            // Patch loaded shaders before they are extracted into the render world.
            apply_shader_fallbacks
                .after(AssetTrackingSystems)
                .run_if(resource_exists::<GlShaderFallbacks>),
        )
        .add_systems(
            PostUpdate,
            disable_unsupported_effects.run_if(resource_exists::<UnsupportedGlEffects>),
        );
    }

    fn finish(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app(RenderApp) else {
            return;
        };
        let render_world = render_app.world();
        let Some(adapter) = render_world.get_resource::<RenderAdapterInfo>() else {
            return;
        };
        if adapter.backend != wgpu::Backend::Gl {
            return;
        }

        let Some(assets) = app.world().get_resource::<AssetServer>() else {
            return;
        };
        let Some(shadow_shader) = assets.get_handle::<Shader>(SHADOW_SHADER) else {
            return;
        };
        let device = render_world.resource::<RenderDevice>().wgpu_device();
        let unsupported = UnsupportedGlEffects {
            point_shadows: !supports_point_shadow_sampling(device),
            // Bevy's SSAO depth pass needs five storage textures.
            ssao: device.limits().max_storage_textures_per_shader_stage >= 5
                && !supports_depth_gather_offset(device),
        };
        let mut fallbacks = Vec::new();
        if unsupported.point_shadows {
            fallbacks.push(ShaderFallback {
                shader: shadow_shader,
                update: without_point_shadows,
            });
        }
        if unsupported.ssao {
            fallbacks.push(ShaderFallback {
                shader: assets.load(SSAO_SHADER),
                update: without_ssao_depth_gather,
            });
        }
        if !fallbacks.is_empty() {
            app.insert_resource(GlShaderFallbacks(fallbacks))
                .insert_resource(unsupported);
        }
    }
}

struct ShaderFallback {
    shader: Handle<Shader>,
    update: fn(&str) -> Option<String>,
}

#[derive(Resource)]
struct GlShaderFallbacks(Vec<ShaderFallback>);

#[derive(Resource)]
struct UnsupportedGlEffects {
    point_shadows: bool,
    ssao: bool,
}

fn disable_unsupported_effects(
    mut commands: Commands,
    unsupported: Res<UnsupportedGlEffects>,
    mut point_lights: Query<&mut PointLight, Changed<PointLight>>,
    ssao_views: Query<Entity, Added<ScreenSpaceAmbientOcclusion>>,
) {
    if unsupported.point_shadows {
        for mut light in &mut point_lights {
            if light.shadow_maps_enabled {
                light.shadow_maps_enabled = false;
            }
        }
    }
    if unsupported.ssao {
        for entity in &ssao_views {
            commands
                .entity(entity)
                .remove::<ScreenSpaceAmbientOcclusion>();
        }
    }
}

fn apply_shader_fallbacks(
    mut commands: Commands,
    mut shaders: ResMut<Assets<Shader>>,
    mut fallbacks: ResMut<GlShaderFallbacks>,
) {
    fallbacks.0.retain(|fallback| {
        let Some(mut shader) = shaders.get_mut(&fallback.shader) else {
            return true;
        };
        if let Source::Wesl(source) = &mut shader.source
            && let Some(updated) = (fallback.update)(source)
        {
            *source = updated.into();
            bevy::log::info!("Applied GL shader fallback for {}", shader.path);
        } else {
            bevy::log::warn!("Could not apply GL shader fallback for {}", shader.path);
        }
        false
    });
    if fallbacks.0.is_empty() {
        commands.remove_resource::<GlShaderFallbacks>();
    }
}

fn without_point_shadows(source: &str) -> Option<String> {
    let start = source.find("fn sample_shadow_cubemap_hardware(")?;
    let body_start = start + source[start..].find('{')? + 1;
    let body_end = body_start + source[body_start..].find("\n}")?;
    let body = &source[body_start..body_end];
    if !body.contains("textureSampleCompareLevel(") {
        return None;
    }
    // Full visibility preserves the point light's unshadowed contribution.
    Some(format!(
        "{}\n    return 1.0;{}",
        &source[..body_start],
        &source[body_end..]
    ))
}

fn without_ssao_depth_gather(source: &str) -> Option<String> {
    let gather = "let depths = textureGather(input_depth, point_clamp_sampler, depths_uv, vec2<i32>(1i, 1i));";
    // Bevy eagerly compiles the depth preprocessing pipeline even with no SSAO views.
    source
        .contains(gather)
        .then(|| source.replacen(gather, "let depths = vec4<f32>(0.0);", 1))
}

fn probe_shader(device: &wgpu::Device, effect: &str, create_pipeline: impl FnOnce()) -> bool {
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    // wgpu logs shader translation errors before routing them to error scopes.
    // Capture the result of this synchronous test and report it at the appropriate level.
    dispatcher::with_default(&Dispatch::none(), create_pipeline);
    let validation = block_on(validation.pop());
    let internal = block_on(internal.pop());
    if let Some(error) = validation.or(internal) {
        bevy::log::warn!(effect, "Disabling an effect with an unsupported GL shader");
        bevy::log::debug!(effect, %error, "GL shader capability check failed");
        false
    } else {
        true
    }
}

fn supports_point_shadow_sampling(device: &wgpu::Device) -> bool {
    probe_shader(device, "point-light shadows", || {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("GL point shadow sampling probe"),
            source: wgpu::ShaderSource::Wgsl(
                "@group(0) @binding(0) var source: texture_depth_cube_array;
                 @group(0) @binding(1) var compare: sampler_comparison;
                 @vertex fn vertex() -> @builtin(position) vec4<f32> {
                     return vec4<f32>(0.0, 0.0, 0.0, 1.0);
                 }
                 @fragment fn fragment() -> @location(0) vec4<f32> {
                     let shadow = textureSampleCompareLevel(source, compare, vec3<f32>(0.0, 0.0, 1.0), 0, 0.5);
                     return vec4<f32>(shadow);
                 }"
                    .into(),
            ),
        });
        let _ = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("GL point shadow sampling probe"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: default(),
                buffers: &[],
            },
            primitive: default(),
            depth_stencil: None,
            multisample: default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: default(),
                targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
    })
}

fn supports_depth_gather_offset(device: &wgpu::Device) -> bool {
    probe_shader(device, "screen-space ambient occlusion", || {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("GL depth gather offset probe"),
            source: wgpu::ShaderSource::Wgsl(
                "@group(0) @binding(0) var source: texture_depth_2d;
                 @group(0) @binding(1) var point_sampler: sampler;
                 @group(0) @binding(2) var output: texture_storage_2d<r32float, write>;
                 @compute @workgroup_size(1) fn main(@builtin(global_invocation_id) id: vec3<u32>) {
                     let coords = vec2<i32>(id.xy);
                     let uv = vec2<f32>(coords) / vec2<f32>(textureDimensions(source));
                     let depths = textureGather(source, point_sampler, uv, vec2<i32>(1i, 1i));
                     textureStore(output, coords, depths);
                 }"
                .into(),
            ),
        });
        let _ = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("GL depth gather offset probe"),
            layout: None,
            module: &shader,
            entry_point: Some("main"),
            compilation_options: default(),
            cache: None,
        });
    })
}
