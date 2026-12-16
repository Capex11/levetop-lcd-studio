# LEVETOP LCD Studio

**Free, open-source software for the round 480×480 USB hardware-monitor screens (LEVETOP / UartTFT, USB `VID_EEEF&PID_1616`)
that ship without an app.** Design your own screen, show live PC stats, and keep a clock running on the screen itself.

![Templates on the round screen](docs/images/hero.png)

**[⬇ Download LCD Studio for Windows](https://github.com/Capex11/levetop-lcd-studio/releases/latest)**: one portable
`.exe`, no installer, no Python.

Everything here was worked out from scratch by talking to the screen. It is not affiliated with LEVETOP.

## What it does

- **Design pages** on a live preview of the round screen: values, bars, clocks, text (including Arabic), shapes and pictures.
  Drag to move, drag a corner to resize.
- **22 ready-made templates** and multi-page **Sets**. Use a template on one page or start a full set.
- **Live PC stats** every second:
  - CPU % and clock;
  - GPU %, temperature, power and VRAM (NVIDIA);
  - RAM % and GB;
  - disk % and MB/s;
  - network down/up.
- **A clock that runs on the screen** (12- or 24-hour), even when the PC app is closed.
- **Up to 3 pages** with automatic rotation, each with its own background and time.
- **Safe pushes**:
  - a verified backup of the screen's own layout comes first;
  - only changed 128 KB blocks are written;
  - every block is checked by checksum;
  - the critical index block is written last.
- **🛠 Repair**: brings back a screen that stays black after an interrupted write, over USB, without opening it
  ([how](docs/RECOVERY.md)). Also checks a working screen block by block against its design.

![Template gallery](docs/images/templates.png)

![LCD Studio](docs/images/app.png)

## Quick start

1. Download `LCDStudio.exe` from [Releases](https://github.com/Capex11/levetop-lcd-studio/releases/latest) and run it.
2. Plug in the screen. The first time, click **Back up the screen first** (read-only, about 8 minutes). This copy of
   the screen's original layout lets you restore it at any time.
3. Pick a template (**Templates**), change what you like, click **Push to screen**.
4. Keep LCD Studio running for live values and page rotation: closing the window hides it in the tray. The clock keeps running without it.

Your designs, backups and saved images live in `%LOCALAPPDATA%\LCDStudio`, shared by every copy and version on the PC.
Keep that folder: the screen's backup is the base of every push and can only be made once, before the first push.

Full guide: [docs/STUDIO.md](docs/STUDIO.md).

## Supported hardware

- Round 480×480 USB screens that show up as **USB `VID_EEEF&PID_1616`** (HID), sold as PC case or desk
  hardware-monitor displays.
- Tested on one unit:
  - controller LEVETOP **LT168B**;
  - flash Winbond **W25N01GV** (1 Gbit SPI NAND);
  - PCB `eM133-V3`.
- Other UartTFT-II screens may work but are untested. LCD Studio refuses to write if the screen's original layout doesn't
  match the supported model.

## If the screen stays black

Unplug it, **hold the button on the back, plug it in while holding it** (the backlight comes on), then use
**🛠 Repair → Check the flash → Repair** in LCD Studio. Details: [docs/RECOVERY.md](docs/RECOVERY.md).

## Limits

- Values, bars and clocks are drawn on **pages 1–3 only**.
- Page rotation and live values need LCD Studio running. The screen has no known way to switch pages by itself.
- The screen's own animation feature doesn't draw on this unit. Motion comes from the PC (bars and digits update every second).
- Windows 10/11 only.

## Build from source

LCD Studio is written in Rust ([egui](https://github.com/emilk/egui)), in `studio-rs/`.

```bash
cd studio-rs
# Git Bash. Once: rustup toolchain install stable-x86_64-pc-windows-gnu
#             rustup target add x86_64-pc-windows-gnullvm
#             rustup component add rust-mingw
#             rustup component add rust-mingw --target x86_64-pc-windows-gnullvm
./build.sh build --release
./build.sh test
```

Portable build: `powershell -ExecutionPolicy Bypass -File tools\package_native.ps1` → `dist\LCDStudio-native\LCDStudio.exe` (one file; licence notices are built in under Help).

`tools/lt168_boot.py` is a standalone command-line version of Repair (Python 3, no packages); see [docs/RECOVERY.md](docs/RECOVERY.md).

## Documentation

| Doc | What's in it |
|---|---|
| [STUDIO.md](docs/STUDIO.md) | using LCD Studio, the push process, the flash layout it writes |
| [RECOVERY.md](docs/RECOVERY.md) | rescue mode, the bootloader protocol, the story of a bricked screen |
| [PROTOCOL.md](docs/PROTOCOL.md) | USB-HID protocol, memory map, flash access, layout format |
| [CAPABILITIES.md](docs/CAPABILITIES.md) | what the screen can do: confirmed, untested, not working |
| [TEMPLATES.md](docs/TEMPLATES.md) | how to design and contribute a template |

## Safety

- **One program at a time.** A system-wide lock (`Local\LevetopLCD.Screen`) keeps two tools from talking to the screen at once.
- **LCD Studio never writes:**
  - anything outside the layout area (`0x0`–`0x400000`);
  - the firmware copies;
  - `RAWB`/`BMT`;
  - register `0x7011` (firmware-update mode).
- **Rescue mode never sends** the bootloader commands that rewrite the controller's own program.
- **Backups belong to one screen.** Another screen needs its own backup before any write.

## Contributing

Pull requests are welcome: templates, fixes, support for more screens. Read [CONTRIBUTING.md](CONTRIBUTING.md). It
includes a guide for AI coding agents. `main` is protected and only the maintainer merges.

## License

[MIT](LICENSE). LEVETOP and UartTFT are trademarks of their owners; this project is independent and uses no vendor code.
