use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
const CONFIRM_CLOSE: &str = "confirm-native-window-close";

pub(super) fn show(ui: &mut egui::Ui) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let id = egui::Id::unique(CONFIRM_CLOSE);
        let mut enabled = ui
            .ctx()
            .data(|data| data.get_temp::<bool>(id))
            .unwrap_or_default();
        if ui
            .checkbox(&mut enabled, "Confirm before closing a native window")
            .changed()
        {
            ui.ctx().data_mut(|data| data.insert_temp(id, enabled));
        }
    }

    let pasted_id = ui.make_persistent_id("pasted-image");
    if let Some(image) = ui.input(|input| {
        input.events.iter().rev().find_map(|event| match event {
            egui::Event::PasteImage(image) => Some(image.clone()),
            _ => None,
        })
    }) {
        let texture = ui
            .ctx()
            .load_texture("Pasted image", image, egui::TextureOptions::LINEAR);
        ui.ctx()
            .data_mut(|data| data.insert_temp(pasted_id, texture));
    }

    ui.collapsing("Clipboard and links", |ui| {
        let screenshot_id = ui.make_persistent_id("clipboard-screenshot");
        let screenshot = ui
            .ctx()
            .data(|data| data.get_temp::<Arc<egui::ColorImage>>(screenshot_id));
        ui.horizontal_wrapped(|ui| {
            if ui.button("Capture screenshot").clicked() {
                let ctx = ui.ctx().clone();
                ui.ctx().request_screenshot(move |image| {
                    ctx.data_mut(|data| data.insert_temp(screenshot_id, image));
                    ctx.request_repaint();
                });
            }
            if ui
                .add_enabled(screenshot.is_some(), egui::Button::new("Copy screenshot"))
                .clicked()
                && let Some(screenshot) = screenshot
            {
                ui.ctx().copy_image((*screenshot).clone());
            }
        });
        ui.label("Paste a clipboard image into this window with Ctrl+V or ⌘V.");
        if let Some(texture) = ui
            .ctx()
            .data(|data| data.get_temp::<egui::TextureHandle>(pasted_id))
        {
            ui.add(egui::Image::new(&texture).max_size(egui::vec2(260.0, 150.0)));
        }
        ui.add(
            egui::Hyperlink::from_label_and_url(
                "egui-bevy on GitHub",
                "https://github.com/rustbasic/egui-bevy",
            )
            .open_in_new_tab(true),
        );
    });
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn confirm_close(ctx: &egui::Context) {
    let enabled =
        ctx.data(|data| data.get_temp::<bool>(egui::Id::unique(CONFIRM_CLOSE))) == Some(true);
    let id = egui::Id::from(ctx.viewport_id()).with("confirm-close-dialog");
    if enabled && ctx.input(|input| input.viewport().close_requested()) {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        ctx.data_mut(|data| data.insert_temp(id, true));
    }
    if ctx.data(|data| data.get_temp::<bool>(id)) != Some(true) {
        return;
    }

    let dialog = egui::Modal::new(id).show(ctx, |ui| {
        ui.heading("Close this viewport?");
        ui.horizontal(|ui| {
            if ui.button("Keep open").clicked() {
                ui.close();
            }
            ui.button("Close viewport").clicked()
        })
        .inner
    });
    if dialog.inner {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
    if dialog.inner || dialog.should_close() {
        ctx.data_mut(|data| data.insert_temp(id, false));
    }
}
