//! Windows pointer hook for tablet data dropped by winit (such as the pen barrel button).
//!
//! winit 0.30 drops `POINTER_PEN_INFO::penFlags` (`PEN_FLAG_BARREL`) on Windows and turns pen
//! inputs into `WindowEvent::Touch`, mapping them to `PointerButton::Primary`. Windows Ink also
//! does not update `GetAsyncKeyState(VK_RBUTTON)` for stylus barrel buttons. This thread-local
//! `WH_GETMESSAGE` hook inspects `WM_POINTER*` messages on the UI thread's message queue to
//! track the physical barrel button state.

#![allow(unsafe_code, clippy::upper_case_acronyms)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

struct State {
    pointer: Option<u32>,
    tracker: crate::barrel::Tracker,
    repaint: Option<Arc<dyn Fn() + Send + Sync>>,
}
static STATE: Mutex<State> = Mutex::new(State { pointer: None, tracker: crate::barrel::Tracker::new(), repaint: None });

/// Consume edge/contact flags once per native UI frame.
pub fn take_barrel() -> crate::barrel::Report {
    STATE.lock().unwrap_or_else(|p| p.into_inner()).tracker.take()
}

static BARREL_DOWN: AtomicBool = AtomicBool::new(false);

#[repr(C)]
struct POINT {
    x: i32,
    y: i32,
}

#[repr(C)]
struct MSG {
    hwnd: *mut std::ffi::c_void,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    pt: POINT,
}

#[repr(C)]
struct POINTER_INFO {
    pointer_type: u32,
    pointer_id: u32,
    frame_id: u32,
    pointer_flags: u32,
    source_device: *mut std::ffi::c_void,
    hwnd_target: *mut std::ffi::c_void,
    pt_pixel_location: POINT,
    pt_himetric_location: POINT,
    pt_pixel_location_raw: POINT,
    pt_himetric_location_raw: POINT,
    dw_time: u32,
    history_count: u32,
    input_data: i32,
    dw_key_states: u32,
    performance_count: u64,
    button_change_type: i32,
}

#[repr(C)]
struct POINTER_PEN_INFO {
    pointer_info: POINTER_INFO,
    pen_flags: u32,
    pen_mask: u32,
    pressure: u32,
    rotation: u32,
    tilt_x: i32,
    tilt_y: i32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn SetWindowsHookExW(
        id_hook: i32,
        lpfn: unsafe extern "system" fn(i32, usize, isize) -> isize,
        h_mod: *mut std::ffi::c_void,
        dw_thread_id: u32,
    ) -> *mut std::ffi::c_void;
    fn UnhookWindowsHookEx(hhk: *mut std::ffi::c_void) -> i32;
    fn CallNextHookEx(hhk: *mut std::ffi::c_void, n_code: i32, w_param: usize, l_param: isize) -> isize;
    fn GetPointerPenInfo(pointer_id: u32, pen_info: *mut POINTER_PEN_INFO) -> i32;
    fn GetPointerPenInfoHistory(pointer_id: u32, entries_count: *mut u32, pen_info: *mut POINTER_PEN_INFO) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
}

const WH_GETMESSAGE: i32 = 3;
const WM_POINTERUPDATE: u32 = 0x0245;
const WM_POINTERDOWN: u32 = 0x0246;
const WM_POINTERUP: u32 = 0x0247;
const WM_POINTERLEAVE: u32 = 0x024A;

/// `PEN_FLAG_BARREL` (winuser.h): the barrel button of the pen is pressed.
pub const PEN_FLAG_BARREL: u32 = 0x00000001;

/// `POINTER_MESSAGE_FLAG_SECONDBUTTON` (winuser.h): the secondary action button is pressed.
pub const POINTER_FLAG_SECONDBUTTON: u32 = 0x00000020;

