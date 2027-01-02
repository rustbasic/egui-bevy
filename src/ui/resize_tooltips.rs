use egui::{AreaState, Context, Id, Order};

pub(super) fn hide_during_window_resize(context: &Context) {
    let Some(dragged) = context
        .dragged_id()
        .and_then(|id| context.read_response(id))
    else {
        return;
    };

    // Both regular and Embedded windows use egui's Window edge and corner widgets.
    let edge_drag_id = Id::unique(dragged.layer_id).with("edge_drag");
    if ![
        "left",
        "right",
        "top",
        "bottom",
        "left_top",
        "right_top",
        "left_bottom",
        "right_bottom",
    ]
    .iter()
    .any(|edge| edge_drag_id.with(edge) == dragged.id)
    {
        return;
    }

    // A tooltip can be submitted before the window is drawn. Clear its layer after layout.
    let layers = context.memory(|memory| memory.areas().visible_layer_ids());
    for layer in layers
        .into_iter()
        .filter(|layer| layer.order == Order::Tooltip)
    {
        context.graphics_mut(|graphics| {
            if let Some(paint) = graphics.get_mut(layer) {
                *paint = Default::default();
            }
        });
        if let Some(mut area) = AreaState::load(context, layer.id)
            && area.interactable
        {
            area.interactable = false;
            context.memory_mut(|memory| memory.areas_mut().set_state(layer, area));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{
        Color32, Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Sense, TouchDeviceId,
        TouchId, TouchPhase, ViewportBuilder, ViewportId, Window, pos2, vec2,
    };

    #[test]
    fn mouse_and_touch_resizing_hides_tooltips_until_release() {
        let tooltip_fill = Color32::from_rgb(226, 41, 150);
        for embedded in [false, true] {
            for touch in [false, true] {
                let context = Context::default();
                let viewport = ViewportId::from_hash_of("resizable preview");
                let window_id = Id::unique(viewport);
                let mut time = 0.0;
                let mut frame = |events| {
                    time += 0.2;
                    let output = context.run_pass(
                        RawInput {
                            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                            time: Some(time),
                            events,
                            ..Default::default()
                        },
                        |ctx| {
                            ctx.root_ui(|ui| {
                                // Keep a tooltip submitted even when egui's own hover checks would hide it.
                                ui.label("Root help").show_tooltip_ui(|ui| {
                                    let (rect, _) =
                                        ui.allocate_exact_size(vec2(24.0, 18.0), Sense::hover());
                                    ui.painter().rect_filled(rect, 0.0, tooltip_fill);
                                });
                            });
                            let window = if embedded {
                                Window::from_viewport(
                                    viewport,
                                    ViewportBuilder::default().with_title("Preview"),
                                )
                            } else {
                                Window::new("Preview")
                            };
                            window
                                .id(window_id)
                                .default_pos(pos2(200.0, 160.0))
                                .default_size(vec2(160.0, 120.0))
                                .show(ctx, |ui| {
                                    ui.allocate_exact_size(ui.available_size(), Sense::hover());
                                });
                            hide_during_window_resize(ctx);
                        },
                    );
                    let tooltip_visible = output.shapes.iter().any(|shape| {
                        matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == tooltip_fill)
                    });
                    output.drop_without_applying_deltas();
                    let bounds = context
                        .memory(|memory| memory.area_rect(window_id))
                        .unwrap();
                    (bounds, tooltip_visible)
                };

                frame(vec![]);
                let (before, visible) = frame(vec![]);
                assert!(visible);
                let corner = before.right_bottom() - vec2(1.0, 1.0);
                assert!(frame(vec![Event::PointerMoved(corner)]).1);

                let events = |pos, phase, pointer_event| {
                    let mut events = Vec::new();
                    if touch {
                        events.push(Event::Touch {
                            device_id: TouchDeviceId(0),
                            id: TouchId(0),
                            phase,
                            pos,
                            force: None,
                        });
                    }
                    events.push(pointer_event);
                    events
                };
                let button = |pos, pressed| Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                };
                assert!(!frame(events(corner, TouchPhase::Start, button(corner, true))).1);
                let end = corner + vec2(35.0, 25.0);
                assert!(!frame(events(end, TouchPhase::Move, Event::PointerMoved(end))).1);
                let (resized, visible) = frame(vec![]);
                assert!(
                    resized.width() > before.width() && resized.height() > before.height(),
                    "window went from {before:?} to {resized:?} for embedded={embedded}, touch={touch}"
                );
                assert!(!visible);

                let mut release = events(end, TouchPhase::End, button(end, false));
                if touch {
                    release.push(Event::PointerGone);
                }
                assert!(frame(release).1);
            }
        }
    }
}
