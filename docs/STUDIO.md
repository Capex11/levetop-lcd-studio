# LCD Studio

A designer and controller for the round 480×480 LEVETOP USB screen (`VID_EEEF&PID_1616`).
Design pages, push them to the screen, and keep live PC stats flowing to it.

## Start

| How | Command |
|---|---|
| Portable | Download the zip from [Releases](https://github.com/Capex11/levetop-lcd-studio/releases/latest), unzip it anywhere and run `LCDStudio.exe` (a native window, no installer). |
| From source | `cd studio-rs && ./build.sh build --release` (Rust; see [CONTRIBUTING.md](../CONTRIBUTING.md)) |

While the screen gets live values or rotates pages, closing the window **hides LCD Studio in the notification area** (tray):
click the icon to open it again, right-click → *Quit* to stop. After quitting, the screen keeps the last page and its clock keeps running.
Only one program can use the screen at a time, so close any other LCD tool first.

Everything the app saves lives in **`LCDStudio-data\`** next to the exe:

| Folder | Contents |
|---|---|
| `project\project.json` | your design; `project\assets\` uploaded pictures; `project\fonts\` uploaded fonts |
| `backups\` | factory backups of the screen's layout area (`<id>.bin` + `<id>.json`) |
| `maps\` | which variable holds which digit, per pushed layout, so the feed knows what to send |
| `images\` | an exact copy of every pushed design (`<hash>.bin` + `.json`), used by Repair and Check |

Copy the whole folder along with the exe to keep everything on another PC.

## Designing

- **Templates** (22) in categories Stats, Clocks, Themes and Hellfire, plus multi-page **Sets** (Hellfire trio, Rotating dashboard, Night drive…). A template goes on the current page or a new page; a Set replaces the design. Everything stays editable, and **Undo** (Ctrl+Z) takes it back. Adding your own: [TEMPLATES.md](TEMPLATES.md).
- **Pages**: up to 3 (the screen draws live values only on pages 1–3). *Show* switches the screen to that page. *Rotate pages* in the top bar cycles through them.
- **Elements**: drag on the canvas, nudge with arrow keys (Shift = 10 px), or type exact values in Properties.

| Element | On the screen |
|---|---|
| Value | Live number: pick a stat, digit font, digit count, decimals, unit. `x` is the right edge of the digits. |
| Bar | Live progress bar with a gradient fill; *full at* sets the value that fills it. |
| Clock | Run by the screen's own clock (set from the PC each time it connects), so it keeps going when LCD Studio is closed. 24-hour HH:MM, or 12-hour H:MM with AM/PM (icon widgets bound to the RTC registers; confirmed on the screen). |
| Text, Shape, Image | Painted into the page picture. |

- **Digit fonts**: each font set (typeface, weight, size, colour) is rendered into digit pictures with real transparency, so numbers sit directly on the background with no box.
- **Background**: a colour, a gradient (radial, top-to-bottom or solid) with an optional decoration (neon rings + grid, dial ring, dot grid, retro scanlines), or an uploaded picture (cropped to fill the circle).

Stats: CPU/GPU/RAM/disk %, CPU GHz, GPU °C / W / VRAM, RAM GB, disk MB/s, network down/up MB/s, PC time and date.
GPU values need an NVIDIA card (NVML).

## Pushing

1. The first time, the app needs a **backup** of the screen's original layout (**Back up the screen first** in the top bar, about 8 minutes, read-only).
   For a screen already changed by these tools, use its existing backup instead (bottom bar: *Use a saved backup* or *Import a backup file…*).
2. **Push to screen** compiles the design, compares it block by block with the screen, writes only changed 128 KiB blocks, and verifies each one by checksum.
3. The app then **switches to another page and back**, which makes the screen redraw from the new layout: no replug needed.
   Exceptions that still need one unplug/replug: a design with a single page (there is no other page to flip to), and a push that
   changes the number of pages (the screen counts its pages at power-up).

*Restore factory layout* (bottom bar) writes the backup back (also resets the extra blocks the design used).

Every push first saves the exact image it writes to `LCDStudio-data\images\<hash>.bin` (with a small `.json`: design name,
pages, date). Repair uses these copies.

## Repair & check (🛠 Repair, top bar)

- **Check the screen against its design** (screen working, read-only): compares every 128 KiB flash block with the saved
  image of the design on the screen and lists any block that differs.
- **Screen stays black** (rescue mode). If a write is interrupted, the screen can stop starting (black, unknown USB device in
  Windows). Unplug it, **hold the button on the back, plug it in while holding it**: the backlight comes on and the screen
  appears as a serial port (USB `VID_EEEF&PID_268A`). The Repair window opens by itself:
  1. **Check the flash** (read-only): the screen computes a checksum of each block; every saved design and factory backup is
     compared, and the best match is picked with its damaged blocks listed.
  2. **Repair**: writes the chosen design from address 0 up to the last damaged block, then verifies every block with the
     screen's own checksum. Repairing block 0 takes about 30 s.
  3. Unplug and plug the screen in normally.

  Rescue mode talks to the controller's bootloader (LEVETOP LT168B). Only identify, flash-id, NAND mode, page write and
  checksum commands are used; the commands that would rewrite the controller's own program are never sent. Details in
  [RECOVERY.md](RECOVERY.md).

### Safety rules built in

- Writes only touch the layout area (0x0–0x9FFFF) and extra blocks that are empty (the factory "stamp") or were written by these tools. Anything else is refused.
- The screen's controller firmware, the router image, RAWB/BMT and register 0x7011 (firmware-update mode) are never touched.
- Pushing needs a backup that belongs to this screen; it is checked by block checksums or by the marker a push leaves at 0x19E00.

## Flash layout written by a push

| Where | What |
|---|---|
| 0x08 / 0x20 / 0x30 | index: page table, background table, glyph table (address, count) |
| 0x19E00 | marker `LCDSTUD1` + layout hash, image size, backup id |
| 0x19F00 | background table (12 B per page) |
| 0x1A000… | display lists (icon digits, bars, clocks) |
| 0x1DDD0 | page table (12 B per page) |
| 0x1DE96 | page-1 background (RGB565) |
| 0x8E696 | glyph table (ARGB4444 digit and bar pictures) |
| 0xA0000 + 460800·(n−1) | background of page n+1 (packed) |
| after the backgrounds | glyph and bar pixel data |

Variables start at 0x0100: one per digit cell (glyph offset 0 = blank, d+1 = digit d) and one per bar (0–100).

## Limits

- **3 pages at most.** The screen draws numbers, bars and clocks only on pages 1–3: a 5-page design written and verified
  byte for byte showed its backgrounds on pages 4 and 5 but no values. Older 4–7-page designs already on a screen still get
  live values on their first three pages.
- **Page rotation and live values need LCD Studio running.** The screen has no known setting to switch pages by itself; the
  PC switches them. The clock keeps running without the PC (it is drawn by the screen from its own clock).

- The screen's own animation record doesn't draw on this unit, so motion comes from the PC (bars and digits update every second).
- Text (type 1) needs a font table this unit doesn't have; labels are painted into the background instead.
- Values update once per second while the app runs. When it is closed, the screen keeps the last values and the clock keeps running.

## Building the portable version

```powershell
powershell -ExecutionPolicy Bypass -File tools\package_native.ps1
```

Produces `dist\LCDStudio-native\LCDStudio.exe` and `dist\LCDStudio-native-portable.zip` (the exe and its guides; no backups or designs).
