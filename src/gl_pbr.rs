use bevy::{
    asset::AssetTrackingSystems,
    ecs::{
        component::ComponentId,
        query::{QueryBuilder, QueryState},
        reflect::{AppTypeRegistry, ReflectComponent},
        schedule::common_conditions::resource_exists,
        world::FilteredEntityMut,
    },
    log::tracing::{Dispatch, dispatcher},
    prelude::*,
    reflect::ReflectMut,
    render::{
        RenderApp,
        renderer::{RenderAdapterInfo, RenderDevice},
    },
    shader::{Shader, Source},
    tasks::block_on,
};

const SHADOW_SHADER: &str = "embedded://bevy_pbr/render/shadow_sampling.wesl";
const SSAO_SHADER: &str = "embedded://bevy_pbr/ssao/preprocess_depth.wesl";
const POINT_LIGHT_TYPE: &str = "bevy_light::point_light::PointLight";
const SSAO_TYPE: &str = "bevy_pbr::ssao::ScreenSpaceAmbientOcclusion";

/// Keeps Bevy PBR usable on native GL adapters with limited shadow or depth sampling support.
///
/// [`crate::EguiBevyPlugin`] installs this compatibility handling automatically. With the
/// `gl-pbr` feature, this plugin can also be added after Bevy's default plugins on its own.
#[cfg(feature = "gl-pbr")]
pub struct EguiBevyGlPbrPlugin;

#[cfg(feature = "gl-pbr")]
impl Plugin for EguiBevyGlPbrPlugin {
    fn build(&self, app: &mut App) {
        install(app);
    }
}

pub(crate) fn install(app: &mut App) {
    if !app.is_plugin_added::<GlPbrCompatibilityPlugin>() {
        app.add_plugins(GlPbrCompatibilityPlugin);
    }
}

struct GlPbrCompatibilityPlugin;

impl Plugin for GlPbrCompatibilityPlugin {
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
        let disable_point_shadows = !supports_point_shadow_sampling(device);
        // Bevy's SSAO depth pass needs five storage textures.
        let disable_ssao = device.limits().max_storage_textures_per_shader_stage >= 5
            && !supports_depth_gather_offset(device);
        let mut fallbacks = Vec::new();
        if disable_point_shadows {
            fallbacks.push(ShaderFallback {
                shader: shadow_shader,
                update: without_point_shadows,
            });
        }
        if disable_ssao {
            fallbacks.push(ShaderFallback {
                shader: assets.load(SSAO_SHADER),
                update: without_ssao_depth_gather,
            });
        }
        if !fallbacks.is_empty() {
            app.insert_resource(GlShaderFallbacks(fallbacks));
            #[cfg(feature = "gl-pbr")]
            app.register_type::<bevy::light::PointLight>()
                .register_type::<bevy::pbr::ScreenSpaceAmbientOcclusion>();

            let effects =
                UnsupportedGlEffects::new(app.world_mut(), disable_point_shadows, disable_ssao);
            app.insert_resource(effects);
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
    point_lights: Option<(
        ReflectComponent,
        QueryState<FilteredEntityMut<'static, 'static>>,
    )>,
    ssao_views: Option<(ComponentId, QueryState<Entity>)>,
}

impl UnsupportedGlEffects {
    fn new(world: &mut World, disable_point_shadows: bool, disable_ssao: bool) -> Self {
        // Use Bevy's reflected components without pulling PBR into 2D applications.
        let point_lights = if disable_point_shadows {
            reflected_component(world, POINT_LIGHT_TYPE).map(|(id, component)| {
                let lights = QueryBuilder::<FilteredEntityMut>::new(world)
                    .mut_id(id)
                    .build();
                (component, lights)
            })
        } else {
            None
        };
        let ssao_views = if disable_ssao {
            reflected_component(world, SSAO_TYPE)
                .map(|(id, _)| (id, QueryBuilder::<Entity>::new(world).with_id(id).build()))
        } else {
            None
        };
        Self {
            point_lights,
            ssao_views,
        }
    }
}

fn reflected_component(world: &mut World, path: &str) -> Option<(ComponentId, ReflectComponent)> {
    let component = world
        .get_resource::<AppTypeRegistry>()?
        .read()
        .get_with_type_path(path)?
        .data::<ReflectComponent>()?
        .clone();
    let id = component.register_component(world);
    Some((id, component))
}

fn disable_unsupported_effects(world: &mut World) {
    world.resource_scope(|world, mut unsupported: Mut<UnsupportedGlEffects>| {
        if let Some((component, lights)) = &mut unsupported.point_lights {
            for entity in lights.iter_mut(world) {
                let Some(mut shadows_enabled) = component.reflect_mut(entity).and_then(|light| {
                    light.filter_map_unchanged(|light| match light.reflect_mut() {
                        ReflectMut::Struct(light) => light
                            .field_mut("shadow_maps_enabled")?
                            .try_downcast_mut::<bool>(),
                        _ => None,
                    })
                }) else {
                    continue;
                };
                shadows_enabled.set_if_neq(false);
            }
        }
        if let Some((id, views)) = &mut unsupported.ssao_views {
            let entities: Vec<_> = views.iter(world).collect();
            for entity in entities {
                world.entity_mut(entity).remove_by_id(*id);
            }
        }
    });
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

#[cfg(all(test, feature = "gl-pbr"))]
mod tests {
    use super::*;
    use bevy::{light::PointLight, pbr::ScreenSpaceAmbientOcclusion};

    #[test]
    fn automatic_and_explicit_plugins_share_the_same_installation() {
        let mut app = App::new();

        install(&mut app);
        app.add_plugins(EguiBevyGlPbrPlugin);

        assert!(app.is_plugin_added::<GlPbrCompatibilityPlugin>());
    }

    #[test]
    fn reflected_gl_fallbacks_disable_only_the_requested_effects() {
        let mut app = App::new();
        app.register_type::<PointLight>()
            .register_type::<ScreenSpaceAmbientOcclusion>();
        let world = app.world_mut();
        let light = world
            .spawn(PointLight {
                shadow_maps_enabled: true,
                ..default()
            })
            .id();
        let camera = world.spawn(ScreenSpaceAmbientOcclusion::default()).id();

        let effects = UnsupportedGlEffects::new(world, false, true);
        world.insert_resource(effects);
        disable_unsupported_effects(world);

        assert!(world.get::<PointLight>(light).unwrap().shadow_maps_enabled);
        assert!(world.get::<ScreenSpaceAmbientOcclusion>(camera).is_none());

        world
            .entity_mut(camera)
            .insert(ScreenSpaceAmbientOcclusion::default());
        let effects = UnsupportedGlEffects::new(world, true, false);
        world.insert_resource(effects);
        disable_unsupported_effects(world);

        assert!(!world.get::<PointLight>(light).unwrap().shadow_maps_enabled);
        assert!(world.get::<ScreenSpaceAmbientOcclusion>(camera).is_some());
    }
}
