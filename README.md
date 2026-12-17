<p align="center">
  <img src="assets/icon.svg" width="128" height="128" alt="Paranoia icon: a black glass pill with a violet and an amber dot" />
</p>

<h1 align="center">Paranoia</h1>

<p align="center">
  <strong>A living notch for Windows.</strong><br />
  A small pill at the top of your screen that opens into your music, lyrics, widgets,
  to-dos, calendar, focus timer and clipboard — and an AI you can ask from anywhere.
</p>

<p align="center">
  <a href="https://github.com/d2rkzzz/Paranoia/releases/latest"><img src="https://img.shields.io/badge/version-0.2.0-7c3aed" alt="Version 0.2.0" /></a>
  <a href="https://www.microsoft.com/windows"><img src="https://img.shields.io/badge/Windows-10%201809%2B%20%7C%2011-0078d4" alt="Windows 10 1809+ and Windows 11" /></a>
  <a href="https://tauri.app"><img src="https://img.shields.io/badge/Tauri-2-24c8db" alt="Built with Tauri 2" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-green" alt="MIT license" /></a>
  <a href="#privacy"><img src="https://img.shields.io/badge/free-no%20account%2C%20no%20tracking-f59e0b" alt="Free, no account, no tracking" /></a>
  <a href="https://ko-fi.com/d2rkzzz"><img src="https://img.shields.io/badge/Ko--fi-buy%20me%20a%20coffee-ff5e5b?logo=kofi&logoColor=white" alt="Buy me a coffee on Ko-fi" /></a>
</p>

<p align="center">
  <a href="https://github.com/d2rkzzz/Paranoia/releases/latest"><strong>Download Paranoia</strong></a>
  ·
  <a href="https://github.com/d2rkzzz/Paranoia/releases">Releases</a>
  ·
  <a href="#build-from-source">Build from source</a>
</p>

