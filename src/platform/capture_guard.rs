use std::collections::HashSet;

#[cfg(windows)]
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
#[cfg(windows)]
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
    DwmSetWindowAttribute,
};
#[cfg(windows)]
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
#[cfg(windows)]
use windows::Win32::System::Threading::GetCurrentProcessId;
#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
#[cfg(windows)]
use windows::Win32::UI::Shell::{ITaskbarList, TaskbarList};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_EXSTYLE, GetClassNameW, GetCursorPos, GetWindow,
    GetWindowDisplayAffinity, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId,
    IsWindowVisible, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};
#[cfg(windows)]
use windows::core::BOOL;

/// Expected Win32 display affinity flag (`0x00000011`).
pub const EXPECTED_AFFINITY: u32 = 0x0000_0011;

/// Verification record for a single native window or popup.
#[derive(Debug, Clone)]
pub struct WindowAffinityReport {
    pub hwnd: isize,
    pub label: String,
    pub applied: bool,
    pub verified: bool,
    pub actual_affinity: u32,
    pub error: Option<String>,
}

impl WindowAffinityReport {
    pub fn is_ok(&self) -> bool {
        self.applied && self.verified && self.actual_affinity == EXPECTED_AFFINITY
    }
}

/// Aggregate capture-exclusion status across all app windows and popups.
#[derive(Debug, Clone)]
pub struct CaptureGuardStatus {
    pub exclusion_enabled: bool,
    pub all_protected: bool,
    pub reports: Vec<WindowAffinityReport>,
    pub failure_summary: Option<String>,
}

impl CaptureGuardStatus {
    #[cfg(test)]
    pub fn evaluate(reports: Vec<WindowAffinityReport>) -> Self {
        Self::evaluate_with_mode(reports, true)
    }

    pub fn evaluate_with_mode(reports: Vec<WindowAffinityReport>, exclusion_enabled: bool) -> Self {
        if !exclusion_enabled {
            return Self {
                exclusion_enabled: false,
                all_protected: false,
                reports,
                failure_summary: Some(
                    "Screen capture exclusion is OFF (Screenshot Debug Mode) — overlay is visible in screenshots and screen shares."
                        .to_string(),
                ),
            };
        }

        if reports.is_empty() {
            return Self {
                exclusion_enabled: true,
                all_protected: false,
                reports,
                failure_summary: Some(
                    "No native window handle found to apply WDA_EXCLUDEFROMCAPTURE.".to_string(),
                ),
            };
        }

        let failures: Vec<String> = reports
            .iter()
            .filter(|r| !r.is_ok())
            .map(|r| match &r.error {
                Some(err) => format!("{} (0x{:X}): {}", r.label, r.hwnd, err),
                None => format!(
                    "{} (0x{:X}): expected affinity 0x{:X}, got 0x{:X}",
                    r.label, r.hwnd, EXPECTED_AFFINITY, r.actual_affinity
                ),
            })
            .collect();

        let all_protected = failures.is_empty();
        let failure_summary = if all_protected {
            None
        } else {
            Some(failures.join(" | "))
        };

        Self {
            exclusion_enabled: true,
            all_protected,
            reports,
            failure_summary,
        }
    }
}

/// Apply `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` and verify with
/// `GetWindowDisplayAffinity` on every known app window/popup and any visible
/// or owned top-level window belonging to the current process.
pub fn enforce_and_verify(known_windows: &[(isize, String)]) -> CaptureGuardStatus {
    set_capture_exclusion(known_windows, true)
}

/// Show or hide the application's top-level windows on the Windows taskbar.
pub fn set_taskbar_visibility(known_windows: &[(isize, String)], show_in_taskbar: bool) {
    #[cfg(windows)]
    {
        set_taskbar_visibility_windows(known_windows, show_in_taskbar);
    }

    #[cfg(not(windows))]
    {
        let _ = (known_windows, show_in_taskbar);
    }
}

