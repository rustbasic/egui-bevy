use crate::{ViewportDisplayMode, show_viewport_deferred_with_mode};
use egui::{Context, Id, Ui, ViewportBuilder, ViewportClass, ViewportId};

pub(super) const TITLE_BAR_HEIGHT: f32 = 28.0;

#[cfg(not(target_arch = "wasm32"))]
#[derive(bevy::prelude::Component)]
pub(super) struct NativeTitleBar {
    pub visible: bool,
    #[cfg(target_os = "windows")]
    pub windows_resize: Option<crate::transparent_viewport::NativeResizeFrame>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct TitleButtons {
    switch_to: Option<ViewportDisplayMode>,
    close: bool,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy)]
pub(super) struct NativeTitleRequest {
    pub visible: bool,
    pub buttons: TitleButtons,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TitleAction {
    SwitchTo(ViewportDisplayMode),
    Close,
}

/// Shows a library-managed viewport with an egui title bar in both modes.
///
/// Use this with [`crate::EguiBevyPlugin::with_shared_viewports`]. Keep `mode` and `open`
/// in the calling app. The title bar updates them on the next parent UI pass after an action.
/// `show_mode_button` controls the switch independently for each viewport. Use
/// [`ViewportBuilder::with_close_button`] to control the close button, which defaults to on.
/// The native window uses the library title bar in place of operating system decorations.
/// [`ViewportBuilder::with_resizable`] controls resizing in either mode.
/// With [`ViewportBuilder::with_transparent(true)`](ViewportBuilder::with_transparent),
/// the embedded window's background lets the parent content show through. Images and widgets
/// keep their own opacity, and the title bar remains visible when enabled.
/// On WebAssembly, the viewport stays embedded and the switch is hidden.
pub fn show_switchable_viewport(
    context: &Context,
    viewport_id: ViewportId,
    builder: ViewportBuilder,
    mode: &mut ViewportDisplayMode,
    open: &mut bool,
    show_mode_button: bool,
    callback: impl Fn(&mut Ui, ViewportClass) + Send + Sync + 'static,
) {
    match take_action(context, viewport_id) {
        Some(TitleAction::SwitchTo(next)) => *mode = next,
        Some(TitleAction::Close) => *open = false,
        None => {}
    }

    #[cfg(target_arch = "wasm32")]
    let current_mode = ViewportDisplayMode::Embedded;
    #[cfg(not(target_arch = "wasm32"))]
    let current_mode = *mode;
    if !*open || builder.visible == Some(false) {
        return;
    }

    let show_title = builder.decorations.unwrap_or(true)
        && builder.title_shown.unwrap_or(true)
        && builder.titlebar_shown.unwrap_or(true);
    let buttons = TitleButtons {
        switch_to: (show_mode_button && !cfg!(target_arch = "wasm32")).then_some(
            match current_mode {
                ViewportDisplayMode::Embedded => ViewportDisplayMode::Deferred,
                ViewportDisplayMode::Deferred => ViewportDisplayMode::Embedded,
            },
        ),
        close: builder.close_button.unwrap_or(true),
    };

    if current_mode == ViewportDisplayMode::Embedded {
        let transparent = builder.transparent == Some(true);
        let title = builder
            .title
            .as_deref()
            .or(builder.app_id.as_deref())
            .unwrap_or("")
            .to_owned();
        let mut window = egui::Window::from_viewport(viewport_id, builder).title_bar(false);
        if transparent {
            window = window.frame(
                egui::Frame::window(&context.global_style())
                    .fill(egui::Color32::TRANSPARENT)
                    .shadow(egui::epaint::Shadow::NONE),
            );
        }
        window.show(context, |ui| {
            if show_title {
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), TITLE_BAR_HEIGHT),
                    egui::Sense::hover(),
                );
                if transparent {
                    ui.painter()
                        .rect_filled(rect, 0.0, ui.visuals().window_fill().to_opaque());
                }
                paint_title_bar(ui, rect, &title, viewport_id, buttons);
                ui.separator();
            }
            callback(ui, ViewportClass::EmbeddedWindow);
        });
    } else {
        #[cfg(not(target_arch = "wasm32"))]
        context.data_mut(|data| {
            data.get_temp_mut_or_default::<egui::ViewportIdMap<NativeTitleRequest>>(requests_id())
                .insert(
                    viewport_id,
                    NativeTitleRequest {
                        visible: show_title,
                        buttons,
                    },
                );
        });
        show_viewport_deferred_with_mode(
            context,
            viewport_id,
            builder.with_decorations(false),
            current_mode,
            callback,
        );
    }
}

