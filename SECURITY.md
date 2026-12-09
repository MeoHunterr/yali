# Security Policy

## Supported Versions

Security fixes are provided for the latest minor/patch release on `main`:

| Version | Supported |
| :--- | :--- |
| `0.3.x` (latest) | Yes |
| `< 0.3.0` | No |

## Reporting a Vulnerability

**Please do not report security vulnerabilities through public GitHub issues.**

Use [GitHub Private Vulnerability Reporting](https://github.com/MeoHunterr/yali/security/advisories/new) to submit a confidential report.

Include as much detail as possible:

- Affected component (e.g., Local OpenAI API server, GGUF/PDF parser, `llama-server` installer/archive extraction, SQLite storage, or UI).
- `yali` version, OS, and reproduction steps or minimal proof of concept.
- Potential impact (e.g., arbitrary file write, credential leak, DNS rebinding, DoS, or crash).

You can expect an initial acknowledgment within **72 hours** and status updates as a fix is prepared and released.

## Scope & Security Model

`yali` is a single-user local desktop application. Security-critical boundaries include:

- **Local API Server (`127.0.0.1`):** Loopback `Host`/`Origin` enforcement, RFC 9112 request framing, optional constant-time Bearer authentication, and strict OpenAI payload allowlisting.
- **Engine & Model Supply Chain:** HTTPS GitHub allowlist and SHA-256 verification for 1-click `llama-server` downloads, staged archive extraction with symlink containment, and SHA-256/GGUF header verification.
- **Local Data & Process Isolation:** `0700`/`0600` permissions on local database/runtime/export paths, parent secret scrubbing before spawning `llama-server`, and bounded PDF/attachment parsing.