#[cfg(windows)]
fn set_taskbar_visibility_windows(known_windows: &[(isize, String)], show_in_taskbar: bool) {
    let mut targets: Vec<isize> = Vec::new();
    let mut seen: HashSet<isize> = HashSet::new();

    for (hwnd, _) in known_windows {
        if *hwnd != 0 && seen.insert(*hwnd) {
            targets.push(*hwnd);
        }
    }

    let known_set = seen.clone();
    for (hwnd, _) in discover_process_windows(&known_set) {
        if hwnd != 0 && seen.insert(hwnd) {
            targets.push(hwnd);
        }
    }

    if targets.is_empty() {
        return;
    }

    // SAFETY: UI thread is typically already STA; ignore RPC_E_CHANGED_MODE if initialized differently.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    // SAFETY: Standard Shell COM TaskbarList instantiation + HrInit on the UI thread.
    let Ok(taskbar): windows::core::Result<ITaskbarList> =
        (unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_ALL) })
    else {
        return;
    };
    if unsafe { taskbar.HrInit() }.is_err() {
        return;
    }

    for hwnd_raw in targets {
        let hwnd = HWND(hwnd_raw as *mut _);
        // SAFETY: Valid top-level window handle belonging to our process.
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            continue;
        }
        if show_in_taskbar {
            let is_known = known_set.contains(&hwnd_raw);
            let has_owner = unsafe { GetWindow(hwnd, GW_OWNER) }
                .map(|h| h.0 as isize != 0)
                .unwrap_or(false);
            if is_known || !has_owner {
                update_ex_style_bits(hwnd, WS_EX_APPWINDOW.0 as isize, WS_EX_TOOLWINDOW.0 as isize);
                let _ = unsafe { taskbar.AddTab(hwnd) };
            }
        } else {
            update_ex_style_bits(hwnd, WS_EX_TOOLWINDOW.0 as isize, WS_EX_APPWINDOW.0 as isize);
            let _ = unsafe { taskbar.DeleteTab(hwnd) };
        }
    }
}

/// Apply or remove `WS_EX_NOACTIVATE` on a window so clicking it does not steal foreground
/// focus or trigger tab-switch / blur detection in background meeting or browser windows.
pub fn set_no_activate_mode(hwnd_raw: isize, enabled: bool) {
    #[cfg(windows)]
    {
        if hwnd_raw == 0 {
            return;
        }
        let hwnd = HWND(hwnd_raw as *mut _);
        let no_act = WS_EX_NOACTIVATE.0 as isize;
        if enabled {
            update_ex_style_bits(hwnd, no_act, 0);
        } else {
            update_ex_style_bits(hwnd, 0, no_act);
        }
    }

    #[cfg(not(windows))]
    {
        let _ = (hwnd_raw, enabled);
    }
}

#[cfg(windows)]
fn update_ex_style_bits(hwnd: HWND, set_bits: isize, clear_bits: isize) {
    // SAFETY: `hwnd` belongs to our process and `GWL_EXSTYLE` reads/updates window style bits.
    let current = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    let desired = (current | set_bits) & !clear_bits;
    if desired != current {
        unsafe { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, desired) };
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )
        };
    }
}

