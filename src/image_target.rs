use super::{ImageAssetId, ImageRequests};
use bevy::{
    platform::time::Instant,
    render::{render_asset::RenderAssets, render_resource::TextureViewId, texture::GpuImage},
};
use egui::{ClippedPrimitive, TextureId, epaint::Primitive};
use egui_wgpu::Renderer;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    time::Duration,
};
use wgpu::{Device, TextureFormat};

#[cfg(not(target_arch = "wasm32"))]
use bevy::{
    asset::AssetEventSystems, camera::RenderTarget, prelude::*, render::renderer::RenderAdapter,
};

const IMAGE_REUSE_WINDOW: Duration = Duration::from_secs(10);
const MAX_IDLE_IMAGES: usize = 256;
const MAX_IDLE_IMAGE_BYTES: u64 = 64 * 1024 * 1024;

struct RegisteredImageTexture {
    id: TextureId,
    source_view: TextureViewId,
    srgb_copy: Option<SrgbImageCopy>,
    estimated_bytes: u64,
    unused_since: Option<Instant>,
}

#[derive(Default)]
pub(super) struct ImageTextureCache {
    entries: HashMap<ImageAssetId, RegisteredImageTexture>,
    visible_copies: Vec<ImageAssetId>,
}

impl ImageTextureCache {
    pub(super) fn prepare_frame(
        &mut self,
        renderer: &mut Renderer,
        device: &Device,
        gpu_images: &RenderAssets<GpuImage>,
        srgb_pipeline: &mut Option<SrgbCopyPipeline>,
        requested: &ImageRequests,
        paint_jobs: &mut Vec<ClippedPrimitive>,
    ) {
        let now = Instant::now();
        self.expire_unused(now, |id| renderer.free_texture(&id));

        let mut replaced_ids = HashMap::new();
        for (&image_id, request) in requested {
            if let Some(image) = gpu_images.get(image_id).filter(|image| is_supported(image)) {
                self.register_image(image_id, image, renderer, device, srgb_pipeline);
            }
            // The UI may have read an ID just before the render thread evicted it. Remap this
            // packet to the new registration, or skip the mesh if its image is unavailable.
            let registered_id = self.entries.get(&image_id).map(|entry| entry.id);
            if let Some(ui_id) = request.texture_id
                && Some(ui_id) != registered_id
            {
                replaced_ids.insert(ui_id, registered_id);
            }
        }

        let drawn = update_image_meshes(paint_jobs, &replaced_ids);
        self.track_usage(
            now,
            requested,
            &drawn,
            |image_id, entry| {
                gpu_images
                    .get(image_id)
                    .is_some_and(|image| image.texture_view.id() == entry.source_view)
            },
            |id| renderer.free_texture(&id),
        );
    }

    fn register_image(
        &mut self,
        image_id: ImageAssetId,
        image: &GpuImage,
        renderer: &mut Renderer,
        device: &Device,
        srgb_pipeline: &mut Option<SrgbCopyPipeline>,
    ) {
        let source_view = image.texture_view.id();
        let previous = self.entries.get(&image_id);
        if previous.is_some_and(|entry| entry.source_view == source_view) {
            return;
        }

        // egui expects sRGB-encoded values. Use an alias of the original texture when possible.
        let descriptor = &image.texture_descriptor;
        let has_unorm_view = descriptor.format == TextureFormat::Rgba8Unorm
            || descriptor.view_formats.contains(&TextureFormat::Rgba8Unorm);
        let is_srgb = image.view_format().is_srgb();
        let unorm_view = (is_srgb && has_unorm_view).then(|| {
            image.texture.create_view(&wgpu::TextureViewDescriptor {
                format: Some(TextureFormat::Rgba8Unorm),
                ..Default::default()
            })
        });
        let srgb_copy = (is_srgb && !has_unorm_view).then(|| {
            let pipeline = srgb_pipeline.get_or_insert_with(|| SrgbCopyPipeline::new(device));
            SrgbImageCopy::new(device, pipeline, image)
        });
        let view = srgb_copy
            .as_ref()
            .map(|copy| &copy.view)
            .unwrap_or_else(|| unorm_view.as_ref().unwrap_or(&image.texture_view));
        let id = if let Some(previous) = previous {
            renderer.update_egui_texture_from_wgpu_texture(
                device,
                view,
                wgpu::FilterMode::Linear,
                previous.id,
            );
            previous.id
        } else {
            renderer.register_native_texture(device, view, wgpu::FilterMode::Linear)
        };

        // Bind groups keep the source allocation alive. Charge both it and any fallback copy.
        let source_bytes = (0..descriptor.mip_level_count)
            .map(|level| rgba8_bytes(descriptor.size.mip_level_size(level, descriptor.dimension)))
            .sum::<u64>();
        let copy_bytes = srgb_copy
            .as_ref()
            .map_or(0, |copy| rgba8_bytes(copy.view.texture().size()));
        self.entries.insert(
            image_id,
            RegisteredImageTexture {
                id,
                source_view,
                srgb_copy,
                estimated_bytes: source_bytes + copy_bytes,
                unused_since: None,
            },
        );
    }

