use bevy::{
    camera::RenderTarget,
    prelude::*,
    render::{
        Render, RenderApp, RenderSystems,
        extract_component::{ExtractComponent, ExtractComponentPlugin},
        gpu_readback::{Readback, ReadbackComplete},
        render_asset::RenderAssets,
        render_resource::{TextureFormat, TextureUsages},
        renderer::RenderDevice,
        texture::GpuImage,
    },
    window::RawHandleWrapper,
};
use raw_window_handle::RawWindowHandle;
use std::{
    collections::BTreeMap,
    ffi::c_void,
    io,
    mem::size_of,
    ptr::{NonNull, null, null_mut},
    sync::{Arc, Mutex},
};
use windows_sys::Win32::{
    Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, SetLastError, WPARAM},
    Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
        CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
        HGDIOBJ, RGBQUAD, ScreenToClient, SelectObject,
    },
    UI::{
        HiDpi::GetDpiForWindow,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetWindowLongPtrW, HTBOTTOM, HTBOTTOMLEFT,
            HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT,
            IsIconic, IsZoomed, SetWindowLongPtrW, ULW_ALPHA, UpdateLayeredWindow, WM_NCDESTROY,
            WM_NCHITTEST, WS_EX_LAYERED, WS_THICKFRAME,
        },
    },
};

const WINDOW_FRAME_SUBCLASS_ID: usize = 1;

#[derive(Default)]
pub(super) struct LayeredWindows(BTreeMap<Entity, LayeredWindow>);

impl LayeredWindows {
    pub(super) fn add(&mut self, entity: Entity, handle: RawHandleWrapper) -> io::Result<()> {
        self.0.insert(entity, LayeredWindow::new(handle)?);
        Ok(())
    }
}

#[derive(Component)]
pub(crate) struct LayeredTarget {
    camera: Entity,
    pub(crate) decorations: bool,
    pub(crate) title_bar_height: u32,
    visible_after_first_frame: Option<bool>,
    size: UVec2,
    was_minimized: bool,
    readback: Option<ReadbackRequest>,
    pixels: Option<Vec<u8>>,
}

impl LayeredTarget {
    pub(crate) fn new(camera: Entity, visible: bool, decorations: bool) -> Self {
        Self {
            camera,
            decorations,
            title_bar_height: 0,
            visible_after_first_frame: Some(visible),
            size: UVec2::ZERO,
            was_minimized: false,
            readback: None,
            pixels: None,
        }
    }

    /// Keep egui's layout tied to the last usable render target while minimized.
    pub(crate) fn physical_size(&self) -> Option<[u32; 2]> {
        (self.size.min_element() > 0).then(|| self.size.to_array())
    }

    fn requested_size(&mut self, resolution: UVec2, client_size: Option<UVec2>) -> Option<UVec2> {
        let Some(client_size) = client_size else {
            self.was_minimized = true;
            return None;
        };
        // The previous Bevy resolution may still be the minimized size on the restore frame.
        // After that, honor Bevy's requested resolution, including programmatic resizes.
        Some(if std::mem::take(&mut self.was_minimized) {
            client_size
        } else {
            resolution
        })
    }

    fn pause_readback(&mut self) {
        if let Some(request) = &self.readback {
            request.state.lock().unwrap().enabled = false;
        }
        self.pixels = None;
    }

    fn can_replace_readback(&mut self, size: UVec2) -> bool {
        let Some(request) = &self.readback else {
            return true;
        };
        let mut state = request.state.lock().unwrap();
        state.enabled = size == self.size;
        if state.enabled {
            return false;
        }

        // The old image stays alive until its GPU copy completes, even during a resize.
        self.pixels = None;
        !state.in_flight
    }
}

impl Drop for LayeredTarget {
    fn drop(&mut self) {
        self.pause_readback();
    }
}

struct ReadbackRequest {
    entity: Entity,
    state: Arc<Mutex<ReadbackState>>,
}

