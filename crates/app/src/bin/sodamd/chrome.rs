//! Native window chrome that egui cannot reach: rounded corners, native drop
//! shadow, and Aero Snap hit-testing for the borderless Windows 11/10 window.
//!
//! This is the workspace's one platform `unsafe` island: Win32 has no safe
//! binding for these calls, and the alternative (turning decorations back on)
//! brings the light title bar the window was built to avoid.

/// Physical-pixel layout of the custom title bar used by Win32 `WM_NCHITTEST`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TitleBarMetrics {
    pub menubar_height: i32,
    pub caption_left: i32,
    pub caption_right: i32,
    pub resize_border: i32,
    pub disable_caption: bool,
    pub fullscreen: bool,
}

/// Non-client hit-test zone mapped to Win32 `HT*` constants.
// Only the Win32 subclass and the tests use this enum and `hit_test_zone`, so
// a plain build elsewhere would flag both as dead code under `-D warnings`.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitZone {
    Client,
    Caption,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// Classifies client-relative physical coordinates `(cx, cy)` inside a window
/// of size `(width, height)` for borderless resize borders and Aero Snap drag.
#[cfg(any(windows, test))]
pub fn hit_test_zone(
    cx: i32,
    cy: i32,
    width: i32,
    height: i32,
    zoomed: bool,
    metrics: TitleBarMetrics,
) -> HitZone {
    if metrics.fullscreen || width <= 0 || height <= 0 {
        return HitZone::Client;
    }
    let in_window_buttons =
        cy >= 0 && cy < metrics.menubar_height && cx >= metrics.caption_right && cx < width;
    if !zoomed && !in_window_buttons {
        let b = metrics.resize_border.max(6);
        let left = cx < b;
        let right = cx >= width - b;
        let top = cy < b;
        let bottom = cy >= height - b;
        match (left, right, top, bottom) {
            (true, _, true, _) => return HitZone::TopLeft,
            (_, true, true, _) => return HitZone::TopRight,
            (true, _, _, true) => return HitZone::BottomLeft,
            (_, true, _, true) => return HitZone::BottomRight,
            (true, _, _, _) => return HitZone::Left,
            (_, true, _, _) => return HitZone::Right,
            (_, _, true, _) => return HitZone::Top,
            (_, _, _, true) => return HitZone::Bottom,
            _ => {}
        }
    }
    if !metrics.disable_caption
        && cy >= 0
        && cy < metrics.menubar_height
        && cx >= metrics.caption_left
        && cx < metrics.caption_right
    {
        return HitZone::Caption;
    }
    HitZone::Client
}

/// Applies the native chrome to this process's main window once it is shown.
/// Returns whether it landed, so the caller can retry on the next frame; off
/// Windows there is nothing to wait for.
#[cfg(not(windows))]
pub fn apply() -> bool {
    true
}

/// Updates the custom title-bar hit-test geometry from the latest UI frame.
#[cfg(not(windows))]
pub fn update_metrics(_metrics: TitleBarMetrics) {}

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
pub use win::{apply, pid_alive, print_pdf, update_metrics};

#[cfg(windows)]
mod win {
    use std::ffi::{OsStr, c_void};
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::sync::{Mutex, OnceLock};

    use super::{HitZone, TitleBarMetrics, hit_test_zone};

    type Hwnd = isize;

    /// `DWMWA_WINDOW_CORNER_PREFERENCE`, Windows 11 only.
    const CORNER_PREFERENCE: u32 = 33;
    /// `DWMWCP_ROUND`.
    const ROUND: u32 = 2;
    /// `GWL_STYLE`.
    const GWL_STYLE: i32 = -16;
    /// `GWL_EXSTYLE`.
    const EXSTYLE: i32 = -20;
    /// `GWLP_WNDPROC`.
    const GWLP_WNDPROC: i32 = -4;
    /// `WS_EX_TOOLWINDOW`: winit's invisible event-target window carries it.
    const TOOLWINDOW: i32 = 0x80;