    fn expire_unused(&mut self, now: Instant, mut free: impl FnMut(TextureId)) {
        self.entries.retain(|_, entry| {
            if entry
                .unused_since
                .is_some_and(|since| now.saturating_duration_since(since) >= IMAGE_REUSE_WINDOW)
            {
                free(entry.id);
                false
            } else {
                true
            }
        });
    }

    fn track_usage(
        &mut self,
        now: Instant,
        requested: &ImageRequests,
        drawn: &HashSet<TextureId>,
        source_is_current: impl Fn(ImageAssetId, &RegisteredImageTexture) -> bool,
        mut free: impl FnMut(TextureId),
    ) {
        let mut idle_bytes = 0;
        let mut idle_count = 0;
        self.visible_copies.clear();
        self.entries.retain(|&image_id, entry| {
            let visible = drawn.contains(&entry.id);
            if visible && entry.srgb_copy.is_some() {
                self.visible_copies.push(image_id);
            }
            if visible || requested.contains_key(&image_id) {
                entry.unused_since = None;
            } else if source_is_current(image_id, entry) {
                entry.unused_since.get_or_insert(now);
                idle_bytes += entry.estimated_bytes;
                idle_count += 1;
            } else {
                free(entry.id);
                return false;
            }
            true
        });

        if idle_bytes <= MAX_IDLE_IMAGE_BYTES && idle_count <= MAX_IDLE_IMAGES {
            return;
        }
        let mut idle_images: Vec<_> = self
            .entries
            .iter()
            .filter_map(|(&image_id, entry)| {
                entry.unused_since.map(|since| (since, entry.id, image_id))
            })
            .collect();
        idle_images.sort_unstable_by_key(|&(since, id, _)| (since, id));
        for (_, _, image_id) in idle_images {
            if idle_bytes <= MAX_IDLE_IMAGE_BYTES && idle_count <= MAX_IDLE_IMAGES {
                break;
            }
            if let Some(entry) = self.entries.remove(&image_id) {
                idle_bytes -= entry.estimated_bytes;
                idle_count -= 1;
                free(entry.id);
            }
        }
    }

    pub(super) fn write_ids(&self, ids: &mut HashMap<ImageAssetId, TextureId>) {
        ids.clear();
        ids.extend(
            self.entries
                .iter()
                .map(|(&image_id, entry)| (image_id, entry.id)),
        );
    }

    pub(super) fn update_visible_copies(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &SrgbCopyPipeline,
    ) {
        for image_id in &self.visible_copies {
            if let Some(copy) = self.entries[image_id].srgb_copy.as_ref() {
                copy.update(encoder, pipeline);
            }
        }
    }
}

fn rgba8_bytes(size: wgpu::Extent3d) -> u64 {
    u64::from(size.width) * u64::from(size.height) * u64::from(size.depth_or_array_layers) * 4
}

fn update_image_meshes(
    paint_jobs: &mut Vec<ClippedPrimitive>,
    replaced_ids: &HashMap<TextureId, Option<TextureId>>,
) -> HashSet<TextureId> {
    let mut drawn = HashSet::new();
    paint_jobs.retain_mut(|job| {
        let Primitive::Mesh(mesh) = &mut job.primitive else {
            return true;
        };
        if let Some(replacement) = replaced_ids.get(&mesh.texture_id) {
            let Some(id) = replacement else {
                return false;
            };
            mesh.texture_id = *id;
        }
        if matches!(mesh.texture_id, TextureId::User(_))
            && !mesh.indices.is_empty()
            && job.clip_rect.is_positive()
        {
            drawn.insert(mesh.texture_id);
        }
        true
    });
    drawn
}

