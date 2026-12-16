//! Added by STORE Code to gpui_platform_windows 0.3.0 (Apache-2.0).
//!
//! The vsync thread used to invalidate every window on every screen refresh.
//! Now it does so only while frames are wanted or input is arriving, and for a
//! short while after. Otherwise it ticks slowly, which still notices a lost
//! graphics device and picks up anything that asked for no frame.
use parking_lot::{Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::UI::WindowsAndMessaging::{
    WM_ACTIVATE, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_KEYFIRST, WM_KEYLAST, WM_MOUSEFIRST,
    WM_MOUSELAST, WM_SHOWWINDOW, WM_SIZE,
};

/// Keep the full rate this long after the last request or input.
const LINGER: Duration = Duration::from_millis(500);
/// Time between ticks while nothing is wanted.
const IDLE_TICK: Duration = Duration::from_millis(250);

pub(crate) static DEMAND: FrameDemand = FrameDemand::new();

pub(crate) struct FrameDemand {
    last: Mutex<Option<Instant>>,
    changed: Condvar,
}

impl FrameDemand {
    const fn new() -> Self {
        Self {
            last: Mutex::new(None),
            changed: Condvar::new(),
        }
    }

    /// Ask for frames at the full rate from now on.
    pub(crate) fn request(&self) {
        *self.last.lock() = Some(Instant::now());
        self.changed.notify_all();
    }

    /// Return at once while frames are wanted. Otherwise wait for a request or
    /// the next idle tick.
    pub(crate) fn wait(&self) {
        let mut last = self.last.lock();
        if last.is_none_or(|at| at.elapsed() >= LINGER) {
            self.changed.wait_for(&mut last, IDLE_TICK);
        }
    }
}

/// Messages that are likely to change what a window shows.
pub(crate) fn is_activity(message: u32) -> bool {
    // Pointer, touch and touchpad messages, WM_NCPOINTERUPDATE to DM_POINTERHITTEST.
    const POINTER: std::ops::RangeInclusive<u32> = 0x0241..=0x0250;
    matches!(
        message,
        WM_ACTIVATE | WM_SHOWWINDOW | WM_SIZE | WM_DPICHANGED | WM_DISPLAYCHANGE
    ) || (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&message)
        || (WM_KEYFIRST..=WM_KEYLAST).contains(&message)
        || POINTER.contains(&message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{WM_KEYDOWN, WM_MOUSEWHEEL, WM_PAINT, WM_TIMER};

    #[test]
    fn idle_waits_and_a_request_restores_the_full_rate() {
        let demand = FrameDemand::new();
        let start = Instant::now();
        demand.wait();
        assert!(start.elapsed() >= IDLE_TICK / 2);

        demand.request();
        let start = Instant::now();
        for _ in 0..50 {
            demand.wait();
        }
        assert!(start.elapsed() < IDLE_TICK);
    }

    #[test]
    fn a_request_ends_an_idle_wait_early() {
        let demand = FrameDemand::new();
        std::thread::scope(|scope| {
            let waiter = scope.spawn(|| {
                while demand.last.lock().is_none() {
                    demand.wait();
                }
            });
            std::thread::sleep(Duration::from_millis(20));
            demand.request();
            waiter.join().unwrap();
        });
    }

    #[test]
    fn input_counts_as_activity_and_painting_does_not() {
        assert!(is_activity(WM_KEYDOWN) && is_activity(WM_MOUSEWHEEL) && is_activity(WM_SIZE));
        assert!(!is_activity(WM_PAINT) && !is_activity(WM_TIMER));
    }
}
