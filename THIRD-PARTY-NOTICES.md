# Third-party notices

## rustyfiles / rf-glass

The Glass backdrop (Settings > Appearance > Shape > Glass) is
drawn by the `rf-glass` crate from rustyfiles
(https://github.com/gelenmedya/rustyfiles), used exactly as published
through a pinned git dependency. Its optical model and presets follow
tomacco/amazing-glass (MIT, (c) 2026 Ivan Tomac), as noted in that code.

MIT License

Copyright (c) 2026 Özer Güzel (gelenmedya)

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## rustyfiles Dock mechanisms

The Dock's island sizes and spacing (72px pills, radius 24, 44px
icons, 12px padding, 10px icon gap, 4px bottom margin), the
magnification bell (1.55x peak, 2.5-slot reach, 160ms fade), the
dark glass tint, real app icons with running dots, smart-hide and
the taskbar hide/restore approach are translated from rustyfiles
source (crates/rf-win/src/dock/layout.rs, magnify.rs, look.rs;
crates/rf-app/src/dock/plan.rs) at
https://github.com/gelenmedya/rustyfiles, MIT licensed, Copyright
(c) 2026 Özer Güzel (gelenmedya). The Dock code itself is
Paranoia's own (Tauri/React + Rust), reimplemented; rustyfiles'
dock is native GPUI and is not copied in. Only the notch rf-glass
engine above is copied code. Category layout (AI status, Recent,
Pinned, Media, Tray/time, Trash) and edit-layout are Paranoia's.

## Wisp mechanism

Scroll over the Dock sound icon to change volume by 2% a notch is
adapted from Wisp (https://github.com/SumirSeth/wisp), MIT licensed.
No Wisp code, plugins or launcher are included.