fn is_supported(image: &GpuImage) -> bool {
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

struct SrgbImageCopy {
    view: wgpu::TextureView,
    source: wgpu::BindGroup,
}

impl SrgbImageCopy {
    fn new(device: &Device, pipeline: &SrgbCopyPipeline, image: &GpuImage) -> Self {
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

    fn update(&self, encoder: &mut wgpu::CommandEncoder, pipeline: &SrgbCopyPipeline) {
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

    fn registration(id: u64, estimated_bytes: u64) -> RegisteredImageTexture {
        RegisteredImageTexture {
            id: TextureId::User(id),
            source_view: TextureViewId::new(),
            srgb_copy: None,
            estimated_bytes,
            unused_since: None,
        }
    }

    #[test]
    fn reuses_a_recent_image_id_and_restarts_expiry_after_drawing_it() {
        let assets = Assets::<Image>::default();
        let image = assets.reserve_handle();
        let id = TextureId::User(0);
        let mut cache = ImageTextureCache::default();
        cache.entries.insert(image.id(), registration(0, 1024));
        let now = Instant::now();
        let almost_expired = now + Duration::from_secs(9);
        let mut freed = Vec::new();
        let requested = ImageRequests::default();
        let no_images = HashSet::new();

        cache.track_usage(
            now,
            &requested,
            &no_images,
            |_, _| true,
            |id| freed.push(id),
        );
        cache.expire_unused(almost_expired, |id| freed.push(id));
        let mut ids = HashMap::new();
        cache.write_ids(&mut ids);
        assert_eq!(ids.get(&image.id()), Some(&id));

        cache.track_usage(
            almost_expired,
            &requested,
            &HashSet::from([id]),
            |_, _| true,
            |id| freed.push(id),
        );
        let hidden_again = now + IMAGE_REUSE_WINDOW;
        cache.expire_unused(hidden_again, |id| freed.push(id));
        cache.track_usage(
            hidden_again,
            &requested,
            &no_images,
            |_, _| true,
            |id| freed.push(id),
        );
        assert!(freed.is_empty());

        cache.expire_unused(hidden_again + IMAGE_REUSE_WINDOW, |id| freed.push(id));
        cache.write_ids(&mut ids);
        assert!(ids.is_empty());
        assert_eq!(freed, vec![id]);
    }

    #[test]
    fn idle_budget_evicts_oldest_inactive_image_and_protects_drawn_images() {
        let assets = Assets::<Image>::default();
        for (image_count, image_bytes) in [(3, MAX_IDLE_IMAGE_BYTES / 2), (MAX_IDLE_IMAGES + 1, 1)]
        {
            let mut cache = ImageTextureCache::default();
            let visible = assets.reserve_handle();
            let visible_id = TextureId::User(0);
            cache
                .entries
                .insert(visible.id(), registration(0, MAX_IDLE_IMAGE_BYTES));
            let oldest = assets.reserve_handle();
            let now = Instant::now();
            let mut oldest_entry = registration(1, image_bytes);
            oldest_entry.unused_since = Some(now - Duration::from_secs(1));
            cache.entries.insert(oldest.id(), oldest_entry);
            let images: Vec<_> = (2..=image_count)
                .map(|index| {
                    let image = assets.reserve_handle();
                    cache
                        .entries
                        .insert(image.id(), registration(index as u64, image_bytes));
                    image
                })
                .collect();

            let mut freed = Vec::new();
            cache.track_usage(
                now,
                &ImageRequests::default(),
                &HashSet::from([visible_id]),
                |_, _| true,
                |id| freed.push(id),
            );
            assert_eq!(freed, vec![TextureId::User(1)]);
            assert!(cache.entries.contains_key(&visible.id()));
            assert!(
                images
                    .iter()
                    .all(|image| cache.entries.contains_key(&image.id()))
            );

            let unloaded = images[0].id();
            cache.track_usage(
                now,
                &ImageRequests::default(),
                &HashSet::from([visible_id]),
                |image, _| image != unloaded,
                |id| freed.push(id),
            );
            assert!(!cache.entries.contains_key(&unloaded));
            assert_eq!(freed, vec![TextureId::User(1), TextureId::User(2)]);
        }
    }

    #[test]
    fn updates_queued_meshes_and_only_keeps_drawn_image_ids() {
        let visible = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(32.0, 32.0));
        let mesh = |id, clip_rect| {
            let mut mesh = egui::Mesh::with_texture(TextureId::User(id));
            mesh.add_rect_with_uv(visible, visible, egui::Color32::WHITE);
            ClippedPrimitive {
                clip_rect,
                primitive: Primitive::Mesh(mesh),
            }
        };
        let mut jobs = vec![
            mesh(1, visible),
            mesh(2, visible),
            mesh(3, egui::Rect::ZERO),
        ];
        let replaced = HashMap::from([
            (TextureId::User(1), Some(TextureId::User(4))),
            (TextureId::User(2), None),
        ]);
        assert_eq!(
            update_image_meshes(&mut jobs, &replaced),
            HashSet::from([TextureId::User(4)])
        );
        assert_eq!(jobs.len(), 2);
        assert!(
            matches!(&jobs[0].primitive, Primitive::Mesh(mesh) if mesh.texture_id == TextureId::User(4))
        );
    }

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
