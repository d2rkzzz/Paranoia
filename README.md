<p align="center">
  <img src="assets/banner.svg" width="900" alt="Paranoia: a flat black pill with a violet and a gold eye, a living notch for Windows" />
</p>

<p align="center">
  A living notch for Windows. A small pill at the top of your screen that opens<br />
  into your music, lyrics, widgets, to-dos and tools, with an AI you can ask from anywhere.
</p>

<p align="center">
  <a href="https://github.com/d2rkzzz/Paranoia/releases/latest"><b>Download Paranoia</b></a>
  · Windows 10 (1809+) and 11 · free and open source (MIT)
</p>

<p align="center">
  <a href="https://github.com/d2rkzzz/Paranoia/releases/latest"><img src="https://img.shields.io/badge/version-0.5.2-7c3aed" alt="Version 0.5.2" /></a>
  <a href="https://tauri.app"><img src="https://img.shields.io/badge/Tauri-2-24c8db" alt="Built with Tauri 2" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-green" alt="MIT license" /></a>
  <a href="https://ko-fi.com/d2rkzzz"><img src="https://img.shields.io/badge/Ko--fi-buy%20me%20a%20coffee-ff5e5b?logo=kofi&logoColor=white" alt="Buy me a coffee on Ko-fi" /></a>
</p>

<p align="center">
  <img src="assets/readme/hero.svg" alt="Paranoia open over a desktop wallpaper, showing music, weather and the next prayer" />
</p>

Move your pointer to the top center of the screen and the pill opens. Move away and it
shrinks back to a clock, your album cover and a pair of beatwaves. Press
**Ctrl+Alt+Space** anywhere to ask a question or translate something.

## What it does

<p align="center">
  <img src="assets/readme/sections.svg" alt="Paranoia sections: Home, Calendar, To-do, Tools and Shelf (Clipboard inside Shelf)" />
</p>

- **Music.** Now Playing from Windows media controls: Spotify, Apple Music, YouTube,
  anything in Chrome, Edge or Firefox. Cover, progress you can click to seek or drag to
  scrub, play/pause, next/previous. When several apps have music, session chips let you
  pick which one Paranoia controls. By default it follows whichever is actually playing.
