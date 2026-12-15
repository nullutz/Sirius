//! Only arm a one-shot deadline while this output has pending work and its
//! cadence differs from the global compositor clock. The clock still wakes
//! us first on earlier ticks so we can recheck the output and DRR period.
use super::*;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows::Win32::{
    Foundation::HANDLE,
    System::Threading::{
        CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateEventW, CreateWaitableTimerExW, SetEvent,
        SetWaitableTimer, TIMER_ALL_ACCESS,
    },
};

// Auto-reset event shared between UI and worker. Never pass a raw handle
// across threads or close it while the worker may still be waiting.
pub(super) struct Signal(Option<OwnedHandle>);

impl Default for Signal {
    fn default() -> Self {
        // SAFETY: successful creation returns a fresh, uniquely owned handle.
        Self(
            unsafe { CreateEventW(None, false, false, None) }
                .ok()
                .map(|h| unsafe { OwnedHandle::from_raw_handle(h.0) }),
        )
    }
}

impl Signal {
    pub fn interrupt(&self) {
        if let Some(event) = &self.0 {
            let _ = unsafe { SetEvent(HANDLE(event.as_raw_handle())) };
        }
    }
}

#[derive(Default)]
pub(super) struct Timer {
    handle: Option<OwnedHandle>,
    unavailable: bool,
}

impl Timer {
    pub fn available(&mut self) -> bool {
        if self.handle.is_none() && !self.unavailable {
            self.handle = unsafe {
                CreateWaitableTimerExW(
                    None,
                    None,
                    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                    TIMER_ALL_ACCESS.0,
                )
            }
            .ok()
            .map(|h| unsafe { OwnedHandle::from_raw_handle(h.0) });
            self.unavailable = self.handle.is_none();
        }
        !self.unavailable
    }

    pub fn wait(&mut self, signal: &Signal, deadline: Option<Instant>, fallback: Duration) {
        let mut handles = [HANDLE::default(); 2];
        let mut count = 0;
        if let Some(h) = &signal.0 {
            handles[count] = HANDLE(h.as_raw_handle());
            count += 1;
        }
        let mut armed = false;
        if let (Some(when), Some(timer)) = (deadline, &self.handle) {
            let handle = HANDLE(timer.as_raw_handle());
            let Some(left) = when.checked_duration_since(Instant::now()) else {
                return;
            };
            // Negative relative deadlines in units of 100 ns. Period zero
            // means this timer cannot repeatedly wake an idle desktop.
            let due = -(left.as_nanos().div_ceil(100).max(1) as i64);
            if unsafe { SetWaitableTimer(handle, &due, 0, None, None, false) }.is_ok() {
                handles[count] = handle;
                count += 1;
                armed = true;
            } else {
                self.unavailable = true;
            }
        }
        // Also bound the first wait on a new target if the compositor
        // itself is asleep or running at a much lower frequency.
        let timeout = (fallback.as_micros() * 3).div_ceil(2000).clamp(1, 40) as u32;
        let tick = unsafe {
            DCompositionWaitForCompositorClock((count > 0).then_some(&handles[..count]), timeout)
        };
        if tick == u32::MAX {
            if armed {
                self.unavailable = true;
            }
            thread::sleep(fallback);
        }
    }
}