/// Read current physical cursor position in screen coordinates.
pub fn cursor_screen_pos() -> Option<(i32, i32)> {
    #[cfg(windows)]
    {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_ok() {
            Some((pt.x, pt.y))
        } else {
            None
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Read physical cursor coordinates and window bounding rectangle `(left, top, right, bottom)`.
pub fn cursor_and_window_rect(hwnd_raw: isize) -> Option<((i32, i32), (i32, i32, i32, i32))> {
    #[cfg(windows)]
    {
        if hwnd_raw == 0 {
            return None;
        }
        let cursor = cursor_screen_pos()?;
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(HWND(hwnd_raw as *mut _), &mut rc) }.is_ok() {
            Some((cursor, (rc.left, rc.top, rc.right, rc.bottom)))
        } else {
            None
        }
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd_raw;
        None
    }
}

/// Return whether the physical primary mouse button is currently held down.
pub fn is_left_mouse_down() -> bool {
    #[cfg(windows)]
    {
        (unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } as u16 & 0x8000) != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Move (or move+resize) a window immediately without stealing OS keyboard/foreground focus.
pub fn set_window_pos_noactivate(hwnd_raw: isize, x: i32, y: i32, w: i32, h: i32, resize: bool) {
    #[cfg(windows)]
    {
        if hwnd_raw == 0 {
            return;
        }
        let mut flags = SWP_NOZORDER | SWP_NOACTIVATE;
        if !resize {
            flags |= SWP_NOSIZE;
        }
        let _ = unsafe { SetWindowPos(HWND(hwnd_raw as *mut _), None, x, y, w, h, flags) };
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd_raw, x, y, w, h, resize);
    }
}

/// Compute clamped `(left, top, right, bottom)` for manual edge/corner resizing.
pub fn compute_resized_window_rect(
    west: bool,
    east: bool,
    north: bool,
    south: bool,
    start: (i32, i32, i32, i32),
    dx: i32,
    dy: i32,
    min_w: i32,
    min_h: i32,
) -> (i32, i32, i32, i32) {
    let (mut left, mut top, mut right, mut bottom) = start;
    if west {
        left = (start.0 + dx).min(start.2 - min_w);
    }
    if east {
        right = (start.2 + dx).max(start.0 + min_w);
    }
    if north {
        top = (start.1 + dy).min(start.3 - min_h);
    }
    if south {
        bottom = (start.3 + dy).max(start.1 + min_h);
    }
    (left, top, right, bottom)
}

/// Apply `WDA_EXCLUDEFROMCAPTURE` (when `exclude == true`) or `WDA_NONE` (when `exclude == false`,
/// for taking debug screenshots) to every known and discovered app window/popup.
pub fn set_capture_exclusion(known_windows: &[(isize, String)], exclude: bool) -> CaptureGuardStatus {
    #[cfg(windows)]
    {
        enforce_and_verify_windows(known_windows, exclude)
    }

    #[cfg(not(windows))]
    {
        let _ = (known_windows, exclude);
        CaptureGuardStatus {
            exclusion_enabled: exclude,
            all_protected: false,
            reports: Vec::new(),
            failure_summary: Some(
                "WDA_EXCLUDEFROMCAPTURE is only supported on Windows 10 2004+ / Windows 11."
                    .to_string(),
            ),
        }
    }
}

#[cfg(windows)]
fn enforce_and_verify_windows(
    known_windows: &[(isize, String)],
    exclude: bool,
) -> CaptureGuardStatus {
    let mut targets: Vec<(isize, String)> = Vec::new();
    let mut seen: HashSet<isize> = HashSet::new();

    for (hwnd, label) in known_windows {
        if *hwnd != 0 && seen.insert(*hwnd) {
            targets.push((*hwnd, label.clone()));
        }
    }

    let known_set: HashSet<isize> = seen.clone();
    let discovered = discover_process_windows(&known_set);
    for (hwnd, class_name) in discovered {
        if seen.insert(hwnd) {
            targets.push((hwnd, format!("Popup/Window [{class_name}]")));
        }
    }

    let reports = targets
        .into_iter()
        .map(|(hwnd, label)| apply_and_verify_single(hwnd, label, exclude))
        .collect();

    CaptureGuardStatus::evaluate_with_mode(reports, exclude)
}

#[cfg(windows)]
fn apply_and_verify_single(hwnd_raw: isize, label: String, exclude: bool) -> WindowAffinityReport {
    let hwnd = HWND(hwnd_raw as *mut _);
    style_borderless_dwm(hwnd);
    let target_affinity = if exclude {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };

    // SAFETY: `hwnd` is a valid top-level window handle belonging to our process.
    let set_res = unsafe { SetWindowDisplayAffinity(hwnd, target_affinity) };
    if let Err(err) = set_res {
        let mut actual = 0u32;
        let _ = unsafe { GetWindowDisplayAffinity(hwnd, &mut actual) };
        return WindowAffinityReport {
            hwnd: hwnd_raw,
            label,
            applied: false,
            verified: false,
            actual_affinity: actual,
            error: Some(format!("SetWindowDisplayAffinity failed: {err}")),
        };
    }

    let mut actual_affinity = 0u32;
    // SAFETY: `hwnd` is a valid window handle and `actual_affinity` is a valid stack u32.
    let get_res = unsafe { GetWindowDisplayAffinity(hwnd, &mut actual_affinity) };
    match get_res {
        Ok(()) => {
            let verified = actual_affinity == target_affinity.0;
            WindowAffinityReport {
                hwnd: hwnd_raw,
                label,
                applied: true,
                verified,
                actual_affinity,
                error: if verified {
                    None
                } else {
                    Some(format!(
                        "GetWindowDisplayAffinity returned 0x{actual_affinity:X} instead of 0x{:X}",
                        target_affinity.0
                    ))
                },
            }
        }
        Err(err) => WindowAffinityReport {
            hwnd: hwnd_raw,
            label,
            applied: true,
            verified: false,
            actual_affinity: 0,
            error: Some(format!("GetWindowDisplayAffinity failed: {err}")),
        },
    }
}

#[cfg(windows)]
fn style_borderless_dwm(hwnd: HWND) {
    // Remove Windows 11 default light top/edge DWM border on borderless transparent overlays.
    // Fails harmlessly on Windows 10 builds that predate DWMWA_BORDER_COLOR.
    let no_border = DWMWA_COLOR_NONE;
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&no_border as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    // Disable Windows 11 default 8px DWM rounding/halo so our 16px transparent glass corners render cleanly.
    let corner_pref: i32 = DWMWCP_DONOTROUND.0;
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner_pref as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        )
    };
}

#[cfg(windows)]
struct EnumState {
    pid: u32,
    known: HashSet<isize>,
    found: Vec<(isize, String)>,
}