- **Synced lyrics.** Line-by-line lyrics from [LRCLIB](https://lrclib.net) with a glowing
  current line. Off by default, one button to toggle.
  While lyrics are on, the collapsed pill keeps showing the current line.
- **Minimalist mode.** Off until you turn it on in Settings. Home drops the
  widgets, media sits left, lyrics split to the right, and only Spotify shows
  as a source. The collapsed pill shows the cover, current lyric line and beatwaves.
- **Widgets.** Pick 2 of 9 for Home: Weather, Next Prayer, World Clock, Moon, Focus,
  Battery, Countdown, This Week, Water.
- **To-do and calendar.** Month calendar with per-day to-dos, times and reminders.
  Google Calendar (secret iCal link) and iPhone/iCloud calendars (public link),
  read-only, no sign-in.
- **Focus and water.** Pomodoro timer with an alarm when a session ends (music pauses,
  then resumes), plus a water tracker with an optional reminder that flashes the pill. The alarm fills the screen by default;
  **Settings > Notch & widgets > Fullscreen alarm** switches it to a small window that
  still rings until you stop it. **Enter** or **Esc** stops the alarm, **S** snoozes it.
- **Clipboard history.** Searchable and pinnable, text and images, **Ctrl+Alt+V**. Keeps
  the newest 500 unpinned and 500 pinned items (oldest trimmed first in each).
  Copies that password managers
  mark as private are never recorded. **Settings > Clipboard & OCR > Keep clipboard
  history** stops recording new copies; what is saved stays until you clear it. History can also clear after a PC
  restart, with pinned clips kept.
- **Smart OCR.** **Ctrl+Alt+O**, drag a box over anything on screen, the text is read
  offline by Windows OCR and copied.
- **Command Bar.** **Ctrl+Alt+K**, type a few letters, Enter. Jump to a tab or a Settings page, paste a snippet, or paste a safe clipboard item into the app you were using. Secrets like tokens, card numbers and one-time codes are filtered out before the list is built, so they never show up in it.
- **Snip & Redact.** **Ctrl+Alt+Shift+S**, drag over part of the screen, then draw, box, arrow, add text or blur. The blur is baked into the pixels before you copy, save or OCR the picture, so the covered part is not hiding underneath.
- **Clipboard transforms and snippets.** Copied text gets small one-click fixes: clean a tracking link, pretty-print JSON, read a color or a timestamp, decode a JWT (signature not checked), or scrub secrets out before you share. Snippets you save in Settings paste with `{date}`, `{time}` or `{clipboard}` filled in, and your previous copy is put back afterwards.
- **Meeting Radar and Live Activities.** Calendar events with a Meet, Zoom or Teams link get a heads-up before they start, with Join, Snooze and Dismiss in the pill, then a live timer while the call runs. Focus, music and meetings share the collapsed pill as small bubbles instead of fighting over it.
- **Audio output switcher.** Home shows your current output device under the mic and output toggles. Click it to move sound to another device without opening Windows Settings.
- **Tools.** Focus timer, water tracker, Smart OCR, Snip & Redact, Keep awake, and Wi-Fi and
  Bluetooth switches in one tab.
- **Prayer times.** Worldwide via Aladhan, with the calculation method picked per
  country (or set manually), Standard or Hanafi Asr. City search or Windows location.
- **Notifications and reminders.** Off by default. Turn on **Settings > General >
  Windows notifications in the notch** and new Windows notifications flash in the pill
  (Windows asks for access first). Their app, title and body are stored on this PC in
  the Calendar list, newest 200, next to Paranoia's own reminders. Nothing is sent
  anywhere. To-do reminders get a Snooze 10m button right in the pill.
- **Shelf.** Drag files onto the notch to keep them handy. Open, show in Explorer, or
  copy to paste elsewhere. Deleted a to-do or a Shelf item by mistake? Undo puts it
  back in the same spot.
- **Year badge.** Settings > About shows a small badge with the year you first ran
  Paranoia on this PC, taken from a first-run date stored locally.
- **Developer mode.** Off by default in Settings > General. It adds screenshot tools
  for the Glass style: Show in screenshots, and Export screenshot PNG (Ctrl+Alt+P),
  which saves the pill or open panel, live Glass look included, to Pictures/Screenshots.
- **Overlays.** Volume, brightness, Caps Lock and keyboard-language changes appear in
  the notch. Bluetooth devices (headphones, controllers, mice, keyboards) flash in the
  pill when they connect, with battery level when Windows reports it. Each overlay has
  its own toggle in **Settings > General**.

The pill hides itself over full-screen games and videos (optional). Hold **Ctrl** with
the pointer on it to fade it out and click what's behind it. Right-click the tray icon
for Ask, Translate, Smart OCR, Snip & Redact, Minimize, Hide, Settings, Start with Windows, About and
Exit.

## Three styles

<p align="center">
  <img src="assets/readme/pills.svg" alt="The Paranoia pill in Island, Notch and Glass styles" />
</p>

Notch sits attached to the top edge and Island hovers below it. Glass floats too,
and bends and frosts the live screen behind the pill, using the GPU. You can also
minimize the pill to a tiny square or circle that reopens on hover, and size the
notch from 80% to 150%.

## Ask and Translate

<p align="center">
  <img src="assets/readme/ask-settings.svg" alt="Ask and Translate window next to Paranoia Settings" />
</p>

**Ctrl+Alt+Space** opens Ask Paranoia, powered by Google Gemini with your own free
key. Follow-ups, copy, new chat. Press **Ctrl+Tab** to cycle Ask, Translate and Command. End a sum
with `=` (`1250*12/7=`) or type `100usd to idr =` for instant math and currency answers,
no key needed.

## What's new in 0.5.2

- Command Bar. Press Ctrl+Alt+K and type to jump to a tab, a Settings
  page, a snippet or a safe clipboard item. Enter runs it. Secrets
  like tokens and card numbers never show up in the list.
- Snip & Redact. Press Ctrl+Alt+Shift+S, drag over part of the
  screen, then draw, add text or blur over anything private. The blur
  is baked into the picture before you copy, save or OCR it.
- Clipboard images are sealed on disk now. New captures are stored
  encrypted for your Windows user, and old plain images in your
  history are converted on load.
- Keep awake and Tasks filters glide the same way now. The selected
  pill slides between options instead of jumping.

## Install

1. Download `Paranoia_0.5.2_x64-setup.exe` from the
   [latest release](https://github.com/d2rkzzz/Paranoia/releases/latest) and run it.
   It installs for your user only, no admin rights needed. If WebView2 is missing
   (rare on Windows 10/11), the installer fetches it from Microsoft.
2. On first start, Settings opens on **Welcome** with three optional setup steps.
3. That's it. Paranoia lives in the tray and the pill is at the top of your screen.

Prefer no installer? Download `Paranoia_0.5.2_x64-portable.zip`, unzip it
anywhere and run `Paranoia.exe`. Everything stays in that folder, so you can
move it or delete it as one piece. It updates in place from the app,
with the download checked against the release signature first.

Paranoia checks for updates once a day and asks
before downloading or installing anything. Turn it off in Settings if you would rather not.

> **SmartScreen warning?** The installer isn't code-signed yet, so Windows may show
> "Windows protected your PC" the first time. That's expected for an unsigned build and
> doesn't mean the file is infected. Click **More info**, then **Run anyway**. If you want
> to check the download first, every release ships a `SHA256SUMS.txt`; compare it with
> `Get-FileHash .\Paranoia_0.5.2_x64-setup.exe` in PowerShell.

Prefer a package manager? Paranoia is on
[Chocolatey](https://community.chocolatey.org/packages/paranoia):

```powershell
choco install paranoia
```

Chocolatey moderation is slow, so that package can lag behind: it currently
serves 0.3.5 while the GitHub release above is 0.5.2, so the GitHub
download is the current one.

Scoop works too, from Paranoia's own bucket:

```powershell
scoop bucket add paranoia https://github.com/d2rkzzz/Paranoia
scoop install paranoia
```

A winget package (`d2rkzzz.Paranoia`) is in review with Microsoft. Once it lands,
`winget install d2rkzzz.Paranoia` will work too.

### Set up Ask & Translate (free Gemini key)

1. Go to <https://aistudio.google.com/apikey>, sign in, click **Create API key** and copy it.
2. In Paranoia: **Settings → Ask & Translate**, paste the key, **Save**, then **Test**.
   (Or just paste it into the Ask bar the first time you open it.)

The key is stored only on your PC, sealed with Windows DPAPI for your user
account, and sent only to Google. The default model is `gemini-flash-latest`, Google's alias for its current
fast free-tier model; you can pick another in Settings. If you hit a free-tier limit,
Paranoia says so. Wait a minute and retry.

### Connect a calendar (read-only)

- **Google:** open <https://calendar.google.com>, click **⋮ → Settings and sharing** next
  to your calendar, scroll to **Integrate calendar** and copy the **Secret address in
  iCal format**. Paste it in **Settings → Calendar**.
- **iPhone/iCloud:** in the Calendar app tap **Calendars**, then the **(i)** next to your
  calendar, turn on **Public Calendar** and copy the share link. Paste it in
  **Settings → Calendar**.

Paranoia only reads the link (every 15 minutes) and never asks you to sign in. The link
is sealed with Windows DPAPI for your user account. Treat it like a password:
anyone who has it can read that calendar.

## Shortcuts

| Keys | Action |
| --- | --- |
| Ctrl+Alt+Space | Ask Paranoia (toggle) |
| Ctrl+Tab / Ctrl+Shift+Tab (in Ask) | Switch Ask / Translate / Command |
| Ctrl+Alt+K | Command Bar |
| Ctrl+Alt+Shift+S | Snip & Redact |
| Ctrl+Alt+O | Smart OCR |
| Ctrl+Alt+V | Clipboard history |
| Ctrl+Alt+D | Open the notch panel |
| Ctrl+Alt+H | Hide or show the notch |
| Ctrl+Alt+S | Open the Shelf |
| Ctrl+Alt+C | Open Calendar |
| Ctrl+Alt+T | Open To-do |
| Ctrl+Alt+M | Mute or unmute the microphone |
| Ctrl+Alt+Shift+M | Mute or unmute the output |
| Hold Ctrl on the pill | Fade the notch to see and click behind it |
| Esc | Close Ask, Translate, Command, OCR or Snip |

All twelve global shortcuts can be rebound in **Settings → Shortcuts** (tray labels refresh
after a restart). If another app already owns a combination, Paranoia tells you in that
same page and keeps your old shortcut. Nothing is saved until Windows accepts the new one.

## Make it yours

Settings has a macOS System Settings feel (sidebar, grouped cards, search) and everything
applies live:

- **Appearance:** shape, size, open size and motion, plus color themes (preset gradients, a solid color, your own two-color
  gradient, or *Surprise me*), 13 built-in fonts, and **+ Add font** for your own
  `.ttf`/`.otf`/`.woff` file. Widget squares can wear a warm-to-cool gradient.
- **Media Player:** cover styles (default, rounded, rotating, bouncy, off, with speed and
  intensity sliders), song-title effects (glow, neon, flicker, glitch, gradient), and
  show/hide toggles for artist, album and source app.
- **Notch & widgets:** Notch/Island/Glass, notch size from 80% to 150%, which monitor
  the notch lives on (primary by default; unplug it and the notch falls back to the
  primary screen, then returns when you plug it back in), your 2 Home widgets, weather
  units, world clocks, countdown, focus/water lengths.
- **Sections:** show or hide and reorder the panel tabs (Home, Calendar, To-do, Tools,
  Shelf — Clipboard lives inside Shelf, switch with the icons at its bottom).

## Privacy

- No account, sign-in, analytics, telemetry, license server or backend. Nothing to unlock.
- Local data lives in `%APPDATA%\com.paranoia.desktop\`. Settings, to-dos and stored notification titles and bodies (newest 200) are plain JSON files. The last OCR result is kept in memory only and is gone on restart. Your Gemini key, calendar links, clipboard history and clipboard images are sealed with Windows DPAPI for your user account, so another Windows user, or a copied folder on another PC, cannot read them. A portable folder moved to a new PC keeps the sealed copies safe, but you may need to re-enter your key and calendar links there. Clear clipboard history in **Settings → Clipboard & OCR** if you copied something sensitive from an app that doesn't mark it private.
- Network calls go only to the free services you actually use: `lrclib.net`,
  `api.open-meteo.com`, `geocoding-api.open-meteo.com`, `api.aladhan.com`,
  `open.er-api.com`, `generativelanguage.googleapis.com` (only with your key), your own
  calendar links, and GitHub (`api.github.com` + `github.com`) for the update check (once a day, and only while
  **Settings → General → Check for updates automatically** is on; it asks GitHub for the
  latest release and sends no data about you). Weather and prayer requests
  include your coordinates, rounded to about 1 km, so the services can answer for your area. The allow-list is enforced per window in
  `src-tauri/capabilities/`. The full list of what is stored, read and sent is in
  [docs/PRIVACY.md](docs/PRIVACY.md).

## Light on resources

A notch that drains your battery is worse than no notch, so idle work was audited hard:
pollers slow down when nothing is happening, the pill clock re-renders once a minute,
equalizer bars animate on the compositor, and loop animations freeze wherever they can't
be seen. Glass bends and frosts the live screen behind the pill, so it uses the GPU
while it is on. Battery saver (**Settings → Appearance → Motion**) and **Settings →
General → Reduce GPU usage** turn that live backdrop off and leave a plain frosted
wash. The notch window also shrinks in height when collapsed instead of holding the full
panel surface open, loop animations (beatwaves, spinning cover, title effects) step
at a reduced frame rate, and nothing animates where it can't be seen. The Ask window is
created on first use, not kept alive hidden from startup. If your GPU still complains,
Reduce GPU usage also freezes the looping animations. Check it yourself in Task Manager:
while idle, `paranoia.exe` and the WebView2 GPU process should use very little CPU.
Exact numbers vary by PC, and Glass costs more than the other styles because it
frosts the live screen.

## Known limitations

Honest list, so there are no surprises:

- **Windows notifications** only mirror while the toggle is on and Windows granted
  access. If Windows said no, allow it in Windows Settings > Privacy & security >
  Notifications, then toggle it off and on in Paranoia. Classic Bluetooth devices report
  their connection state reliably; some BLE devices only show after they have been
  present for a few seconds.
- **Glass** can hide Paranoia from screenshots, recordings and screen sharing on some
  PCs. Settings shows a notice under Appearance when yours does this. Switch to Notch
  or Island if you need Paranoia visible there.
- **Overlays** appear in addition to Windows' own volume/brightness flyout, not instead of it.
- **Brightness** only works on screens that report it through WMI (laptops/tablets).
- **Shelf** can't drag files back out to other apps; use Copy and paste.
- **The notch** sits on one monitor: pick it in Settings > Notch & widgets > Monitor
  (primary by default). Unplug that monitor and it falls back to the primary screen, then
  returns when you plug it back in.
- **Calendar recurrence** covers the common RRULE forms; rare ones (like "second Tuesday
  of the month") show only the first occurrence.
- **My location** needs Windows Location turned on for desktop apps; otherwise pick a city.
- **Unsigned installer:** SmartScreen may warn on first run (see Install).

## Build from source

Paranoia is developed and tested on Windows 11 (64-bit); Windows 10 1809+ should
also work. You need [Node.js](https://nodejs.org) 22+,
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
`src-tauri/target/release/bundle/nsis/Paranoia_0.5.2_x64-setup.exe`. The first build
downloads Rust crates and the NSIS tool, so it needs internet and takes a few minutes.

```
assets/icon.svg          app icon source (black glass pill, violet + amber dots)
assets/readme/           screenshots used in this README
src/                     React + TypeScript UI (one bundle, picked per window)
  notch/                 Notch shell, Home, Calendar, To-do, Tools, Shelf, Clipboard
  ask/                   Ask Paranoia, Translate, Command Bar
  settings/              Settings window (About page included)
  about/  alarm/  ocr/   About badge card, fullscreen alarm, OCR/snip overlay
  widgets/  ui/          the 9 widgets; shared controls and icons
  lib/                   store, Gemini, LRCLIB, quick math/FX, iCal, weather/prayer/moon
src-tauri/               Rust: windows, tray, shortcuts, SMTC media, OCR, clipboard
tools/                   version and network-import checks run in CI
tests/logic.test.ts      logic checks
```

## Contributing

Issues and pull requests are welcome; see [CONTRIBUTING.md](CONTRIBUTING.md) for the
setup and [SECURITY.md](SECURITY.md) for reporting a vulnerability. If you change
behavior, run `npm run typecheck` and
`npm run test:logic` before opening a PR, and keep the two house rules: everything stays
local (no new network calls without a good reason), and idle means idle (no always-on
animations or fast pollers).

## Credits

- Made by **d2rkzzz**, inspired by the notch and Dynamic Island apps on macOS, iOS and
  Windows that proved a pill at the top of the screen is a good idea.
- Lyrics by [LRCLIB](https://lrclib.net), a community-contributed database.
- Weather and geocoding by [Open-Meteo](https://open-meteo.com).
- Prayer times by [Aladhan](https://aladhan.com).
- Currency rates by [open.er-api.com](https://open.er-api.com).
- The Glass backdrop is drawn by the `rf-glass` crate from
  [rustyfiles](https://github.com/gelenmedya/rustyfiles) (MIT), used as published;
  see [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
- Built with [Tauri](https://tauri.app), React and Rust.
- Paranoia is free. If it earns a place on your screen, you can
  [buy me a coffee](https://ko-fi.com/d2rkzzz).

## License

[MIT](LICENSE), copyright (c) 2026 Dark (d2rkzzz). Use it, fork it, make it yours.
