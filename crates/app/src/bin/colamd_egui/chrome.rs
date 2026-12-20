//! Native window chrome that egui cannot reach: the rounded corners Windows 11
//! gives to decorated windows but not to a borderless one.
//!
//! This is the workspace's one platform `unsafe` island: Win32 has no safe
//! binding for these calls, and the alternative (turning decorations back on)
//! brings the light title bar the window was built to avoid.

/// Applies the native chrome to this process's main window once it is shown.
/// Returns whether it landed, so the caller can retry on the next frame; off
/// Windows there is nothing to wait for.
#[cfg(not(windows))]
pub fn apply() -> bool {
    true
}

#[cfg(windows)]
pub use win::apply;

#[cfg(windows)]
mod win {
    use std::ffi::c_void;

    type Hwnd = isize;

    /// `DWMWA_WINDOW_CORNER_PREFERENCE`, Windows 11 only.
    const CORNER_PREFERENCE: u32 = 33;
    /// `DWMWCP_ROUND`.
    const ROUND: u32 = 2;
    /// `GWL_EXSTYLE`.
    const EXSTYLE: i32 = -20;
    /// `WS_EX_TOOLWINDOW`: winit's invisible event-target window carries it.
    const TOOLWINDOW: isize = 0x80;

    unsafe extern "system" {
        fn GetWindowLongW(hwnd: Hwnd, index: i32) -> isize;
        fn EnumWindows(callback: extern "system" fn(Hwnd, isize) -> i32, data: isize) -> i32;
        fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
        fn IsWindowVisible(hwnd: Hwnd) -> i32;
        fn GetClassNameW(hwnd: Hwnd, name: *mut u16, len: i32) -> i32;
        fn GetCurrentProcessId() -> u32;
        fn DwmSetWindowAttribute(
            hwnd: Hwnd,
            attribute: u32,
            value: *const c_void,
            size: u32,
        ) -> i32;
    }

    /// Picks the first shown top-level window of this process that is not the
    /// console or a helper, and hands it back through `data`.
    extern "system" fn main_window(hwnd: Hwnd, data: isize) -> i32 {
        let mut pid = 0;
        // SAFETY: the system passes a live `hwnd`; `pid` outlives the call.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        // SAFETY: `hwnd` is live and neither call takes a pointer.
        if pid != unsafe { GetCurrentProcessId() }
            || unsafe { IsWindowVisible(hwnd) } == 0
            || unsafe { GetWindowLongW(hwnd, EXSTYLE) } & TOOLWINDOW != 0
        {
            return 1;
        }
        let mut name = [0u16; 64];
        // SAFETY: the buffer holds 64 wide characters, which is what is passed.
        let len = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), 64) };
        let class = String::from_utf16_lossy(&name[..len.max(0) as usize]);
        if class == "ConsoleWindowClass" {
            return 1;
        }
        // SAFETY: `data` points at the caller's `Hwnd`, which lives for the
        // whole enumeration.
        unsafe { *(data as *mut Hwnd) = hwnd };
        0
    }

    /// Rounds the window's corners.
    pub fn apply() -> bool {
        let mut hwnd: Hwnd = 0;
        // SAFETY: `main_window` only writes through `data`, which points at
        // `hwnd` and outlives the enumeration.
        unsafe { EnumWindows(main_window, &mut hwnd as *mut Hwnd as isize) };
        if hwnd == 0 {
            return false;
        }
        let round = ROUND;
        // SAFETY: `hwnd` is a live top-level window of this process, and
        // `round` outlives the call.
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                CORNER_PREFERENCE,
                &round as *const u32 as *const c_void,
                std::mem::size_of::<u32>() as u32,
            );
        }
        true
    }
}