/// Pure decode of whether the stylus barrel button is pressed.
///
/// Plain tip contact sets `POINTER_FLAG_INCONTACT` (`0x0004`) and optionally `POINTER_FLAG_FIRSTBUTTON`
/// (`0x0010`), which must never be confused with the barrel button (`POINTER_FLAG_SECONDBUTTON`, `0x0020`).
pub fn is_barrel_pressed(pen_flags: Option<u32>, pointer_message_flags: u32) -> bool {
    let second_button = (pointer_message_flags & POINTER_FLAG_SECONDBUTTON) != 0;
    match pen_flags {
        Some(pen) => (pen & PEN_FLAG_BARREL) != 0 || second_button,
        None => second_button,
    }
}

/// Windows returns newest first; bound the history scratch space before asking for it.
fn pen_history(pointer_id: u32, current: POINTER_PEN_INFO) -> Vec<POINTER_PEN_INFO> {
    let count = current.pointer_info.history_count;
    if !(2..=256).contains(&count) {
        return vec![current];
    }
    // SAFETY: this FFI output structure contains only integers, pointers and POINT values;
    // zero initializes every field, and Windows writes at most the supplied capacity.
    let mut frames: Vec<POINTER_PEN_INFO> = (0..count).map(|_| unsafe { std::mem::zeroed() }).collect();
    let mut read = count;
    // SAFETY: frames has count initialized, correctly aligned elements and lives through the
    // call; read advertises exactly that writable capacity. No borrowed output escapes.
    let ok = unsafe { GetPointerPenInfoHistory(pointer_id, &mut read, frames.as_mut_ptr()) };
    if ok == 0 || read == 0 || read > count {
        return vec![current];
    }
    frames.truncate(read as usize);
    frames
}

unsafe extern "system" fn get_msg_proc(code: i32, w_param: usize, l_param: isize) -> isize {
    // PM_REMOVE only: PeekMessage(PM_NOREMOVE) must not consume the same edge repeatedly.
    if code == 0 && w_param == 1 && l_param != 0 {
        // SAFETY: WH_GETMESSAGE's HC_ACTION callback receives a valid MSG pointer.
        let msg = unsafe { &*(l_param as *const MSG) };
        let pointer_id = (msg.w_param & 0xFFFF) as u32;
        let mut state = STATE.lock().unwrap_or_else(|p| p.into_inner());
        let changed = match msg.message {
            WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP => {
                // SAFETY: a properly sized, zero-initialized output lives through the OS call;
                // the pointer identifier is from the message being removed on this UI thread.
                let info = unsafe {
                    let mut info: POINTER_PEN_INFO = std::mem::zeroed();
                    (GetPointerPenInfo(pointer_id, &mut info) != 0).then_some(info)
                };
                if let Some(info) = info {
                    state.pointer = Some(pointer_id);
                    let frames = pen_history(pointer_id, info);
                    for (index, info) in frames.iter().enumerate().rev() {
                        let flags = info.pointer_info.pointer_flags | if index == 0 { (msg.w_param >> 16) as u32 } else { 0 };
                        let held = is_barrel_pressed(Some(info.pen_flags), flags) || info.pointer_info.button_change_type == 3;
                        let contact = flags & 0x10000 != 0 || (index == 0 && msg.message == WM_POINTERDOWN);
                        let tipless = info.pen_mask & 1 != 0 && info.pressure == 0;
                        if flags & 0x8000 != 0 {
                            state.tracker.clear();
                        } else {
                            state.tracker.observe(held, contact, tipless, info.pointer_info.dw_time);
                        }
                    }
                    true
                } else if state.pointer == Some(pointer_id) {
                    let held = is_barrel_pressed(None, (msg.w_param >> 16) as u32);
                    let contact = msg.message == WM_POINTERDOWN;
                    state.tracker.observe(held, contact, false, msg.time);
                    true
                } else {
                    false
                }
            }
            WM_POINTERLEAVE if state.pointer == Some(pointer_id) => {
                state.pointer = None;
                state.tracker.leave();
                true
            }
            0x024C if state.pointer == Some(pointer_id) => {
                state.pointer = None;
                state.tracker.clear();
                true
            }
            0x0008 => {
                state.pointer = None;
                state.tracker.clear();
                true
            }
            _ => false,
        };
        BARREL_DOWN.store(state.tracker.held(), Ordering::Relaxed);
        let wake = changed.then(|| state.repaint.clone()).flatten();
        drop(state);
        if let Some(wake) = wake {
            wake();
        }
    }
    // SAFETY: forwarding the original hook arguments; Win32 ignores the first parameter.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, w_param, l_param) }
}

