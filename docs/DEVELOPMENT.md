# MeetMate Development & Release Guide

## Architecture

MeetMate runs the UI on the main OS thread (`eframe` / `egui` Glow renderer), audio capture callbacks lock-free (`cpal` WASAPI only copies slices), network/LLM tasks on a `tokio` multi-thread runtime, and local speaker embeddings on a dedicated CPU thread — connected with bounded `mpsc` channels.

```text
src/
├── audio/
│   ├── capture.rs       # WASAPI loopback (Them) + microphone (Me) streams & device hot-swap
│   ├── resampler.rs     # rubato 16 kHz mono i16 PCM 100 ms chunks
│   ├── wav.rs           # 10s debug WAV writer (user-triggered only)
│   └── mod.rs           # Audio coordinator & headphone classifier
├── brain/
│   ├── answer.rs        # Question prompt, structured parser (summary + fenced code + bullets), failover
│   ├── detector.rs      # Question detection + repeat suppression
│   ├── llm.rs           # Google Gemini & Groq free-tier SSE streaming clients
│   ├── speaker.rs       # Local CPU sherpa-onnx speaker embeddings (in-memory only)
│   └── transcript.rs    # 5-minute in-memory transcript + mic-echo dedup + live speaker rename
├── config/
│   └── mod.rs           # AppConfig persistence (%APPDATA%\MeetMate\config.json)
├── platform/
│   ├── capture_guard.rs # WDA_EXCLUDEFROMCAPTURE enforcement & GetWindowDisplayAffinity checks
│   ├── credentials.rs   # Windows Credential Manager storage for API keys
│   ├── hotkeys.rs       # Global Win32 hotkeys thread
│   └── updater.rs       # GitHub Releases semver check + one-click Inno Setup updater
├── stt/
│   ├── gemini_live.rs   # Gemini Live WebSocket STT provider with session rotation & backoff
│   └── mod.rs           # SttProvider trait & coordinator
└── ui/
    ├── overlay.rs       # 70/30 MeetMate overlay, Settings window, code cards, export
    └── theme.rs         # Windows 11 dark-navy glass palette & vector icons
```

## Prerequisites (Windows)

- Windows 10 (2004+) or Windows 11
- [Rust stable toolchain](https://rustup.rs/) (`edition = "2024"`)
- Visual Studio C++ Build Tools (for native `sherpa-onnx` C-API linking; `sherpa-onnx-sys` automatically downloads prebuilt static libraries during build)
- *(Optional, for building local Setup installers)* [Inno Setup 6](https://jrsoftware.org/isinfo.php)

## Building & Running Locally

1. Download the local CPU speaker embedding model (`~28 MB`) into `models/`:
   ```powershell
   New-Item -ItemType Directory -Force -Path models | Out-Null
   Invoke-WebRequest `
     -Uri "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/wespeaker_en_voxceleb_CAM++.onnx" `
     -OutFile "models\wespeaker_en_voxceleb_CAM++.onnx"
   ```
2. Run tests and start MeetMate:
   ```powershell
   cargo test --locked
   cargo run
   ```
3. Build a release binary and installer locally:
   ```powershell
   cargo build --release --locked
   & "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" "installer\MeetMate.iss"
   ```
   The installer is written to `installer\Output\MeetMate-Setup-<version>.exe`.

## Automated GitHub Releases

[`.github/workflows/release.yml`](../.github/workflows/release.yml) runs on every push to `main` and on `v*` tags:
- Push to `main`: runs `cargo test --locked`, compiles `MeetMate.exe`, packages `MeetMate-Setup-<version>.exe`, and uploads workflow artifacts.
- Push a `v*` tag (or trigger `workflow_dispatch` with `release_tag`): publishes a **GitHub Release** with `MeetMate-Setup-<version>.exe`, `MeetMate.exe`, and `SHA256SUMS.txt`.

```powershell
# Bump version in Cargo.toml / Cargo.lock if desired, commit, then tag:
git tag v0.1.1
git push origin v0.1.1
```

Once published, installed MeetMate copies update in one click via **Settings → General → App Updates → One-Click Update**.

## Verification Checklist

Run through these checks before relying on MeetMate in a live call (especially screen-share visibility from a second device):

1. **Screen-Share Exclusion (Second Device Check)**:
   - Open MeetMate and ensure **Settings → General → Capture Protection → Exclude from screen capture** is **ON** and both windows report `0x11 Applied`.
   - Start a screen share (full screen and window share) in **Zoom**, **Google Meet**, and **Microsoft Teams**.
   - View the shared screen from a **second device** (phone or second laptop) and verify neither the MeetMate overlay nor its Settings window appears on the shared feed.
   - Toggle capture protection **OFF** briefly and verify the red `Visible` / Screenshot Debug Mode banner appears immediately, then click **Re-enable**.
2. **Audio & Echo Separation**:
   - Connect headphones; confirm no `Headphones required` warning banner appears.
   - Open **Settings → Audio → Save 10s WAV** while playing remote speech and speaking into your mic; confirm `them_<ts>.wav` and `me_<ts>.wav` play cleanly (`16 kHz` mono PCM).
3. **Live STT & Speaker Recognition**:
   - Speak into the mic (`Me`) and play multi-speaker audio (`Them`); verify `Me` stays `Me` while remote speakers populate as `Speaker 1`, `Speaker 2`, or `Unknown` without delaying text or answers.
   - Click any `Speaker K` badge to rename it and verify earlier lines update immediately.
4. **Live Answers (Spoken & Coding)**:
   - Trigger conceptual and coding questions (`Answer` button or `Alt+Shift+A`) and confirm first-word latency `<= 3s`, formatted opening paragraph + monospace code block + bullets, and `< / >` / `Copy` / `Copy Code` actions.
5. **Persistence & Export**:
   - Save API keys + Context Notes, restart MeetMate, and confirm they reload automatically.
   - Click **Export** in the header (or **Export Session (.md)** in **Settings → Audio**) and inspect the Markdown file in `Documents\MeetMate Exports\`.
