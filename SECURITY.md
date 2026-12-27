# Security Policy

Thank you for helping keep **VeilCopilot** and its users safe.

## Supported Versions

VeilCopilot is currently in pre-release development (`0.1.0`). Security fixes target the latest state on the default branch and future tagged releases.

| Version | Supported |
| --- | --- |
| `0.1.x` (pre-release) | Best effort (fixes on default branch) |

## Reporting a Vulnerability

**Please do not report security vulnerabilities through public GitHub issues, discussions, or pull requests.**

Once this repository is published on GitHub, use **GitHub Private Vulnerability Reporting** (Security tab → *Report a vulnerability*) so the report remains private until a fix is ready.

> **Maintainer setup note:** Enable *Private vulnerability reporting* in GitHub repository settings immediately after creating the public repository, and optionally add a dedicated security contact email here if desired.

Please include:
- A clear description of the vulnerability and potential impact.
- Step-by-step reproduction instructions (or proof of concept).
- Affected component/file paths and Windows/VeilCopilot version.
- Any suggested fix or mitigation.

**Never include real API keys, tokens, passwords, private certificates, or personal resume/transcript data in a report.**

## Security Architecture & Known Caveats

- **API keys:** Stored in Windows Credential Manager (DPAPI-encrypted under `com.aidesktop.copilot/provider/<id>`). Keys are masked in the UI and excluded from JSON settings, browser storage, and logs.
- **Error sanitization:** Provider errors are scrubbed to avoid echoing API keys or authorization headers.
- **Markdown rendering:** Untrusted raw HTML is rendered as inert text and unsafe URL schemes are sanitized.
- **Screen-sharing exclusion:** Uses Windows `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` and `ITaskbarList::DeleteTab`, which apply only to supported Windows capture APIs and do not guarantee universal invisibility.
- **Known pre-1.0 hardening items:**
  - `app.security.csp` in `src-tauri/tauri.conf.json` is currently `null`.
  - Whisper model SHA-256 verification in `src-tauri/src/transcription/model_manager.rs` is skipped while expected hashes remain empty.
  - Initial zero-budget Windows releases are unsigned (no paid Authenticode certificate); users should verify `SHA256SUMS.txt`.
