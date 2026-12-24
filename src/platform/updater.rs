use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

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
    Downloading(String),
    Installing(String),
    Error(String),
}

#[derive(Debug, Deserialize)]
struct GithubReleaseJson {
    tag_name: String,
    html_url: String,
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

/// Prefer the Windows Setup `.exe` installer, falling back to a standalone `.exe`.
pub fn select_release_asset(assets: &[ReleaseAsset]) -> Option<ReleaseAsset> {
    assets
        .iter()
        .find(|a| {
            let l = a.name.to_ascii_lowercase();
            l.ends_with(".exe") && l.contains("setup")
        })
        .or_else(|| {
            assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"))
        })
        .cloned()
}

pub fn parse_latest_release_json(raw_json: &str, current_version: &str) -> Result<UpdateCheckOutcome, String> {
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

    let asset = select_release_asset(&assets).ok_or_else(|| {
        format!(
            "Release {} found, but no Windows .exe setup asset was attached yet.",
            rel.tag_name
        )
    })?;

    Ok(UpdateCheckOutcome::UpdateAvailable(ReleaseInfo {
        tag_name: rel.tag_name,
        html_url: rel.html_url,
        asset,
    }))
}

fn build_client() -> Client {
    Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(120))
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

/// Download the latest installer or binary and launch a detached helper that applies it after exit.
pub async fn download_and_stage_update(release: &ReleaseInfo) -> Result<(), String> {
    let client = build_client();
    let resp = client
        .get(&release.asset.download_url)
        .send()
        .await
        .map_err(|e| format!("Download failed: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Download failed: HTTP {}", resp.status()));
    }

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("Failed reading installer bytes: {e}"))?;
    if bytes.len() < 100_000 {
        return Err(format!(
            "Downloaded file looks incomplete ({} bytes).",
            bytes.len()
        ));
    }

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
    let asset_path = update_dir.join(&safe_name);
    std::fs::write(&asset_path, &bytes)
        .map_err(|e| format!("Failed writing installer file: {e}"))?;

    launch_staged_update(&asset_path)
}

fn launch_staged_update(asset_path: &PathBuf) -> Result<(), String> {
    let current_exe = std::env::current_exe()
        .map_err(|e| format!("Failed locating current executable: {e}"))?;
    let is_setup_installer = asset_path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.to_ascii_lowercase().contains("setup"));

    let script_path = asset_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("apply_update.cmd");

    let script = if is_setup_installer {
        format!(
            "@echo off\r\n\
             timeout /t 2 /nobreak >nul\r\n\
             \"{}\" /SILENT /CLOSEAPPLICATIONS /NORESTART\r\n\
             if exist \"%LOCALAPPDATA%\\Programs\\MeetMate\\MeetMate.exe\" (\r\n\
               start \"\" \"%LOCALAPPDATA%\\Programs\\MeetMate\\MeetMate.exe\"\r\n\
             ) else if exist \"%LOCALAPPDATA%\\Programs\\MeetMate\\meeting-copilot.exe\" (\r\n\
               start \"\" \"%LOCALAPPDATA%\\Programs\\MeetMate\\meeting-copilot.exe\"\r\n\
             ) else (\r\n\
               start \"\" \"{}\"\r\n\
             )\r\n",
            asset_path.display(),
            current_exe.display()
        )
    } else {
        format!(
            "@echo off\r\n\
             timeout /t 2 /nobreak >nul\r\n\
             copy /y \"{}\" \"{}\"\r\n\
             start \"\" \"{}\"\r\n",
            asset_path.display(),
            current_exe.display(),
            current_exe.display()
        )
    };

    std::fs::write(&script_path, script)
        .map_err(|e| format!("Failed creating updater script: {e}"))?;

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        Command::new("cmd")
            .args(["/C", &script_path.to_string_lossy()])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Failed launching updater: {e}"))?;
    }
    #[cfg(not(windows))]
    {
        Command::new("cmd")
            .args(["/C", &script_path.to_string_lossy()])
            .spawn()
            .map_err(|e| format!("Failed launching updater: {e}"))?;
    }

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
    fn selects_setup_installer_over_raw_exe() {
        let json = r#"{
            "tag_name": "v0.2.0",
            "html_url": "https://github.com/satyakiabhijit/MeetMate/releases/tag/v0.2.0",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "meeting-copilot.exe",
                    "browser_download_url": "https://example.com/meeting-copilot.exe",
                    "size": 12000000
                },
                {
                    "name": "MeetMate-Setup-v0.2.0.exe",
                    "browser_download_url": "https://example.com/MeetMate-Setup-v0.2.0.exe",
                    "size": 41000000
                }
            ]
        }"#;

        let out = parse_latest_release_json(json, "0.1.0").expect("parse release");
        match out {
            UpdateCheckOutcome::UpdateAvailable(info) => {
                assert_eq!(info.tag_name, "v0.2.0");
                assert_eq!(info.asset.name, "MeetMate-Setup-v0.2.0.exe");
            }
            other => panic!("Expected UpdateAvailable, got {other:?}"),
        }
    }
}
