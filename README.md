<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="public/brand/veilcopilot-logo-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="public/brand/veilcopilot-logo-light.svg" />
    <img alt="VeilCopilot" src="public/brand/veilcopilot-logo-dark.svg" width="280" />
  </picture>
</p>

<h3 align="center">Your AI. Your Workspace. Your Control.</h3>

<p align="center">
  <strong>Your AI Assistant. Not on Your Shared Screen.</strong>
</p>

<p align="center">
  Open-source, local-first Windows desktop AI workspace built with Tauri 2, Rust, and React.<br />
  Live microphone &amp; system audio transcription via local Whisper &bull; 14 AI providers &amp; Ollama &bull; Screen-sharing privacy.
</p>

<p align="center">
  <strong>Status:</strong> Beta (v0.2.0-beta.1) &bull;
  <strong>Platform:</strong> Windows 10/11 (x64) &bull;
  <strong>License:</strong> <a href="LICENSE">MIT</a>
</p>

> **Beta Notice:** VeilCopilot continues the existing repository at [github.com/shi-stack-j/VeilCopilot](https://github.com/shi-stack-j/VeilCopilot) (renamed from `shi-stack-j/Nexora`, preserving history and historical releases `v0.1.0`–`v0.1.3`). **v0.2.0-beta.1** introduces the full VeilCopilot identity (`app.veilcopilot.desktop`), non-destructive migration from legacy Nexora (`com.aidesktop.copilot`), single-instance focus handling, and bundled Sherpa-ONNX / ONNX Runtime DLLs. This beta ships as an **unsigned NSIS installer only** (`VeilCopilot_0.2.0-beta.1_x64-setup.exe`); MSI packaging is deferred until a stable numeric release version.

---

## Table of Contents

1. [Product Overview](#product-overview)
2. [Main Features](#main-features)
3. [Supported AI Providers (14)](#supported-ai-providers-14)
4. [Ollama &amp; Local AI Support](#ollama--local-ai-support)
5. [Local Whisper Transcription](#local-whisper-transcription)
6. [Simultaneous Microphone &amp; System Audio Capture](#simultaneous-microphone--system-audio-capture)
7. [Live Assistance &amp; Floating Widget](#live-assistance--floating-widget)
8. [Profile &amp; Contextual Knowledge](#profile--contextual-knowledge)
9. [Screen-Sharing Exclusion &amp; Limitations](#screen-sharing-exclusion--limitations)
10. [Transparency Controls](#transparency-controls)
11. [Privacy &amp; Security Architecture](#privacy--security-architecture)
12. [Implementation &amp; Verification Status](#implementation--verification-status)
13. [Windows Installation Instructions](#windows-installation-instructions)
14. [First-Run Setup](#first-run-setup)
15. [Provider Configuration](#provider-configuration)
16. [System Requirements](#system-requirements)
17. [Architecture &amp; Technology Stack](#architecture--technology-stack)
18. [Developer Setup](#developer-setup)
19. [Testing Instructions](#testing-instructions)
20. [Troubleshooting](#troubleshooting)
21. [Contributing](#contributing)
22. [License &amp; Third-Party Notices](#license--third-party-notices)
23. [Roadmap](#roadmap)
24. [Known Limitations](#known-limitations)

---

## Product Overview

**VeilCopilot** is a Windows-first desktop AI assistant designed for people who want real-time transcription, multi-provider AI chat, personal context, and screen-sharing privacy in one lightweight native app — without mandatory cloud hosting, subscriptions, or developer tools at runtime.

- **Bring your own AI:** Use a local **Ollama** model for zero-cost offline inference, connect a local OpenAI-compatible gateway such as **FreeLLMAPI**, or plug in API keys for 12 cloud AI providers (billed directly by your chosen provider, if applicable).
- **Local speech-to-text:** Transcription runs locally on your machine using `whisper.cpp` via `whisper-rs`. No audio is uploaded to a cloud transcription service.
- **Native Windows privacy:** Toggle display-affinity exclusion (`WDA_EXCLUDEFROMCAPTURE`) and taskbar button hiding (`ITaskbarList::DeleteTab`) for supported Windows capture APIs.
- **Zero-budget & open source:** Free to self-build, inspect, and extend under the MIT License.

---

## Main Features

- **Assistant Workspace:** Multi-turn streaming chat with shared Markdown rendering (headings, GFM tables, syntax-highlighted code blocks, inline/block math), stop/cancel controls, and conversation persistence.
- **Live Assistance Panel & Floating Widget:** Dedicated always-on-top compact overlay and expandable translucent assistance panel synchronized with the main dashboard's transcript and AI state.
- **Simultaneous Audio Capture:** Independent microphone capture (`cpal`) and system audio loopback capture (Windows WASAPI) feeding one bounded inference pipeline.
- **Incremental Local Whisper Transcription:** Voice Activity Detection (VAD), bounded inference queue, two-stage provisional/finalized utterances, and Hindi / English / Roman Hinglish language support.
- **Interactive Transcript Chunks:** Select one or multiple microphone/system transcript segments, merge chronologically with overlap cleanup, edit the draft, and send directly to the assistant.
- **14 AI Providers + Resilience Layer:** Shared pooled HTTP client, streaming SSE handling, centralized error normalization (15 categories), sanitized diagnostics, retry policy, timeouts, stream guards, and health monitoring.
- **Profile & Contextual Knowledge:** Upload or paste resumes (`PDF`, `DOCX`, `TXT`), job descriptions, skills, experience, and custom instructions injected into AI requests.
- **Native Windows Controls:** System tray integration, customizable global hotkeys (`Ctrl+Shift+Space`, `Ctrl+Shift+A`, `Ctrl+Shift+T`), screen-sharing exclusion, taskbar hiding, and adjustable Live Assistance glass transparency (`0–100%`).

---

## Supported AI Providers (14)

See [PROVIDERS.md](PROVIDERS.md) for endpoint details, model discovery routes, capability badges, and notes.

| Category | Provider | ID | Default Base URL | Auth | Billing Note |
| --- | --- | --- | --- | --- | --- |
| Local | **Ollama** | `ollama` | `http://127.0.0.1:11434` | None | Free (runs locally) |
| Gateway | **FreeLLMAPI** | `freellmapi` | `http://localhost:3001/v1` | Bearer API key | Depends on your gateway |
| Native API | **Google Gemini** | `gemini` | `https://generativelanguage.googleapis.com/v1beta` | `x-goog-api-key` | External vendor terms/quota |
| Native API | **Anthropic Claude** | `anthropic` | `https://api.anthropic.com` | `x-api-key` + `anthropic-version` | External vendor billing |
| Search-Grounded | **Perplexity AI** | `perplexity` | `https://api.perplexity.ai` | Bearer API key | External vendor billing; preserves citations |
| OpenAI-Compatible | **OpenAI** | `openai` | `https://api.openai.com/v1` | Bearer API key | External vendor billing |
| OpenAI-Compatible | **Groq** | `groq` | `https://api.groq.com/openai/v1` | Bearer API key | External vendor terms/quota |
| OpenAI-Compatible | **OpenRouter** | `openrouter` | `https://openrouter.ai/api/v1` | Bearer API key | External vendor terms/billing |
| OpenAI-Compatible | **DeepSeek** | `deepseek` | `https://api.deepseek.com` | Bearer API key | External vendor billing |
| OpenAI-Compatible | **Mistral AI** | `mistral` | `https://api.mistral.ai/v1` | Bearer API key | External vendor terms/billing |
| OpenAI-Compatible | **xAI (Grok)** | `xai` | `https://api.x.ai/v1` | Bearer API key | External vendor billing |
| OpenAI-Compatible | **Together AI** | `together` | `https://api.together.xyz/v1` | Bearer API key | External vendor billing |
| OpenAI-Compatible | **Cerebras** | `cerebras` | `https://api.cerebras.ai/v1` | Bearer API key | External vendor terms/billing |
| OpenAI-Compatible | **Fireworks AI** | `fireworks` | `https://api.fireworks.ai/inference/v1` | Bearer API key | External vendor billing |

> **Verification note:** All 14 providers are implemented and covered by automated **mock HTTP** tests in Rust (`src-tauri/src/intelligence/provider_tests.rs` and `resilience_tests.rs`) and frontend unit tests (`src/utils/providers.test.mjs`). Not all 14 providers have been live-tested against production vendor APIs.

---

## Ollama & Local AI Support

VeilCopilot connects directly to a local [Ollama](https://ollama.com) instance (default `http://127.0.0.1:11434`, customizable in **AI Providers**):

- No API key required.
- Discovers locally installed models via `GET /api/tags`.
- Supports streaming and non-streaming completions.
- Reports actionable errors if Ollama is not installed or not running.
- Ollama is **optional** and **not bundled** with VeilCopilot.

---

## Local Whisper Transcription

VeilCopilot uses local `whisper.cpp` inference through `whisper-rs` (`0.16.0`):

- **Supported models** (downloaded on demand from Hugging Face `ggerganov/whisper.cpp`, never bundled into installers):
  - `base` (`ggml-base.bin`, ~142 MB) — default
  - `small` (`ggml-small.bin`, ~490 MB)
  - `medium` (`ggml-medium.bin`, ~1.5 GB)
- **Storage location:** `%LOCALAPPDATA%\com.aidesktop.copilot\models`
- **Safe download lifecycle:** Downloads asynchronously into a `.part` temporary file, supports cancellation and duplicate-download prevention, verifies HTTP status and non-empty file size, and renames atomically when complete.
- **Note on model checksums:** Expected SHA-256 digests in `src-tauri/src/transcription/model_manager.rs` are currently intentionally empty (skipped until authoritatively pinned).
- **Multilingual support:** Supports English (`en`), Hindi (`hi`), and auto/Roman Hinglish (`auto`). Uses `detect_language = false` to avoid the `whisper.cpp` zero-segment decoding bug.
- **Two-stage live transcripts:** Provisional hypotheses update in place while speaking and finalize on natural pauses detected by VAD.

---

## Simultaneous Microphone & System Audio Capture

- Captures **microphone input** (`cpal`) and **system audio loopback** (Windows WASAPI) at the same time.
- Both producers feed a single shared bounded inference queue (`BoundedInferenceQueue`) consumed by one Whisper worker to bound memory usage and prevent blocking the UI thread.
- Transcript entries clearly tag their audio source (Microphone vs. System Audio) and share one synchronized `TranscriptStore` across the Main Dashboard, Live Assistance Panel, and Floating Widget.
- Pipeline stop and application exit perform safe non-blocking shutdown outside the IPC/UI thread.

---

## Live Assistance & Floating Widget

- **Floating Widget:** Compact always-on-top draggable overlay displaying session timer, live microphone/system capture status, start/stop controls, and quick access to Live Assistance. Always omits a taskbar button.
- **Live Assistance Panel:** Separate translucent always-on-top overlay synchronized with the main app's transcript, AI streaming replies, and provider state.
- **Interactive Transcript Chunks:** Check one or more chunks (selection uses stable IDs and survives live updates), click **Merge Selected** to combine chronologically and edit the prompt, or click **Ask AI** on an individual chunk.
- **Global Shortcuts (Windows, customizable):**
  - `Ctrl+Shift+Space` — Toggle window
  - `Ctrl+Shift+A` — Open Assistant
  - `Ctrl+Shift+T` — Open Transcription

---

## Profile & Contextual Knowledge

- Manage reusable personal/professional background, skills, education, experience, and custom instructions under **Profile / My Context**.
- Upload or paste resumes (`PDF`, `DOCX`, `TXT`) and review/edit extracted text before saving.
- Attach, toggle, replace, or remove an active **Job Description** (with company name and role) independently of your personal profile.
- Active context is assembled in Rust (`src-tauri/src/intelligence/context_builder.rs`) and included in AI completion requests across providers.

---

## Screen-Sharing Exclusion & Limitations

When **Screen-Sharing Privacy** is enabled, VeilCopilot applies two native Windows APIs:

1. **Window capture exclusion:** `SetWindowDisplayAffinity` with `WDA_EXCLUDEFROMCAPTURE` (`0x00000011`), requiring Windows 10 2004 (build 19041) or newer.
2. **Taskbar hiding:** `ITaskbarList::DeleteTab` (via Tauri `set_skip_taskbar`) hides Main Dashboard and Live Assistance taskbar buttons while privacy is active, and restores them on exit.

### Honest Limitations

- **Not universal invisibility:** `WDA_EXCLUDEFROMCAPTURE` only hides VeilCopilot from supported Windows capture APIs (such as modern Graphics Capture and standard Desktop Duplication callers). It **cannot** guarantee exclusion from every screen recorder, capture card, external camera, remote desktop driver, older OS build, or third-party app using non-standard capture paths.
- Users should verify how VeilCopilot appears in their specific meeting or recording tool before relying on it in sensitive sessions.

---

## Transparency Controls

Live Assistance features a native transparent Tauri window paired with Windows DWM alpha-behind composition and a **0–100% Transparency Slider** in the header:

- `0%` — Nearly opaque, maximum readability.
- `50%` — Balanced translucent glass (default).
- `100%` — Maximum transparency showing desktop/apps behind the window.
- Surface hierarchy keeps outer shell most translucent while preserving readability on panels, cards, transcripts, and input areas in both dark and light themes.
- Persisted across restarts in `settings.json`.

---

## Privacy & Security Architecture

- **API keys:** Stored exclusively in **Windows Credential Manager** (DPAPI-encrypted per provider via `CredWriteW` / `CredReadW` / `CredDeleteW` under `com.aidesktop.copilot/provider/<id>`). Never written to `localStorage`, `sessionStorage`, JSON files, or logs, and masked in the UI.
- **Error & log sanitization:** Provider errors are sanitized (`sanitize_error_text`) so API keys and authorization headers never leak into UI error messages or diagnostic logs.
- **Local storage:** Non-secret settings (`settings.json`), conversations, profile data, and downloaded Whisper models live locally under `%LOCALAPPDATA%\com.aidesktop.copilot\`.
- **No telemetry / no mandatory cloud:** VeilCopilot sends no analytics or telemetry. Outbound network calls happen only when you download a Whisper model, query a cloud AI provider you configured, or install WebView2 during setup.
- **Markdown rendering safety:** Rendered AI HTML/links sanitize URLs and treat raw HTML as inert text (`src/utils/markdownParser.js`).
- **Tauri CSP note:** `app.security.csp` in `src-tauri/tauri.conf.json` is currently `null` (hardening planned; tracked in [Roadmap](#roadmap)).
- Report vulnerabilities privately via [SECURITY.md](SECURITY.md).

---

## Implementation & Verification Status

| Capability | Status | Evidence / Notes |
| --- | --- | --- |
| Tauri 2 + React 19 + Rust desktop app | Implemented & locally tested | `npm run build` and Rust unit tests pass |
| 14 AI providers & resilience layer | Implemented & mock-tested | Automated loopback HTTP mock tests pass; not all 14 live-tested |
| Windows Credential Manager storage | Implemented & locally tested | Native `CredWriteW`/`CredReadW`/`CredDeleteW` in `src-tauri/src/storage/credentials.rs` |
| Simultaneous mic + system audio + Whisper | Implemented & locally tested | Real local capture & unit tests; Hindi/Hinglish accuracy varies by model |
| Live Assistance & Floating Widget + transparency slider | Implemented & locally tested | Unit tests + DWM alpha-behind transparency |
| Screen-sharing exclusion (`WDA_EXCLUDEFROMCAPTURE`) & taskbar hiding | Implemented & locally tested | Effective on supported Windows capture APIs only |
| Profile & context injection (`PDF`, `DOCX`, `TXT`) | Implemented & locally tested | Pure-Rust parsing (`flate2`, `quick-xml`, `encoding_rs`) + unit tests |
| Shared Markdown & math renderer | Implemented & unit-tested | 44/44 frontend tests pass |
| NSIS (`.exe`) & WiX (`.msi`) bundling config | NSIS active for beta; MSI deferred | `src-tauri/tauri.conf.json` bundles 4 Sherpa/ONNX DLLs; MSI deferred until stable numeric version |
| GitHub Actions CI & draft release workflows | Updated for VeilCopilot NSIS beta | `ci-windows.yml` and `release-windows.yml` verified locally; `v0.1.0` historical run passed |
| Unsigned Windows installers | Historical Nexora `v0.1.0`–`v0.1.3`; `v0.2.0-beta.1` prepared | Local `VeilCopilot_0.2.0-beta.1_x64-setup.exe` built & verified; clean-VM test pending |
| Automatic in-app updates | Not implemented | Manual downloads from GitHub Releases planned |
| macOS / Linux support | Not implemented | Windows 10/11 x64 only |

---

## Windows Installation Instructions

> **Download Status:** Unsigned beta installers are published on [GitHub Releases](https://github.com/shi-stack-j/VeilCopilot/releases). For **`v0.2.0-beta.1`**, only the per-user **NSIS installer** is provided (MSI packaging is deferred until a stable numeric release version). Clean Windows VM testing remains pending. The full end-user flow is documented in [docs/WINDOWS_INSTALL.md](docs/WINDOWS_INSTALL.md):

1. Download `VeilCopilot_0.2.0-beta.1_x64-setup.exe` (or `VeilCopilot_x64-setup.exe` from the GitHub Release assets) along with `SHA256SUMS.txt`.
2. Verify the SHA-256 hash in PowerShell (`Get-FileHash .\VeilCopilot_x64-setup.exe -Algorithm SHA256`).
3. Run the installer — **no Node.js, Rust, or Visual Studio required**.
4. Launch **VeilCopilot** from the Start Menu.
5. Configure an AI provider (or connect local **Ollama**).
6. Download a Whisper model (`base` recommended first) when you want local transcription.
7. Start using VeilCopilot.

Because zero-budget releases will initially be **unsigned**, Windows SmartScreen may show an unrecognized-app warning on first launch. Verify checksums and only download from the official repository. **Do not disable Windows Defender or SmartScreen.**

---

## First-Run Setup

1. Launch **VeilCopilot** from the Start Menu (`%LOCALAPPDATA%\VeilCopilot`). Existing Nexora (`com.aidesktop.copilot`) users keep their legacy installation and data untouched while VeilCopilot migrates settings, conversations, profile documents, credentials, and models non-destructively into `app.veilcopilot.desktop`.
2. Open **AI Providers**, select a provider, and either:
   - Use **Ollama** (`http://127.0.0.1:11434`, no key required), or
   - Enter an API key (saved encrypted in Windows Credential Manager) and click **Save Key**, then **Test & Discover Models** (or **Verify Connection** for Perplexity).
3. *(Optional)* Open **Transcription** and download the `base` Whisper model (~142 MB) into `%LOCALAPPDATA%\app.veilcopilot.desktop\models`.
4. *(Optional)* Open **Profile** to add background, resume text, or an active job description.
5. *(Optional)* Open **Settings** to toggle screen-sharing privacy or customize global shortcuts.

---

## Provider Configuration

- Endpoint URLs, model selection, and active provider persist in `settings.json`.
- API keys are stored only in Windows Credential Manager (`app.veilcopilot.desktop/provider/<id>`; legacy `com.aidesktop.copilot/provider/<id>` entries are read non-destructively during migration).
- Clicking **Verify Connection** on Perplexity sends a 1-token chat completion ping (minimal provider token usage may apply) because Perplexity does not expose a universal public `GET /models` list endpoint.
- See [PROVIDERS.md](PROVIDERS.md) for full details per provider.

---

## System Requirements

- **OS:** Windows 10 (build 19041 / 2004+ recommended for `WDA_EXCLUDEFROMCAPTURE`) or Windows 11, **64-bit (x64)**
- **Runtime dependency:** Microsoft Edge WebView2 Runtime (installed automatically via Tauri's `downloadBootstrapper` if missing; requires internet during install when absent)
- **Disk space:** App itself is compact; allow extra space for Whisper models (`~142 MB` for `base`, `~490 MB` for `small`, `~1.5 GB` for `medium`) and any optional Ollama models
- **Internet:** Required only for first-time WebView2 bootstrapper (if missing), downloading Whisper models, and calling cloud AI providers
- **Audio:** Microphone and/or WASAPI-compatible playback device for live transcription

---

## Architecture & Technology Stack

- **Desktop shell:** Tauri 2 (`2.13.1`, `tray-icon` feature)
- **Frontend:** React 19, JavaScript/JSX (no TypeScript), Vite 8, `lucide-react`
- **Backend:** Rust (edition 2024), `tokio`, `reqwest`, `serde`, `tracing`
- **Audio & STT:** `cpal` (mic), Windows WASAPI loopback (system audio), `whisper-rs` (`0.16.0` / `whisper.cpp`)
- **Documents:** `flate2`, `quick-xml`, `encoding_rs`
- **Packaging:** Tauri NSIS (`.exe`) & WiX (`.msi`) bundlers with `downloadBootstrapper` WebView2 mode

```text
src/
  App.jsx, AppContent.jsx         Window routing (main / live / floating)
  context/AppContext.jsx          Shared state, events, IPC actions
  hooks/useOverlayBridge.js       Cross-window transcript & status sync
  services/tauri.js               Tauri invoke wrapper
  components/                     Workspace, Live Panel, Widget, Providers,
                                  Profile, Transcription, Settings, Markdown
  utils/                          Provider catalog/status, transcript merge,
                                  markdown/math parser, transparency, tests
src-tauri/src/
  lib.rs                          Tauri setup, commands, safe exit cleanup
  audio/                          cpal mic & WASAPI loopback capture
  transcription/                  VAD, queue, scheduler, Whisper engine, models
  intelligence/                   14 providers, resilience, context builder
  storage/                        Credential Manager, settings, profile, docs
  windows/                        Overlays, DWM transparency, privacy, tray, hotkeys
  commands/                       Tauri IPC command handlers
```

---

## Developer Setup

### Prerequisites (Windows 10/11 x64)

- Node.js 22+ and npm
- Rust stable (`x86_64-pc-windows-msvc`) with `rustfmt`
- Visual Studio Build Tools (C++ workload / MSVC linker)
- CMake and LLVM/`libclang` (required by `whisper-rs-sys` / `bindgen`; set `LIBCLANG_PATH` to LLVM's `bin` folder)

### Run in Development

```powershell
npm install
npm run tauri dev
```

### Build Production Installers

```powershell
npx tauri build --target x86_64-pc-windows-msvc --bundles nsis
powershell -ExecutionPolicy Bypass -File ./scripts/verify-windows-release.ps1 -TargetTriple x86_64-pc-windows-msvc
```

See [RELEASE.md](RELEASE.md) for the complete zero-budget CI/CD and release process.

---

## Testing Instructions

```powershell
# Frontend unit tests (44 tests)
node --test src/utils/*.test.mjs

# Production frontend bundle
npm run build

# Rust formatting, check, and unit tests
cargo fmt --all --manifest-path src-tauri/Cargo.toml -- --check
cargo check --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml --lib
```

---

## Troubleshooting

- **Missing WebView2 during install:** Ensure internet access so the silent WebView2 bootstrapper can complete.
- **"Whisper Model Not Downloaded":** Download `base` (or `small`/`medium`) in **Transcription**, or check `%LOCALAPPDATA%\app.veilcopilot.desktop\models` (legacy Nexora models remain intact in `%LOCALAPPDATA%\com.aidesktop.copilot\models`).
- **Ollama unreachable:** Verify Ollama is running locally and reachable at `http://127.0.0.1:11434` (or update the custom endpoint in **AI Providers**).
- **Provider test fails with 401/403/429:** Re-check your API key, account quota, and selected model ID in **AI Providers**.
- **Screen-sharing exclusion unavailable:** Confirm Windows 10 build 19041+ or Windows 11 and test with your specific capture app.
- **`libclang.dll` / CMake errors building from source:** Install LLVM and CMake and set `LIBCLANG_PATH` to `<LLVM>\bin`.

---

## Contributing

Contributions, bug reports, and documentation improvements are welcome! See [CONTRIBUTING.md](CONTRIBUTING.md).

---

## License & Third-Party Notices

- **VeilCopilot** is licensed under the [MIT License](LICENSE).
- See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for direct npm/Cargo license audit results, `MPL-2.0` tooling notes, and third-party asset/model terms.

---

## Roadmap

- First public GitHub CI build and tagged unsigned beta `.exe`/`.msi` release.
- Clean Windows 10/11 VM installation, WebView2 bootstrapper, and uninstall verification.
- Pin authoritative SHA-256 digests for Whisper models in `model_manager.rs` and tighten Tauri CSP (`app.security.csp`).
- Automated transitive Cargo license audit (`cargo-deny` / `cargo-about`) and optional free OSS code signing evaluation.
- Improved Hindi / Roman Hinglish transcription accuracy and optional vision/tool-calling support.

---

## What's New in v0.2.0-beta.1

- **VeilCopilot identity & packaging:** Updated product name, publisher, window titles, icons, SVG brand assets, license copyright (`VeilCopilot Contributors`), and version to `0.2.0-beta.1` with identifier `app.veilcopilot.desktop`.
- **Non-destructive Nexora migration:** Safely migrates settings, conversations, atomic profile directories, all 15 provider credentials, and local models from legacy `com.aidesktop.copilot` without deleting or overwriting legacy data or existing VeilCopilot files. Includes the L-1 retry reservation fix ensuring `models_active` is reserved before unlocking `tier1_ready`.
- **Single-instance focus handling:** Race-free per-session mutex ensures launching a second instance focuses the existing VeilCopilot window instead of opening a duplicate process.
- **Native runtime DLL packaging fix:** Bundled `sherpa-onnx-c-api.dll`, `sherpa-onnx-cxx-api.dll`, `onnxruntime.dll`, and `onnxruntime_providers_shared.dll` beside `ai-desktop-copilot.exe` via `bundle.resources` in `src-tauri/tauri.conf.json`.
- **NSIS-only beta:** Ships `VeilCopilot_0.2.0-beta.1_x64-setup.exe`; MSI packaging is deferred until a stable numeric release version (WiX v3 rejects non-numeric pre-release suffixes).

---

## What's New in v0.1.3

- **CI/build reliability (since `v0.1.2` tag):** Fixed Windows CI/release warm-cache `LNK1181` failures caused by `Swatinem/rust-cache@v2` leaving empty `sherpa-onnx-prebuilt` directories, added explicit pre-link verification of the 4 required Sherpa-ONNX/ONNX Runtime native files, and handled `stop_pipeline_workers()` `Result` explicitly in `tests.rs`.
- **Includes all `v0.1.2` upgrades (first public prerelease since `v0.1.1`):** No runtime code changes between `v0.1.2` and `v0.1.3`.

---

## What's New in v0.1.2

- **English streaming transcription:** Local low-latency incremental streaming ASR using Sherpa-ONNX Zipformer (`zipformer-en-2023-06-26`) with stabilized confirmed/provisional transcript updates.
- **Hindi streaming transcription:** Optional offline Devanagari Hindi streaming ASR powered by Sherpa-ONNX Indic-Lekhan (`indic-lekhan-hi`, CC-BY-4.0).
- **Hinglish transcription support:** Integrated Oriserve Whisper Hindi2Hinglish Swift Q5_1 (`hinglish-swift-q5_1`, Apache-2.0) with lazy runtime download, atomic `.part` rename, and pinned SHA-256 verification. *(Note: Hinglish uses chunk-based Whisper VAD decoding and has higher latency than the English/Hindi streaming engines.)*
- **Stop → Start restart reliability:** Session-scoped monotonic segment IDs (`utt-<source>-s<epoch>-<id>`), source-specific timestamp offsetting, and session-scoped Whisper overlap suppression prevent ID collisions and missing transcript lines after stopping and restarting capture.
- **Microphone & system-audio capture improvements:** Safer queue handling, stateful resampling/audio processing improvements, and unified transcription lifecycle orchestration across Main App, Live Assistance, and Floating Widget.
- **Stability & maintenance:** Scrubbed local benchmark paths in tests (configurable via `NEXORA_EN_BENCH_DIR` / `NEXORA_HI_BENCH_DIR`), expanded unit/regression coverage, and tightened `.gitignore` rules for `*.onnx` and `*.part` files.

---

## What's New in v0.1.1

- **Consistent mouse cursor:** Standard arrow cursor enforced across all WebView content (`src/styles/global.css`) while preserving typing, text selection, dragging, and the blinking insertion caret.
- **WebView typing-suggestion suppression:** Added `autoComplete="off"`, `autoCorrect="off"`, `autoCapitalize="none"`, `spellCheck={false}`, and `writingsuggestions="false"` on all text inputs, composers, and forms. *(Note: Windows OS hardware-keyboard text prediction `EnableHwkbTextPrediction` is a system-wide setting and is not changed by Nexora.)*
- **Overlay drag-outline mitigation:** Floating Widget and Live Assistance now move directly via pointer-captured `set_position()` instead of Win32 `SC_MOVE`, avoiding the white wireframe drag rectangle drawn when Windows *"Show window contents while dragging"* (`DragFullWindows = 0`) is off. *(Main dashboard still uses the native OS title bar / `SC_MOVE`.)*
- **Independent Floating Widget audio controls:** The existing microphone and speaker buttons independently toggle mic and WASAPI system-audio capture (all 4 combinations supported, zero extra buttons added) without restarting the live Whisper worker.
- **Privacy preserved:** Existing `WDA_EXCLUDEFROMCAPTURE` / `SetWindowDisplayAffinity` and taskbar-hiding lifecycle remain unchanged.

---

## Known Limitations

- **Windows 10/11 x64 only** (no macOS or Linux builds).
- **No published installers yet**; no clean Windows VM installation test has been completed yet.
- **No auto-updater** (users will update manually from future GitHub Releases).
- **Screen-sharing exclusion is not universal** across all capture software/hardware.
- **Not all 14 AI providers have been live-tested** against production endpoints (all are mock-tested).
- **No vision/image attachments or tool-calling payloads** sent by the chat composer yet.
- **Unsigned beta builds** may trigger Windows SmartScreen warnings until a code-signing solution is available.
- **Whisper model SHA-256 verification** is currently skipped until authoritative hashes are pinned in `model_manager.rs`.
- **Tauri CSP** is currently `null` in `tauri.conf.json`.
- **PDF extraction** handles text-based PDFs via built-in parsing; scanned image-only PDFs (requiring OCR) are not supported.
