# Code signing policy

Paranoia is free and open source (MIT). Releases are built from this
repository in GitHub Actions (`.github/workflows/build-windows.yml`), and
the updater payload is minisign-signed through the Tauri updater, so the
app only installs updates signed with the project key.

Each release publishes `SHA256SUMS.txt` next to the installer, so anyone
can verify a download against the release page. Package-manager hashes
(Chocolatey, Scoop) come from that file.

Authenticode signing through the SignPath Foundation (free for open
source, HSM-backed, certificate issued to "SignPath Foundation") is
prepared in `docs/release-signing.md` but not active yet. Until it is,
Windows SmartScreen may warn on first install; the SHA256 check above is
the way to verify the file.

TODO (confirm before publishing):

- [ ] Maintainer names / roles for signing approval
- [ ] Two-factor authentication status on maintainer accounts
- [ ] SignPath Foundation approval status and project/policy slugs
- [ ] Backup approver if the maintainer is unavailable
