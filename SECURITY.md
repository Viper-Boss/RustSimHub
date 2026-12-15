# Security Policy

## Supported Versions

RustSimHub is currently in active pre-release development (`0.1.0`). Security fixes are applied to the `main` branch only.

| Version / Branch | Supported |
| --- | --- |
| `main` (`0.1.0` pre-release) | :white_check_mark: |
| Older commits / snapshots | :x: |

## Reporting a Vulnerability

Please **do not** report security vulnerabilities through public GitHub issues.

Instead, use **GitHub Private Vulnerability Reporting** on this repository (`Security` -> `Advisories` -> `Report a vulnerability`).

When submitting a report, please include:

- Affected component or crate (e.g., `rustsimhub-auth`, `rustsimhub-core`, `rustsimhub-edge`, `rustsimhub-update`).
- Steps to reproduce or a minimal proof of concept.
- Potential impact and any suggested remediation.
- **Sanitized logs only**: never include SIM identifiers (IMSI/ICCID/phone numbers), SMS contents, private keys, session tokens, or unredacted hardware dumps.

### Response Expectations

- We aim to acknowledge receipt within **5 business days**.
- Confirmed vulnerabilities will be prioritized for a fix on `main` and coordinated before public disclosure.

## Scope

In scope:

- Rust userland crates (`crates/*`, `native/audio-alsa`), systemd privilege boundaries, IPC/authentication/session handling, web UI/CSP/HTTP hardening, and signed update/recovery verification.

Out of scope:

- Upstream vendor modem firmware, bootloader/Qualcomm EDL hardware security, and third-party Linux kernel or Debian package vulnerabilities (report those upstream).