#[derive(Default)]
struct ReadbackState {
    enabled: bool,
    in_flight: bool,
}

impl ReadbackState {
    fn begin(&mut self) -> bool {
        if !self.enabled || self.in_flight {
            return false;
        }
        self.in_flight = true;
        true
    }

    fn complete(&mut self) -> bool {
        std::mem::take(&mut self.in_flight) && self.enabled
    }
}

#[derive(Clone, Component, ExtractComponent)]
#[extract_app(RenderApp)]
struct LayeredReadback {
    window: Entity,
    state: Arc<Mutex<ReadbackState>>,
}

pub(super) fn install(app: &mut App) {
    app.world_mut().insert_non_send(LayeredWindows::default());
    app.add_plugins(ExtractComponentPlugin::<LayeredReadback>::default())
        .add_systems(Last, present);
    app.sub_app_mut(RenderApp).add_systems(
        Render,
        limit_readbacks
            .after(RenderSystems::PrepareAssets)
            .before(RenderSystems::PrepareResources),
    );
}

fn limit_readbacks(
    mut commands: Commands,
    requests: Query<(Entity, &LayeredReadback, &Readback)>,
    images: Res<RenderAssets<GpuImage>>,
) {
    for (entity, request, readback) in &requests {
        let ready = matches!(readback, Readback::Texture(image) if images.get(image).is_some());
        if !ready || !request.state.lock().unwrap().begin() {
            // Only skip this render frame. The main-world component still identifies
            // the image for ReadbackComplete observers and is extracted again next frame.
            commands.entity(entity).remove::<Readback>();
        }
    }
}

pub(super) fn resize_targets(
    mut commands: Commands,
    mut windows: Query<(Entity, &Window, &mut LayeredTarget)>,
    mut targets: Query<&mut RenderTarget, With<Camera>>,
    images: Option<ResMut<Assets<Image>>>,
    device: Option<Res<RenderDevice>>,
    layers: NonSend<LayeredWindows>,
) {
    let (Some(device), Some(mut images)) = (device, images) else {
        return;
    };
    let max_size = device.limits().max_texture_dimension_2d;
    for (window_entity, window, mut target) in &mut windows {
        if device.is_changed() {
            // A readback submitted to the previous device may never complete.
            target.pause_readback();
            if let Some(request) = target.readback.take() {
                commands.entity(request.entity).despawn();
            }
        }
        let client_size = layers
            .0
            .get(&window_entity)
            .and_then(LayeredWindow::client_size);
        let Some(size) = target.requested_size(window.resolution.physical_size(), client_size)
        else {
            target.pause_readback();
            continue;
        };
        if size.min_element() == 0 || size.max_element() > max_size {
            target.pause_readback();
            continue;
        }
        if !target.can_replace_readback(size) {
            continue;
        }
        let Ok(mut camera_target) = targets.get_mut(target.camera) else {
            continue;
        };
        let mut image =
            Image::new_target_texture(size.x, size.y, TextureFormat::Rgba8UnormSrgb, None);
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let image = images.add(image);
        *camera_target = RenderTarget::Image(image.clone().into());
        let state = Arc::new(Mutex::new(ReadbackState {
            enabled: true,
            ..default()
        }));
        let readback = commands
            .spawn((
                ChildOf(window_entity),
                Readback::texture(image),
                LayeredReadback {
                    window: window_entity,
                    state: state.clone(),
                },
            ))
            .observe(capture)
            .id();
        if let Some(previous) = target.readback.replace(ReadbackRequest {
            entity: readback,
            state,
        }) {
            commands.entity(previous.entity).despawn();
        }
        target.size = size;
        target.pixels = None;
    }
}

fn capture(
    mut event: On<ReadbackComplete>,
    requests: Query<&LayeredReadback>,
    mut targets: Query<&mut LayeredTarget>,
) {
    if let Ok(request) = requests.get(event.entity)
        && request.state.lock().unwrap().complete()
        && let Ok(mut target) = targets.get_mut(request.window)
        && target.readback.as_ref().map(|request| request.entity) == Some(event.entity)
    {
        target.pixels = Some(std::mem::take(&mut event.event_mut().data));
    }
}

