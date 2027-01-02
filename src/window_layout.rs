use egui::{Context, Id, InnerResponse, Rect, Ui, Window};

#[cfg(any(target_arch = "wasm32", test))]
use {
    egui::{AreaState, Pos2, Vec2},
    serde::{Deserialize, Serialize},
};

pub(super) fn show<R>(
    context: &Context,
    id: Id,
    window: Window<'_>,
    bounds: Option<Rect>,
    body_open: bool,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> Option<InnerResponse<Option<R>>> {
    let window = window.id(id);
    #[cfg(any(target_arch = "wasm32", test))]
    if let Some(screen) = context.data(|data| data.get_temp::<ScreenLayout>(orientation_id())) {
        return show_oriented(
            context,
            id,
            window,
            bounds,
            body_open,
            screen.orientation,
            add_contents,
        );
    }
    #[cfg(not(any(target_arch = "wasm32", test)))]
    let _ = (bounds, body_open);
    window.show(context, add_contents)
}

#[cfg(any(target_arch = "wasm32", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Orientation {
    Portrait,
    Landscape,
}

#[cfg(any(target_arch = "wasm32", test))]
#[derive(Clone, Copy)]
struct ScreenLayout {
    orientation: Orientation,
    size: [u32; 2],
    waiting_for_resize: Option<Orientation>,
}

#[cfg(any(target_arch = "wasm32", test))]
fn orientation_id() -> Id {
    Id::unique("egui-bevy-screen-layout")
}

#[cfg(any(target_arch = "wasm32", test))]
fn observe_orientation(context: &Context, orientation: Orientation, size: [u32; 2]) {
    if size.contains(&0) {
        return;
    }

    let id = orientation_id();
    let waiting = context.data_mut(|data| {
        let canvas_orientation = if size[0] > size[1] {
            Orientation::Landscape
        } else {
            Orientation::Portrait
        };
        if let Some(mut previous) = data.get_temp::<ScreenLayout>(id)
            && previous.orientation != orientation
            && previous.size == size
            && canvas_orientation != orientation
            && previous.waiting_for_resize != Some(orientation)
        {
            // The browser can report rotation before Bevy receives the canvas resize.
            // Check again on the next frame for fixed-size canvases as well.
            previous.waiting_for_resize = Some(orientation);
            data.insert_temp(id, previous);
            return true;
        }

        data.insert_temp(
            id,
            ScreenLayout {
                orientation,
                size,
                waiting_for_resize: None,
            },
        );
        false
    });
    if waiting {
        context.request_repaint();
    }
}

#[cfg(any(target_arch = "wasm32", test))]
#[derive(Clone, Copy, Deserialize, Serialize)]
struct Placement {
    position: Pos2,
    expanded_size: Option<Vec2>,
}

#[cfg(any(target_arch = "wasm32", test))]
#[derive(Clone, Copy, Default, Deserialize, Serialize)]
struct Placements {
    initial: Option<Placement>,
    portrait: Option<Placement>,
    landscape: Option<Placement>,
}

#[cfg(any(target_arch = "wasm32", test))]
impl Placements {
    fn for_orientation(&mut self, orientation: Orientation) -> &mut Option<Placement> {
        match orientation {
            Orientation::Portrait => &mut self.portrait,
            Orientation::Landscape => &mut self.landscape,
        }
    }
}

#[cfg(any(target_arch = "wasm32", test))]
#[derive(Clone, Copy)]
struct Restore {
    orientation: Orientation,
    placement: Option<Placement>,
    position_frame: u64,
    size_frame: Option<u64>,
}

