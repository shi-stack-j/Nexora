# Third-Party Notices & Dependency License Review

This document records the license review performed for **VeilCopilot** (formerly Nexora) prior to its public release. VeilCopilot itself is distributed under the [MIT License](LICENSE) (`Copyright (c) 2026 VeilCopilot Contributors`).

> **Scope & Honesty Note:** All **direct** npm and Cargo dependencies and the full `package-lock.json` license metadata have been inspected. However, **not all 483 transitive packages in `src-tauri/Cargo.lock` have been individually audited**; the Cargo section below covers every direct dependency plus a local Cargo cache scan of 303 cached crates (which may include older versions not in `Cargo.lock`). A full transitive Rust audit (e.g., via `cargo-deny` or `cargo-about` in CI) is recommended before a major stable release.

---

## 1. Direct Frontend (npm) Dependencies

Source: [`package.json`](package.json) and installed `node_modules/*/package.json`.

| Package | Version | Type | License | Attribution / Notice File |
| --- | --- | --- | --- | --- |
| `@tauri-apps/api` | `2.13.0` | Runtime | `Apache-2.0 OR MIT` | `LICENSE-MIT`, `LICENSE-APACHE-2.0` |
| `lucide-react` | `1.94.0` | Runtime | `ISC` | `LICENSE` (Copyright Eric Fennis / Lucide contributors) |
| `react` | `19.3.1` | Runtime | `MIT` | `LICENSE` |
| `react-dom` | `19.3.1` | Runtime | `MIT` | `LICENSE` |
| `@tauri-apps/cli` | `2.13.1` | Dev / Build | `Apache-2.0 OR MIT` | `LICENSE-MIT`, `LICENSE-APACHE-2.0` |
| `@vitejs/plugin-react` | `6.3.1` | Dev / Build | `MIT` | `LICENSE` (Evan You / Vite contributors) |
| `vite` | `8.4.5` | Dev / Build | `MIT` | `LICENSE.md` |

### Full `package-lock.json` Summary (60 locked packages)

| SPDX License | Count | Notes |
| --- | --- | --- |
| `MIT` | 31 | Permissive; compatible with MIT |
| `Apache-2.0 OR MIT` | 13 | Permissive dual license; compatible with MIT |
| `MPL-2.0` | 12 | All 12 are `lightningcss` (`1.33.0`) and its platform optional binaries (`dev` build tooling only, not shipped as app source) |
| `ISC` | 2 | Permissive; preserve copyright notice |
| `Apache-2.0` | 1 | Permissive; preserve license/NOTICE where redistributed |
| `BSD-3-Clause` | 1 | Permissive; preserve copyright notice & disclaimer |

No `GPL`, `LGPL`, `AGPL`, `SSPL`, or non-commercial licenses were found in `package-lock.json`.

---

## 2. Direct Rust (Cargo) Dependencies

Source: [`src-tauri/Cargo.toml`](src-tauri/Cargo.toml), [`src-tauri/Cargo.lock`](src-tauri/Cargo.lock), and local Cargo registry crate manifests.

| Crate | Locked Version | License | Notes |
| --- | --- | --- | --- |
| `tauri` | `2.13.1` | `Apache-2.0 OR MIT` | Desktop runtime framework (`tray-icon` feature) |
| `tauri-build` | `2.8.1` | `Apache-2.0 OR MIT` | Build-time script helper |
| `serde` | `1.0.230` | `MIT OR Apache-2.0` | Serialization |
| `serde_json` | `1.0.157` | `MIT OR Apache-2.0` | JSON handling |
| `cpal` | `0.15.3` | `Apache-2.0` | Cross-platform audio I/O (preserve Apache-2.0 notice) |
| `tokio` | `1.55.0` | `MIT` | Async runtime |
| `lazy_static` | `1.5.1` | `MIT OR Apache-2.0` | Static initialization |
| `hound` | `3.5.1` | `Apache-2.0` | WAV reading/writing (preserve Apache-2.0 notice) |
| `reqwest` | `0.11.27` | `MIT OR Apache-2.0` | HTTP client |
| `sha2` | `0.10.9` | `MIT OR Apache-2.0` | SHA-256 hashing |
| `whisper-rs` | `0.16.0` | `Unlicense` | Rust bindings to `whisper.cpp` |
| `whisper-rs-sys` *(transitive FFI)* | `0.15.0` | `Unlicense` | Bundles upstream `whisper.cpp` C/C++ build (`MIT`-licensed upstream; verify bundled `whisper.cpp` license notice before commercial redistribution) |
| `tracing` | `0.1.45` | `MIT` | Structured logging |
| `tracing-subscriber` | `0.3.24` | `MIT` | Log subscriber |
| `flate2` | `1.1.11` | `MIT OR Apache-2.0` | Compression / DOCX zip parsing |
| `quick-xml` | `0.42.0` | `MIT` | XML parsing for DOCX documents |
| `encoding_rs` | `0.8.44` | `(Apache-2.0 OR MIT) AND BSD-3-Clause` | Character encoding (preserve BSD-3-Clause notice) |
| `base64` | `0.21.7` *(resolved in lockfile; `Cargo.toml` specifies `0.23.1` range or check before lockfile refresh)* | `MIT OR Apache-2.0` | Base64 encoding/decoding |

