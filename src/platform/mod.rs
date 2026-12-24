pub mod capture_guard;
pub mod credentials;
pub mod file_dialog;
pub mod hotkeys;
pub mod screen_capture;
pub mod updater;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// Extract a Win32 `HWND` (as `isize`) from any `HasWindowHandle` implementor.
pub fn extract_hwnd<T: HasWindowHandle>(source: &T) -> Result<isize, String> {
    let handle = source
        .window_handle()
        .map_err(|e| format!("Failed to get window handle: {e}"))?;

    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => Ok(win32.hwnd.get()),
        other => Err(format!("Expected Win32 window handle, got {other:?}")),
    }
}