fn present(
    mut windows: Query<(&mut Window, &mut LayeredTarget)>,
    mut layers: NonSendMut<LayeredWindows>,
) {
    layers.0.retain(|entity, layer| {
        let Ok((mut window, mut target)) = windows.get_mut(*entity) else {
            return false;
        };
        let Some(pixels) = target.pixels.take() else {
            return true;
        };
        // Do not change the native window geometry while it is minimized.
        if !layer.is_minimized() {
            match layer.present(target.size, &pixels) {
                Ok(()) => {
                    layer.present_failed = false;
                    layer.update_frame_hit_test(
                        target.title_bar_height.min(target.size.y),
                        window.resizable,
                    );
                    if let Some(visible) = target.visible_after_first_frame.take() {
                        window.visible = visible;
                    }
                }
                Err(error) => {
                    if !layer.present_failed {
                        warn!("egui-bevy: could not present {}: {error}", window.title);
                    }
                    layer.present_failed = true;
                }
            }
        }
        true
    });
}

struct LayeredWindow {
    _handle: RawHandleWrapper,
    hwnd: HWND,
    bitmap: Option<Bitmap>,
    present_failed: bool,
    hit_test_title_height: Option<u32>,
}

impl LayeredWindow {
    fn new(handle: RawHandleWrapper) -> io::Result<Self> {
        let RawWindowHandle::Win32(raw) = handle.get_window_handle() else {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "expected a Win32 window",
            ));
        };
        let hwnd = raw.hwnd.get() as HWND;
        ensure_layered_style(hwnd)?;
        Ok(Self {
            _handle: handle,
            hwnd,
            bitmap: None,
            present_failed: false,
            hit_test_title_height: None,
        })
    }

    fn update_frame_hit_test(&mut self, title_height: u32, resizable: bool) {
        let hit_test_title_height = (title_height > 0 || resizable).then_some(title_height);
        if self.hit_test_title_height == hit_test_title_height {
            return;
        }
        self.hit_test_title_height = hit_test_title_height;
        // Reinstalling on the HWND's thread also updates the title height in client pixels.
        let updated = unsafe {
            match hit_test_title_height {
                Some(height) => SetWindowSubclass(
                    self.hwnd,
                    Some(window_frame_proc),
                    WINDOW_FRAME_SUBCLASS_ID,
                    height as usize,
                ),
                None => RemoveWindowSubclass(
                    self.hwnd,
                    Some(window_frame_proc),
                    WINDOW_FRAME_SUBCLASS_ID,
                ),
            }
        };
        if updated == 0 {
            warn!("egui-bevy: could not update layered window frame hit testing");
        }
    }

    fn is_minimized(&self) -> bool {
        // The retained handle keeps the winit window alive.
        unsafe { IsIconic(self.hwnd) != 0 }
    }

    fn client_size(&self) -> Option<UVec2> {
        if self.is_minimized() {
            return None;
        }
        // Query the HWND directly so an intermediate minimized Bevy resolution cannot
        // resize both the bitmap and egui after a restore.
        client_rect(self.hwnd).map(|rect| UVec2::new(rect.right as u32, rect.bottom as u32))
    }

    fn present(&mut self, size: UVec2, rgba: &[u8]) -> io::Result<()> {
        // Winit can rewrite styles when the window is shown or restored.
        ensure_layered_style(self.hwnd)?;
        let row_bytes = size.x as usize * 4;
        let stride = RenderDevice::align_copy_bytes_per_row(row_bytes);
        if rgba.len() != stride * size.y as usize {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected readback size",
            ));
        }
        if self
            .bitmap
            .as_ref()
            .is_none_or(|bitmap| bitmap.size != size)
        {
            self.bitmap = Some(Bitmap::new(size)?);
        }
        let bitmap = self.bitmap.as_mut().unwrap();
        let bgra = bitmap.pixels_mut();
        for (output, input) in bgra
            .chunks_exact_mut(row_bytes)
            .zip(rgba.chunks_exact(stride))
        {
            write_bgra_row(output, &input[..row_bytes]);
        }
        let border = resize_border_width(self.hwnd).min(size.min_element() / 2);
        if border > 0 {
            paint_resize_border(bgra, size, border);
        }
        let dimensions = SIZE {
            cx: size.x as i32,
            cy: size.y as i32,
        };
        let origin = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // The dedicated memory DC holds a top-down BGRA DIB. A null destination point
        // keeps the position selected by Bevy's regular window controls.
        if unsafe {
            UpdateLayeredWindow(
                self.hwnd,
                0,
                null(),
                &dimensions,
                bitmap.dc,
                &origin,
                0,
                &blend,
                ULW_ALPHA,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for LayeredWindow {
    fn drop(&mut self) {
        // Remove our callback before the retained window handle is released.
        unsafe {
            RemoveWindowSubclass(self.hwnd, Some(window_frame_proc), WINDOW_FRAME_SUBCLASS_ID)
        };
    }
}

unsafe extern "system" fn window_frame_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    subclass_id: usize,
    title_bar_height: usize,
) -> LRESULT {
    if message == WM_NCDESTROY {
        unsafe { RemoveWindowSubclass(hwnd, Some(window_frame_proc), subclass_id) };
    }
    let hit = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    if message == WM_NCHITTEST && hit == HTCLIENT as LRESULT {
        // WM_NCHITTEST packs signed screen coordinates, including negative monitor positions.
        let mut point = POINT {
            x: lparam as i16 as i32,
            y: (lparam >> 16) as i16 as i32,
        };
        if unsafe { ScreenToClient(hwnd, &mut point) } != 0 {
            if let Some(rect) = client_rect(hwnd)
                && let Some(edge) = resize_hit_test(point, rect, resize_border_width(hwnd))
            {
                return edge as LRESULT;
            }
            // Keep the window movable by its caption between the resize edges.
            if point.y >= 0 && (point.y as usize) < title_bar_height {
                return HTCAPTION as LRESULT;
            }
        }
    }
    hit
}

fn client_rect(hwnd: HWND) -> Option<RECT> {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    (unsafe { GetClientRect(hwnd, &mut rect) } != 0).then_some(rect)
}

fn resize_border_width(hwnd: HWND) -> u32 {
    // Read the current native style so a runtime Resizable command also updates hit testing.
    if unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32 & WS_THICKFRAME == 0
        || unsafe { IsZoomed(hwnd) } != 0
    {
        return 0;
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 { 6 } else { (6 * dpi).div_ceil(96) }
}

fn resize_hit_test(point: POINT, rect: RECT, border: u32) -> Option<u32> {
    let border = (border as i32).min(rect.right.min(rect.bottom) / 2);
    if border <= 0 || !(0..rect.right).contains(&point.x) || !(0..rect.bottom).contains(&point.y) {
        return None;
    }
    let left = point.x < border;
    let right = point.x >= rect.right - border;
    let top = point.y < border;
    let bottom = point.y >= rect.bottom - border;
    match (left, right, top, bottom) {
        (true, _, true, _) => Some(HTTOPLEFT),
        (_, true, true, _) => Some(HTTOPRIGHT),
        (true, _, _, true) => Some(HTBOTTOMLEFT),
        (_, true, _, true) => Some(HTBOTTOMRIGHT),
        (true, _, _, _) => Some(HTLEFT),
        (_, true, _, _) => Some(HTRIGHT),
        (_, _, true, _) => Some(HTTOP),
        (_, _, _, true) => Some(HTBOTTOM),
        _ => None,
    }
}

fn paint_resize_border(bgra: &mut [u8], size: UVec2, border: u32) {
    // Zero-alpha pixels pass mouse input through. Composite a translucent stroke into the DIB.
    let tint = |pixels: &mut [u8]| {
        for pixel in pixels.chunks_exact_mut(4) {
            const ALPHA: u16 = 96;
            const GRAY: u16 = 128 * ALPHA / 255;
            for channel in &mut pixel[..3] {
                *channel = (GRAY + u16::from(*channel) * (255 - ALPHA) / 255) as u8;
            }
            pixel[3] = (ALPHA + u16::from(pixel[3]) * (255 - ALPHA) / 255) as u8;
        }
    };
    let row_bytes = size.x as usize * 4;
    let edge_bytes = border as usize * 4;
    for (y, row) in bgra.chunks_exact_mut(row_bytes).enumerate() {
        if y < border as usize || y >= (size.y - border) as usize {
            tint(row);
        } else {
            tint(&mut row[..edge_bytes]);
            tint(&mut row[row_bytes - edge_bytes..]);
        }
    }
}

fn ensure_layered_style(hwnd: HWND) -> io::Result<()> {
    // Preserve the activation, hit testing, and taskbar styles chosen by winit.
    unsafe {
        let styles = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if styles & WS_EX_LAYERED == 0 {
            SetLastError(0);
            if SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (styles | WS_EX_LAYERED) as isize) == 0
                && GetLastError() != 0
            {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok(())
}

struct Bitmap {
    size: UVec2,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: NonNull<u8>,
}

impl Bitmap {
    fn new(size: UVec2) -> io::Result<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.x as i32,
                biHeight: -(size.y as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [RGBQUAD {
                rgbBlue: 0,
                rgbGreen: 0,
                rgbRed: 0,
                rgbReserved: 0,
            }],
        };
        // Own the memory DC and its selected DIB until this bitmap is dropped.
        unsafe {
            let dc = CreateCompatibleDC(0);
            if dc == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut pixels: *mut c_void = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, 0, 0);
            let Some(pixels) = NonNull::new(pixels.cast()).filter(|_| bitmap != 0) else {
                let error = io::Error::last_os_error();
                if bitmap != 0 {
                    DeleteObject(bitmap);
                }
                DeleteDC(dc);
                return Err(error);
            };
            let previous = SelectObject(dc, bitmap);
            if previous == 0 {
                let error = io::Error::last_os_error();
                DeleteObject(bitmap);
                DeleteDC(dc);
                return Err(error);
            }
            Ok(Self {
                size,
                dc,
                bitmap,
                previous,
                pixels,
            })
        }
    }

    fn pixels_mut(&mut self) -> &mut [u8] {
        let len = self.size.x as usize * self.size.y as usize * 4;
        // A 32-bit DIB has no row padding. It is exclusively owned by this bitmap.
        unsafe { std::slice::from_raw_parts_mut(self.pixels.as_ptr(), len) }
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        // Deselect the owned bitmap before deleting it.
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

fn write_bgra_row(bgra: &mut [u8], rgba: &[u8]) {
    for (out, pixel) in bgra.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
        let [r, g, b, a] = [pixel[0], pixel[1], pixel[2], pixel[3]];
        out.copy_from_slice(&[
            layered_channel(b, a),
            layered_channel(g, a),
            layered_channel(r, a),
            a,
        ]);
    }
}

fn layered_channel(encoded: u8, alpha: u8) -> u8 {
    if alpha == 0 {
        return 0;
    }
    if alpha == 255 {
        return encoded;
    }
    // Bevy blends in linear light. The Win32 DIB expects premultiplied sRGB bytes.
    let a = f32::from(alpha) / 255.0;
    let encoded = f32::from(encoded) / 255.0;
    let linear = if encoded <= 0.04045 {
        encoded / 12.92
    } else {
        ((encoded + 0.055) / 1.055).powf(2.4)
    };
    let straight = (linear / a).min(1.0);
    let encoded = if straight <= 0.0031308 {
        straight * 12.92
    } else {
        1.055 * straight.powf(1.0 / 2.4) - 0.055
    };
    (encoded * f32::from(alpha)).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layered_resize_edges_match_the_painted_border() {
        let size = UVec2::new(12, 10);
        let mut pixels = vec![0; (size.x * size.y * 4) as usize];
        let rect = RECT {
            left: 0,
            top: 0,
            right: size.x as i32,
            bottom: size.y as i32,
        };
        paint_resize_border(&mut pixels, size, 2);

        for (x, y, edge) in [
            (1, 1, Some(HTTOPLEFT)),
            (6, 1, Some(HTTOP)),
            (10, 1, Some(HTTOPRIGHT)),
            (1, 5, Some(HTLEFT)),
            (6, 5, None),
            (10, 5, Some(HTRIGHT)),
            (1, 8, Some(HTBOTTOMLEFT)),
            (6, 8, Some(HTBOTTOM)),
            (10, 8, Some(HTBOTTOMRIGHT)),
        ] {
            assert_eq!(resize_hit_test(POINT { x, y }, rect, 2), edge);
            let alpha = pixels[((y as u32 * size.x + x as u32) * 4 + 3) as usize];
            assert_eq!(alpha != 0, edge.is_some());
        }
        assert_eq!(resize_hit_test(POINT { x: 1, y: 1 }, rect, 0), None);
    }

    #[test]
    fn layered_pixels_use_premultiplied_bgra() {
        let mut output = [0; 12];
        write_bgra_row(
            &mut output,
            &[255, 100, 1, 0, 5, 10, 15, 255, 188, 0, 0, 128],
        );
        assert_eq!(output, [0, 0, 0, 0, 15, 10, 5, 255, 0, 0, 128, 128]);
    }

    #[test]
    fn restore_preserves_the_client_size_and_later_resizes_work() {
        let mut target = LayeredTarget::new(Entity::PLACEHOLDER, true, false);
        let original = UVec2::new(420, 340);
        let minimized = UVec2::new(160, 28);
        let resized = UVec2::new(640, 480);
        target.size = original;
        assert_eq!(target.requested_size(minimized, None), None);
        assert_eq!(target.physical_size(), Some([420, 340]));
        assert_eq!(
            target.requested_size(minimized, Some(original)),
            Some(original)
        );
        assert_eq!(
            target.requested_size(resized, Some(original)),
            Some(resized)
        );
    }

    #[test]
    fn layered_readback_waits_for_the_gpu_before_accepting_another_frame() {
        let mut state = ReadbackState {
            enabled: true,
            ..default()
        };
        assert!(state.begin());
        assert!(!state.begin());
        assert!(!state.begin());
        assert!(state.complete());
        assert!(state.begin());
    }

    #[test]
    fn resize_and_minimize_pause_readback_until_the_old_copy_finishes() {
        let mut target = LayeredTarget::new(Entity::PLACEHOLDER, true, false);
        let original = UVec2::new(420, 340);
        let resized = UVec2::new(640, 480);
        let state = Arc::new(Mutex::new(ReadbackState {
            enabled: true,
            ..default()
        }));
        target.size = original;
        target.readback = Some(ReadbackRequest {
            entity: Entity::PLACEHOLDER,
            state: state.clone(),
        });
        assert!(state.lock().unwrap().begin());

        target.pixels = Some(vec![255]);
        assert!(!target.can_replace_readback(resized));
        assert!(target.pixels.is_none());
        assert_eq!(target.physical_size(), Some(original.to_array()));
        assert!(!state.lock().unwrap().complete());
        assert!(target.can_replace_readback(resized));

        assert!(!target.can_replace_readback(original));
        assert!(state.lock().unwrap().begin());
        target.pause_readback();
        assert!(!state.lock().unwrap().complete());
        assert!(!state.lock().unwrap().begin());
        assert!(!target.can_replace_readback(original));
        assert!(state.lock().unwrap().begin());

        drop(target);
        assert!(!state.lock().unwrap().complete());
        assert!(!state.lock().unwrap().begin());
    }
}
