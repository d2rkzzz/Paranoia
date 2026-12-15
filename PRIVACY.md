# Privacy

Paranoia has no account and no server of its own. There is no analytics,
telemetry or tracking code in the app, and nothing about you is sent to the
developer.

## What stays on your PC

Everything the app saves lives in `%APPDATA%\com.paranoia.desktop\`:

- your settings, shortcuts, to-dos, shelf items and focus stats
- your Gemini API key and calendar iCal links, if you added them
- your clipboard history, including copied images, as plain files on disk
- small caches for weather, prayer times, lyrics and calendar events

Clipboard history is plain text on disk. If you copied something sensitive,
clear it in Settings, or use the delete button below.

## What leaves your PC, and when

The app only makes network requests for features you actually use:

- Ask Paranoia and Translate send your question, and your own Gemini key, to
  Google (`generativelanguage.googleapis.com`). Nothing is sent until you ask.
- Lyrics requests send the track title and artist to LRCLIB (`lrclib.net`).
- Weather sends the location you picked, rounded to about 1 km, to Open-Meteo
  (`api.open-meteo.com`, `geocoding-api.open-meteo.com`).
- Prayer times send the city you picked to Aladhan (`api.aladhan.com`).
- Currency conversion in Ask sends the currencies to `open.er-api.com`.
- Calendar fetches the iCal links you pasted in yourself.
- The update check asks GitHub for the latest Paranoia release. It can be
  turned off in Settings.

Each of those services has its own privacy policy, and your IP address is
visible to whichever one a request goes to, the same as any website visit.
The list of hosts the app is allowed to contact is enforced in
`src-tauri/capabilities/default.json`.

## Deleting your data

Settings, About, "Delete all my data" removes your settings, to-dos,
clipboard history, shelf, calendar links and Gemini key from this PC, then
you restart the app to start fresh. You can also quit Paranoia and delete the
`%APPDATA%\com.paranoia.desktop\` folder yourself. Uninstalling the app does
not remove that folder on its own.

## Questions

Open an issue at https://github.com/d2rkzzz/Paranoia/issues
