use std::io::{BufWriter, Read, Write};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reqwest::Client;
use serde::Deserialize;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/satyakiabhijit/MeetMate/releases/latest";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub download_url: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub html_url: String,
    pub notes: String,
    pub asset: ReleaseAsset,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckOutcome {
    UpToDate { current: String },
    UpdateAvailable(ReleaseInfo),
    NoReleasesYet,
}

#[derive(Debug, Clone)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate(String),
    Available(ReleaseInfo),
    NoReleasesYet,
    Downloading {
        tag: String,
        downloaded: u64,
        total: u64,
    },
    Installing(String),
    Error(String),
}

#[derive(Debug, Deserialize)]
struct GithubReleaseJson {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GithubAssetJson>,
}

#[derive(Debug, Deserialize)]
struct GithubAssetJson {
    name: String,
    browser_download_url: String,
    size: Option<u64>,
}

/// Parse `"v1.2.3"` or `"1.2.3"` into numeric `(major, minor, patch)`.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let clean = raw.trim().trim_start_matches(['v', 'V']);
    let core = clean.split(['-', '+']).next().unwrap_or(clean);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

/// Strip common markdown punctuation (`#`, `**`, backticks) into compact readable release notes.
pub fn clean_release_notes(raw: &str) -> String {
    let mut lines = Vec::new();
    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cleaned = trimmed
            .trim_start_matches('#')
            .trim()
            .replace("**", "")
            .replace('`', "");
        if cleaned.to_ascii_lowercase().starts_with("full changelog:") {
            continue;
        }
        if !cleaned.is_empty() {
            lines.push(cleaned);
        }
        if lines.len() >= 4 {
            break;
        }
    }
    lines.join("\n")
}

/// True when the running executable lives in a user-writable folder alongside its ONNX model,
/// enabling an instantaneous in-place binary hot-swap without running Inno Setup.
fn can_hot_swap_binary() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(dir) = exe.parent() else {
        return false;
    };
    if !dir
        .join("models")
        .join("wespeaker_en_voxceleb_CAM++.onnx")
        .is_file()
    {
        return false;
    }
    let probe = dir.join(".meetmate_update_probe");
    if std::fs::File::create(&probe).is_ok() {
        let _ = std::fs::remove_file(&probe);
        true
    } else {
        false
    }
}

/// Select the fastest safe release asset: raw `MeetMate.exe` for instant hot-swap when
/// `prefer_binary` is true, or the Inno Setup installer otherwise.
pub fn select_release_asset(assets: &[ReleaseAsset], prefer_binary: bool) -> Option<ReleaseAsset> {
    let find_binary = || {
        assets
            .iter()
            .find(|a| {
                let l = a.name.to_ascii_lowercase();
                l == "meetmate.exe" || (l.ends_with(".exe") && !l.contains("setup"))
            })
            .cloned()
    };
    let find_setup = || {
        assets
            .iter()
            .find(|a| {
                let l = a.name.to_ascii_lowercase();
                l.ends_with(".exe") && l.contains("setup")
            })
            .cloned()
    };

    if prefer_binary {
        find_binary().or_else(find_setup)
    } else {
        find_setup().or_else(find_binary)
    }
}

pub fn parse_latest_release_json(
    raw_json: &str,
    current_version: &str,
) -> Result<UpdateCheckOutcome, String> {
    parse_latest_release_json_with_mode(raw_json, current_version, can_hot_swap_binary())
}

pub fn parse_latest_release_json_with_mode(
    raw_json: &str,
    current_version: &str,
    prefer_binary: bool,
) -> Result<UpdateCheckOutcome, String> {
    let rel: GithubReleaseJson =
        serde_json::from_str(raw_json).map_err(|e| format!("Invalid GitHub release JSON: {e}"))?;

    if rel.draft || rel.prerelease {
        return Ok(UpdateCheckOutcome::NoReleasesYet);
    }

    if !is_newer_version(current_version, &rel.tag_name) {
        return Ok(UpdateCheckOutcome::UpToDate {
            current: current_version.to_string(),
        });
    }

    let assets: Vec<ReleaseAsset> = rel
        .assets
        .into_iter()
        .map(|a| ReleaseAsset {
            name: a.name,
            download_url: a.browser_download_url,
            size: a.size.unwrap_or(0),
        })
        .collect();

    let asset = select_release_asset(&assets, prefer_binary).ok_or_else(|| {
        format!(
            "Release {} found, but no Windows .exe asset was attached yet.",
            rel.tag_name
        )
    })?;

    Ok(UpdateCheckOutcome::UpdateAvailable(ReleaseInfo {
        tag_name: rel.tag_name,
        html_url: rel.html_url,
        notes: clean_release_notes(rel.body.as_deref().unwrap_or("")),
        asset,
    }))
}

