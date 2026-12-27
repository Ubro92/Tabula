//! Standby notifications (Windows `PowerRegisterSuspendResumeNotification`): lets the background
//! process switch the RAM LEDs off just before the PC sleeps (as Armoury Crate does: the RAM stays
//! powered in standby and keeps its last colour) and notice the wake-up at once.
//!
//! The callback runs on a system thread and the PC does not sleep until it returns, so it only sets
//! flags and waits (briefly, only when the feature is wanted) for the engine to say it is done.

use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

static WANTED: AtomicBool = AtomicBool::new(false);
static SUSPENDING: AtomicBool = AtomicBool::new(false);
static DONE: AtomicBool = AtomicBool::new(false);
static RESUMED: AtomicBool = AtomicBool::new(false);

#[cfg(any(windows, test))]
const PBT_APMSUSPEND: u32 = 0x4;
#[cfg(any(windows, test))]
const PBT_APMRESUMESUSPEND: u32 = 0x7;
#[cfg(any(windows, test))]
const PBT_APMRESUMEAUTOMATIC: u32 = 0x12;

/// Tell the callback whether the engine wants to act before sleeping (otherwise it never waits).
pub fn set_wanted(w: bool) {
    WANTED.store(w, SeqCst);
}

#[cfg(any(windows, test))]
fn on_event(ty: u32) {
    match ty {
        PBT_APMSUSPEND => {
            DONE.store(false, SeqCst);
            SUSPENDING.store(WANTED.load(SeqCst), SeqCst);
        }
        PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => {
            SUSPENDING.store(false, SeqCst);
            RESUMED.store(true, SeqCst);
        }
        _ => {}
    }
}

/// True while the PC is about to sleep and the engine has to act (see `suspend_done`).
pub fn suspend_pending() -> bool {
    SUSPENDING.load(SeqCst)
}

/// The engine finished its pre-sleep work: let the PC go to sleep.
pub fn suspend_done() {
    SUSPENDING.store(false, SeqCst);
    DONE.store(true, SeqCst);
}

/// True (once) after the PC woke up.
pub fn take_resumed() -> bool {
    RESUMED.swap(false, SeqCst)
}

/// Something the engine should look at right now.
pub fn event_pending() -> bool {
    SUSPENDING.load(SeqCst) || RESUMED.load(SeqCst)
}

#[cfg(windows)]
pub fn register() {
    use std::ffi::c_void;
    #[repr(C)]
    struct Params {
        callback: unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> u32,
        context: *mut c_void,
    }
    #[link(name = "powrprof")]
    extern "system" {
        fn PowerRegisterSuspendResumeNotification(flags: u32, recipient: *const Params, handle: *mut *mut c_void) -> u32;
    }
    unsafe extern "system" fn callback(_ctx: *mut c_void, ty: u32, _setting: *mut c_void) -> u32 {
        on_event(ty);
        if ty == PBT_APMSUSPEND && SUSPENDING.load(SeqCst) {
            // Windows only gives a couple of seconds before it suspends.
            for _ in 0..90 {
                if DONE.load(SeqCst) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            SUSPENDING.store(false, SeqCst);
        }
        0
    }
    const DEVICE_NOTIFY_CALLBACK: u32 = 2;
    // Windows copies the callback and context during the call, so a local is enough.
    let params = Params { callback, context: std::ptr::null_mut() };
    let mut handle: *mut c_void = std::ptr::null_mut();
    let rc = unsafe { PowerRegisterSuspendResumeNotification(DEVICE_NOTIFY_CALLBACK, &params, &mut handle) };
    if rc == 0 {
        crate::info!("standby notifications registered");
    } else {
        crate::warn!("standby notifications not available (error {rc}): relying on the clock to notice a wake-up");
    }
}

#[cfg(not(windows))]
pub fn register() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suspend_and_resume_flags() {
        set_wanted(false);
        on_event(PBT_APMSUSPEND);
        assert!(!suspend_pending(), "nothing to do when the feature is off");
        set_wanted(true);
        on_event(PBT_APMSUSPEND);
        assert!(suspend_pending() && event_pending());
        suspend_done();
        assert!(!suspend_pending());
        assert!(!take_resumed());
        on_event(PBT_APMRESUMEAUTOMATIC);
        assert!(event_pending());
        assert!(take_resumed());
        assert!(!take_resumed());
        set_wanted(false);
    }
}
