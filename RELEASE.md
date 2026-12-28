# VeilCopilot — Release Engineering & Zero-Budget Windows Distribution Guide

This document covers the **zero-budget** release architecture and maintainer workflow for building, verifying, and distributing **VeilCopilot** for Windows 10/11 (x64).

## Zero-Budget Distribution Architecture

VeilCopilot uses only free, open-source infrastructure — **no paid hosting, paid CI/CD, paid databases, paid signing certificates, or mandatory cloud services**:

| Component | Service / Tool | Cost | Free Limits & Caveats |
| --- | --- | --- | --- |
| Source code & issue tracker | Public GitHub repository | Free | Standard GitHub public repo terms |
| Windows CI & installer builds | GitHub Actions (`windows-latest`) | Free for public repositories | Subject to GitHub Actions concurrency, job timeout (CI: 45 min, Release: 50 min), and storage/retention limits (CI artifacts: 14 days, Release artifacts: 30 days) |
| Installer & checksum distribution | GitHub Releases (`softprops/action-gh-release`) | Free | Subject to GitHub Release asset size limits (2 GB per file; VeilCopilot installers stay compact because Whisper/Ollama models are not bundled) |
| Optional product website | GitHub Pages *(future, optional)* | Free for public repositories | Static HTML/docs only; subject to GitHub Pages bandwidth/size guidelines |
| Local speech-to-text models | Runtime download from Hugging Face (`ggerganov/whisper.cpp`) | Free | Requires user internet on first download; subject to upstream Hugging Face availability |
| Optional local AI | User-installed Ollama (`http://127.0.0.1:11434`) | Free | Uses the user's own CPU/GPU/RAM; not bundled |
| Optional cloud AI providers | User-supplied API keys (OpenAI, Gemini, Anthropic, etc.) | Paid/free per vendor | **Not free by default** — billed directly under each user's own vendor account and quota |
| Code signing *(optional, future)* | None initially (unsigned beta) | $0 initially | Windows SmartScreen may warn on unsigned installers; zero-cost OSS signing programs (e.g., SignPath Foundation) may be evaluated later |

