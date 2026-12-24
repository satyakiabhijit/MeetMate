# MeetMate

Windows 10/11 desktop Meeting Copilot built in Rust (`eframe`/`egui` Glow, WASAPI loopback + microphone, `rubato`, `tokio`, Gemini Live STT, Google Gemini & Groq free-tier answers, local CPU `sherpa-onnx` speaker recognition, and Windows capture exclusion via `WDA_EXCLUDEFROMCAPTURE`).

## Features
- **Stealth Glass Overlay**: Borderless, always-on-top, draggable, resizable, adjustable opacity (`35–96%`), excluded from screen sharing (`WDA_EXCLUDEFROMCAPTURE`) with live verification banner.
- **Dual-Stream Audio & Live STT**: Separate WASAPI loopback (`Them`) and microphone (`Me`) 16 kHz mono PCM streams to Gemini Live (`gemini-transcribe-live-1`).
- **Speaker Recognition & Echo Guard**: Local CPU embeddings (`sherpa-onnx` + `wespeaker_en_voxceleb_CAM++.onnx`, in-memory only) label `"Them"` speakers as `"Speaker 1"`, `"Speaker 2"`, or `"Unknown"`, allow live renaming/correction, warn when speakers are active without headphones, and remove mic-bleed duplicate text.
- **Interview Answers**: Question detection (including speaker-pause trigger) streaming a concise opening paragraph + supporting bullets from **Google Gemini** or **Groq** with `<= 3s` first-word failover.
- **One-Click Updater**: Check & install newer Windows Setup releases directly from **Settings → General → App Updates**.

## Local Build & Test
1. Place `wespeaker_en_voxceleb_CAM++.onnx` in `models/` (downloaded automatically in CI, or download from [`k2-fsa/sherpa-onnx` speaker-recognition-models](https://github.com/k2-fsa/sherpa-onnx/releases/tag/speaker-recongition-models)).
2. Run tests and app:
   ```powershell
   cargo test
   cargo run
   ```

## Publishing a Release (`MeetMate-Setup`)
GitHub Actions (`.github/workflows/release.yml`) builds `MeetMate-Setup-<version>.exe` automatically on every push to `main`, and publishes a GitHub Release when you push a version tag (or run the workflow manually with `release_tag`):
```powershell
git tag v0.1.1
git push origin v0.1.1
```
Once published, existing installations can update in one click via **Settings → General → App Updates → One-Click Update**.
