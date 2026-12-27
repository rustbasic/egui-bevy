use bevy::math::UVec2;
use std::{mem::size_of, ptr::null};
use windows_sys::{
    Win32::{
        Foundation::{HWND, POINT, WPARAM},
        Graphics::Gdi::InvalidateRect,
        UI::{
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::{TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent},
            WindowsAndMessaging::{
                GWL_STYLE, GetPropW, GetWindowLongPtrW, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT,
                HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IsZoomed, RemovePropW, SetPropW,
                WM_CANCELMODE, WM_EXITSIZEMOVE, WM_MOUSEMOVE, WM_NCLBUTTONDOWN, WM_NCMOUSELEAVE,
                WM_NCMOUSEMOVE, WM_STYLECHANGED, WS_THICKFRAME,
            },
        },
    },
    core::{PCWSTR, w},
};

const HIGHLIGHT_PROPERTY: PCWSTR = w!("egui-bevy.layered-resize-highlight");
// The low byte holds the Windows resize hit-test code.
const DRAGGING: usize = 1 << 8;
const MUTED: [u8; 3] = [148, 139, 132];
const ACCENT: [u8; 3] = [249, 181, 94];
const STROKE_ALPHA: u8 = 176;

pub(super) struct ResizeFrame {
    size: UVec2,
    stroke: u32,
    edge: u32,
    grip: u32,
}

impl ResizeFrame {
    pub(super) fn for_window(hwnd: HWND, size: UVec2) -> Option<Self> {
        if !can_resize(hwnd) {
            return None;
        }
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        Some(Self::new(size, if dpi == 0 { 96 } else { dpi }))
    }

    fn new(size: UVec2, dpi: u32) -> Self {
        let half = size.min_element() / 2;
        Self {
            size,
            stroke: ((dpi + 48) / 96).max(1).min(half),
            edge: (6 * dpi).div_ceil(96).min(half),
            grip: (18 * dpi).div_ceil(96).min(half),
        }
    }

    pub(super) fn hit_test(&self, point: POINT) -> Option<u32> {
        let (Ok(x), Ok(y)) = (u32::try_from(point.x), u32::try_from(point.y)) else {
            return None;
        };
        if x >= self.size.x || y >= self.size.y {
            return None;
        }
        if x >= self.size.x - self.grip && y >= self.size.y - self.grip {
            return Some(HTBOTTOMRIGHT);
        }
        let left = x < self.edge;
        let right = x >= self.size.x - self.edge;
        let top = y < self.edge;
        let bottom = y >= self.size.y - self.edge;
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

    pub(super) fn paint(&self, bgra: &mut [u8], highlight: u32) {
        let [left, top, right, bottom] = match highlight {
            HTLEFT => [true, false, false, false],
            HTTOP => [false, true, false, false],
            HTRIGHT => [false, false, true, false],
            HTBOTTOM => [false, false, false, true],
            HTTOPLEFT => [true, true, false, false],
            HTTOPRIGHT => [false, true, true, false],
            HTBOTTOMLEFT => [true, false, false, true],
            HTBOTTOMRIGHT => [false, false, true, true],
            _ => [false; 4],
        }
        .map(|active| if active { ACCENT } else { MUTED });
        let stroke_bytes = self.stroke as usize * 4;
        let edge_bytes = self.edge as usize * 4;
        let row_bytes = self.size.x as usize * 4;
        for (y, row) in bgra.chunks_exact_mut(row_bytes).enumerate() {
            let y = y as u32;
            let bottom_grip = y >= self.size.y - self.grip;
            if y < self.edge || y >= self.size.y - self.edge {
                enable_mouse_hit(row);
            } else {
                let right_bytes = if bottom_grip {
                    self.grip as usize * 4
                } else {
                    edge_bytes
                };
                enable_mouse_hit(&mut row[..edge_bytes]);
                enable_mouse_hit(&mut row[row_bytes - right_bytes..]);
            }
            if y < self.stroke {
                paint_stroke(row, top);
            } else if y >= self.size.y - self.stroke {
                paint_stroke(row, bottom);
            } else {
                paint_stroke(&mut row[..stroke_bytes], left);
                paint_stroke(&mut row[row_bytes - stroke_bytes..], right);
            }

            if bottom_grip {
                let color = if highlight == HTBOTTOMRIGHT {
                    ACCENT
                } else {
                    MUTED
                };
                self.paint_grip_row(row, y, color);
            }
        }
    }

    fn paint_grip_row(&self, row: &mut [u8], y: u32, color: [u8; 3]) {
        // Use the same 18-point layout as the grip hit target, with inset diagonal strokes.
        let scale = self.grip as f32 / 18.0;
        let ty = (self.size.y as f32 - y as f32 - 0.5) / scale;
        for x in self.size.x - self.grip..self.size.x {
            let tx = (self.size.x as f32 - x as f32 - 0.5) / scale;
            if tx.min(ty) < 3.0 || tx.max(ty) > 14.0 {
                continue;
            }
            let distance = (tx + ty - 12.0).abs().min((tx + ty - 17.0).abs());
            let coverage = (0.5 * scale + 0.5 - distance * scale * std::f32::consts::FRAC_1_SQRT_2)
                .clamp(0.0, 1.0);
            let offset = x as usize * 4;
            blend_stroke(
                &mut row[offset..offset + 4],
                color,
                (coverage * STROKE_ALPHA as f32).round() as u8,
            );
        }
    }
}

pub(super) fn can_resize(hwnd: HWND) -> bool {
    unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_THICKFRAME != 0 && IsZoomed(hwnd) == 0 }
}

