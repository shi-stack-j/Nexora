# Contributing to VeilCopilot

Thank you for your interest in contributing to **VeilCopilot** — an open-source, zero-budget Windows desktop AI workspace!

## Ground Rules

- Keep changes focused, clean, and well-tested.
- Be respectful and constructive in all issues and pull requests.
- Respect the **zero-budget** principle: do not introduce mandatory paid APIs, paid hosting, paid CI services, or paid certificates.
- **JavaScript/JSX only** on the frontend (`src/`). Do not introduce TypeScript.
- Never commit API keys, secrets, `.env` files, certificates, local databases, Whisper model binaries (`.bin`/`.gguf`), or personal paths.
- Never break compatibility by changing `identifier` (`com.aidesktop.copilot`), Windows Credential Manager key prefixes, or the WiX `upgradeCode` without an explicit migration plan.

## Prerequisites (Windows 10/11 x64)

- Node.js 22+ and npm
- Rust stable (`x86_64-pc-windows-msvc`) with `rustfmt`
- Visual Studio Build Tools (C++ workload / MSVC linker)
- CMake and LLVM/`libclang` (set `LIBCLANG_PATH` to LLVM's `bin` directory)

## Getting Started

1. Fork the repository on GitHub and clone your fork.
2. Create a descriptive branch (`git checkout -b fix/short-description` or `feat/short-description`).
3. Install frontend dependencies:
   ```powershell
   npm install
   ```
4. Launch the desktop app in development mode:
   ```powershell
   npm run tauri dev
   ```

## Checks to Run Before Opening a Pull Request

```powershell
# Rust formatting, check, and unit tests
cargo fmt --all --manifest-path src-tauri/Cargo.toml -- --check
cargo check --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml --lib

# Frontend unit tests and production build
node --test src/utils/*.test.mjs
npm run build
```

Note: Automated provider tests run against local mocked HTTP servers and do not require real API keys or paid accounts.

## Reporting Bugs & Requesting Features

- Open an issue on GitHub with a clear title and reproduction steps.
- For bugs, include your Windows version/build, VeilCopilot version, reproduction steps, and **sanitized** error messages (never paste API keys or personal documents).
- For security vulnerabilities, **do not** open a public issue — follow [SECURITY.md](SECURITY.md).

## Pull Request Process

1. Summarize what changed and why.
2. Honestly distinguish between code verified with automated tests, manually tested at runtime, and untested (e.g., live cloud provider endpoints).
3. Keep PRs small and easy to review. Documentation fixes and beginner-friendly improvements are always welcome!

## Licensing

By contributing to VeilCopilot, you agree that your contributions will be licensed under the project's [MIT License](LICENSE).