fn build_client() -> Client {
    Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(180))
        .user_agent(format!("MeetMate-Updater/{CURRENT_VERSION}"))
        .build()
        .unwrap_or_else(|_| Client::new())
}

/// Query GitHub Releases for the latest version of MeetMate.
pub async fn check_for_update() -> Result<UpdateCheckOutcome, String> {
    let client = build_client();
    let resp = client
        .get(GITHUB_LATEST_RELEASE_URL)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("Network error checking updates: {e}"))?;

    if resp.status().as_u16() == 404 {
        return Ok(UpdateCheckOutcome::NoReleasesYet);
    }
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("GitHub API HTTP {status}: {body}"));
    }

    let text = resp
        .text()
        .await
        .map_err(|e| format!("Failed reading release metadata: {e}"))?;
    parse_latest_release_json(&text, CURRENT_VERSION)
}

/// Stream-download the latest binary (for instant hot-swap) or Setup installer and apply it.
pub async fn download_and_stage_update<F>(release: &ReleaseInfo, on_progress: F) -> Result<(), String>
where
    F: Fn(u64, u64) + Send + Sync,
{
    let client = build_client();
    let resp = client
        .get(&release.asset.download_url)
        .send()
        .await
        .map_err(|e| format!("Download failed: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Download failed: HTTP {}", resp.status()));
    }

    let total_bytes = resp.content_length().unwrap_or(release.asset.size);
    let is_setup = release.asset.name.to_ascii_lowercase().contains("setup");

    let current_exe = std::env::current_exe()
        .map_err(|e| format!("Failed locating current executable: {e}"))?;

    let (dest_path, use_hot_swap) = if !is_setup && can_hot_swap_binary() {
        let exe_dir = current_exe
            .parent()
            .ok_or_else(|| "Failed locating executable directory".to_string())?;
        let exe_name = current_exe
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("MeetMate.exe");
        (exe_dir.join(format!("{exe_name}.new")), true)
    } else {
        let update_dir = std::env::temp_dir().join("MeetMate-Update");
        std::fs::create_dir_all(&update_dir)
            .map_err(|e| format!("Failed creating temp update dir: {e}"))?;
        let safe_name: String = release
            .asset
            .name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        (update_dir.join(&safe_name), false)
    };

    let file = std::fs::File::create(&dest_path)
        .map_err(|e| format!("Failed creating update file: {e}"))?;
    let mut writer = BufWriter::with_capacity(256 * 1024, file);

    let mut downloaded: u64 = 0;
    let mut last_emit = Instant::now();
    let mut stream = resp.bytes_stream();

    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                drop(writer);
                let _ = std::fs::remove_file(&dest_path);
                return Err(format!("Download interrupted: {e}"));
            }
        };
        if let Err(e) = writer.write_all(&chunk) {
            drop(writer);
            let _ = std::fs::remove_file(&dest_path);
            return Err(format!("Failed writing update file: {e}"));
        }
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        if last_emit.elapsed() >= Duration::from_millis(65) {
            last_emit = Instant::now();
            on_progress(downloaded, total_bytes);
        }
    }

    if let Err(e) = writer.flush() {
        let _ = std::fs::remove_file(&dest_path);
        return Err(format!("Failed flushing update file: {e}"));
    }
    drop(writer);
    on_progress(downloaded, total_bytes.max(downloaded));

    if downloaded < 100_000 || (total_bytes > 0 && downloaded != total_bytes) {
        let _ = std::fs::remove_file(&dest_path);
        return Err(format!(
            "Downloaded file incomplete ({downloaded} of {total_bytes} bytes)."
        ));
    }

    if let Err(err) = verify_pe_header(&dest_path) {
        let _ = std::fs::remove_file(&dest_path);
        return Err(err);
    }

    if use_hot_swap {
        hot_swap_and_relaunch(&current_exe, &dest_path)
    } else {
        launch_setup_installer(&current_exe, &dest_path)
    }
}

fn verify_pe_header(path: &Path) -> Result<(), String> {
    let mut f = std::fs::File::open(path)
        .map_err(|e| format!("Failed opening downloaded file: {e}"))?;
    let mut magic = [0u8; 2];
    f.read_exact(&mut magic)
        .map_err(|e| format!("Failed reading downloaded header: {e}"))?;
    if &magic != b"MZ" {
        return Err("Downloaded file is not a valid Windows executable.".to_string());
    }
    Ok(())
}