fn enable_mouse_hit(pixels: &mut [u8]) {
    // Windows skips zero-alpha pixels. Keep the rest of the drag target almost transparent.
    for pixel in pixels.chunks_exact_mut(4) {
        pixel[3] = pixel[3].max(1);
    }
}

fn paint_stroke(pixels: &mut [u8], color: [u8; 3]) {
    for pixel in pixels.chunks_exact_mut(4) {
        blend_stroke(pixel, color, STROKE_ALPHA);
    }
}

fn blend_stroke(pixel: &mut [u8], color: [u8; 3], alpha: u8) {
    let alpha = u16::from(alpha);
    for (channel, color) in pixel[..3].iter_mut().zip(color) {
        *channel = ((u16::from(color) * alpha + u16::from(*channel) * (255 - alpha)) / 255) as u8;
    }
    pixel[3] = (alpha + u16::from(pixel[3]) * (255 - alpha) / 255) as u8;
}

pub(super) fn highlight(hwnd: HWND) -> u32 {
    (feedback(hwnd) & !DRAGGING) as u32
}

pub(super) fn update_feedback(hwnd: HWND, message: u32, hit: WPARAM) {
    if !matches!(
        message,
        WM_NCMOUSEMOVE
            | WM_NCLBUTTONDOWN
            | WM_MOUSEMOVE
            | WM_NCMOUSELEAVE
            | WM_EXITSIZEMOVE
            | WM_CANCELMODE
            | WM_STYLECHANGED
    ) {
        return;
    }
    let previous = feedback(hwnd);
    let resizing = previous & DRAGGING != 0;
    let on_edge = (HTLEFT..=HTBOTTOMRIGHT).contains(&(hit as u32));
    let next = match message {
        WM_NCMOUSEMOVE if !resizing && on_edge => hit,
        WM_NCMOUSEMOVE | WM_MOUSEMOVE | WM_NCMOUSELEAVE if !resizing => 0,
        WM_NCLBUTTONDOWN if on_edge => hit | DRAGGING,
        WM_EXITSIZEMOVE => previous & !DRAGGING,
        WM_CANCELMODE | WM_STYLECHANGED => 0,
        _ => return,
    };
    if previous == next {
        return;
    }
    if next == 0 {
        clear_feedback(hwnd);
    } else {
        unsafe { SetPropW(hwnd, HIGHLIGHT_PROPERTY, next as isize) };
        if previous == 0 || message == WM_EXITSIZEMOVE {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_NONCLIENT | TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            unsafe { TrackMouseEvent(&mut track) };
        }
    }
    // Let winit schedule a redraw when the highlighted edge changes, also in reactive modes.
    if (previous & !DRAGGING) != (next & !DRAGGING) {
        unsafe { InvalidateRect(hwnd, null(), 0) };
    }
}

fn feedback(hwnd: HWND) -> usize {
    (unsafe { GetPropW(hwnd, HIGHLIGHT_PROPERTY) }) as usize
}

pub(super) fn clear_feedback(hwnd: HWND) {
    unsafe { RemovePropW(hwnd, HIGHLIGHT_PROPERTY) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_hits_are_wider_than_the_strokes_and_cover_both_grip_lines() {
        let size = UVec2::new(64, 48);
        let frame = ResizeFrame::new(size, 96);
        let mut pixels = vec![0; (size.x * size.y * 4) as usize];
        frame.paint(&mut pixels, 0);

        for (x, y, edge, visible) in [
            (4, 4, Some(HTTOPLEFT), false),
            (32, 0, Some(HTTOP), true),
            (59, 4, Some(HTTOPRIGHT), false),
            (4, 24, Some(HTLEFT), false),
            (32, 24, None, false),
            (59, 24, Some(HTRIGHT), false),
            (4, 43, Some(HTBOTTOMLEFT), false),
            (32, 43, Some(HTBOTTOM), false),
            (size.x as i32 - 7, 42, Some(HTBOTTOMRIGHT), true),
            (size.x as i32 - 9, 42, Some(HTBOTTOMRIGHT), false),
            (size.x as i32 - 12, 42, Some(HTBOTTOMRIGHT), true),
        ] {
            assert_eq!(frame.hit_test(POINT { x, y }), edge);
            let alpha = pixels[((y as u32 * size.x + x as u32) * 4 + 3) as usize];
            assert_eq!(alpha > 1, visible);
            assert_eq!(alpha != 0, edge.is_some());
        }

        let mut highlighted = vec![0; pixels.len()];
        frame.paint(&mut highlighted, HTBOTTOMRIGHT);
        assert_ne!(pixels, highlighted);
        assert!(
            pixels
                .chunks_exact(4)
                .zip(highlighted.chunks_exact(4))
                .all(|(idle, hover)| idle[3] == hover[3])
        );
    }
}
