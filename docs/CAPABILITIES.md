# What the screen can do: full control list

Status:
- ✅ **ours**: confirmed on this screen
- 📗 **family**: documented and tested on hardware for the same UartTFT-II firmware family
  (Aula L99 keyboard screen), not yet tried on ours
- ❓ unknown

Sources for 📗:
- gregbrunk/l99-control-center `research/FINDINGS.md`
- softce/aula-l99-research `docs/image-format.md`
- ElliottSancrant/Aula-L99-Open-Source-Display `studio/build_widgets.py`
- LEVETOP's UI_Editor-II sample (`SerialPortCommands.csv`), as quoted by gregbrunk

The screen's own controller firmware is not readable , so this list comes from
the family research plus our own tests.

## A. Live controls (RAM, no flash write, instant)

| Register / var | Function | Status |
|---|---|---|
| `0x7001` | brightness 0–63 | ✅ ours |
| any variable `0x0000–0x3FFF` | feeds widgets bound to it | ✅ ours |
| `0x7000` | switch page | ✅ ours (2-page test layout); a replug always starts on page 0 |
| `0x7002–0x7008` | clock year…second, weekday; write to set | ✅ ours: write applies within ~1 s and keeps ticking |
| `0x700D` | open popup window | 📗 |
| `0x700E` | auto-dimming on/off | 📗 |
| `0x700F` | dim level (ours: 10) | 📗 |
| `0x7010` | time until sleep/dim, seconds? (ours: 60) | 📗 |
| `0x700A` / `0x700B` | play sound / volume (ours: 10) | 📗 (needs a speaker; ours probably has none) |
| `0x703F` | language bank | 📗 |
| `0x7011` | `0xAA55` = firmware-update mode | **never written** |

## B. Layout building blocks (flash; shown after a page switch or a replug)

Display records: `type u16, param u16, len u8, payload` (len & 0x7F bytes).

| Type | Widget | Payload (LE) | Status |
|---|---|---|---|
| `0D` | background picture | via background table | ✅ ours |
| `03` | icon / state icon | `var, x, y, first_icon, FFFF, vmin, vmax, FFFF` → draws `first + value − vmin` | ✅ ours |
| `04` | number | `var, flags(0x83), x, y, digits u8, 2 bytes, first_icon, last_icon`; ours centres on x | ✅ ours (flags ❓, maybe alignment) |
| `06` | **clock** from the screen's RTC, drawn with icon digits | `x, y, first_icon, last_icon, format u8` (icons: digits 0–9 then 4 colon frames); format 5 = HH:MM ✅; 4/1/7 (large time, date, weekday) 📗 | ✅ ours (format 5; with or without a trailing FFFF) |
| `0B` (11) | **progress bar** | `var, x, y, fill_icon, min u8, max u8, 3 bytes (0), track_x, track_y, track_icon`; fill revealed in proportion | ✅ ours (with or without a trailing FFFF; the track position is independent) |
| `05` | **animation** from the animation table | `?, x, y, ?, ?, anim_index, …` | ❌ ours: nothing drawn in 5 variants (LT and RGB565 frames, with and without a variable, 12- and 14-byte records). Use PC-driven icon frames instead |
| `01` | text from variables (GB2312) | `var, count, x1, y1, x2, y2, font_w, font_h, font, 0, align, …`, colour at bytes 20–21 | 📗; **ours has no font table** ❓ |
| `10` (16) | countdown | ❓ | 📗 seen |
| `08` | ❓ | ❓ | 📗 seen |

Touch records (`0x8001` go-to-page, `0x800B` write RAM, `0xC003` toggle…) need a touch panel. Ours
probably has none; it would need testing to rule out.

## C. Resources

| Item | Where (index at flash 0x0) | Status |
|---|---|---|
| Pages | `0x08`: table, count. 12 B each: `display_off u32, display_len u16, touch_off u32, touch_len u16` | ✅ ours (1 page) |
| Page backgrounds | `0x20`: table, count. 12 B image descriptors, one per page | ✅ ours: table moved to 0x1A600, page-2 picture (RGB565) at 0xA0000 |
| Animations | `0x28`: table, count. Per animation `frame_table u32, frame_count u32`; per frame 16 B `addr, ?, w, h, size|fmt` | ❌ not working on ours (see type 05) |
| Icons / glyphs | `0x30`: table, count | ✅ ours (35) |
| Fonts | `0x10`? (ours: 0) | ❓ |
| Start-up values | `0x00` → `0x11DD0` | ✅ ours |

**Image formats** (descriptor `addr u32, w u16, h u16, size u24, fmt u8`):
- 0/1 = RGB565 LE ✅ ours
- **2 = ARGB4444 LE with alpha** ✅ ours: anti-aliased digits blend over a bright orange band with
  no box. Images can live anywhere in flash (tested at 0x110800).
- 3 = LEVETOP "LT" palette + RLE container, lossless, used for compressed backgrounds and
  animation frames 📗

## D. Measured behaviour (family)

- Animation delay unit is milliseconds. Full-screen frames reach about 7.5 fps, and the screen
  tears (no double buffering). Every frame must use the same delay; at most 255 frames.
- Number and icon widgets repaint their patch from the page background, so widgets over a picture
  look clean.
- Record order on a page is the draw order, and records can be reordered.

## E. What this means for LCD Studio

Possible with what is known:
- multiple pages (e.g. stats / clock / picture) switched from the PC
- **progress bars** for CPU/GPU/RAM
- a **clock that runs without the PC** (RTC + type 6)
- **anti-aliased digits over any background** (ARGB4444)
- compressed backgrounds, so more pages fit
- **animations** (GIF → frames) if type 5 works on ours
- sleep and dimming control

Not possible (as far as known): drawing arbitrary pixels live from the PC. Everything shown must be
in the layout; the PC feeds values.

## F. Limits found

- Values (numbers, bars, clock) are drawn on **pages 1–3 only**; pages 4–5 of a verified 5-page layout showed backgrounds only.
- No page timer is known: rotation is driven by the PC through `0x7000`.
- Rescue mode: the controller (LEVETOP **LT168B**) has a USB bootloader (button on the back held at plug-in) that can write
  and checksum the NAND. See RECOVERY.md.

## G. Live test results (2026-12-16)

| Test | Result |
|---|---|
| Write the RTC | ✅ |
| Two pages, switched with `0x7000` | ✅ |
| Per-page background (second picture at 0xA0000) | ✅ |
| Clock record (type 6, format 5) | ✅ |
| Progress bars (type 11) | ✅ |
| ARGB4444 alpha over a bright background | ✅ |
| Animation record (type 5) | ❌ |
| PC-driven frames | ✅ the link sustains 20 fps exactly, 400 writes/s max. A bar moving in 4 % steps at 20 fps looked "not very smooth"; finer steps at 50 fps not yet judged |
| Dimming / sleep registers | not yet tested |

## G. Original test plan

RAM only (no flash):
1. Write the RTC (`0x7002–0x7008`) and read it back.
2. `0x700E` / `0x700F` / `0x7010`: dimming and sleep.
3. `0x700D`: popup; `0x703F`: language.

One test layout (rehearsed and verified, restorable as before):
1. Two pages, switched with `0x7000`.
2. A progress bar (type 11).
3. A native clock (type 6).
4. ARGB4444 digits with alpha over a bright background.
5. A short animation (type 5) with a 3–4-frame table.
6. Number widget `flags`: alignment.
