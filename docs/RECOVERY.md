# Recovery: a screen that stays black after an interrupted write

**Status (2026-12-16): solved.** The screen was brought back over USB without opening the case. Its design
was verified block by block. LCD Studio now has this built in (🛠 Repair).

## If your screen stays black

1. In LCD Studio, open **🛠 Repair**.
2. Unplug the screen. **Hold the button on the back and plug it in while holding it.** The backlight comes on.
   Windows shows "USB Serial Device (COMx)", `USB\VID_EEEF&PID_268A`.
3. **Check the flash** (read-only). It finds which saved design or factory backup the flash holds and which blocks are damaged.
4. **Repair**. It rewrites from address 0 up to the last damaged block, then verifies every block with the screen's own checksum.
5. Unplug, then plug in normally. Then open LCD Studio: it sets the clock and sends the live values.

Command line, if needed:

```
python tools/lt168_boot.py info
python tools/lt168_boot.py crc 0 0x20000 "%LOCALAPPDATA%/LCDStudio/images/<hash>.bin"
python tools/lt168_boot.py write "%LOCALAPPDATA%/LCDStudio/images/<hash>.bin" --yes --len 0x20000
```

## What happened

1. A 5-page design was pushed from LCD Studio and verified. Pages 1–3 showed values; pages 4–5 showed only their backgrounds.
2. To investigate, a test image was written with an early research tool that wrote **block 0 first**.
   - The screen reset itself at `0xD800`, in the middle of block 0. Block 0 had been erased and only partly rewritten.
3. The firmware then hung at power-up.
   - No USB device came up: Windows reported "Device Descriptor Request Failed", `VID_0000&PID_0002`, code 43.
   - Other ports, a USB 2.0 hub and `pnputil /restart-device` made no difference.

Why the reset happened is still unknown. LCD Studio writes block 0 **last**, keeps a write journal, and now saves every
pushed image so Repair always has a source.

## The bootloader

- **Entry:** hold the button on the back while plugging in (it pulls the controller's BUSY pin low).
- **Controller:** **LEVETOP LT168B** (marking `LT168B 2346-L01`, PCB `eM133-V3`). The bootloader lives inside the controller,
  so a damaged external flash cannot break it.
- **Flash:** Winbond **W25N01GV**, 1 Gbit SPI NAND, WSON-8 8×6 mm, 2 KB pages, 128 KB blocks.
- **The NAND stores plain bytes.** The `9d0ad96d` XOR seen over HID is applied by the normal firmware when it reads.
- The tool for this chip is LEVETOP's **LT_Uart_GUI** (V3.53B from levetop.cn). Its protocol was read statically with
  capstone; the updater was never run.

All integers are little-endian. **CRC0** = standard CRC-32 table, start value 0, no final XOR
(`zlib.crc32(d, 0xFFFFFFFF) ^ 0xFFFFFFFF`; CRC0("123456789") = 0x2DFD2D88).

| Cmd | Bytes sent | Reply |
|---|---|---|
| `K` identify / flash mode | 64-byte packet: `4B sub "LT" nonce32`; [8..12] = CRC0 of bytes 0..11 computed with chip `0x1971168B` there; `E8 17` at 12; `7F` at 16; length u32 at 20; CRC0 of bytes 0..31 at 32. sub `0x30` = identify, `0x32` = flash programming | `K` + CRC0(`4B sub "LT" nonce 8B 16 71 19 "POTL"`), proving LT168B; boot version at [9..13] (ours `0x23121401`) |
| `m` flash ID | `6D 01 sel` (sel 1 = NAND) | `7D 21 AA EF` = W25N01GV |
| `o` addressing | `6F 02` = NAND | `7F` |
| `l` write page | `6C addr32 toggle len16 data[≤2048] CRC0(all before)`. The toggle starts at 0 and flips after each accepted page | `7C status`; status ≤ 1 = accepted |
| `n` checksum | `6E addr32 len32 expect32 CRC0(13 bytes)` | `7E '0'` progress…, then `7E '1'` (matches expect) or `'2'` (differs) + CRC0 of the range |

**The write sequence**, the same as LEVETOP's tool: `K 0x30` (with the length), `K 0x32` (with the length), `m`, `o 02`, then
`l` for every page from address 0 up to the length, then `n` per block to verify. There is no separate erase command.
Rewriting block 0 took 27 s.

**Never sent:**
- `K` with sub `0x31`, and `L`, `J`, `N`, `H`, `I`: these update the controller's own program or boot settings;
- `h`: erase the whole chip;
- `O`: leave the bootloader at an address.

## Dead ends, and why they misled

- **The LT268A protocol** (LEVETOP's LT_VCOM_GUI, from LEVETOP's site) was tried first, because the USB ID is `PID_268A`.
  - The bootloader **answers it**: identify, flash ID, 64-byte `j`/`k`/`l` chunks acknowledged with `7C`, and an "erase whole flash" that replies after 0.4 s.
  - **None of it reached the NAND.** Those acknowledgements were error replies. The old script only checked their first byte.
  - The `l` closing packets of two chunks (0x2600, 0x3800) even hung the bootloader.
  - The tell-tale signs:
    - the "whole-chip erase" took 0.4 s;
    - the checksum command answered "unsupported", because the packet lacked its CRC;
    - the screen behaved the same after every "successful" restore.
- **The fix came from the board photo.** The controller is marked LT168B. LEVETOP's LT168B demo-board manual says to
  flash it with LT_Uart_GUI in this same USB mode, and that tool's flash table lists W25N01GV as NAND.
  - With the LT168B identify, the checksum command worked.
  - Block 1 matched the design (so the rest was intact).
  - Block 0 matched the design up to `0xD800` and was blank after it, exactly where the original write stopped.
  - One verified 128 KB write fixed it.
- **Hardware route** (not needed in the end): a CH341A at **3.3 V**, a WSON-8 8×6 pogo-pin probe and SNANDer. The common
  black CH341A drives its data lines at 5 V, which this flash chip doesn't tolerate.

## Lessons

- A write to block 0 that is cut off leaves the screen unable to start, but **the bootloader survives**, so it is recoverable over USB.
- Never trust an acknowledgement's first byte alone: check the status byte and verify with a read-back checksum.
- Identify the chip from the board before trusting a USB ID. `PID_268A` is shared across LEVETOP's bootloaders.
- Keep the exact image of anything written. LCD Studio now saves every pushed image (`%LOCALAPPDATA%\LCDStudio\images`).
- The screen draws values only on pages 1–3, so LCD Studio now limits designs to 3 pages.

## Files

- `tools/lt168_boot.py`: standalone rescue-mode tool (`info`, `crc`, `write`). LCD Studio's `studio-rs/src/rescue.rs` is the same protocol.
- `%LOCALAPPDATA%\LCDStudio\images\<hash>.bin`: exact copies of pushed designs, the source for a repair. `...\LCDStudio\backups\`: the screen's factory layout.
