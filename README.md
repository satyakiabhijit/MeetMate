<p align="center">
  <img src="docs/meetmate.png" width="112" alt="MeetMate">
</p>

<h1 align="center">MeetMate</h1>

<p align="center">
  An open-source Windows 10/11 meeting & interview copilot overlay built in Rust — invisible to screen sharing via <code>WDA_EXCLUDEFROMCAPTURE</code>.
</p>

<p align="center">
  <a href="https://github.com/satyakiabhijit/MeetMate/releases/latest"><img src="https://img.shields.io/github/v/release/satyakiabhijit/MeetMate?label=release" alt="Latest release"></a>
  <a href="https://github.com/satyakiabhijit/MeetMate/releases"><img src="https://img.shields.io/github/downloads/satyakiabhijit/MeetMate/total" alt="Downloads"></a>
  <img src="https://img.shields.io/badge/Windows-10%202004%2B%20%7C%2011-0078D4" alt="Windows 10 2004+ or Windows 11">
  <img src="https://img.shields.io/badge/Rust-2024-orange" alt="Rust">
  <a href="LICENSE"><img src="https://img.shields.io/github/license/satyakiabhijit/MeetMate" alt="License"></a>
</p>

<p align="center">
  <a href="#download"><b>Download</b></a> ·
  <a href="#features"><b>Features</b></a> ·
  <a href="#first-launch"><b>First launch</b></a> ·
  <a href="#hotkeys"><b>Hotkeys</b></a> ·
  <a href="#privacy"><b>Privacy</b></a> ·
  <a href="docs/DEVELOPMENT.md"><b>Building</b></a> ·
  <a href="CONTRIBUTING.md"><b>Contributing</b></a>
</p>

<p align="center">
  <img src="docs/screenshots/meetmate-ui.jpg" alt="MeetMate Overlay and Settings UI" width="880">
</p>

## Features

### Invisible to screen capture

- Uses Win32 `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` (`0x11`) on every MeetMate window and verifies it every 2 seconds via `GetWindowDisplayAffinity`.
- Shows a live status pill and red alert banner if capture exclusion fails or when you temporarily toggle **Exclude from screen capture** off to take screenshots.
- Dark navy glass overlay (`#0B0F1A`) with adjustable opacity (`35–96%`), borderless drag/resize, and always-on-top window behavior.

### Real-time dual-stream audio & live transcription

- Captures **system output audio** (`Them`, WASAPI loopback) and **microphone audio** (`Me`) on separate streams in `16 kHz` mono 16-bit PCM `100 ms` chunks (`cpal` + `rubato`), handling device changes automatically.
- Streams both channels independently over WebSockets to **Gemini Live** (`gemini-transcribe-live-1`), showing italic interim text immediately and replacing it with final text.
- Rotates long sessions cleanly before limits with backoff and rate-limit warnings.

### Coding & spoken interview answers (free tiers)

- Automatically detects questions in `"Them"` lines—including unpunctuated questions on speaker pause—plus an instant **Answer** button / hotkey (`Alt+Shift+A`).
- Supports **Google Gemini** (`gemini-3.5-flash-lite`, `gemini-3.5-flash`, `gemini-3.8-flash`) and **Groq** (`llama-3.1-8b-instant`, `llama-3.3-70b-versatile`) with selectable main & backup failover if a model exceeds the `3s` first-word target or hits rate limits.
- **Structured answers**: behavioral/conceptual questions produce a short opening paragraph + 3–4 bullets; coding/SQL/algorithm questions stream a concise complexity summary + syntax-clean monospace **code block** (with **Copy Code**) + edge-case bullets.
- **70 / 30 answer-first layout**: `Suggested Answer` takes 70% height (`16px` text, `1.5` line height, pinned `< / >`, `Copy`, and `Answer` buttons) above a compact `Transcript` reference card.

### Local speaker recognition & echo protection

- Strictly separates `Me` (mic) from `Them` (loopback) and runs **local CPU speaker embeddings** via `sherpa-onnx` (`wespeaker_en_voxceleb_CAM++.onnx`) to label remote participants as `"Speaker 1"`, `"Speaker 2"`, etc., without delaying live text or answers.
- Flags short clips or overlapping voices as `"Unknown"` instead of guessing, with an adjustable confidence slider (`0.30–0.85`).
- Click any `"Speaker K"` or `"Unknown"` badge in the transcript to **rename** that speaker across all earlier lines or reassign a turn.
- Monitors output devices for speakers vs. headphones and automatically strips mic-bleed duplicate text.

### Persistent settings, export & one-click updates