fn action_id(viewport: ViewportId) -> Id {
    Id::from(viewport).with("egui-bevy-title-action")
}

fn take_action(context: &Context, viewport: ViewportId) -> Option<TitleAction> {
    context.data_mut(|data| {
        data.remove_temp::<Option<TitleAction>>(action_id(viewport))
            .flatten()
    })
}

fn send_action(context: &Context, viewport: ViewportId, action: TitleAction) {
    context.data_mut(|data| data.insert_temp(action_id(viewport), Some(action)));
    context.request_repaint_of(ViewportId::ROOT);
}

#[cfg(not(target_arch = "wasm32"))]
fn requests_id() -> Id {
    Id::unique("egui-bevy-native-title-requests")
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn begin_frame(context: &Context, closed: &std::collections::BTreeSet<ViewportId>) {
    let previous = context.data_mut(|data| {
        data.remove_temp::<egui::ViewportIdMap<NativeTitleRequest>>(requests_id())
    });
    if let Some(previous) = previous {
        for &viewport in closed {
            if previous.contains_key(&viewport) {
                send_action(context, viewport, TitleAction::Close);
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn native_title_requests(context: &Context) -> egui::ViewportIdMap<NativeTitleRequest> {
    context.data(|data| data.get_temp(requests_id()).unwrap_or_default())
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn show_native_title_bar(
    context: &Context,
    title: &str,
    viewport_id: ViewportId,
    height: f32,
    buttons: TitleButtons,
    native_caption_drag: bool,
) -> f32 {
    let viewport = context.viewport_rect();
    egui::Area::new(Id::from(viewport_id).with("egui-bevy-title-bar"))
        .order(egui::Order::Foreground)
        .fixed_pos(viewport.min)
        .constrain_to(viewport)
        .fade_in(false)
        .show(context, |ui| {
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(viewport.width(), height), egui::Sense::hover());
            // Layered windows receive pointer input over the painted title bar.
            ui.painter()
                .rect_filled(rect, 0.0, ui.visuals().window_fill().to_opaque());
            let drag_rect = paint_title_bar(ui, rect, title, viewport_id, buttons);
            if !native_caption_drag
                && ui
                    .interact(
                        drag_rect,
                        ui.scope_id().with("move-window"),
                        egui::Sense::drag(),
                    )
                    .drag_started_by(egui::PointerButton::Primary)
            {
                context.send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
            rect.max.x - drag_rect.max.x
        })
        .inner
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn show_native_frame(
    ui: &Ui,
    viewport_id: ViewportId,
    resizable: bool,
    native_resize: Option<(bool, bool)>,
) {
    let context = ui.ctx();
    let viewport = context.viewport_rect();
    let id = Id::from(viewport_id).with("egui-bevy-native-frame");
    // AppKit handles its own borderless resize edges. Winit's drag_resize_window is unsupported there.
    let client_resize = resizable
        && native_resize.is_none()
        && cfg!(any(target_os = "windows", target_os = "linux"));
    let mut active = native_resize
        .is_some_and(|(can_resize, highlighted)| can_resize && resizable && highlighted);
    if client_resize {
        for (direction, cursor, rect) in resize_regions(viewport) {
            if !rect.is_positive() {
                continue;
            }
            let area = egui::Area::new(id.with(direction as u8))
                .order(egui::Order::Foreground)
                .fixed_pos(rect.min)
                .constrain_to(viewport)
                .default_size(rect.size())
                .fade_in(false)
                .sense(egui::Sense::drag());
            context.move_to_top(area.layer());
            let response = area
                .show(context, |ui| ui.set_min_size(rect.size()))
                .response;
            if response.hovered() || response.dragged() {
                context.set_cursor_icon(cursor);
                active = true;
            }
            if response.drag_started_by(egui::PointerButton::Primary) {
                context.send_viewport_cmd(egui::ViewportCommand::BeginResize(direction));
            }
        }
    }

    let visuals = ui.visuals();
    let color = if active {
        visuals.hyperlink_color
    } else {
        visuals
            .window_stroke
            .color
            .lerp_to_gamma(visuals.weak_text_color(), 0.4)
    };
    let stroke = egui::Stroke::new(1.0, color);
    let layer = egui::LayerId::new(egui::Order::Foreground, id);
    context.move_to_top(layer);
    let painter = egui::Painter::new(context.clone(), layer, viewport);
    painter.rect_stroke(viewport, 0.0, stroke, egui::StrokeKind::Inside);
    let show_grip =
        client_resize || (resizable && native_resize.is_some_and(|(can_resize, _)| can_resize));
    if show_grip && viewport.size().min_elem() >= 36.0 {
        for offset in [9.0, 14.0] {
            let corner = viewport.right_bottom();
            painter.line_segment(
                [
                    corner - egui::vec2(offset, 3.0),
                    corner - egui::vec2(3.0, offset),
                ],
                stroke,
            );
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn resize_regions(
    viewport: egui::Rect,
) -> [(egui::ResizeDirection, egui::CursorIcon, egui::Rect); 8] {
    use egui::{CursorIcon, Rect, ResizeDirection, pos2};

    let half = viewport.size().min_elem() / 2.0;
    let edge = 6.0_f32.min(half);
    let grip = 18.0_f32.min(half);
    let (left, top, right, bottom) = (
        viewport.min.x,
        viewport.min.y,
        viewport.max.x,
        viewport.max.y,
    );
    let rect = |x, y, max_x, max_y| Rect::from_min_max(pos2(x, y), pos2(max_x, max_y));
    [
        (
            ResizeDirection::NorthWest,
            CursorIcon::ResizeNorthWest,
            rect(left, top, left + edge, top + edge),
        ),
        (
            ResizeDirection::North,
            CursorIcon::ResizeNorth,
            rect(left + edge, top, right - edge, top + edge),
        ),
        (
            ResizeDirection::NorthEast,
            CursorIcon::ResizeNorthEast,
            rect(right - edge, top, right, top + edge),
        ),
        (
            ResizeDirection::West,
            CursorIcon::ResizeWest,
            rect(left, top + edge, left + edge, bottom - edge),
        ),
        (
            ResizeDirection::East,
            CursorIcon::ResizeEast,
            rect(right - edge, top + edge, right, bottom - grip),
        ),
        (
            ResizeDirection::SouthWest,
            CursorIcon::ResizeSouthWest,
            rect(left, bottom - edge, left + edge, bottom),
        ),
        (
            ResizeDirection::South,
            CursorIcon::ResizeSouth,
            rect(left + edge, bottom - edge, right - grip, bottom),
        ),
        (
            ResizeDirection::SouthEast,
            CursorIcon::ResizeSouthEast,
            rect(right - grip, bottom - grip, right, bottom),
        ),
    ]
}

fn paint_title_bar(
    ui: &mut Ui,
    rect: egui::Rect,
    title: &str,
    viewport_id: ViewportId,
    buttons: TitleButtons,
) -> egui::Rect {
    const GAP: f32 = 4.0;
    let count = u32::from(buttons.close) + u32::from(buttons.switch_to.is_some());
    let button_width =
        ((rect.width() - GAP * (count + 1) as f32) / count.max(1) as f32).clamp(0.0, 24.0);
    let mut right = rect.max.x;
    if button_width >= 12.0 && rect.height() >= 14.0 {
        let button_size = egui::vec2(button_width, (rect.height() - 4.0).min(24.0));
        let mut next_rect = || {
            right -= GAP + button_width;
            egui::Rect::from_min_size(
                egui::pos2(right, rect.center().y - button_size.y / 2.0),
                button_size,
            )
        };
        if buttons.close {
            let bounds = next_rect();
            let response = title_button(ui, bounds, "close-viewport", "Close window");
            let center = bounds.center();
            let stroke = icon_stroke(ui, &response);
            for slope in [-1.0, 1.0] {
                let offset = egui::vec2(4.0, slope * 4.0);
                ui.painter()
                    .line_segment([center - offset, center + offset], stroke);
            }
            if response.clicked() {
                send_action(ui.ctx(), viewport_id, TitleAction::Close);
            }
        }
        if let Some(mode) = buttons.switch_to {
            let bounds = next_rect();
            let hint = match mode {
                ViewportDisplayMode::Deferred => "Open in a separate window",
                ViewportDisplayMode::Embedded => "Return to the parent window",
            };
            let response = title_button(ui, bounds, "switch-viewport-mode", hint);
            paint_switch_icon(ui, bounds.center(), mode, icon_stroke(ui, &response));
            if response.clicked() {
                send_action(ui.ctx(), viewport_id, TitleAction::SwitchTo(mode));
            }
        }
    }

    let drag_rect = rect.with_max_x(right);
    let text_rect = drag_rect.shrink2(egui::vec2(8.0_f32.min(drag_rect.width() / 2.0), 0.0));
    if text_rect.is_positive() {
        let mut text_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(text_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        text_ui.shrink_clip_rect(text_rect);
        text_ui.add(egui::Label::new(title).truncate().selectable(false));
    }
    drag_rect
}

fn title_button(ui: &Ui, rect: egui::Rect, id: &str, hint: &str) -> egui::Response {
    let response = ui.interact(rect, ui.scope_id().with(id), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), hint));
    if response.hovered() || response.is_pointer_button_down_on() || response.has_focus() {
        let visuals = ui.style().interact(&response);
        ui.painter()
            .rect_filled(rect, visuals.corner_radius, visuals.weak_bg_fill);
    }
    response.on_hover_text(hint)
}

fn icon_stroke(ui: &Ui, response: &egui::Response) -> egui::Stroke {
    egui::Stroke::new(1.35, ui.style().interact(response).fg_stroke.color)
}

fn paint_switch_icon(ui: &Ui, center: egui::Pos2, mode: ViewportDisplayMode, stroke: egui::Stroke) {
    let pos = |x: f32, y: f32| center + egui::vec2(x - 8.0, y - 8.0);
    ui.painter().add(egui::Shape::line(
        vec![
            pos(7.5, 3.5),
            pos(2.5, 3.5),
            pos(2.5, 13.5),
            pos(12.5, 13.5),
            pos(12.5, 8.5),
        ],
        stroke,
    ));
    let arrow = egui::Stroke::new(1.45, ui.visuals().hyperlink_color);
    ui.painter()
        .line_segment([pos(7.0, 9.0), pos(14.0, 2.0)], arrow);
    let head = match mode {
        ViewportDisplayMode::Deferred => vec![pos(10.0, 2.0), pos(14.0, 2.0), pos(14.0, 6.0)],
        ViewportDisplayMode::Embedded => vec![pos(7.0, 5.0), pos(7.0, 9.0), pos(11.0, 9.0)],
    };
    ui.painter().add(egui::Shape::line(head, arrow));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_transparency_removes_only_the_window_background() {
        let frame_fill = egui::Color32::from_rgb(25, 70, 120);
        let content_fill = egui::Color32::from_rgb(180, 60, 35);
        for transparent in [false, true] {
            let context = Context::default();
            context.global_style_mut(|style| {
                style.visuals.window_fill = frame_fill;
                style.visuals.window_shadow = egui::epaint::Shadow::NONE;
                style.animation_time = 0.0;
            });
            let viewport_id = ViewportId::from_hash_of("transparent frame test");
            let draw = || {
                let mut output = context.run_ui(egui::RawInput::default(), |ui| {
                    let mut mode = ViewportDisplayMode::Embedded;
                    let mut open = true;
                    show_switchable_viewport(
                        ui.ctx(),
                        viewport_id,
                        ViewportBuilder::default()
                            .with_title("Preview")
                            .with_decorations(false)
                            .with_transparent(transparent),
                        &mut mode,
                        &mut open,
                        false,
                        move |ui, _| {
                            let (rect, _) = ui
                                .allocate_exact_size(egui::vec2(100.0, 60.0), egui::Sense::hover());
                            ui.painter().rect_filled(rect, 0.0, content_fill);
                        },
                    );
                });
                output.textures_delta.clear();
                output.shapes
            };
            draw();
            let shapes = draw();
            let has_fill = |color| {
                shapes.iter().any(
                    |shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == color),
                )
            };
            assert_eq!(has_fill(frame_fill), !transparent);
            assert!(has_fill(content_fill));
        }
    }

    #[cfg(any(target_os = "windows", target_os = "linux"))]
    #[test]
    fn native_frame_grip_captures_resize_only_when_enabled() {
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 200.0));
        for (resizable, pos, expected) in [
            (
                true,
                egui::pos2(310.0, 190.0),
                Some(egui::ResizeDirection::SouthEast),
            ),
            (
                true,
                egui::pos2(160.0, 3.0),
                Some(egui::ResizeDirection::North),
            ),
            (true, egui::pos2(200.0, 100.0), None),
            (false, egui::pos2(310.0, 190.0), None),
        ] {
            let context = Context::default();
            let frame = |events| {
                let mut output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(bounds),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        ui.allocate_rect(bounds, egui::Sense::drag());
                        show_native_frame(ui, ViewportId::ROOT, resizable, None);
                    },
                );
                output.textures_delta.clear();
                output
            };
            frame(vec![]);
            frame(vec![egui::Event::PointerMoved(pos)]);
            let output = frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }]);
            let command = output.viewport_output[&ViewportId::ROOT]
                .commands
                .iter()
                .find_map(|command| match command {
                    egui::ViewportCommand::BeginResize(direction) => Some(*direction),
                    _ => None,
                });
            assert_eq!(command, expected, "pointer at {pos:?}");
        }
    }

    #[test]
    fn title_switch_and_close_have_separate_click_targets() {
        let context = Context::default();
        let viewport = ViewportId::from_hash_of("title bar test");
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 100.0));
        let frame = |buttons, events| {
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(bounds),
                    events,
                    ..Default::default()
                },
                |ui| {
                    paint_title_bar(
                        ui,
                        bounds.with_max_y(TITLE_BAR_HEIGHT),
                        "Preview",
                        viewport,
                        buttons,
                    );
                },
            );
            output.textures_delta.clear();
        };
        let deferred = Some(ViewportDisplayMode::Deferred);
        let embedded = Some(ViewportDisplayMode::Embedded);
        for (switch_to, close, x, expected) in [
            (
                deferred,
                true,
                276.0,
                Some(TitleAction::SwitchTo(ViewportDisplayMode::Deferred)),
            ),
            (deferred, true, 304.0, Some(TitleAction::Close)),
            (
                embedded,
                false,
                304.0,
                Some(TitleAction::SwitchTo(ViewportDisplayMode::Embedded)),
            ),
            (None, false, 304.0, None),
        ] {
            let buttons = TitleButtons { switch_to, close };
            let pos = egui::pos2(x, TITLE_BAR_HEIGHT / 2.0);
            frame(buttons, vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(
                    buttons,
                    vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
            assert_eq!(take_action(&context, viewport), expected);
        }
    }
}