/// Pure-Rust sub-50ms self-replacement on Windows:
/// Windows NTFS permits renaming a running `.exe`, so we move `MeetMate.exe -> MeetMate.exe.old`,
/// atomically rename `MeetMate.exe.new -> MeetMate.exe`, and spawn the updated binary immediately.
fn hot_swap_and_relaunch(current_exe: &Path, new_exe: &Path) -> Result<(), String> {
    let dir = current_exe
        .parent()
        .ok_or_else(|| "Missing executable parent directory".to_string())?;
    let name = current_exe
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("MeetMate.exe");
    let old_exe = dir.join(format!("{name}.old"));

    let _ = std::fs::remove_file(&old_exe);
    std::fs::rename(current_exe, &old_exe).map_err(|e| {
        let _ = std::fs::remove_file(new_exe);
        format!("Failed staging running executable for update: {e}")
    })?;

    if let Err(err) = std::fs::rename(new_exe, current_exe) {
        // Roll back if moving the new executable into place fails.
        let _ = std::fs::rename(&old_exe, current_exe);
        let _ = std::fs::remove_file(new_exe);
        return Err(format!("Failed activating updated executable: {err}"));
    }

    if let Err(err) = Command::new(current_exe)
        .args(["--after-update-pid", &std::process::id().to_string()])
        .spawn()
    {
        let _ = std::fs::rename(current_exe, new_exe);
        let _ = std::fs::rename(&old_exe, current_exe);
        return Err(format!("Failed launching updated MeetMate: {err}"));
    }

    Ok(())
}

/// Fallback installer flow using PowerShell `Wait-Process` (avoids broken `timeout /t` under `CREATE_NO_WINDOW`).
fn launch_setup_installer(current_exe: &Path, setup_path: &Path) -> Result<(), String> {
    let pid = std::process::id();
    let setup_escaped = setup_path.to_string_lossy().replace('\'', "''");
    let exe_escaped = current_exe.to_string_lossy().replace('\'', "''");
    let ps_script = format!(
        "$p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; \
         if ($p) {{ $p | Wait-Process -Timeout 12 -ErrorAction SilentlyContinue }}; \
         Start-Process -FilePath '{setup_escaped}' -ArgumentList '/SILENT','/CLOSEAPPLICATIONS','/NORESTART' -Wait; \
         $target = \"$env:LOCALAPPDATA\\Programs\\MeetMate\\MeetMate.exe\"; \
         if (Test-Path $target) {{ Start-Process -FilePath $target }} else {{ Start-Process -FilePath '{exe_escaped}' }}"
    );

    let mut cmd = Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-WindowStyle",
        "Hidden",
        "-Command",
        &ps_script,
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn()
        .map_err(|e| format!("Failed launching installer: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_versions_correctly() {
        assert!(is_newer_version("0.1.0", "v0.1.1"));
        assert!(is_newer_version("0.1.9", "v0.1.10"));
        assert!(is_newer_version("0.1.0", "0.2.0"));
        assert!(!is_newer_version("0.1.0", "v0.1.0"));
        assert!(!is_newer_version("0.2.0", "v0.1.9"));
    }

    #[test]
    fn prefers_binary_for_hot_swap_and_setup_for_full_install() {
        let json = r###"{
            "tag_name": "v0.2.0",
            "html_url": "https://github.com/satyakiabhijit/MeetMate/releases/tag/v0.2.0",
            "body": "## What's Changed\n- **Fast updates** via `MeetMate.exe`",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "MeetMate.exe",
                    "browser_download_url": "https://example.com/MeetMate.exe",
                    "size": 14000000
                },
                {
                    "name": "MeetMate-Setup-0.2.0.exe",
                    "browser_download_url": "https://example.com/MeetMate-Setup-0.2.0.exe",
                    "size": 41000000
                }
            ]
        }"###;

        let hot = parse_latest_release_json_with_mode(json, "0.1.0", true).expect("hot swap");
        match hot {
            UpdateCheckOutcome::UpdateAvailable(info) => {
                assert_eq!(info.asset.name, "MeetMate.exe");
                assert!(info.notes.contains("Fast updates"));
            }
            other => panic!("Expected UpdateAvailable, got {other:?}"),
        }

        let setup = parse_latest_release_json_with_mode(json, "0.1.0", false).expect("setup");
        match setup {
            UpdateCheckOutcome::UpdateAvailable(info) => {
                assert_eq!(info.asset.name, "MeetMate-Setup-0.2.0.exe");
            }
            other => panic!("Expected UpdateAvailable, got {other:?}"),
        }
    }
}
