# Security Policy — BuilderCost Studio

## Security Guarantees & Design Principles
- **Zero Persisted Paid API Keys**: Gemini, OpenAI, Anthropic, and optional search/pricing API settings default strictly to blank (`""`) in `crates/buildercost-core/src/config.rs` and `backend/.env.example`, are never written to `localStorage`/`sessionStorage`/disk, and are redacted from all error traces and logs.
- **SSRF & Input Hardening**: Custom AI base URLs require `https://` or loopback `http://127.0.0.1` / `http://localhost` (blocking private, link-local, CGNAT, and metadata IPv4/IPv6 ranges); uploaded diagrams undergo strict magic-byte, extension, size (50 MB), and decompression-bomb pixel validation.
- **Zero Hidden Shell/Console Escalation**: All runtime binaries are native Rust (`BuilderCostService.exe` compiled with `#![cfg_attr(windows, windows_subsystem = "windows")]`), browser launches validate safe loopback URLs before invoking Win32 `ShellExecuteExW`, and all subprocesses run through `buildercost_core::process::command` (`CREATE_NO_WINDOW`) with zero shell command interpolation.
- **Formal Arithmetic & Invariant Verification**: All Low, Medium, and High estimate tiers and 9-sheet Excel/printable reports are kernel-checked by Lean 4 (`BuilderCost.validateEstimate_sound`, zero `sorry`) and stamped with a canonical `SHA-256` digest.
- **Local Network Isolation**: `buildercost-server` binds exclusively to loopback (`127.0.0.1`) with explicit origin-restricted CORS.
- **Automated Continuous Security Scanning**: Every push and pull request to `main` runs **RAPTOR-aligned SAST (Semgrep + Rust Clippy `-D warnings`)**, **GitHub CodeQL**, **Gitleaks secret scanning**, **SCA dependency audits (`cargo-audit`)**, **Lean 4 formal verification**, and **all-Rust Windows MSI packaging & live Windows Service E2E verification**.

## Reporting a Vulnerability
This is a solo-developer maintained repository (`@oyesanyf`). Please report suspected security vulnerabilities privately via GitHub Security Advisories on `oyesanyf/BuilderCost` rather than opening a public issue.
