use std::sync::mpsc as std_mpsc;
use std::thread::JoinHandle;

use eframe::egui;
use tokio::sync::mpsc;

use crate::config::{HotkeyAction, HotkeyBinding};

#[cfg(windows)]
use windows::Win32::Foundation::{LPARAM, WPARAM};
#[cfg(windows)]
use windows::Win32::System::Threading::GetCurrentThreadId;
#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey,
    UnregisterHotKey,
};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_HOTKEY, WM_QUIT, WM_USER,
};

/// Status of global hotkey registration.
#[derive(Debug, Clone)]
pub struct HotkeyRegistrationStatus {
    pub binding: HotkeyBinding,
    pub registered: bool,
    pub error: Option<String>,
}

/// Handle to the background global-hotkey listener thread.
pub struct HotkeyListener {
    thread_id: u32,
    join_handle: Option<JoinHandle<()>>,
    pub statuses: Vec<HotkeyRegistrationStatus>,
}

impl HotkeyListener {
    /// Start a dedicated Win32 message loop thread to register and listen for global hotkeys.
    pub fn start(
        bindings: Vec<HotkeyBinding>,
        tx: mpsc::Sender<HotkeyAction>,
        egui_ctx: egui::Context,
    ) -> Self {
        #[cfg(windows)]
        {
            start_windows(bindings, tx, egui_ctx)
        }

        #[cfg(not(windows))]
        {
            let _ = (tx, egui_ctx);
            let statuses = bindings
                .into_iter()
                .map(|binding| HotkeyRegistrationStatus {
                    binding,
                    registered: false,
                    error: Some("Global hotkeys require Windows.".to_string()),
                })
                .collect();
            Self {
                thread_id: 0,
                join_handle: None,
                statuses,
            }
        }
    }
}

impl Drop for HotkeyListener {
    fn drop(&mut self) {
        #[cfg(windows)]
        if self.thread_id != 0 {
            // SAFETY: `self.thread_id` is the valid Win32 thread ID of our hotkey loop.
            let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        }
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(windows)]
fn start_windows(
    bindings: Vec<HotkeyBinding>,
    tx: mpsc::Sender<HotkeyAction>,
    egui_ctx: egui::Context,
) -> HotkeyListener {
    let (ready_tx, ready_rx) = std_mpsc::sync_channel::<(u32, Vec<HotkeyRegistrationStatus>)>(1);

    let join_handle = std::thread::Builder::new()
        .name("global-hotkeys".to_string())
        .spawn(move || {
            // SAFETY: `GetCurrentThreadId` has no preconditions.
            let tid = unsafe { GetCurrentThreadId() };

            // Ensure this thread's Win32 message queue exists before returning `tid`.
            let mut init_msg = MSG::default();
            // SAFETY: Valid stack `MSG` pointer and null HWND.
            let _ = unsafe { PeekMessageW(&mut init_msg, None, WM_USER, WM_USER, PM_NOREMOVE) };

            let mut registered_ids: Vec<(i32, HotkeyAction)> = Vec::new();
            let mut statuses: Vec<HotkeyRegistrationStatus> = Vec::with_capacity(bindings.len());

            for (idx, binding) in bindings.iter().enumerate() {
                let id = (idx as i32) + 1;
                let mut mods: HOT_KEY_MODIFIERS = MOD_NOREPEAT;
                if binding.alt {
                    mods |= MOD_ALT;
                }
                if binding.ctrl {
                    mods |= MOD_CONTROL;
                }
                if binding.shift {
                    mods |= MOD_SHIFT;
                }
                let vk = binding.win32_vk();

                // SAFETY: Registers hotkey on the current thread (`HWND = None`).
                match unsafe { RegisterHotKey(None, id, mods, vk) } {
                    Ok(()) => {
                        tracing::info!(
                            hotkey = %binding.display(),
                            action = ?binding.action,
                            "Registered global hotkey"
                        );
                        registered_ids.push((id, binding.action));
                        statuses.push(HotkeyRegistrationStatus {
                            binding: binding.clone(),
                            registered: true,
                            error: None,
                        });
                    }
                    Err(err) => {
                        tracing::warn!(
                            hotkey = %binding.display(),
                            action = ?binding.action,
                            error = %err,
                            "Failed to register global hotkey"
                        );
                        statuses.push(HotkeyRegistrationStatus {
                            binding: binding.clone(),
                            registered: false,
                            error: Some(err.to_string()),
                        });
                    }
                }
            }

            let _ = ready_tx.send((tid, statuses));

            let mut msg = MSG::default();
            loop {
                // SAFETY: Valid stack `MSG` pointer, null HWND listens to thread messages.
                let res = unsafe { GetMessageW(&mut msg, None, 0, 0) };
                if res.0 <= 0 {
                    break;
                }

                if msg.message == WM_HOTKEY {
                    let hotkey_id = msg.wParam.0 as i32;
                    if let Some((_, action)) = registered_ids.iter().find(|(id, _)| *id == hotkey_id)
                    {
                        tracing::debug!(?action, "Global hotkey pressed");
                        let _ = tx.try_send(*action);
                        egui_ctx.request_repaint();
                    }
                }
            }

            for (id, _) in registered_ids {
                // SAFETY: Unregisters hotkey previously registered on this thread.
                let _ = unsafe { UnregisterHotKey(None, id) };
            }
        })
        .ok();

    match ready_rx.recv() {
        Ok((thread_id, statuses)) => HotkeyListener {
            thread_id,
            join_handle,
            statuses,
        },
        Err(_) => HotkeyListener {
            thread_id: 0,
            join_handle,
            statuses: Vec::new(),
        },
    }
}
