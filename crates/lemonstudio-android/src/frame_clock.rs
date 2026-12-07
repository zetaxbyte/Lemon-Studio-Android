// SPDX-License-Identifier: GPL-3.0-or-later
//! Choreographer uses the same prepared Android looper as the native event loop.

use std::ffi::{c_long, c_void};
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, Instant};

use winit::event_loop::ControlFlow;

use crate::frame::Cadence;

#[link(name = "android")]
unsafe extern "C" {
    fn AChoreographer_getInstance() -> *mut c_void;
    // API 24 is available on every supported device. Both supported ABIs have 64-bit C longs.
    fn AChoreographer_postFrameCallback(
        choreographer: *mut c_void,
        callback: extern "C" fn(c_long, *mut c_void),
        data: *mut c_void,
    );
}

#[derive(Default)]
struct Signal {
    active: AtomicBool,
    posted: AtomicBool,
    ready: AtomicBool,
    time_ns: AtomicI64,
}

extern "C" fn on_frame(time_ns: c_long, data: *mut c_void) {
    // SAFETY: request() transfers one Arc reference to this one-shot callback. The reference keeps Signal alive
    // even if the window is suspended or the shell is dropped before Android delivers the callback.
    let signal = unsafe { Arc::from_raw(data.cast::<Signal>()) };
    signal.posted.store(false, Ordering::Release);
    if signal.active.load(Ordering::Acquire) {
        signal.time_ns.store(time_ns as i64, Ordering::Relaxed);
        signal.ready.store(true, Ordering::Release);
        crate::wake();
    }
}

pub struct FrameClock {
    choreographer: Option<NonNull<c_void>>,
    signal: Arc<Signal>,
    cadence: Cadence,
    start: Instant,
}

impl FrameClock {
    pub fn new() -> Self {
        // SAFETY: android-activity prepared this thread's looper before calling android_main.
        let choreographer = NonNull::new(unsafe { AChoreographer_getInstance() });
        if choreographer.is_none() {
            log::warn!("Choreographer unavailable; using a 60 Hz deadline timer");
        }
        Self { choreographer, signal: Arc::default(), cadence: Cadence::default(), start: Instant::now() }
    }

    pub fn resume(&mut self) {
        self.cadence.reset();
        self.start = Instant::now();
        self.signal.active.store(true, Ordering::Release);
    }

    pub fn pause(&self) {
        self.signal.active.store(false, Ordering::Release);
        self.signal.ready.store(false, Ordering::Release);
    }

    pub fn request(&self) {
        let Some(choreographer) = self.choreographer else { return };
        if self.signal.active.load(Ordering::Acquire) && !self.signal.posted.swap(true, Ordering::AcqRel) {
            let signal = Arc::into_raw(self.signal.clone()).cast_mut().cast();
            // SAFETY: the instance belongs to this looper thread and on_frame consumes exactly the reference above.
            unsafe { AChoreographer_postFrameCallback(choreographer.as_ptr(), on_frame, signal) };
        }
    }

    pub fn due(&mut self, now: Instant) -> bool {
        let time_ns = if self.choreographer.is_some() {
            if !self.signal.ready.swap(false, Ordering::AcqRel) {
                return false;
            }
            self.signal.time_ns.load(Ordering::Relaxed)
        } else {
            now.saturating_duration_since(self.start).as_nanos().min(i64::MAX as u128) as i64
        };
        self.cadence.due(time_ns)
    }

    pub fn control_flow(&self) -> ControlFlow {
        if self.choreographer.is_some() {
            ControlFlow::Wait
        } else {
            ControlFlow::WaitUntil(self.start + Duration::from_nanos(self.cadence.next().max(0) as u64))
        }
    }
}

impl Drop for FrameClock {
    fn drop(&mut self) {
        self.pause();
    }
}
