use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, Mutex},
};

use bevy::{ecs::system::NonSendMarker, platform::time::Instant, prelude::*};
use bevy_winit::{EventLoopProxy, EventLoopProxyWrapper, WinitUserEvent};
use send_wrapper::SendWrapper;
use wasm_bindgen::{JsCast, closure::Closure};

use super::{EguiBevySet, EguiCameraUi, UiStates};

pub(super) fn install(app: &mut App) {
    app.add_systems(Update, begin_frame.before(EguiBevySet::RunUi))
        .add_systems(Update, schedule_repaint.after(EguiBevySet::RunUi));
}

#[derive(Clone)]
pub(super) struct RepaintSignal {
    proxy: EventLoopProxy<WinitUserEvent>,
    pending: Arc<Mutex<PendingRepaint>>,
}

#[derive(Default)]
struct PendingRepaint {
    deadline: Option<Instant>,
    running_ui: bool,
}

impl RepaintSignal {
    pub(super) fn attach(&self, context: &egui::Context) {
        let signal = self.clone();
        context.set_request_repaint_callback(move |request| {
            let Some(deadline) = Instant::now().checked_add(request.delay) else {
                return;
            };
            let mut pending = signal.pending.lock().unwrap();
            if pending.deadline.is_none_or(|current| deadline < current) {
                pending.deadline = Some(deadline);
                if !pending.running_ui {
                    drop(pending);
                    let _ = signal.proxy.send_event(WinitUserEvent::WakeUp);
                }
            }
        });
    }
}

fn begin_frame(
    proxy: Option<Res<EventLoopProxyWrapper>>,
    mut states: ResMut<UiStates>,
    cameras: Query<Ref<EguiCameraUi>>,
) {
    let first_frame = states.repaint.is_none();
    if first_frame {
        let Some(proxy) = proxy else { return };
        let signal = RepaintSignal {
            proxy: (**proxy).clone(),
            pending: Arc::default(),
        };
        if let Some(context) = &states.shared_context {
            signal.attach(context);
        } else {
            for window in states.windows.values() {
                signal.attach(&window.context);
            }
        }
        states.repaint = Some(signal);
    }
    let Some(signal) = &states.repaint else {
        return;
    };
    let mut pending = signal.pending.lock().unwrap();
    pending.running_ui = true;
    if pending
        .deadline
        .is_some_and(|deadline| deadline <= Instant::now())
    {
        pending.deadline = None;
    }
    drop(pending);
    for camera in &cameras {
        if first_frame || camera.is_added() {
            signal.attach(&camera.context);
        }
    }
}

fn schedule_repaint(
    _main_thread: NonSendMarker,
    states: Res<UiStates>,
    mut timer: Local<Option<SendWrapper<BrowserTimer>>>,
) {
    let Some(signal) = &states.repaint else {
        return;
    };
    let deadline = {
        let mut pending = signal.pending.lock().unwrap();
        pending.running_ui = false;
        pending.deadline
    };
    let Some(deadline) = deadline else {
        *timer = None;
        return;
    };
    if timer
        .as_ref()
        .is_some_and(|timer| timer.deadline == deadline && !timer.fired.get())
    {
        return;
    }
    *timer = BrowserTimer::new(deadline, signal.proxy.clone()).map(SendWrapper::new);
}

struct BrowserTimer {
    window: web_sys::Window,
    timeout: i32,
    deadline: Instant,
    fired: Rc<Cell<bool>>,
    _callback: Closure<dyn FnMut()>,
}

impl BrowserTimer {
    fn new(deadline: Instant, proxy: EventLoopProxy<WinitUserEvent>) -> Option<Self> {
        let window = web_sys::window()?;
        let fired = Rc::new(Cell::new(false));
        let completed = fired.clone();
        let callback = Closure::wrap(Box::new(move || {
            completed.set(true);
            let _ = proxy.send_event(WinitUserEvent::WakeUp);
        }) as Box<dyn FnMut()>);
        let delay = deadline.saturating_duration_since(Instant::now());
        // The browser timeout accepts a signed 32-bit millisecond value. A long wait
        // is scheduled in chunks and checked again when the timer wakes Bevy.
        let millis = (delay.as_secs_f64() * 1000.0).ceil() as i32;
        let timeout = window
            .set_timeout_with_callback_and_timeout_and_arguments_0(
                callback.as_ref().unchecked_ref(),
                millis,
            )
            .ok()?;
        Some(Self {
            window,
            timeout,
            deadline,
            fired,
            _callback: callback,
        })
    }
}

impl Drop for BrowserTimer {
    fn drop(&mut self) {
        self.window.clear_timeout_with_handle(self.timeout);
    }
}
