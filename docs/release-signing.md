# Release signing readiness

Paranoia releases are built in GitHub Actions and the updater payload is
minisign-signed (Tauri updater). Authenticode signing through the
SignPath Foundation (free for open source, HSM-backed, certificate issued
to "SignPath Foundation") is prepared but not active: CI must not fail
while approval is pending.

## Readiness checklist

- [x] Public, actively maintained, already-released repository
- [x] Verifiable CI build (`.github/workflows/build-windows.yml`)
- [x] Consistent product name "Paranoia" in `tauri.conf.json`, installer
      and binary metadata
- [x] Version single-sourced from `package.json` / `tauri.conf.json`
- [x] Own source and binaries only (third-party notices in
      `THIRD-PARTY-NOTICES.md`)
- [x] Uninstaller shipped by the NSIS installer
- [x] Privacy note: no telemetry; data stays on the PC (see README)
- [x] `SHA256SUMS.txt` generated and published with each release, so
      Chocolatey/Scoop hashes come from the release, not by hand
- [ ] SignPath Foundation project approval (apply, then wait days to a
      few weeks)
- [ ] SignPath API token + project/policy slugs in GitHub secrets
- [ ] Activate the signing step in the release workflow (manual gate
      until the first signed release is verified on a clean PC)

## Activating later

Once approved, add a tag-only step after the installer build that submits
the `.exe` to SignPath and publishes the signed artifact. Keep it
manual-gated (`workflow_dispatch` input or environment approval) for the
first release; only fail closed once signing is proven. Do not switch
installers (no Velopack) and keep minisign updater signing as is.
