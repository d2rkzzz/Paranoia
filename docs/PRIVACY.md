# Privacy

Paranoia has no telemetry, no account, and no analytics. This page lists
what it stores, what it reads from Windows, and what it sends over the
network, based on the code in this repository.

## Stored locally

Everything below stays on your PC, under
`%APPDATA%\com.paranoia.desktop\`. The portable zip keeps the same
data in a `data` folder beside `Paranoia.exe` instead, so the whole
folder can be moved or deleted as one piece. Portable mode never
writes the Windows startup registry key.

| Data | Where |
| --- | --- |
| Settings, to-dos, notes, calendar cache, shelf list | local key-value store |
| Notification titles and bodies (newest 200, if the mirror is on) | local key-value store |
| Clipboard history (text, images, copied file lists; pinned items kept) | local store + clipboard image folder |
| API keys you paste in Settings (e.g. Gemini) | local store, never logged |
| Crash log (`crash.log`, rotating, 1 MB cap) | app-data folder; never contains clipboard text, keys, or note/task text |

Secrets at rest (your Gemini key, calendar links, the clipboard
history file, and clipboard images) are sealed with Windows DPAPI,
tied to your Windows user account. New clipboard images are stored
as sealed files, never plain PNGs, and older plain PNGs are sealed
on first load. Because DPAPI is per-user, a portable folder moved
to another PC or Windows user cannot unseal those secrets there:
Paranoia keeps the sealed copies untouched (clipboard history is
copied aside) instead of wiping them, and they read again back on the
original account. Re-entering the key or links on the new PC replaces
them.

Developer mode (off by default, Settings > General) adds Glass
screenshot tools: Show in screenshots, and Export screenshot PNG,
which saves a composed picture of the pill or panel to
Pictures/Screenshots when you press its hotkey, tray entry, or button.
Nothing is captured or saved while Developer mode is off.

Snip & Redact freezes the screen under your cursor in memory, the
same way Smart OCR does. The frozen picture is cleared when you copy,
save, OCR, or cancel. Blur blocks are baked into the edited pixels
before anything is copied, saved, or read by OCR, so the covered
original is not in the result. A copied snip is not recorded in
Paranoia's clipboard history; a saved snip goes to Pictures/Screenshots
only when you press Save.

The last Smart OCR result is not stored: Paranoia keeps it in memory only
for the current session (so it stays visible in Tools until you clear it),
never writes it to disk, and it is gone when Paranoia restarts. Older builds
kept a copy in the webview's local storage; current builds delete that copy
on start. The text is still copied to the Windows clipboard, like any copy,
and is never recorded in Paranoia's clipboard history.

## Read from Windows

- Now Playing (title, artist, cover, position) from Windows media controls.
- Volume, brightness, Bluetooth, battery and similar system status.
- Notifications mirror, only after you enable it in Settings.
- Clipboard contents, except formats other apps mark private
  (password-manager exclusions are honoured and never read). Copies that
  look like high-confidence secrets (API keys, bearer tokens, private-key
  blocks, card numbers) are not recorded either, even when the source app
  did not mark them private. Plain emails and short numeric codes are
  still recorded.
- Files you drag onto the Shelf, and screen pixels for OCR / Glass
  capture, only while those features are in use.

## Sent over the network

Only when the matching feature is used, and only to that service.
All requests go through `src/lib/net.ts` and the allow-list in
`src-tauri/capabilities/`:

| Service | Why | What is sent |
| --- | --- | --- |
| lrclib.net | synced lyrics | track title, artist, album, duration |
| api.github.com | update check | a request for the latest release; nothing about you |
| github.com | update download, when you accept one | a download request for the release file |
| geocoding-api.open-meteo.com | city search in Settings | the place name you type |
| api.open-meteo.com | weather | your coordinates, rounded to 2 decimals (about 1 km) |
| api.aladhan.com | prayer times | your coordinates, rounded to 2 decimals (about 1 km) |
| open.er-api.com | currency rates | a request for USD-based rates |
| calendar.google.com / iCloud calendar hosts | calendar, if you paste a link | a fetch of the secret or public iCal link you pasted; there is no sign-in and no password |
| generativelanguage.googleapis.com | Ask and Translate, if you add your own key | the text you type, and your key in a header to Google |

Nothing else leaves the device. There is no Paranoia server.
