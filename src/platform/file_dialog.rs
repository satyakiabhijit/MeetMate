use std::path::{Path, PathBuf};

/// Open a native Windows "Save As" dialog for choosing where to save an exported `.md` session.
/// Returns `Ok(None)` if the user cancelled.
pub fn pick_export_markdown_path(
    default_dir: &Path,
    default_filename: &str,
) -> Result<Option<PathBuf>, String> {
    #[cfg(windows)]
    {
        pick_export_markdown_path_windows(default_dir, default_filename)
    }

    #[cfg(not(windows))]
    {
        let _ = default_filename;
        Ok(Some(default_dir.join(default_filename)))
    }
}

/// Open Windows Explorer highlighting the exported file (or its parent folder).
pub fn reveal_in_explorer(path: &str) {
    #[cfg(windows)]
    {
        let p = Path::new(path);
        if p.exists() {
            let _ = std::process::Command::new("explorer")
                .arg(format!("/select,{}", p.display()))
                .spawn();
        } else if let Some(parent) = p.parent() {
            let _ = std::process::Command::new("explorer").arg(parent).spawn();
        }
    }

    #[cfg(not(windows))]
    {
        let _ = path;
    }
}

#[cfg(windows)]
fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn pick_export_markdown_path_windows(
    default_dir: &Path,
    default_filename: &str,
) -> Result<Option<PathBuf>, String> {
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        CoUninitialize,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST, FileSaveDialog,
        IFileSaveDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
    };
    use windows::core::{HRESULT, PCWSTR};

    const HRESULT_ERROR_CANCELLED: HRESULT = HRESULT(0x8007_04C7u32 as i32);

    let _ = std::fs::create_dir_all(default_dir);

    // SAFETY: Standard STA COM lifetime scoped to this picker thread.
    let com_res = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    struct ComUninit(bool);
    impl Drop for ComUninit {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }
    let _com_guard = ComUninit(com_res.is_ok());

    // SAFETY: Standard Shell FileSaveDialog instantiation on STA thread.
    let dialog: IFileSaveDialog = unsafe { CoCreateInstance(&FileSaveDialog, None, CLSCTX_ALL) }
        .map_err(|e| format!("Failed opening Windows Save dialog: {e}"))?;

    unsafe {
        let mut opts = dialog
            .GetOptions()
            .map_err(|e| format!("Failed querying Save dialog options: {e}"))?;
        opts |= FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT | FOS_PATHMUSTEXIST;
        dialog
            .SetOptions(opts)
            .map_err(|e| format!("Failed configuring Save dialog options: {e}"))?;

        let filter_name = to_wide_null("Markdown file (*.md)");
        let filter_spec = to_wide_null("*.md");
        let all_name = to_wide_null("All files (*.*)");
        let all_spec = to_wide_null("*.*");
        let specs = [
            COMDLG_FILTERSPEC {
                pszName: PCWSTR(filter_name.as_ptr()),
                pszSpec: PCWSTR(filter_spec.as_ptr()),
            },
            COMDLG_FILTERSPEC {
                pszName: PCWSTR(all_name.as_ptr()),
                pszSpec: PCWSTR(all_spec.as_ptr()),
            },
        ];
        dialog
            .SetFileTypes(&specs)
            .map_err(|e| format!("Failed setting Save dialog filters: {e}"))?;

        let ext_w = to_wide_null("md");
        dialog
            .SetDefaultExtension(PCWSTR(ext_w.as_ptr()))
            .map_err(|e| format!("Failed setting default extension: {e}"))?;

        let fname_w = to_wide_null(default_filename);
        dialog
            .SetFileName(PCWSTR(fname_w.as_ptr()))
            .map_err(|e| format!("Failed setting default filename: {e}"))?;

        let title_w = to_wide_null("Save MeetMate Interview Session");
        dialog
            .SetTitle(PCWSTR(title_w.as_ptr()))
            .map_err(|e| format!("Failed setting dialog title: {e}"))?;

        if default_dir.is_dir() {
            let dir_w = to_wide_null(&default_dir.to_string_lossy());
            if let Ok(folder_item) =
                SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(dir_w.as_ptr()), None)
            {
                let _ = dialog.SetFolder(&folder_item);
            }
        }

        if let Err(err) = dialog.Show(None) {
            if err.code() == HRESULT_ERROR_CANCELLED {
                return Ok(None);
            }
            return Err(format!("Save dialog error: {err}"));
        }

        let item = dialog
            .GetResult()
            .map_err(|e| format!("Failed reading selected save path: {e}"))?;
        let raw_ptr = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .map_err(|e| format!("Failed reading file path string: {e}"))?;
        let path_str = raw_ptr
            .to_string()
            .map_err(|e| format!("Invalid UTF-16 file path: {e}"))?;
        CoTaskMemFree(Some(raw_ptr.0.cast()));

        let mut chosen = PathBuf::from(path_str);
        if chosen.extension().is_none() {
            chosen.set_extension("md");
        }
        Ok(Some(chosen))
    }
}
