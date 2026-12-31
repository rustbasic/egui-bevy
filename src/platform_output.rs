use bevy::clipboard::Clipboard;

pub(super) fn handle(clipboard: &mut Clipboard, commands: &[egui::OutputCommand]) {
    for command in commands {
        match command {
            egui::OutputCommand::CopyText(text) => {
                let _ = clipboard.set_text(text.clone());
            }
            egui::OutputCommand::CopyImage(image) => copy_image(clipboard, image),
            egui::OutputCommand::OpenUrl(url) => open_url(url),
            egui::OutputCommand::TextSelectionSettled(_) => {}
        }
    }
}

#[cfg(any(target_arch = "wasm32", unix, windows))]
pub(super) fn image_rgba(image: &egui::ColorImage) -> Option<(u32, u32, Vec<u8>)> {
    let [width, height] = image.resolution();
    if width == 0 || height == 0 || width.checked_mul(height)? != image.pixels().len() {
        return None;
    }
    let width = u32::try_from(width).ok()?;
    let height = u32::try_from(height).ok()?;
    let rgba = image
        .pixels()
        .iter()
        .flat_map(|pixel| pixel.to_srgba_unmultiplied())
        .collect();
    Some((width, height, rgba))
}

#[cfg(all(not(target_arch = "wasm32"), any(unix, windows)))]
fn copy_image(clipboard: &mut Clipboard, image: &egui::ColorImage) {
    use bevy::{
        asset::RenderAssetUsages,
        image::Image,
        render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    };

    let Some((width, height, rgba)) = image_rgba(image) else {
        bevy::log::warn!("egui-bevy could not copy an invalid image");
        return;
    };
    let image = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD,
    );
    if let Err(error) = clipboard.set_image(&image) {
        bevy::log::warn!("egui-bevy could not copy an image: {error}");
    }
}

#[cfg(target_arch = "wasm32")]
fn copy_image(_: &mut Clipboard, image: &egui::ColorImage) {
    super::web_clipboard::copy_image(image);
}

#[cfg(not(any(target_arch = "wasm32", unix, windows)))]
fn copy_image(_: &mut Clipboard, _: &egui::ColorImage) {
    bevy::log::warn_once!("egui-bevy image clipboard is unavailable on this platform");
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn paste(clipboard: &mut Clipboard) -> Option<egui::Event> {
    if let Some(Ok(text)) = clipboard.fetch_text().poll_result()
        && !text.is_empty()
    {
        return Some(egui::Event::Paste(text));
    }

    #[cfg(any(unix, windows))]
    {
        let image = clipboard.fetch_image().ok()?;
        let size = [image.width() as usize, image.height() as usize];
        rgba_paste_event(size, image.data.as_deref()?)
    }
    #[cfg(not(any(unix, windows)))]
    None
}

#[cfg(any(target_arch = "wasm32", unix, windows))]
pub(super) fn rgba_paste_event([width, height]: [usize; 2], rgba: &[u8]) -> Option<egui::Event> {
    if width == 0 || height == 0 || width.checked_mul(height)?.checked_mul(4)? != rgba.len() {
        return None;
    }
    Some(egui::Event::PasteImage(std::sync::Arc::new(
        egui::ColorImage::from_rgba_unmultiplied([width, height], rgba),
    )))
}

#[cfg(not(target_arch = "wasm32"))]
fn open_url(url: &egui::OpenUrl) {
    if let Err(error) = webbrowser::open(&url.url) {
        bevy::log::warn!("egui-bevy could not open a link: {error}");
    }
}

#[cfg(target_arch = "wasm32")]
fn open_url(url: &egui::OpenUrl) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let base = window
        .document()
        .and_then(|document| document.base_uri().ok().flatten());
    let parsed = match base {
        Some(base) => web_sys::Url::new_with_base(&url.url, &base),
        None => web_sys::Url::new(&url.url),
    };
    let Ok(parsed) = parsed else {
        return;
    };
    if !matches!(parsed.protocol().as_str(), "http:" | "https:") {
        return;
    }
    let address = parsed.href();
    let result = if url.new_tab {
        window
            .open_with_url_and_target_and_features(&address, "_blank", "noopener")
            .map(|_| ())
    } else {
        window.location().set_href(&address)
    };
    if let Err(error) = result {
        bevy::log::warn!("egui-bevy could not open a link: {error:?}");
    }
}
