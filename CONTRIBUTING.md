# Contributing to MeetMate

Contributions, bug reports, and feature ideas are welcome!

## Getting Started

1. Fork and clone `https://github.com/satyakiabhijit/MeetMate.git`.
2. Follow the setup instructions in [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) to download the `wespeaker_en_voxceleb_CAM++.onnx` model and run tests locally.
3. Verify your changes before opening a PR:
   ```powershell
   cargo test --locked
   cargo build --release --locked
   ```

## Guidelines

- Keep audio callbacks non-blocking (copy samples only; no allocations/locks/network I/O in `cpal` callbacks).
- Keep transcripts (`<= 5 min` rolling) and speaker embeddings strictly in memory unless the user clicks an explicit export action.
- Never log or serialize API keys outside Windows Credential Manager.
- By contributing, you agree your contributions are licensed under the [MIT License](LICENSE).