#[cfg(windows)]
fn is_system_helper_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "IME"
            | "MSCTFIME UI"
            | "CiceroUIWndFrame"
            | "OleMainThreadWndClass"
            | "WorkerW"
            | "tooltips_class32"
            | "PseudoConsoleWindow"
            | "ConsoleWindowClass"
    ) || class_name.contains("ThreadMessage")
        || class_name.contains("Thread Event Target")
}

#[cfg(windows)]
unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` points to `EnumState` on the stack of `discover_process_windows`.
    let state = unsafe { &mut *(lparam.0 as *mut EnumState) };
    let mut win_pid = 0u32;
    // SAFETY: Valid HWND from EnumWindows.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut win_pid)) };
    if win_pid != state.pid {
        return BOOL(1);
    }

    let raw = hwnd.0 as isize;
    if state.known.contains(&raw) {
        return BOOL(1);
    }

    // Check if the window is visible or owned by one of our known windows.
    // SAFETY: Valid HWND.
    let visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
    // SAFETY: Valid HWND.
    let owner = unsafe { GetWindow(hwnd, GW_OWNER) }
        .map(|h| h.0 as isize)
        .unwrap_or(0);
    let owned_by_us = owner != 0 && state.known.contains(&owner);

    if !visible && !owned_by_us {
        return BOOL(1);
    }

    let mut buf = [0u16; 128];
    // SAFETY: `buf` is a valid mutable UTF-16 buffer.
    let len = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    let class_name = String::from_utf16_lossy(&buf[..len]);

    if !owned_by_us && is_system_helper_class(&class_name) {
        return BOOL(1);
    }

    state.found.push((raw, class_name));
    BOOL(1)
}

#[cfg(windows)]
fn discover_process_windows(known: &HashSet<isize>) -> Vec<(isize, String)> {
    // SAFETY: `GetCurrentProcessId` has no preconditions.
    let pid = unsafe { GetCurrentProcessId() };
    let mut state = EnumState {
        pid,
        known: known.clone(),
        found: Vec::new(),
    };
    let lparam = LPARAM((&mut state as *mut EnumState) as isize);
    // SAFETY: `enum_windows_proc` only accesses `state` synchronously during `EnumWindows`.
    let _ = unsafe { EnumWindows(Some(enum_windows_proc), lparam) };
    state.found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_reports_fails_verification() {
        let status = CaptureGuardStatus::evaluate(vec![]);
        assert!(!status.all_protected);
        assert!(status.failure_summary.is_some());
    }

    #[test]
    fn matching_affinity_passes_verification() {
        let status = CaptureGuardStatus::evaluate(vec![WindowAffinityReport {
            hwnd: 0x1234,
            label: "Main Overlay".to_string(),
            applied: true,
            verified: true,
            actual_affinity: EXPECTED_AFFINITY,
            error: None,
        }]);
        assert!(status.all_protected);
        assert!(status.failure_summary.is_none());
    }

    #[test]
    fn mismatched_affinity_triggers_failure() {
        let status = CaptureGuardStatus::evaluate(vec![
            WindowAffinityReport {
                hwnd: 0x1234,
                label: "Main Overlay".to_string(),
                applied: true,
                verified: true,
                actual_affinity: EXPECTED_AFFINITY,
                error: None,
            },
            WindowAffinityReport {
                hwnd: 0x5678,
                label: "Popup".to_string(),
                applied: true,
                verified: false,
                actual_affinity: 0,
                error: Some("mismatch".to_string()),
            },
        ]);
        assert!(!status.all_protected);
        let summary = status.failure_summary.expect("failure summary");
        assert!(summary.contains("Popup"));
    }

    #[test]
    fn disabled_exclusion_reports_unprotected() {
        let status = CaptureGuardStatus::evaluate_with_mode(
            vec![WindowAffinityReport {
                hwnd: 0x1234,
                label: "Main Overlay".to_string(),
                applied: true,
                verified: true,
                actual_affinity: 0,
                error: None,
            }],
            false,
        );
        assert!(!status.exclusion_enabled);
        assert!(!status.all_protected);
        assert!(status.failure_summary.is_some());
    }

    #[test]
    fn resized_rect_clamps_to_minimum_dimensions_without_flipping_opposite_edge() {
        let start = (100, 100, 860, 620);
        let (l, t, r, b) = compute_resized_window_rect(true, false, true, false, start, 1000, 1000, 360, 280);
        assert_eq!(r, 860);
        assert_eq!(b, 620);
        assert_eq!(r - l, 360);
        assert_eq!(b - t, 280);
    }
}
