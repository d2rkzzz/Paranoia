# Contributing to Paranoia

Paranoia is a small, fast, local-only notch for Windows. Contributions that keep it
that way are very welcome.

## Before you start

- For bugs and ideas, open an issue first if the change is big — saves everyone time.
- Small fixes (typos, a broken layout, a wrong prayer method) can go straight to a PR.

## Dev setup

Windows 10 1809+ or Windows 11, Node.js 20+, Rust stable (MSVC), and the Microsoft
C++ Build Tools (Desktop development with C++ workload).

```powershell
npm install
npm run app:dev        # run with hot reload
npm run typecheck
npm run test:logic
npm run app:build      # release build + installer
```

## House rules

1. **Local first.** No accounts, no telemetry, no new network calls without a clear
   reason. If a feature needs the network, it uses a free service and goes through the
   allow-list in `src-tauri/capabilities/default.json`.
2. **Idle means idle.** No always-on animations, no fast pollers, no `backdrop-filter`
   over the transparent notch window. If it moves, it should be transform/opacity.
3. **Free means free.** No paywalls, license checks or "pro" gates. Ever.
4. **Match the motion.** Apple-style easing, 150–450 ms, smooth and quiet. Settings
   follows macOS System Settings patterns.

## Pull requests

- Keep PRs focused: one fix or one feature.
- Run `npm run typecheck` and `npm run test:logic` before opening.
- Say what you tested on a real Windows machine — the notch, tray and media controls
  can't be verified from CI alone.
- Screenshots or a short clip help a lot for UI changes.

Thanks for helping make the top of the screen useful.