    /// Style bits that enable native Aero Snap, taskbar minimize/maximize, and DWM shadow.
    const WS_CAPTION: isize = 0x00C0_0000;
    const WS_THICKFRAME: isize = 0x0004_0000;
    const WS_SYSMENU: isize = 0x0008_0000;
    const WS_MINIMIZEBOX: isize = 0x0002_0000;
    const WS_MAXIMIZEBOX: isize = 0x0001_0000;

    const WM_NCDESTROY: u32 = 0x0082;
    const WM_NCCALCSIZE: u32 = 0x0083;
    const WM_NCHITTEST: u32 = 0x0084;

    const HTCLIENT: isize = 1;
    const HTCAPTION: isize = 2;
    const HTLEFT: isize = 10;
    const HTRIGHT: isize = 11;
    const HTTOP: isize = 12;
    const HTTOPLEFT: isize = 13;
    const HTTOPRIGHT: isize = 14;
    const HTBOTTOM: isize = 15;
    const HTBOTTOMLEFT: isize = 16;
    const HTBOTTOMRIGHT: isize = 17;

    const SM_CXFRAME: i32 = 32;
    const SM_CYFRAME: i32 = 33;
    const SM_CXPADDEDBORDER: i32 = 92;

    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_FRAMECHANGED: u32 = 0x0020;

    /// `PROCESS_QUERY_LIMITED_INFORMATION`.
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    /// `STILL_ACTIVE`.
    const STILL_ACTIVE: u32 = 259;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct NcCalcSizeParams {
        rgrc: [Rect; 3],
        lppos: *mut c_void,
    }

    #[repr(C)]
    struct Margins {
        cx_left_width: i32,
        cx_right_width: i32,
        cy_top_height: i32,
        cy_bottom_height: i32,
    }

    static ORIG_WNDPROC: AtomicIsize = AtomicIsize::new(0);
    static SUBCLASSED_HWND: AtomicIsize = AtomicIsize::new(0);
    static METRICS: OnceLock<Mutex<TitleBarMetrics>> = OnceLock::new();