- **Survives updates & restarts**: API keys stay in **Windows Credential Manager**, while context notes, model selections, language, opacity, font size, and speaker threshold persist in `%APPDATA%\MeetMate\config.json` (never wiped by installer upgrades).
- **Session export**: One-click Markdown export (**Export** header button or **Settings → Audio → Export Session (.md)**) writes Q&As, code blocks, and speaker-labeled transcript to `Documents\MeetMate Exports\`.
- **One-Click Update**: Check and install newer GitHub Releases silently from **Settings → General → App Updates**.

## Download

Get the latest Windows installer (`MeetMate-Setup-<version>.exe`) or portable binary (`MeetMate.exe`) from [**GitHub Releases**](https://github.com/satyakiabhijit/MeetMate/releases/latest).

1. Download and run **`MeetMate-Setup-<version>.exe`** (installs per-user to `%LOCALAPPDATA%\Programs\MeetMate` — no admin UAC prompt needed).
2. Launch **MeetMate** from the Start Menu or Desktop shortcut.

*(If you don't see a release on the Releases page yet, GitHub Actions builds and publishes one automatically whenever a `v*` version tag is pushed — see [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).)*

## First launch

1. **Put on headphones** so system audio doesn't bleed into your microphone.
2. Open **Settings → AI & Context**:
   - Enter your **Gemini Key** (from [Google AI Studio](https://aistudio.google.com/apikey)) for live transcription and/or Gemini answers.
   - Optionally enter a **Groq Key** (from [Groq Console](https://console.groq.com/keys)) and pick **Answer By: Google Gemini | Groq**.
   - Click **Test** next to Gemini, Groq, and Answer By to verify live connections.
   - Optionally paste your resume/project summary into **Context Notes** (use the built-in **Gemini / ChatGPT / Claude** links + **Copy PDF Prompt** to summarize a PDF in seconds).
   - Click **Save & Apply** so your keys and context persist across restarts and updates.
3. Verify screen-share invisibility before joining a real call (see the [Verification Checklist](docs/DEVELOPMENT.md#verification-checklist)).

## Hotkeys

| Action | Default Shortcut |
| --- | --- |
| Show / Hide overlay | `Alt + Shift + O` |
| Pause / Resume capture | `Alt + Shift + P` |
| Clear transcript & delete voice embeddings | `Alt + Shift + C` |
| Answer latest `"Them"` question now | `Alt + Shift + A` |
| Previous answer | `Alt + Shift + [` |
| Next answer | `Alt + Shift + ]` |
| Copy current Q&A | `Alt + Shift + Y` |

## Privacy

- Live transcripts stay **in memory only** for a rolling **5-minute** window and are never saved automatically to disk (sessions are written only when you explicitly click **Export** or **Save 10s WAV**).
- Voice embeddings (`sherpa-onnx` CPU) exist **only in RAM** and are zeroed/deleted when you clear the overlay, click **End Meeting / Delete Voice Embeddings**, or exit MeetMate.
- API keys are stored solely in **Windows Credential Manager** (`MeetMate`) and are never logged or written to `config.json`.
- Transcript text sent for answers is wrapped as untrusted `<recent_transcript_data>` so spoken prompt-injection attempts are ignored.

## FAQ

- **Will `WDA_EXCLUDEFROMCAPTURE` hide MeetMate on every screen-share app?**
  It works on Windows 10 2004+ / Windows 11 with modern capture APIs (`Zoom`, `Google Meet`, `Microsoft Teams`, `Discord`, `OBS Window/Display Capture` on standard Desktop Window Manager compositing). Always test from a second device on your exact meeting client, because capture behavior depends on the OS version and meeting client's capture API.
- **Why does MeetMate ask for headphones?**
  Keeping `"Me"` (microphone) and `"Them"` (system output) clean prevents acoustic echo; MeetMate also detects and removes duplicate `"Me"` text if loopback audio leaks into the mic.

## Credits

| Project | License | Role |
| --- | --- | --- |
| [eframe / egui](https://github.com/emilk/egui) | MIT / Apache-2.0 | Transparent Glow glass UI & multi-viewport Settings window |
| [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) | Apache-2.0 | Local CPU speaker embedding extraction (`wespeaker_en_voxceleb_CAM++.onnx`) |
| [cpal](https://github.com/RustAudio/cpal) | Apache-2.0 | WASAPI loopback (`Them`) & microphone (`Me`) capture |
| [rubato](https://github.com/HEnquist/rubato) | MIT | Audio resampling to `16 kHz` mono PCM |
| [tokio](https://github.com/tokio-rs/tokio) & [tokio-tungstenite](https://github.com/snapview/tokio-tungstenite) | MIT | Async runtime & Gemini Live WebSockets |
| [reqwest](https://github.com/seanmonstar/reqwest) | MIT / Apache-2.0 | Google Gemini, Groq & GitHub Releases HTTPS streaming |
| [keyring](https://github.com/hwchen/keyring-rs) | MIT / Apache-2.0 | Windows Credential Manager secret storage |
| [windows-rs](https://github.com/microsoft/windows-rs) | MIT / Apache-2.0 | Win32 `WDA_EXCLUDEFROMCAPTURE`, DWM & global hotkeys |

## Building from source

Build prerequisites, module architecture, tests (including multi-speaker evaluation), release packaging, and the screen-share verification checklist are in [**docs/DEVELOPMENT.md**](docs/DEVELOPMENT.md).

## License

MIT. See [LICENSE](LICENSE).

## Star History

<a href="https://www.star-history.com/?repos=satyakiabhijit%2FMeetMate&type=date&legend=top-left">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=satyakiabhijit/MeetMate&type=date&theme=dark&legend=top-left" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=satyakiabhijit/MeetMate&type=date&legend=top-left" />
   <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=satyakiabhijit/MeetMate&type=date&legend=top-left" />
 </picture>
</a>