> **Current Status:** The repository is at [github.com/shi-stack-j/VeilCopilot](https://github.com/shi-stack-j/VeilCopilot) (renamed in place from `shi-stack-j/Nexora`, preserving history and historical releases `v0.1.0`–`v0.1.3`). Historical **Nexora v0.1.0–v0.1.3** prereleases remain intact. **VeilCopilot v0.2.0-beta.1** is prepared as an **NSIS-only unsigned beta release** via `.github/workflows/release-windows.yml`; MSI packaging is deferred until a stable numeric release version.

## Compatibility & Identity Guarantees

- **Product / Display Name:** `VeilCopilot`
- **Release Version (beta):** `0.2.0-beta.1` (tag `v0.2.0-beta.1`)
- **Tagline:** `Your AI. Your Workspace. Your Control.`
- **New Bundle Identifier:** `app.veilcopilot.desktop` (data in `%LOCALAPPDATA%\app.veilcopilot.desktop`, credentials under `app.veilcopilot.desktop/provider/*`)
- **Legacy Nexora Identifier (read-only migration source):** `com.aidesktop.copilot` (settings, conversations, profile documents, models in `%LOCALAPPDATA%\com.aidesktop.copilot`, and credentials under `com.aidesktop.copilot/provider/*` remain untouched during non-destructive migration)
- **WiX Upgrade Code (pinned for VeilCopilot):** `01e079e5-a832-42bf-a5c2-e219a1cec782` (distinct from legacy Nexora's `8b87b2d9-705d-5833-921b-e0ccf8b75664`; never change across future VeilCopilot updates)
- **Bundler targets:** `["nsis", "msi"]` configured in `src-tauri/tauri.conf.json`; **beta builds emit NSIS only** because WiX v3 rejects non-numeric pre-release suffixes (such as `-beta.1`). MSI builds resume on stable numeric versions.
- **Native runtime DLLs:** `sherpa-onnx-c-api.dll`, `sherpa-onnx-cxx-api.dll`, `onnxruntime.dll`, and `onnxruntime_providers_shared.dll` are bundled beside `ai-desktop-copilot.exe` via `bundle.resources`.
- **Whisper models:** Downloaded at runtime — never bundled into the installer.
- **WebView2 runtime:** `downloadBootstrapper` (`silent: true`) keeps installers compact while installing WebView2 automatically on Windows 10 machines that lack it (requires internet during install when absent).

## Prerequisites for Local Windows Release Builds

- Windows 10/11 x64
- Node.js 22+ and npm
- Rust stable (`x86_64-pc-windows-msvc`) with `rustfmt`
- Visual Studio Build Tools (C++ workload / MSVC linker)
- CMake and LLVM/`libclang` (required by `whisper-rs-sys` / `bindgen`; set `LIBCLANG_PATH` to LLVM's `bin` folder)
- Internet access on first `tauri build` so Tauri CLI can fetch NSIS (`makensis.exe`) and WiX Toolset (`candle.exe` / `light.exe`) into `%LOCALAPPDATA%\tauri\`

## Local Production Build

```powershell
# 1. Verify formatting, Rust checks, tests, and frontend bundle
cargo fmt --all --manifest-path src-tauri/Cargo.toml -- --check
cargo check --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml --lib
node --test src/utils/*.test.mjs
npm run build

# 2. Generate genuine NSIS (.exe) installer for beta (use --bundles nsis,msi for stable numeric releases)
npx tauri build --target x86_64-pc-windows-msvc --bundles nsis

# 3. Verify executable, 4 runtime DLLs, canonical NSIS installer, and generate dist-release/SHA256SUMS.txt
#    (Add -RequireMsi for stable numeric releases.)
powershell -ExecutionPolicy Bypass -File ./scripts/verify-windows-release.ps1 -TargetTriple x86_64-pc-windows-msvc
```

Staged output in `dist-release/`:
- `VeilCopilot_x64-setup.exe` (verified & staged from `VeilCopilot_0.2.0-beta.1_x64-setup.exe`, NSIS per-user installer)
- `SHA256SUMS.txt` (SHA-256 digests, self-verified by the script)
- *(Future stable numeric releases with `-RequireMsi` will also include `VeilCopilot_<version>_x64_en-US.msi`.)*

## Automated GitHub Actions Workflows

1. **Continuous Integration** (`.github/workflows/ci-windows.yml`)
   - Triggers on `push` / `pull_request` to `main` / `master` and manual `workflow_dispatch`.
   - Uses `actions/checkout@v4`, `actions/setup-node@v4` (Node 22), `dtolnay/rust-toolchain@stable`, `KyleMayes/install-llvm-action@v2` (LLVM 17 + `LIBCLANG_PATH`), and `Swatinem/rust-cache@v2`.
   - Runs `cargo fmt --check`, `cargo check`, `cargo test --lib`, frontend `node --test`, `npm run build`, builds the NSIS beta installer, verifies checksums and all 4 runtime DLLs via `scripts/verify-windows-release.ps1`, and uploads artifacts (`VeilCopilot-windows-x64`, 14-day retention).
   - Permissions: `contents: read`.
2. **Draft Release Automation** (`.github/workflows/release-windows.yml`)
   - Triggers on version tags matching `v*` (e.g., `v0.2.0-beta.1`, `v1.0.0`) or manual `workflow_dispatch` (note: draft release creation runs only when `startsWith(github.ref, 'refs/tags/v')`).
   - Runs the full test gate first; any failure stops the workflow before creating a release.
   - Uploads workflow artifacts (`VeilCopilot-windows-x64-release`, 30-day retention).
   - Always creates a **draft** prerelease (`draft: true`, `prerelease: true`, `generate_release_notes: true`) for maintainer review before public publication.
   - Permissions: `contents: write`.

## Tagging a Release

```bash
# Ensure version matches in package.json, src-tauri/Cargo.toml, and src-tauri/tauri.conf.json
git tag v0.2.0-beta.1
git push origin v0.2.0-beta.1
```

Then review the generated draft release in GitHub → **Releases**, verify attached artifacts (`VeilCopilot_x64-setup.exe`, `SHA256SUMS.txt`), test installation on a clean Windows 10/11 VM, and publish manually.

## Verifying SHA-256 Checksums (PowerShell)

```powershell
Get-FileHash .\VeilCopilot_x64-setup.exe -Algorithm SHA256
Get-Content .\SHA256SUMS.txt
```

## Windows Code Signing (Unsigned Beta vs. Optional Future Signing)

- **Unsigned Beta (default, zero-budget):** When signing secrets are absent, CI produces unsigned installers and labels the draft release `Unsigned beta build (no signing certificate configured)`. Windows SmartScreen may display an unrecognized-app warning. Never disable Windows security or instruct users to bypass OS protections.
- **Optional Future Signing (free OSS program or user-supplied cert):** If signing secrets are later configured in GitHub Actions (never commit certificates or private keys):
  - `WINDOWS_CERTIFICATE_BASE64` — Base64-encoded `.pfx` code-signing certificate
  - `WINDOWS_CERTIFICATE_PASSWORD` — Password for the `.pfx` file
  - `WINDOWS_CERT_THUMBPRINT` — SHA-1 thumbprint of the certificate
  - `WINDOWS_TIMESTAMP_URL` — RFC 3161 TSP timestamp server URL

`release-windows.yml` imports the certificate into the ephemeral runner store, passes thumbprint + timestamp URL to Tauri via a temporary `--config` override file, deletes temporary files in `finally`, and never echoes secret values.

## Troubleshooting

- **Missing NSIS / WiX tools:** Tauri downloads them automatically into `%LOCALAPPDATA%\tauri\`. Ensure outbound HTTPS is allowed during the first build.
- **MSVC linker errors (`link.exe` not found):** Run from a Visual Studio Developer PowerShell or call `vcvars64.bat`.
- **LLVM / `libclang.dll` missing:** Install LLVM and set `LIBCLANG_PATH` to `<LLVM>\bin`.
- **WiX upgrade mismatch:** Keep `bundle.windows.wix.upgradeCode` unchanged (`01e079e5-a832-42bf-a5c2-e219a1cec782`) across every future VeilCopilot version.
- **Duplicate `com.aidesktop.copilot` data warning:** Never alter `identifier` in `tauri.conf.json` without implementing a data/credential migration path first; legacy `com.aidesktop.copilot` remains a read-only migration source.