> Grab `Paranoia_0.2.0_x64-setup.exe` from the
> [latest release](https://github.com/d2rkzzz/Paranoia/releases/latest) and run it.
> Prefer building it yourself? It takes one command, see below.

Move your pointer to the top center of the screen and the pill opens. Move away and it
shrinks back to a clock, your album cover and a pair of beatwaves. Press **Ctrl+Alt+Space**
anywhere to ask a question or translate something. Everything is free and unlocked: no
account, no license key, no store purchase, no tracking. Your data stays on your PC.

## Features

| | |
| --- | --- |
| **Music** | Now Playing from Windows media controls: Spotify, Apple Music, YouTube, anything in Chrome/Edge/Firefox. Cover, progress (click to seek or drag to scrub, it follows your cursor), play/pause, next/previous. When several apps have music, session chips let you pick which one Paranoia controls; by default it follows whichever is actually playing. |
| **Synced lyrics** | Line-by-line lyrics from [LRCLIB](https://lrclib.net) with a glowing current line and skeleton bars while they load. Off by default, one button to toggle. While lyrics are on, the collapsed pill keeps showing the current line like a karaoke bar. |
| **Ask Paranoia** | **Ctrl+Alt+Space**, powered by Google Gemini with your own free key. Follow-ups, copy, new chat. Press **Tab** and it becomes a translator. End a sum with `=` (`1250*12/7=`) or type `100usd to idr =` for instant math and currency answers, no key needed. |
| **Widgets** | Pick 2 of 9 for Home: Weather, Next Prayer, World Clock, Moon, Focus, Battery, Countdown, This Week, Water. |
| **To-do & calendar** | Month calendar with per-day to-dos, times and reminders. Google Calendar (secret iCal link) and iPhone/iCloud calendars (public link), read-only, no sign-in. |
| **Focus & water** | Pomodoro timer with a full-screen alarm when a session ends (music pauses, then resumes), plus a simple water tracker. |
| **Clipboard history** | Unlimited, searchable, pinnable — text and images, **Ctrl+Alt+V**. Copies that password managers mark as private are never recorded. |
| **Smart OCR** | **Ctrl+Alt+O**, drag a box over anything on screen, the text is read offline by Windows OCR and copied. |
| **Prayer times** | Worldwide via Aladhan, with the calculation method picked per country (or set manually), Standard or Hanafi Asr. City search or Windows location. |
| **Notifications & reminders** | Optional: Windows notifications flash in the pill and land in the Calendar list (Windows asks for access first; titles never leave your PC). To-do reminders get a Snooze 10m button right in the pill. |
| **Shelf** | Drag files onto the notch to keep them handy. Open, show in Explorer, or copy to paste elsewhere. Deleted a to-do or a Shelf item by mistake? Undo puts it back in the same spot. |
| **Overlays** | Volume, brightness, Caps Lock and keyboard-language changes appear in the notch. |
| **Three styles** | Classic (attached to the top edge), Floating, and Glass — a Liquid Glass pill with layered translucency, a specular edge and a tint sampled from your album art. Minimize it to a tiny square or circle that reopens on hover. |

The pill hides itself over full-screen games and videos (optional). Hold **Ctrl** with the
pointer on it to fade it out and click what's behind it. Right-click the tray icon for
Ask, Translate, Smart OCR, Minimize, Hide, Settings, Start with Windows, About and Exit.
Start with Windows is on by default from the first install; turn it off in the tray or
Settings and it stays off.

## What's new in 0.2.0

- Microinteractions across the app: sliding tab indicator, buttons that press in,
  icons that morph, and animations you can interrupt mid-flight
- Optional Windows notifications in the pill, plus a Snooze button on to-do reminders
- Animated undo when you delete a to-do or remove a Shelf item
- Timeline drag scrubbing that follows your cursor, like the volume bar
- Skeleton bars while lyrics load
- Brighter tab icons, and Home no longer clips at the bottom

## Install

1. Download the installer (see the note at the top) and run `Paranoia_0.2.0_x64-setup.exe`.
   It installs for your user only — no admin rights needed. If WebView2 is missing
   (rare on Windows 10/11), the installer fetches it from Microsoft.
2. On first start, Settings opens on **Welcome** with three optional setup steps.
3. That's it. Paranoia lives in the tray and the pill is at the top of your screen.

> **SmartScreen warning?** The installer isn't code-signed yet, so Windows may show
> "Windows protected your PC" the first time. That's expected for an unsigned build and
> doesn't mean the file is infected. Click **More info → Run anyway**.

### Set up Ask & Translate (free Gemini key)

1. Go to <https://aistudio.google.com/apikey>, sign in, click **Create API key** and copy it.
2. In Paranoia: **Settings → Ask & Translate**, paste the key, **Save**, then **Test**.
   (Or just paste it into the Ask bar the first time you open it.)

The key is stored only on your PC and sent only to Google. The default model is
`gemini-flash-latest`, Google's alias for its current fast free-tier model; you can pick
another in Settings. If you hit a free-tier limit, Paranoia says so — wait a minute and retry.

### Connect a calendar (read-only)

- **Google:** open <https://calendar.google.com>, click **⋮ → Settings and sharing** next to
  your calendar, scroll to **Integrate calendar** and copy the **Secret address in iCal
  format**. Paste it in **Settings → Calendar**.
- **iPhone/iCloud:** in the Calendar app tap **Calendars**, then the **(i)** next to your
  calendar, turn on **Public Calendar** and copy the share link. Paste it in
  **Settings → Calendar**.

Paranoia only reads the link (every 15 minutes) and never asks you to sign in. Treat the
link like a password: anyone who has it can read that calendar.

## Shortcuts

| Keys | Action |
| --- | --- |
| Ctrl+Alt+Space | Ask Paranoia (toggle) |
| Tab (in Ask) | Switch Ask / Translate |
| Ctrl+Alt+O | Smart OCR |
| Ctrl+Alt+V | Clipboard history |
| Ctrl+Alt+D | Open the notch panel |
| Ctrl+Alt+H | Hide or show the notch |
| Hold Ctrl on the pill | Fade the notch to see and click behind it |
| Esc | Close Ask, Translate or OCR |

All five global shortcuts can be rebound in **Settings → Shortcuts** (tray labels refresh
after a restart). If another app already owns a combination, Paranoia falls back to a free
one and tells you in that same page.

## Make it yours

Settings has a macOS System Settings feel — sidebar, grouped cards, search — and everything
applies live:

- **Appearance:** color themes (preset gradients, a solid color, your own two-color
  gradient, or *Surprise me*), 13 built-in fonts, and **+ Add font** for your own
  `.ttf`/`.otf`/`.woff` file. Widget squares can wear a warm-to-cool gradient.
- **Media Player:** cover styles (default, rounded, rotating, bouncy, off — with speed and
  intensity sliders), song-title effects (glow, neon, flicker, glitch, gradient), and
  show/hide toggles for artist, album and source app.
- **Notch & widgets:** Classic/Floating/Glass, your 2 Home widgets, weather units, world
  clocks, countdown, focus/water lengths.
- **Sections:** show or hide the panel tabs (Home, Today, To-do, Tools, Shelf, Clipboard).

## Privacy

- No account, sign-in, analytics, telemetry, license server or backend. Nothing to unlock.
- Local data lives in `%APPDATA%\com.paranoia.desktop\` (settings, to-dos, Gemini key,
  clipboard history and images). Clipboard history is plain text on disk — clear it in
  **Settings → Clipboard & OCR** if you copied something sensitive from an app that doesn't
  mark it private.
- Network calls go only to the free services you actually use: `lrclib.net`,
  `api.open-meteo.com`, `geocoding-api.open-meteo.com`, `api.aladhan.com`,
  `open.er-api.com`, `generativelanguage.googleapis.com` (only with your key), and your own
  calendar links. The allow-list is enforced in `src-tauri/capabilities/default.json`.

## Light on resources

A notch that drains your battery is worse than no notch, so idle work was audited hard:
pollers slow down when nothing is happening, the pill clock re-renders once a minute,
equalizer bars animate on the compositor, and loop animations freeze wherever they can't
be seen. The glass pill deliberately uses layered gradients instead of `backdrop-filter`
blur — over a transparent window that blur could never sample the desktop, it only made
the WebView2 GPU process repaint every frame (~12% CPU and "Very high" power usage).
The notch window also shrinks to pill size when collapsed instead of holding a
760x600 transparent surface open, loop animations (beatwaves, spinning cover, title
effects) step at a reduced frame rate, and nothing animates where it can't be seen.
The Ask window is created on first use, not kept alive hidden from startup.
If your GPU still complains, **Settings → General → Reduce GPU usage** freezes the
looping animations and simplifies the Glass sheen.
Check it yourself in Task Manager: both `paranoia.exe` and the WebView2 GPU process should
sit at or near 0% while idle, and stay low while music plays.

## Known limitations

Honest list, so there are no surprises:

- **Today notifications** are Paranoia's own (reminders, focus, calendar alerts). Reading
  other apps' Windows notifications needs a packaged (MSIX) identity this installer doesn't have.
- **Glass** doesn't truly blur or refract the desktop behind it — a transparent window
  can't sample the desktop. It fakes the depth with gradients, highlights and album tint.
- **Overlays** appear in addition to Windows' own volume/brightness flyout, not instead of it.
- **Brightness** only works on screens that report it through WMI (laptops/tablets).
- **Shelf** can't drag files back out to other apps; use Copy and paste.
- **The notch** sits on one monitor: pick it in Settings > Notch & widgets > Monitor
  (primary by default). Unplug that monitor and it falls back to the primary screen,
  then returns when you plug it back in.
- **Calendar recurrence** covers the common RRULE forms; rare ones (like "second Tuesday
  of the month") show only the first occurrence.
- **My location** needs Windows Location turned on for desktop apps; otherwise pick a city.
- **Unsigned installer:** SmartScreen may warn on first run (see Install).

## Build from source

You need Windows 10 1809+ or Windows 11 (64-bit), [Node.js](https://nodejs.org) 20+,
[Rust](https://rustup.rs) stable (MSVC), and the Microsoft C++ Build Tools with the
**Desktop development with C++** workload. WebView2 is already part of Windows.

```powershell
winget install Rustlang.Rustup
winget install Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"

npm install
npm run app:dev        # run with hot reload
npm run app:build      # release build + installer
npm run test:logic     # unit checks for math, lyrics, iCal, moon, prayer methods
npm run typecheck
```

`npm run app:build` regenerates the app icons from `assets/icon.svg`, then writes
`src-tauri/target/release/paranoia.exe` and the installer at
`src-tauri/target/release/bundle/nsis/Paranoia_0.2.0_x64-setup.exe`. The first build
downloads Rust crates and the NSIS tool, so it needs internet and takes a few minutes.

```
assets/icon.svg          app icon source (black glass pill, violet + amber dots)
src/                     React + TypeScript UI (one bundle, picked per window)
  notch/                 Notch shell, Home, Today, To-do, Tools, Shelf, Clipboard
  ask/                   Ask Paranoia + Translate
  settings/              Settings window
  widgets/               the 9 widgets
  lib/                   store, Gemini, LRCLIB, quick math/FX, iCal, weather/prayer/moon
src-tauri/               Rust: windows, tray, shortcuts, SMTC media, OCR, clipboard
tests/logic.test.ts      logic checks
```

## Contributing

Issues and pull requests are welcome. If you change behavior, run `npm run typecheck` and
`npm run test:logic` before opening a PR, and keep the two house rules: everything stays
local (no new network calls without a good reason), and idle means idle (no always-on
animations or fast pollers).

## Credits

- Made by **d2rkzzz**, inspired by the notch/Dynamic Island apps on macOS, iOS
  and Windows that proved a pill at the top of the screen is a good idea.
- Lyrics by [LRCLIB](https://lrclib.net), a community-contributed database.
- Weather and geocoding by [Open-Meteo](https://open-meteo.com).
- Prayer times by [Aladhan](https://aladhan.com).
- Currency rates by [open.er-api.com](https://open.er-api.com).
- Built with [Tauri](https://tauri.app), React and Rust.
- Paranoia is free. If it earns a place on your screen, you can
  [buy me a coffee](https://ko-fi.com/d2rkzzz).

## License

[MIT](LICENSE) — copyright (c) 2026 Dark (d2rkzzz). Use it, fork it, make it yours.