#[cfg(any(target_arch = "wasm32", test))]
fn show_oriented<R>(
    context: &Context,
    window_id: Id,
    mut window: Window<'_>,
    bounds: Option<Rect>,
    body_open: bool,
    orientation: Orientation,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> Option<InnerResponse<Option<R>>> {
    let id = window_id.with("egui-bevy-orientation-placements");
    let frame = context.cumulative_frame_nr();
    let mut restore = context.data_mut(|data| {
        if let Some(restore) = data.get_temp::<Restore>(id)
            && restore.orientation == orientation
        {
            return restore;
        }
        let mut placements = data.get_persisted::<Placements>(id).unwrap_or_default();
        let placement = placements
            .for_orientation(orientation)
            .or(placements.initial);
        Restore {
            orientation,
            placement,
            position_frame: frame,
            size_frame: None,
        }
    });

    if let Some(placement) = restore.placement
        && placement.position.is_finite()
    {
        let bounds = bounds.unwrap_or_else(|| context.content_rect());
        let size = placement
            .expanded_size
            .filter(|size| size.is_finite() && size.min_elem() > 0.0)
            .map(|size| size.min(bounds.size()));
        if restore.position_frame == frame {
            if body_open
                && let Some(size) = size
                && let Some(mut area) = AreaState::load(context, window_id)
                && let Some(layer) =
                    context.memory(|memory| memory.layer_ids().find(|layer| layer.id == window_id))
            {
                // egui constrains the position using the area size before laying out its contents.
                area.size = Some(size);
                context.memory_mut(|memory| memory.areas_mut().set_state(layer, area));
            }
            window = window.current_pos(placement.position);
        }
        if body_open
            && restore.size_frame.is_none_or(|applied| applied == frame)
            && let Some(size) = size
        {
            // Seed egui's existing resize state during the restore frame.
            window = window.default_size(size).min_size(size).max_size(size);
        }
    }

    let response = window.show(context, add_contents);
    if let Some(shown) = &response
        && let Some(position) = AreaState::load(context, window_id).and_then(|area| area.pivot_pos)
        && position.is_finite()
    {
        let rect = shown.response.rect;
        let expanded_size =
            (body_open && shown.inner.is_some() && rect.is_positive() && rect.is_finite())
                .then(|| rect.size());
        if expanded_size.is_some() {
            restore.size_frame.get_or_insert(frame);
        }
        context.data_mut(|data| {
            let placements = data.get_persisted_mut_or_default::<Placements>(id);
            let initial = placements.initial.get_or_insert(Placement {
                position,
                expanded_size,
            });
            initial.expanded_size = initial.expanded_size.or(expanded_size);
            let previous = placements.for_orientation(orientation);
            let expanded_size =
                expanded_size.or(previous.and_then(|placement| placement.expanded_size));
            *previous = Some(Placement {
                position,
                expanded_size,
            });
        });
    }
    context.data_mut(|data| data.insert_temp(id, restore));
    response
}

#[cfg(target_arch = "wasm32")]
pub(super) use browser::{orientation_target, update_orientation};

#[cfg(target_arch = "wasm32")]
mod browser {
    use egui::Context;
    use wasm_bindgen::{JsCast, JsValue};
    use web_sys::{EventTarget, Window, js_sys::Reflect};

    use super::{Orientation, observe_orientation};

    fn screen_orientation(window: &Window) -> Option<JsValue> {
        let screen = Reflect::get(window, &JsValue::from_str("screen")).ok()?;
        Reflect::get(&screen, &JsValue::from_str("orientation")).ok()
    }

    pub(crate) fn orientation_target(window: &Window) -> Option<EventTarget> {
        screen_orientation(window)?.dyn_into().ok()
    }

    pub(crate) fn update_orientation(context: &Context, size: [u32; 2]) {
        let Some(window) = web_sys::window() else {
            return;
        };
        if window.navigator().max_touch_points() <= 0 {
            return;
        }

        let orientation = screen_orientation(&window)
            .and_then(|orientation| Reflect::get(&orientation, &JsValue::from_str("type")).ok())
            .and_then(|kind| match kind.as_string()?.as_str() {
                "portrait-primary" | "portrait-secondary" => Some(Orientation::Portrait),
                "landscape-primary" | "landscape-secondary" => Some(Orientation::Landscape),
                _ => None,
            })
            .or_else(|| {
                // Older mobile browsers expose the rotation through window.orientation.
                match Reflect::get(&window, &JsValue::from_str("orientation"))
                    .ok()?
                    .as_f64()?
                {
                    0.0 | 180.0 | -180.0 => Some(Orientation::Portrait),
                    90.0 | -90.0 | 270.0 => Some(Orientation::Landscape),
                    _ => None,
                }
            });
        if let Some(orientation) = orientation {
            observe_orientation(context, orientation, size);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{RawInput, Sense, ViewportBuilder, ViewportId, pos2, vec2};

    const PORTRAIT_SIZE: [u32; 2] = [420, 740];
    const LANDSCAPE_SIZE: [u32; 2] = [740, 420];

    fn render(
        context: &Context,
        embedded: bool,
        orientation: Orientation,
        requested: Option<Rect>,
    ) -> (Rect, Id) {
        let size = match orientation {
            Orientation::Portrait => PORTRAIT_SIZE,
            Orientation::Landscape => LANDSCAPE_SIZE,
        };
        observe_orientation(context, orientation, size);
        let viewport = ViewportId::from_hash_of("orientation layout test");
        let id = Id::unique(viewport);
        let mut result = None;
        let output = context.run_pass(
            RawInput {
                screen_rect: Some(Rect::from_min_size(
                    Pos2::ZERO,
                    vec2(size[0] as f32, size[1] as f32),
                )),
                ..Default::default()
            },
            |ctx| {
                let window = if embedded {
                    Window::from_viewport(
                        viewport,
                        ViewportBuilder::default().with_title("Inspector"),
                    )
                } else {
                    Window::new("Inspector")
                };
                let mut window =
                    window.default_rect(Rect::from_min_size(pos2(40.0, 50.0), vec2(230.0, 180.0)));
                if let Some(rect) = requested {
                    window = window
                        .current_pos(rect.min)
                        .min_size(rect.size())
                        .max_size(rect.size());
                }
                if let Some(shown) = show(ctx, id, window, None, true, |ui| {
                    ui.allocate_exact_size(ui.available_size(), Sense::hover());
                    ui.make_persistent_id("notes")
                }) && let Some(notes_id) = shown.inner
                {
                    result = Some((shown.response.rect, notes_id));
                }
            },
        );
        output.drop_without_applying_deltas();
        result.expect("the window has a body")
    }

    #[test]
    fn portrait_and_landscape_layouts_restore_on_rotation_and_reload() {
        for embedded in [false, true] {
            let context = Context::default();
            let (_, notes_id) = render(&context, embedded, Orientation::Portrait, None);
            let (initial, _) = render(&context, embedded, Orientation::Portrait, None);
            let portrait_request = Rect::from_min_size(pos2(50.0, 110.0), vec2(280.0, 320.0));
            let (portrait, _) = render(
                &context,
                embedded,
                Orientation::Portrait,
                Some(portrait_request),
            );
            assert_eq!(portrait, portrait_request);

            let (first_landscape, landscape_notes_id) =
                render(&context, embedded, Orientation::Landscape, None);
            assert_eq!(first_landscape, initial);
            assert_eq!(landscape_notes_id, notes_id);
            let landscape_request = Rect::from_min_size(pos2(490.0, 95.0), vec2(180.0, 190.0));
            let (landscape, _) = render(
                &context,
                embedded,
                Orientation::Landscape,
                Some(landscape_request),
            );
            assert_eq!(landscape, landscape_request);

            assert_eq!(
                render(&context, embedded, Orientation::Portrait, None),
                (portrait, notes_id)
            );
            assert_eq!(
                render(&context, embedded, Orientation::Landscape, None),
                (landscape, notes_id)
            );
            assert_eq!(
                render(&context, embedded, Orientation::Landscape, None),
                (landscape, notes_id)
            );

            let memory = context.memory(|memory| ron::to_string(memory).unwrap());
            let restarted = Context::default();
            restarted.memory_mut(|memory_slot| *memory_slot = ron::from_str(&memory).unwrap());
            assert_eq!(
                render(&restarted, embedded, Orientation::Portrait, None),
                (portrait, notes_id)
            );
            assert_eq!(
                render(&restarted, embedded, Orientation::Landscape, None),
                (landscape, notes_id)
            );
        }
    }

    #[test]
    fn waits_for_canvas_resize_and_uses_screen_orientation_with_the_keyboard_open() {
        let context = Context::default();
        let current = || {
            context.data(|data| {
                data.get_temp::<ScreenLayout>(orientation_id())
                    .unwrap()
                    .orientation
            })
        };
        observe_orientation(&context, Orientation::Portrait, PORTRAIT_SIZE);
        observe_orientation(&context, Orientation::Landscape, PORTRAIT_SIZE);
        assert_eq!(current(), Orientation::Portrait);
        observe_orientation(&context, Orientation::Landscape, LANDSCAPE_SIZE);
        assert_eq!(current(), Orientation::Landscape);

        observe_orientation(&context, Orientation::Portrait, PORTRAIT_SIZE);
        observe_orientation(&context, Orientation::Portrait, [PORTRAIT_SIZE[0], 280]);
        assert_eq!(current(), Orientation::Portrait);
    }
}
