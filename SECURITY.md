# Security Policy

## Supported versions

| Version | Supported          |
|---------|--------------------|
| `main`  | Yes                |
| `0.1.x` | Yes                |

Security fixes are made on `main` and, as applicable, in the `0.1.x` line.

## Reporting a vulnerability

Please do not open a public GitHub issue for security vulnerabilities.

Report vulnerabilities privately using GitHub Security Advisories on
<https://github.com/Luisgarmendia/sql-audit>: open the repository's
**Security** tab and choose **Report a vulnerability**. If advisories are not
available to you, email <lgarmendia3@gmail.com> instead.

Include as much of the following as possible:

- **Affected component** (`agent`, `control-plane`, `web`, `desktop`, or
  `proto`).
- **Reproduction** steps or a proof of concept.
- **Impact** — what an attacker could do and under which conditions.
- **Version** — release version, tag, or commit where you observed the issue.

Never include secrets or credentials in a report: no private keys,
certificates, tokens, passwords, connection strings, database contents, or
production logs. Redact sensitive values before sharing.

We will review reports and coordinate a fix and disclosure, but no specific
response or fix timeline is promised.