> **Version note:** `src-tauri/Cargo.toml` requests `base64 = "0.23.1"` while the first `name = "base64"` match in `Cargo.lock` was `0.21.7` (multiple versions may exist in the dependency graph). Run `cargo tree -p base64` if checking exact deduplicated versions.

### Transitive Cargo Cache Scan (Partial)

- **Total packages in `src-tauri/Cargo.lock`:** 483
- **Cached crates scanned locally:** 303 (directory scan of local Cargo registry cache; not filtered strictly to `Cargo.lock`)
- **Strong copyleft (`GPL`, `LGPL`, `AGPL`, `SSPL`, `BSL-1.1`, `CDDL`, `EUPL`, `CC-BY-NC`) matched in scanned cache:** None
- **Weak file-level copyleft (`MPL-2.0`) matched in scanned cache:**
  - `cssparser-0.38.0` (`MPL-2.0`)
  - `cssparser-macros-0.7.1` (`MPL-2.0`)
  - `dtoa-short-0.3.5` (`MPL-2.0`)
  - `option-ext-0.2.0` (`MPL-2.0`)
  - `selectors-0.41.0` (`MPL-2.0`)

**Compatibility assessment:** `MPL-2.0` is a weak file-level copyleft license compatible with distributing an MIT-licensed application, provided any modified `MPL-2.0` source files remain available under `MPL-2.0` and copyright notices are preserved. VeilCopilot does not modify these crates.

---

## 3. Third-Party Assets & Runtime Downloads

| Asset | Source | Distribution | License / Terms |
| --- | --- | --- | --- |
| Brand logos & app icons (`public/brand/*`, `src-tauri/icons/*`) | Original VeilCopilot vector artwork | Bundled | MIT (project license) |
| Lucide icons | `lucide-react` npm package | Bundled | `ISC` — retain Lucide attribution |
| Whisper GGML models (`ggml-base.bin`, `ggml-small.bin`, `ggml-medium.bin`) | Downloaded at runtime from `https://huggingface.co/ggerganov/whisper.cpp` | **Not bundled** in installers | Subject to upstream `whisper.cpp` / OpenAI Whisper model terms (MIT) |
| Microsoft Edge WebView2 Runtime | Installed on demand via Tauri `downloadBootstrapper` | **Not bundled** in installers | Subject to Microsoft WebView2 Runtime redistribution/user terms |
| Ollama (optional) | Installed separately by user from `https://ollama.com` | **Not bundled** | MIT (upstream Ollama); downloaded models have their own individual licenses |

---

## 4. Attribution Checklist for Public Releases

- [x] Include [`LICENSE`](LICENSE) (`Copyright (c) 2026 VeilCopilot Contributors`).
- [x] Retain this `THIRD_PARTY_NOTICES.md` file in the repository and future release documentation.
- [x] Preserve existing `LICENSE` / `NOTICE` obligations for `Apache-2.0` (`cpal`, `hound`, Tauri), `ISC` (`lucide-react`), `BSD-3-Clause` (`encoding_rs`), and `MPL-2.0` crates (unmodified).
- [ ] Before calling VeilCopilot `1.0` stable, run an automated transitive license audit (e.g., `cargo-deny` or `cargo-about`, both free open-source tools) against all 483 `Cargo.lock` packages.
- [ ] Confirm and pin the copyright notice for upstream `whisper.cpp` compiled via `whisper-rs-sys`.
