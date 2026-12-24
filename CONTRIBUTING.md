# Contributing to Paranoia

Paranoia is a Dynamic Island for Windows, built with Tauri, React, TypeScript and Rust. Bug fixes and small improvements are welcome. For a new feature or a large change, open an issue first so we can agree on the shape of it before you spend time building it.

## How a contribution works

You do not need permission to contribute, and you do not push to this repository directly. The `main` branch is protected. Your change arrives as a pull request, it gets reviewed, and it only lands after approval.

1. Fork this repository to your own GitHub account.
2. Clone your fork to your PC.
3. Create a branch for your change, for example `fix/lyrics-scroll` or `feat/clipboard-search`.
4. Make the change and commit it on that branch.
5. Push the branch to your fork.
6. Open a pull request from your branch to `main` in this repository.
7. Reply to review comments and push fixes to the same branch. The pull request updates itself.

Keep each pull request to one fix or one feature. A pull request that mixes a bug fix, a redesign and a refactor is hard to review and will probably be asked to split.

## Setup

You need Windows 10 version 1809 or later, or Windows 11. Install Node.js 20 or later, Rust stable with the MSVC toolchain, and the Microsoft C++ Build Tools with the "Desktop development with C++" workload. Paranoia uses WebView2, which ships with Windows 11 and current Windows 10.

```powershell
git clone https://github.com/<your-username>/Paranoia.git
cd Paranoia
git checkout -b fix/short-description
npm ci
npm run app:dev
```

`npm run app:dev` runs Paranoia with hot reload. To check your work:

```powershell
npm run check
cargo test --manifest-path src-tauri/Cargo.toml --locked
```

If your change touches Rust, Tauri configuration or the installer, also run `npm run app:build` and make sure the build finishes.

## Release notes

Anything in a release that was not verified on a real Windows screen gets an `Untested here:` line in the notes, so users know what to watch for.

## Before you open the pull request

Run `npm run check` and the Rust tests (`cargo test --manifest-path src-tauri/Cargo.toml --locked`), then test the change in the running app on a real Windows machine. The notch position, the tray, media controls and window behaviour cannot be verified from CI alone, and a green build has hidden broken screens here before. In the pull request description, say what you tested and on which Windows version.

For anything visual, attach a screenshot or a short clip. Show the wide pill and the open panel, because a change that fits one often breaks the other. Before and after shots make review much faster.

## House rules

Paranoia sits on screen all day, so idle has to mean idle. No always-on animations and no fast polling loops. Animate with transform and opacity where you can, keep motion in the 150 to 450 ms range, and respect the reduced motion and reduce GPU settings.

Be careful with the notch geometry and the open and close morph. The window keeps a constant width while it opens and closes, and changing that brings back a visible jump at the end of the animation. If your change touches window sizing, say so in the pull request and test opening and closing several times.

Calendar work is welcome. If you are planning a large rework of that section rather than a small fix, open an issue first so the shape of it can be agreed before you build it.

Do not add accounts, telemetry or new network calls without discussing it in an issue first. If a feature needs the network, it should use a free service and go through the allow list in the Tauri capability files. Never commit secrets, signing keys or a `.env` file.

Paranoia is free and open source. Do not add paywalls, license checks or pro gates, and do not rename the app or change its branding in a contribution.

## Reporting bugs

Open an issue with your Windows version, the Paranoia version from Settings, what you expected, what happened instead, and a screenshot if the problem is visible. Steps to reproduce help more than anything else.
