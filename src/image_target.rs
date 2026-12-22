use bevy::render::texture::GpuImage;
use std::borrow::Cow;
use wgpu::{Device, TextureFormat};

#[cfg(not(target_arch = "wasm32"))]
use bevy::{
    asset::AssetEventSystems, camera::RenderTarget, prelude::*, render::renderer::RenderAdapter,
};

pub(super) fn is_supported(image: &GpuImage) -> bool {
    let texture = &image.texture_descriptor;
    matches!(
        texture.format,
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb
    ) && texture.dimension == wgpu::TextureDimension::D2
        && texture.sample_count == 1
        && texture.usage.contains(wgpu::TextureUsages::TEXTURE_BINDING)
        && image
            .texture_view_descriptor
            .as_ref()
            .and_then(|view| view.dimension)
            .map_or(texture.size.depth_or_array_layers == 1, |dimension| {
                dimension == wgpu::TextureViewDimension::D2
            })
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn install_fallback(app: &mut App) {
    app.add_systems(
        PostUpdate,
        use_native_srgb_targets
            .before(AssetEventSystems)
            .run_if(needs_srgb_target_fallback),
    );
}

#[cfg(not(target_arch = "wasm32"))]
fn needs_srgb_target_fallback(
    adapter: Option<Res<RenderAdapter>>,
    mut needed: Local<bool>,
) -> bool {
    let Some(adapter) = adapter else {
        return false;
    };
    if adapter.is_changed() {
        *needed = adapter.get_info().backend == wgpu::Backend::Gl
            && !adapter
                .get_downlevel_capabilities()
                .flags
                .contains(wgpu::DownlevelFlags::VIEW_FORMATS);
    }
    *needed
}

#[cfg(not(target_arch = "wasm32"))]
fn use_native_srgb_targets(
    targets: Query<&RenderTarget, With<Camera>>,
    mut images: ResMut<Assets<Image>>,
) {
    for handle in targets.iter().filter_map(RenderTarget::as_image) {
        let needs_srgb = images.get(handle).is_some_and(|image| {
            let texture = &image.texture_descriptor;
            texture.format == TextureFormat::Rgba8Unorm
                && texture.view_formats == [TextureFormat::Rgba8UnormSrgb]
                && image
                    .texture_view_descriptor
                    .as_ref()
                    .and_then(|view| view.format)
                    == Some(TextureFormat::Rgba8UnormSrgb)
        });
        if needs_srgb && let Some(mut image) = images.get_mut(handle) {
            // Promote the camera's sRGB view to the base format before Bevy uploads the asset.
            image.texture_descriptor.format = TextureFormat::Rgba8UnormSrgb;
            image.texture_descriptor.view_formats = &[];
        }
    }
}

pub(super) struct SrgbCopyPipeline(wgpu::RenderPipeline);

impl SrgbCopyPipeline {
    pub(super) fn new(device: &Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("egui-bevy sRGB image copy"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(include_str!("image_target.wgsl"))),
        });
        Self(
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("egui-bevy sRGB image copy"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(TextureFormat::Rgba8Unorm.into())],
                }),
                multiview_mask: None,
                cache: None,
            }),
        )
    }
}

pub(super) struct SrgbImageCopy {
    pub(super) view: wgpu::TextureView,
    source: wgpu::BindGroup,
}

impl SrgbImageCopy {
    pub(super) fn new(device: &Device, pipeline: &SrgbCopyPipeline, image: &GpuImage) -> Self {
        let size = image.texture_descriptor.size;
        let mip_level = image
            .texture_view_descriptor
            .as_ref()
            .map_or(0, |view| view.base_mip_level);
        let view = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("egui-bevy encoded image"),
                size: wgpu::Extent3d {
                    depth_or_array_layers: 1,
                    ..size.mip_level_size(mip_level, wgpu::TextureDimension::D2)
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default());
        let source = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("egui-bevy sRGB image source"),
            layout: &pipeline.0.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&image.texture_view),
            }],
        });
        Self { view, source }
    }

    pub(super) fn update(&self, encoder: &mut wgpu::CommandEncoder, pipeline: &SrgbCopyPipeline) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("egui-bevy sRGB image copy"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline.0);
        pass.set_bind_group(0, &self.source, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn promotes_only_camera_targets_with_an_alternate_srgb_view() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .add_systems(PostUpdate, use_native_srgb_targets);
        let target_image = Image::new_target_texture(
            64,
            32,
            TextureFormat::Rgba8Unorm,
            Some(TextureFormat::Rgba8UnormSrgb),
        );
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        let target = images.add(target_image.clone());
        let other = images.add(target_image);
        app.world_mut().spawn((
            Camera::default(),
            RenderTarget::Image(target.clone().into()),
        ));

        app.update();

        let images = app.world().resource::<Assets<Image>>();
        let target = images.get(&target).unwrap();
        assert_eq!(
            target.texture_descriptor.format,
            TextureFormat::Rgba8UnormSrgb
        );
        assert!(target.texture_descriptor.view_formats.is_empty());
        assert_eq!(
            target.texture_view_descriptor.as_ref().unwrap().format,
            Some(TextureFormat::Rgba8UnormSrgb)
        );
        let other = images.get(&other).unwrap();
        assert_eq!(other.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(
            other.texture_descriptor.view_formats,
            [TextureFormat::Rgba8UnormSrgb]
        );
    }
}
