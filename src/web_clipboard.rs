use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Blob, CanvasRenderingContext2d, Clipboard, ClipboardItem, HtmlCanvasElement, js_sys,
};

fn clipboard() -> Option<Clipboard> {
    let window = web_sys::window()?;
    window
        .is_secure_context()
        .then(|| window.navigator().clipboard())
        .filter(|clipboard| !clipboard.is_undefined())
}

pub(super) fn copy_image(image: &egui::ColorImage) {
    let Some(clipboard) = clipboard().filter(|clipboard| has_method(clipboard, "write")) else {
        bevy::log::warn_once!("egui-bevy image copying requires the browser Clipboard API");
        return;
    };
    let Some((width, height, rgba)) = super::platform_output::image_rgba(image) else {
        bevy::log::warn!("egui-bevy could not copy an invalid image");
        return;
    };

    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    if let Err(error) = encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&rgba))
    {
        bevy::log::warn!("egui-bevy could not encode a clipboard image: {error}");
        return;
    }
    match png_clipboard_item(&png) {
        Ok(item) => {
            let write = clipboard.write(&js_sys::Array::of1(&item));
            spawn_local(async move {
                if let Err(error) = JsFuture::from(write).await {
                    bevy::log::warn!("egui-bevy could not write a clipboard image: {error:?}");
                }
            });
        }
        Err(error) => bevy::log::warn!("egui-bevy could not create a clipboard image: {error:?}"),
    }
}

fn png_clipboard_item(png: &[u8]) -> Result<ClipboardItem, JsValue> {
    let mime = "image/png";
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(png));
    let blob = Blob::new_with_u8_array_sequence_and_options(&parts, &options)?;
    let data = js_sys::Object::new();
    js_sys::Reflect::set(&data, &JsValue::from_str(mime), &blob)?;
    ClipboardItem::new_with_record_from_str_to_blob_promise(&data)
}

pub(super) fn request_paste(deliver: impl FnOnce(egui::Event) + 'static) {
    let Some(clipboard) = clipboard() else {
        return;
    };
    if has_method(&clipboard, "read") {
        let read = clipboard.read();
        spawn_local(async move {
            let event = match JsFuture::from(read).await {
                Ok(items) => event_from_items(js_sys::Array::from(&items)).await,
                Err(_) => read_text(&clipboard).await,
            };
            if let Some(event) = event {
                deliver(event);
            }
        });
    } else if has_method(&clipboard, "readText") {
        let read = clipboard.read_text();
        spawn_local(async move {
            if let Some(event) = text_event(read).await {
                deliver(event);
            }
        });
    }
}

fn has_method(clipboard: &Clipboard, name: &str) -> bool {
    js_sys::Reflect::get(clipboard, &JsValue::from_str(name)).is_ok_and(|value| value.is_function())
}

async fn read_text(clipboard: &Clipboard) -> Option<egui::Event> {
    if !has_method(clipboard, "readText") {
        return None;
    }
    text_event(clipboard.read_text()).await
}

async fn text_event(promise: js_sys::Promise) -> Option<egui::Event> {
    let text = JsFuture::from(promise).await.ok()?.as_string()?;
    (!text.is_empty()).then_some(egui::Event::Paste(text))
}

async fn event_from_items(items: js_sys::Array) -> Option<egui::Event> {
    let items: Vec<_> = items
        .iter()
        .filter_map(|item| item.dyn_into::<ClipboardItem>().ok())
        .collect();
    for item in &items {
        if item.types().includes(&JsValue::from_str("text/plain"), 0)
            && let Ok(blob) = JsFuture::from(item.get_type("text/plain")).await
            && let Ok(blob) = blob.dyn_into::<Blob>()
            && let Some(event) = text_event(blob.text()).await
        {
            return Some(event);
        }
    }
    for item in &items {
        for mime in item.types().iter().filter_map(|value| value.as_string()) {
            if mime.starts_with("image/")
                && let Ok(blob) = JsFuture::from(item.get_type(&mime)).await
                && let Ok(blob) = blob.dyn_into::<Blob>()
                && let Some(event) = image_event(blob).await
            {
                return Some(event);
            }
        }
    }
    None
}

pub(super) async fn image_event(blob: Blob) -> Option<egui::Event> {
    let window = web_sys::window()?;
    let canvas = window
        .document()?
        .create_element("canvas")
        .ok()?
        .dyn_into::<HtmlCanvasElement>()
        .ok()?;
    let ctx = canvas
        .get_context("2d")
        .ok()??
        .dyn_into::<CanvasRenderingContext2d>()
        .ok()?;
    let bitmap = JsFuture::from(window.create_image_bitmap_with_blob(&blob).ok()?)
        .await
        .ok()?
        .dyn_into::<web_sys::ImageBitmap>()
        .ok()?;
    let (width, height) = (bitmap.width(), bitmap.height());
    canvas.set_width(width);
    canvas.set_height(height);
    let drawn = ctx.draw_image_with_image_bitmap(&bitmap, 0.0, 0.0);
    bitmap.close();
    drawn.ok()?;
    let rgba = ctx
        .get_image_data(0.0, 0.0, f64::from(width), f64::from(height))
        .ok()?
        .data();
    super::platform_output::rgba_paste_event([width as usize, height as usize], &rgba.0)
}
