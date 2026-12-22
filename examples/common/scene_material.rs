//! Shared diffuse material for quick startup in the 3D examples.

use bevy::{
    asset::{load_internal_asset, uuid_handle},
    mesh::MeshVertexBufferLayoutRef,
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{
        AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError,
    },
    shader::{Shader, ShaderRef},
};

const SHADER: Handle<Shader> = uuid_handle!("9175c8cd-f5b5-415b-885c-03811b2fc510");

pub fn plugin(app: &mut App) {
    load_internal_asset!(app, SHADER, "scene_material.wesl", Shader::from_wesl);
    app.add_plugins(MaterialPlugin::<SceneMaterial>::default());
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
#[bind_group_data(SceneMaterialKey)]
pub struct SceneMaterial {
    #[uniform(0)]
    color: LinearRgba,
    point_shadows: bool,
}

impl SceneMaterial {
    pub fn new(color: Color, point_shadows: bool) -> Self {
        Self {
            color: color.to_linear(),
            point_shadows,
        }
    }
}

impl From<Color> for SceneMaterial {
    fn from(color: Color) -> Self {
        Self::new(color, false)
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct SceneMaterialKey(bool);

impl From<&SceneMaterial> for SceneMaterialKey {
    fn from(material: &SceneMaterial) -> Self {
        Self(material.point_shadows)
    }
}

impl Material for SceneMaterial {
    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    fn specialize(
        _: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // Compile shadow sampling only for scenes that use a point-light shadow map.
        if key.bind_group_data.0
            && let Some(fragment) = &mut descriptor.fragment
        {
            fragment.shader_defs.push("SCENE_POINT_SHADOWS".into());
        }
        Ok(())
    }
}
