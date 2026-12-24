# Installing Nexora on Windows

**Nexora** — *Your AI. Your Workspace. Your Control.*

> **Pre-Release Notice:** The public repository is live at [github.com/shi-stack-j/Nexora](https://github.com/shi-stack-j/Nexora) and unsigned **CI-generated artifacts** (`Nexora_x64-setup.exe`, `Nexora_0.1.0_x64_en-US.msi`, `SHA256SUMS.txt`) have been built by [Windows CI Run #1](https://github.com/shi-stack-j/Nexora/actions/runs/51646415672) (checksums verified; NSIS EXE installation and launch manually tested on Windows 11; MSI installation, application testing, and uninstallation manually tested on Windows 11 with user data preserved; clean Windows VM testing remains pending). **No version tag or official GitHub Release has been published yet** — CI artifacts are temporary build outputs, not published releases. The steps below describe the expected end-user flow once an official release is published.

## System Requirements

- **Operating System:** Windows 10 (build 19041 / 2004+ recommended for screen-sharing exclusion) or Windows 11, **64-bit (x64)** only
- **No developer tools required:** Normal users do **not** need Node.js, Rust, npm, CMake, LLVM, or Visual Studio
- **WebView2 Runtime:** Microsoft Edge WebView2 Runtime is required by Tauri 2. Nexora is configured with Tauri's silent `downloadBootstrapper`, which keeps the installer compact and automatically installs WebView2 on Windows machines that do not already have it
- **Internet requirements (first-time setup):**
  - Required during installation only if Microsoft Edge WebView2 Runtime is missing
  - Required when downloading optional local Whisper transcription models from Hugging Face
  - Required when connecting to cloud AI providers (not needed for local **Ollama** once installed and pulled)
- **Disk space:** Reserve space for optional Whisper models (`~142 MB` for `base`, `~490 MB` for `small`, `~1.5 GB` for `medium`) and any local Ollama models you pull

## Expected User Journey (Once Released)

1. **Download the official installer:** Go to the official Nexora GitHub Releases page and download either:
   - `Nexora_x64-setup.exe` *(recommended)* — per-user NSIS installer with Start Menu shortcut, optional Desktop shortcut, and clean uninstall registration.
   - `Nexora_<version>_x64_en-US.msi` — Windows Installer (WiX) package for managed deployments.
   - Also download `SHA256SUMS.txt` from the same release to verify file integrity.
2. **Verify your download (recommended):**
   ```powershell
   Get-FileHash .\Nexora_x64-setup.exe -Algorithm SHA256
   Get-Content .\SHA256SUMS.txt
   ```
   Confirm the SHA-256 hash matches `SHA256SUMS.txt` exactly before running the installer.
3. **Run the installer:** Launch the `.exe` or `.msi` and follow the prompts. No administrator rights are required for the per-user NSIS installer.
4. **Launch Nexora:** Open **Nexora** from the Windows Start Menu (or the optional Desktop shortcut).
5. **Configure an AI provider or Ollama:**
   - Open **AI Providers**.
   - **Option A — Zero-cost local AI:** Install [Ollama](https://ollama.com) separately (not bundled), start it locally, and select **Ollama** (`http://127.0.0.1:11434`, no API key required).
   - **Option B — Cloud or gateway provider:** Select any supported provider (14 total), enter your API key, click **Save Key** (stored encrypted in **Windows Credential Manager**), then test connection & select a model. Note that cloud providers may require their own accounts, quotas, or billing.
6. **Download a Whisper model when needed:** Open **Transcription** and click **Download Model** (`base` recommended first). Models are **not** bundled in the installer and are downloaded on demand from `ggerganov/whisper.cpp` on Hugging Face into:
   ```text
   %LOCALAPPDATA%\com.aidesktop.copilot\models
   ```
7. **Start using Nexora:** Use **Assistant**, **Transcription**, **Live Assistance**, **Floating Widget**, and **Profile** as needed.

## Unsigned Installer & Windows SmartScreen Note

Nexora is distributed on a **zero-budget** model without a paid Authenticode code-signing certificate initially. As a result, early releases will be marked **Unsigned beta build**, and Windows SmartScreen may show an unrecognized-app notice on first run.

- Verify `SHA256SUMS.txt` against your downloaded file.
- Only download installers from the official Nexora GitHub Releases page.
- **Do not disable Windows Defender or Windows SmartScreen.**

## Updating & Uninstalling

- **Updating:** Nexora does **not** include an automatic in-app updater yet. When new versions are released, download and run the newer installer from GitHub Releases. Your settings, conversations, profile data, Whisper models, and Windows Credential Manager keys are preserved because the app identifier (`com.aidesktop.copilot`) and WiX upgrade code stay consistent.
- **Uninstalling:** Open Windows **Settings → Apps → Installed apps → Nexora → Uninstall**.
