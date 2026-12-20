# Security Policy — BuilderCost Studio

## Security Guarantees & Design Principles
- **Zero Persisted Paid API Keys**: Gemini, OpenAI, Anthropic, and optional search API settings default strictly to blank (`""`), are never written to `localStorage`/`sessionStorage`/disk, and are redacted from error traces.
- **SSRF & Input Hardening**: Custom AI base URLs require `https://` or loopback `http://127.0.0.1` / `http://localhost`; uploaded diagrams undergo strict magic-byte, extension, size (50 MB), and decompression-bomb pixel validation.
- **Formal Arithmetic & Invariant Verification**: All Low, Medium, and High estimate tiers and printable reports are kernel-checked by Lean 4 (`BuilderCost.validateEstimate_sound`, zero `sorry`) and stamped with a canonical `SHA-256` digest.
- **Automated Continuous Security Scanning**: Every push and pull request to `main` runs **RAPTOR-aligned SAST (Semgrep + Bandit)**, **GitHub CodeQL (Python & JavaScript)**, **Gitleaks secret scanning**, **SCA dependency audits (`pip-audit` & `npm audit`)**, and **Lean 4 formal verification**.

## Reporting a Vulnerability
This is a solo-developer maintained repository (`@oyesanyf`). Please report suspected security vulnerabilities privately via GitHub Security Advisories on `oyesanyf/BuilderCost` rather than opening a public issue.
