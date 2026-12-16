# Contributing

Thanks for helping with LCD Studio (`Capex11/levetop-lcd-studio`, MIT).
This project writes to the flash of a real device. Please read the safety rules below before you change anything that touches the screen.

## Workflow

1. Fork the repository.
2. Create a branch in your fork.
3. Open a pull request against `main`.

`main` is protected. Only the maintainer (@Capex11) reviews and merges. Nobody else can merge or push to `main`.

Keep each PR small and focused. One topic per PR.

Adding a template? Read [docs/TEMPLATES.md](docs/TEMPLATES.md) first.

## Build and test

Windows only. Use Git Bash. One-time setup:

```sh
rustup toolchain install stable-x86_64-pc-windows-gnu
rustup default stable-x86_64-pc-windows-gnu
rustup target add x86_64-pc-windows-gnullvm
rustup component add rust-mingw
rustup component add rust-mingw --target x86_64-pc-windows-gnullvm
```

The build setup is in `studio-rs/build.sh` and `studio-rs/.cargo/config.toml`. It uses Rust's own linker, so you don't need Visual Studio or GCC.

```sh
cd studio-rs
./build.sh build --release
./build.sh test
```

Some tests compile every template against the factory backup (`backups/flash_000000-0A0000_descrambled.bin`).
That file is not in the repository. When `backups/` is absent, those tests skip and pass without checking anything.
If you changed the compiler or a template and can't run them, say so in your PR.

## Hardware safety rules

These are hard rules. A PR that breaks one will not be merged.

- Never write outside `0x0`-`0x400000`.
- Never touch the firmware copies, RAWB/BMT or register `0x7011` (firmware-update mode).
- Block 0 is written last.
- Every write is CRC-verified.
- In rescue mode, only these bootloader commands are allowed: `K` (sub `0x30` and `0x32`), `m`, `o 02`, `l`, `n`.
- Never send `K` with sub `0x31`, or `L`, `J`, `N`, `H`, `I`, `h` or `O`. They change the controller's own program or boot settings, or erase the whole chip.
- One program at a time talks to the screen. The app holds the mutex `Local\LevetopLCD.Screen`. Don't bypass it.

Why they exist: an interrupted block-0 write once left a screen black. It was repaired over USB. The story is in [docs/RECOVERY.md](docs/RECOVERY.md).
The built-in checks are listed in [docs/STUDIO.md](docs/STUDIO.md), section "Safety rules built in".

A PR that writes flash must say how it was tested and on what hardware.

## Never commit

- Flash dumps or backups. They belong to one screen.
- Firmware, or LEVETOP binaries, tools or manuals. They are proprietary. Link to them instead.
- Personal data: serial numbers, usernames, local paths, photos with identifying details.

## For AI coding agents

This applies to Claude Code, Codex, Copilot and similar tools.

- Read `README.md`, [docs/STUDIO.md](docs/STUDIO.md) and [docs/RECOVERY.md](docs/RECOVERY.md) first.
- Treat the hardware safety rules above as hard constraints.
- Never run a write against a real screen without the human's explicit OK.
- Prefer read-only checks, such as a CRC compare.
- Keep diffs minimal. Don't reformat unrelated code.
- Don't add dependencies without a reason. Say what the reason is in the PR.
- Run `./build.sh test` before you open a PR.
- Follow the writing style of the app: short plain sentences, no jargon in the UI.
- Say in the PR description that an agent was used.

## Code style

Match the code around your change. A few habits in this code base:

- Error messages tell the user what to do next. For example: "Use fewer different digit fonts (or smaller ones), or fewer pages."
- Validation lives in `validate` in `studio-rs/src/compiler.rs`. Put new design limits there, with a message that names the page.
- Comments say why, not what.
- User-facing text is plain English. Say "screen", not "device"; say "block", not "sector", only where the user needs it.

## Reporting bugs

Open an issue. Include:

- Windows version.
- Screen USB IDs (Device Manager, Details, Hardware Ids). Normal mode is `VID_EEEF&PID_1616`. Rescue mode is `VID_EEEF&PID_268A`.
- What the status bar in LCD Studio says. Copy the text.
- What the screen shows: normal, black, white band, wrong page.
- Exact steps, starting from a plugged-in screen.
- Whether another program was using the screen.

If a push was interrupted, don't push again. Open the issue first. Repair (🛠 Repair in the top bar) can usually fix it.