/// Keeps the thread-local pointer message hook installed; dropping it removes the hook.
/// Main-thread only (not `Send`).
pub struct Monitor {
    hook: *mut std::ffi::c_void,
}

impl Monitor {
    /// Installs the thread-local pointer message hook on the UI thread.
    pub fn install() -> Result<Self, crate::Error> {
        Self::install_with_repaint(|| {})
    }

    /// Wake the native event loop even for a driver click with no winit pointer event.
    pub fn install_with_repaint(repaint: impl Fn() + Send + Sync + 'static) -> Result<Self, crate::Error> {
        // SAFETY: GetCurrentThreadId has no preconditions. SetWindowsHookExW installs
        // a thread-specific WH_GETMESSAGE hook on the calling thread's message queue
        // using our extern "system" callback.
        let hook = unsafe {
            let thread_id = GetCurrentThreadId();
            SetWindowsHookExW(WH_GETMESSAGE, get_msg_proc, std::ptr::null_mut(), thread_id)
        };
        if hook.is_null() {
            return Err(crate::Error::Platform("SetWindowsHookExW returned null".into()));
        }
        STATE.lock().unwrap_or_else(|p| p.into_inner()).repaint = Some(Arc::new(repaint));
        Ok(Self { hook })
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        // SAFETY: `self.hook` is the non-null handle returned by `SetWindowsHookExW`,
        // unhooked exactly once here on the thread that created it.
        unsafe {
            UnhookWindowsHookEx(self.hook);
        }
        BARREL_DOWN.store(false, Ordering::Relaxed);
        let mut state = STATE.lock().unwrap_or_else(|p| p.into_inner());
        state.pointer = None;
        state.tracker.clear();
        state.repaint = None;
    }
}

/// Returns true if the stylus barrel button is physically pressed.
pub fn is_barrel_button_down() -> bool {
    BARREL_DOWN.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const POINTER_FLAG_INCONTACT: u32 = 0x0004;
    const POINTER_FLAG_FIRSTBUTTON: u32 = 0x0010;

    #[test]
    fn plain_pen_contact_is_not_treated_as_barrel() {
        // Plain tip touch on digitizer: INCONTACT is set, first button may be set, no barrel flag.
        assert!(!is_barrel_pressed(Some(0), POINTER_FLAG_INCONTACT));
        assert!(!is_barrel_pressed(Some(0), POINTER_FLAG_INCONTACT | POINTER_FLAG_FIRSTBUTTON));
        assert!(!is_barrel_pressed(None, POINTER_FLAG_INCONTACT));
    }

    #[test]
    fn pen_barrel_flag_is_detected() {
        assert!(is_barrel_pressed(Some(PEN_FLAG_BARREL), 0));
        assert!(is_barrel_pressed(Some(PEN_FLAG_BARREL), POINTER_FLAG_INCONTACT));
    }

    #[test]
    fn pointer_message_second_button_is_detected() {
        assert!(is_barrel_pressed(None, POINTER_FLAG_SECONDBUTTON));
        assert!(is_barrel_pressed(Some(0), POINTER_FLAG_SECONDBUTTON));
        assert!(is_barrel_pressed(Some(0), POINTER_FLAG_INCONTACT | POINTER_FLAG_SECONDBUTTON));
    }
}
