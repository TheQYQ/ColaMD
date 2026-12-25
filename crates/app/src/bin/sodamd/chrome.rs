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
#[derive(Clone, Copy, Debug)]
pub enum PrintError {
    Shell,
}

/// Asks the platform shell to print a PDF using its registered print handler.
#[cfg(not(windows))]
pub fn print_pdf(_path: &std::path::Path) -> Result<(), std::io::Error> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "system printing is unavailable; export PDF instead",
    ))
}

#[cfg(target_os = "linux")]
pub fn pid_alive(pid: u32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(all(not(windows), not(target_os = "linux")))]
pub fn pid_alive(pid: u32) -> bool {
    pid == std::process::id()
}

#[cfg(windows)]
pub use win::{apply, pid_alive, print_pdf};

#[cfg(windows)]
mod win {
    use std::ffi::{OsStr, c_void};
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    type Hwnd = isize;

    /// `DWMWA_WINDOW_CORNER_PREFERENCE`, Windows 11 only.
    const CORNER_PREFERENCE: u32 = 33;
    /// `DWMWCP_ROUND`.
    const ROUND: u32 = 2;
    /// `GWL_EXSTYLE`.
    const EXSTYLE: i32 = -20;
    /// `WS_EX_TOOLWINDOW`: winit's invisible event-target window carries it.
    const TOOLWINDOW: i32 = 0x80;

    /// `PROCESS_QUERY_LIMITED_INFORMATION`.
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    /// `STILL_ACTIVE`.
    const STILL_ACTIVE: u32 = 259;

    unsafe extern "system" {
        fn GetWindowLongW(hwnd: Hwnd, index: i32) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn GetExitCodeProcess(handle: isize, code: *mut u32) -> i32;
        fn CloseHandle(handle: isize) -> i32;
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
        fn ShellExecuteW(
            hwnd: Hwnd,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> isize;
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

    fn wide(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn strip_verbatim_prefix(path: &Path) -> std::borrow::Cow<'_, OsStr> {
        let s = path.as_os_str();
        if let Some(text) = s.to_str()
            && let Some(rest) = text.strip_prefix(r"\\?\")
            && !rest.starts_with(r"UNC\")
            && !rest.starts_with(r"unc\")
        {
            return std::borrow::Cow::Owned(OsStr::new(rest).to_os_string());
        }
        std::borrow::Cow::Borrowed(s)
    }

    /// Returns whether the process with `pid` appears to still be running.
    pub fn pid_alive(pid: u32) -> bool {
        if pid == 0 {
            return false;
        }
        // SAFETY: OpenProcess returns 0 on failure or a live handle owned by us,
        // which we close before returning.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle == 0 {
            return false;
        }
        let mut code = 0u32;
        // SAFETY: `handle` is live and `code` outlives the call.
        let ok = unsafe { GetExitCodeProcess(handle, &mut code) };
        // SAFETY: `handle` is owned by this function and closed once.
        unsafe { CloseHandle(handle) };
        ok != 0 && code == STILL_ACTIVE
    }

    /// ShellExecute returns a value <= 32 when no print handler accepted.
    pub fn print_pdf(path: &Path) -> Result<(), super::PrintError> {
        let operation = wide(OsStr::new("print"));
        let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let file = wide(&strip_verbatim_prefix(&canonical));
        // SAFETY: both UTF-16 buffers are NUL-terminated and live through the
        // call; null parent/parameters/directory pointers are accepted by
        // ShellExecuteW for this operation.
        let result = unsafe {
            ShellExecuteW(
                0,
                operation.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        };
        if result > 32 {
            Ok(())
        } else {
            Err(super::PrintError::Shell)
        }
    }

    #[cfg(test)]
    mod tests {
        use std::path::Path;

        #[test]
        fn strip_verbatim_prefix_removes_drive_prefix_only() {
            assert_eq!(
                &*super::strip_verbatim_prefix(Path::new(r"\\?\C:\temp\a.pdf")),
                Path::new(r"C:\temp\a.pdf").as_os_str()
            );
            assert_eq!(
                &*super::strip_verbatim_prefix(Path::new(r"\\?\UNC\server\share\a.pdf")),
                Path::new(r"\\?\UNC\server\share\a.pdf").as_os_str()
            );
        }
    }
}
