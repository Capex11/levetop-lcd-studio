# Changelog

All notable changes are listed here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [0.1.0] - 2026-12-16

First public release.

### Added

- **LCD Studio**, a native Windows app in Rust (`studio-rs/`). One portable `.exe`, no Python needed.
  - Templates and Sets (ready-made multi-page designs).
  - Per-page templates: each page can use a different template.
  - Up to 3 pages, with page rotation.
  - Live stats on the screen: CPU, GPU, RAM, disk, CPU clock, GPU temperature, power and memory, disk and network speed, PC time and date.
  - A native 12/24-hour clock. The screen runs it from its own clock, so it keeps going when the app is closed.
  - Arabic text.
  - Drag and resize on the canvas.
  - Undo and redo.
- **Push to the screen** with block verification.
  - Only changed 128 KiB blocks are written. Each is checked by CRC.
  - Block 0 is written last.
  - Every pushed image is saved, so Repair always has a source.
  - Backup of the screen's layout area, restore of the factory layout, and Import a backup file.
- **🛠 Repair** (rescue mode) and **Check**.
  - Check compares every flash block with the saved image of the design on the screen.
  - Repair talks to the controller's USB bootloader (LEVETOP LT168B) and repairs a screen that stays black. No case opening, no programmer.
- One data folder per Windows user (`%LOCALAPPDATA%\LCDStudio`), shared by every copy and version; **Import from another copy…** brings in backups, maps and saved designs.
- A brightness floor, so the screen can't be dimmed to black.
- Close to tray: while the screen gets live values or rotates pages, closing the window keeps LCD Studio running in the notification area.
- `tools/lt168_boot.py`: standalone command-line rescue tool (check and repair over the bootloader).
- Documentation: protocol, flash layout, recovery story, capabilities.
- Contributor guides: `CONTRIBUTING.md` and `docs/TEMPLATES.md`.

### Known limitations

- Values appear only on pages 1-3. This is why designs are limited to 3 pages.
- Page rotation and live values need the app running (it can stay in the tray). The screen has no known setting to rotate pages by itself. The clock keeps running without the app.
- The screen's own animation record doesn't draw on this unit.
- Windows only.
- Tested on one screen model (LEVETOP, `VID_EEEF&PID_1616`, controller LT168B, Winbond W25N01GV flash).