    fn metrics_cell() -> &'static Mutex<TitleBarMetrics> {
        METRICS.get_or_init(|| Mutex::new(TitleBarMetrics::default()))
    }

    fn current_metrics() -> TitleBarMetrics {
        metrics_cell()
            .lock()
            .map(|guard| *guard)
            .unwrap_or_default()
    }

    pub fn update_metrics(metrics: TitleBarMetrics) {
        if let Ok(mut guard) = metrics_cell().lock() {
            *guard = metrics;
        }
    }

    unsafe extern "system" {
        fn GetWindowLongW(hwnd: Hwnd, index: i32) -> i32;
        fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, new_long: isize) -> isize;
        fn CallWindowProcW(
            prev: isize,
            hwnd: Hwnd,
            msg: u32,
            wparam: usize,
            lparam: isize,
        ) -> isize;
        fn SetWindowPos(
            hwnd: Hwnd,
            after: Hwnd,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
        fn ScreenToClient(hwnd: Hwnd, point: *mut Point) -> i32;
        fn IsZoomed(hwnd: Hwnd) -> i32;
        fn GetDpiForWindow(hwnd: Hwnd) -> u32;
        fn GetSystemMetricsForDpi(index: i32, dpi: u32) -> i32;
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
        fn DwmExtendFrameIntoClientArea(hwnd: Hwnd, margins: *const Margins) -> i32;
        fn ShellExecuteW(
            hwnd: Hwnd,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> isize;
    }

    extern "system" fn subclass_proc(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize {
        match msg {
            WM_NCCALCSIZE if wparam != 0 => {
                let metrics = current_metrics();
                // SAFETY: `wparam != 0` guarantees Win32 passed a valid `NCCALCSIZE_PARAMS` pointer.
                if unsafe { IsZoomed(hwnd) } != 0 && !metrics.fullscreen {
                    // SAFETY: `hwnd` is a live window handle.
                    let dpi = unsafe { GetDpiForWindow(hwnd) };
                    let dpi = if dpi == 0 { 96 } else { dpi };
                    // SAFETY: pure system metric queries with valid constants and DPI.
                    let pad = unsafe { GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) };
                    let fx = unsafe { GetSystemMetricsForDpi(SM_CXFRAME, dpi) } + pad;
                    let fy = unsafe { GetSystemMetricsForDpi(SM_CYFRAME, dpi) } + pad;
                    // SAFETY: `lparam` points to `NcCalcSizeParams` while `wparam != 0`.
                    let params = unsafe { &mut *(lparam as *mut NcCalcSizeParams) };
                    params.rgrc[0].left += fx;
                    params.rgrc[0].right -= fx;
                    params.rgrc[0].top += fy;
                    params.rgrc[0].bottom -= fy;
                }
                0
            }
            WM_NCHITTEST => {
                let x = ((lparam as usize) & 0xFFFF) as u16 as i16 as i32;
                let y = (((lparam as usize) >> 16) & 0xFFFF) as u16 as i16 as i32;
                let mut pt = Point { x, y };
                let mut rc = Rect::default();
                // SAFETY: `hwnd` is live and both `pt` and `rc` outlive the calls.
                let ok_pt = unsafe { ScreenToClient(hwnd, &mut pt) } != 0;
                let ok_rc = unsafe { GetClientRect(hwnd, &mut rc) } != 0;
                if ok_pt && ok_rc {
                    let zoomed = unsafe { IsZoomed(hwnd) } != 0;
                    return match hit_test_zone(
                        pt.x,
                        pt.y,
                        rc.right - rc.left,
                        rc.bottom - rc.top,
                        zoomed,
                        current_metrics(),
                    ) {
                        HitZone::Client => HTCLIENT,
                        HitZone::Caption => HTCAPTION,
                        HitZone::Left => HTLEFT,
                        HitZone::Right => HTRIGHT,
                        HitZone::Top => HTTOP,
                        HitZone::Bottom => HTBOTTOM,
                        HitZone::TopLeft => HTTOPLEFT,
                        HitZone::TopRight => HTTOPRIGHT,
                        HitZone::BottomLeft => HTBOTTOMLEFT,
                        HitZone::BottomRight => HTBOTTOMRIGHT,
                    };
                }
                let orig = ORIG_WNDPROC.load(Ordering::Acquire);
                if orig != 0 {
                    // SAFETY: `orig` is the previous window procedure saved when subclassing.
                    unsafe { CallWindowProcW(orig, hwnd, msg, wparam, lparam) }
                } else {
                    HTCLIENT
                }
            }
            WM_NCDESTROY => {
                let orig = ORIG_WNDPROC.load(Ordering::Acquire);
                if SUBCLASSED_HWND.load(Ordering::Acquire) == hwnd && orig != 0 {
                    // SAFETY: restoring the original wndproc during destruction prevents dangling calls.
                    unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, orig) };
                    SUBCLASSED_HWND.store(0, Ordering::Release);
                    ORIG_WNDPROC.store(0, Ordering::Release);
                }
                if orig != 0 {
                    // SAFETY: `orig` is valid and receives the final WM_NCDESTROY.
                    unsafe { CallWindowProcW(orig, hwnd, msg, wparam, lparam) }
                } else {
                    0
                }
            }
            _ => {
                let orig = ORIG_WNDPROC.load(Ordering::Acquire);
                if orig != 0 {
                    // SAFETY: forwards unhandled messages to the previous window procedure.
                    unsafe { CallWindowProcW(orig, hwnd, msg, wparam, lparam) }
                } else {
                    0
                }
            }
        }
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

    /// Rounds the window's corners, installs the non-client subclass for
    /// native Aero Snap / resize borders, and enables the DWM drop shadow.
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
        // Restore frame styles required for DWM drop shadows and Aero Snap;
        // `WM_NCCALCSIZE` strips the visible native title bar and thick frame.
        // SAFETY: `hwnd` is a live top-level window belonging to this process.
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            let desired =
                style | WS_CAPTION | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU;
            if desired != style {
                SetWindowLongPtrW(hwnd, GWL_STYLE, desired);
            }
            if SUBCLASSED_HWND.load(Ordering::Acquire) != hwnd {
                let prev =
                    SetWindowLongPtrW(hwnd, GWLP_WNDPROC, subclass_proc as *const () as isize);
                if prev != 0 {
                    ORIG_WNDPROC.store(prev, Ordering::Release);
                    SUBCLASSED_HWND.store(hwnd, Ordering::Release);
                }
            }
            let margins = Margins {
                cx_left_width: 0,
                cx_right_width: 0,
                cy_top_height: 0,
                cy_bottom_height: 1,
            };
            DwmExtendFrameIntoClientArea(hwnd, &margins);
            SetWindowPos(
                hwnd,
                0,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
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

    /// Runs `verb` on `path` through the shell. ShellExecute returns a value
    /// above 32 only when a handler accepted the request.
    fn shell_execute(verb: &str, path: &Path) -> isize {
        let operation = wide(OsStr::new(verb));
        let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let file = wide(&strip_verbatim_prefix(&canonical));
        // SAFETY: both UTF-16 buffers are NUL-terminated and live through the
        // call; null parent/parameters/directory pointers are accepted by
        // ShellExecuteW for these operations.
        unsafe {
            ShellExecuteW(
                0,
                operation.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        }
    }

    /// Hands a PDF to its handler: the registered print verb when the handler
    /// has one (Acrobat, Foxit and the like). Edge and Chrome register none
    /// for PDFs, so the file falls back to the default viewer to print from.
    pub fn print_pdf(path: &Path) -> Result<(), super::PrintError> {
        if shell_execute("print", path) > 32 || shell_execute("open", path) > 32 {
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

#[cfg(test)]
mod tests {
    use super::{HitZone, TitleBarMetrics, hit_test_zone};

    fn metrics() -> TitleBarMetrics {
        TitleBarMetrics {
            menubar_height: 34,
            caption_left: 280,
            caption_right: 862,
            resize_border: 6,
            disable_caption: false,
            fullscreen: false,
        }
    }

    #[test]
    fn hit_test_zone_covers_edges_corners_caption_and_controls() {
        let m = metrics();
        assert_eq!(hit_test_zone(2, 2, 1000, 700, false, m), HitZone::TopLeft);
        assert_eq!(hit_test_zone(500, 2, 1000, 700, false, m), HitZone::Top);
        assert_eq!(
            hit_test_zone(998, 2, 1000, 700, false, m),
            HitZone::Client,
            "window close button must remain clickable instead of TopRight resize"
        );
        assert_eq!(hit_test_zone(2, 350, 1000, 700, false, m), HitZone::Left);
        assert_eq!(hit_test_zone(998, 350, 1000, 700, false, m), HitZone::Right);
        assert_eq!(
            hit_test_zone(2, 698, 1000, 700, false, m),
            HitZone::BottomLeft
        );
        assert_eq!(
            hit_test_zone(500, 698, 1000, 700, false, m),
            HitZone::Bottom
        );
        assert_eq!(
            hit_test_zone(998, 698, 1000, 700, false, m),
            HitZone::BottomRight
        );
        assert_eq!(
            hit_test_zone(100, 18, 1000, 700, false, m),
            HitZone::Client,
            "menu bar buttons stay client"
        );
        assert_eq!(
            hit_test_zone(500, 18, 1000, 700, false, m),
            HitZone::Caption
        );
        assert_eq!(
            hit_test_zone(900, 18, 1000, 700, false, m),
            HitZone::Client,
            "window control buttons stay client"
        );
        assert_eq!(
            hit_test_zone(500, 200, 1000, 700, false, m),
            HitZone::Client
        );
    }

    #[test]
    fn hit_test_zone_respects_zoomed_disabled_caption_and_fullscreen() {
        let m = metrics();
        assert_eq!(hit_test_zone(2, 2, 1000, 700, true, m), HitZone::Client);
        assert_eq!(hit_test_zone(500, 2, 1000, 700, true, m), HitZone::Caption);

        let mut modal = m;
        modal.disable_caption = true;
        assert_eq!(
            hit_test_zone(500, 18, 1000, 700, false, modal),
            HitZone::Client
        );

        let mut full = m;
        full.fullscreen = true;
        assert_eq!(hit_test_zone(2, 2, 1000, 700, false, full), HitZone::Client);
        assert_eq!(
            hit_test_zone(500, 18, 1000, 700, false, full),
            HitZone::Client
        );
    }
}
