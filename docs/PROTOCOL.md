# LEVETOP round USB screen: technical reference

Everything learned about the screen, from 2026-12-16 onwards, without vendor software.

Notation used below:
- ✅ confirmed (on the screen, or by reading data back)
- 🔶 inferred from data, not yet tested
- ❓ unknown

## 1. Device

| Field | Value |
|---|---|
| USB ID | `VID_EEEF&PID_1616` ✅ |
| Strings | manufacturer `LEVETOP`, product `USB-HID`, serial `TEST_1.0` ✅ |
| Transport | USB HID, Windows built-in `HidUsb` driver (no driver install) ✅ |
| Reports | 64-byte input and 64-byte output, no report ID; Windows adds a leading `00` ✅ |
| Firmware | LEVETOP **UartTFT-II**, tag `V1.1.1_PH4T5`, board string "THIS IS H288A VERSION", built 2020-10-30 ✅ |
| CPU | 32-bit **MIPS, big-endian**, code at `0x80000000` ✅ |
| Panel | round **480×480**, RGB565 ✅ |
| Flash | 128 MiB NAND ✅ |

The screen is silent until the host sends it something.

## 2. Framing

### Short frame (variables and registers)

One frame per output report (`00` + frame, zero-padded to 64 bytes):

```
5A A5 LEN BODY CRC_lo CRC_hi        LEN = len(BODY) + 2
CRC = CRC16/MODBUS over BODY (poly 0xA001 reflected, init 0xFFFF), little-endian
```

| BODY | Meaning |
|---|---|
| `03 ADDR16 CNT16` | read CNT words (max 124) from ADDR, big-endian ✅ |
| `10 ADDR16 W1 W2 …` | write big-endian words starting at ADDR ✅ |

Replies:
- an ack first: `5A A5 04 <cmd> FF <crc>`
- then, for reads, `5A A5 LEN 03 ADDR CNT DATA… CRC`

### Extended frame (flash)

```
5A A5 00 LEN16(BE) | CMD ADDR32(BE) DATA | CRC16/MODBUS(from CMD) LE      LEN16 = bytes CMD..CRC
```

| CMD | Meaning |
|---|---|
| `0x64 ADDR DATA` | write up to 2048 bytes at ADDR ✅ |
| `0x66 ADDR LEN32` | reply carries the **CRC32** (standard zlib) of flash[ADDR:ADDR+LEN] ✅ |

`0x64` details:
- If ADDR is 128 KiB-aligned, the firmware first **erases the whole 128 KiB block**.
- Bytes are sent **plain**; the device applies the flash scramble itself.
- Reply: an ack, then an extended frame `64 ADDR "OK"`.

### Windows notes

- Use separate read and write handles. Synchronous I/O on one handle serialises, so a blocking
  `ReadFile` would stop every `WriteFile`.
- Cancel the reader with `CancelIoEx` before closing.
- **Only one program at a time.** Two programs sending at once interleave 64-byte packets and corrupt
  multi-packet frames: a `0x64` write once failed half-way and left an erased (white) block. `Screen()`
  holds the named mutex `Local\LevetopLCD.Screen`, and a second opener gets `ScreenBusy`. ✅

## 3. Variables and registers (RAM, reset on replug)

Variables are `0x0000–0x3FFF` (16-bit words); registers are `0x7000–0x71FF`.

| Address | Meaning | Status |
|---|---|---|
| `0x7000` | page register: stores writes, but a one-page layout ignores it | ✅ ignored / ❓ with more pages |
| `0x7001` | **backlight** 0–63 (`0x3F` = full) | ✅ visually |
| `0x7002–0x7008` | RTC: yy, mm, dd, hh, mm, ss, weekday | ✅ ticking (factory 2023-10-18); ❓ writable |
| `0x7009–0x700A` | 0 | ❓ |
| `0x700B`, `0x700F` | 10 | ❓ (on the Aula L99, `0x700B` is volume) |
| `0x7010` | 60 | ❓ (maybe a sleep timeout) |
| `0x7011` | **DANGER**: `0xAA55` enters firmware-update mode | never written; the driver refuses |
| `0x2001–0x2010` | mirror of `0x7001–0x7010` | ✅ |

**Factory layout variables:**
- Number widgets read a 64-bit big-endian value at CPU `0x0000`, GPU `0x000C`, RAM `0x0020` and
  DISK `0x0024` (4 words each; the value sits in the last word for small numbers) ✅
- `0x0500` drives the four "%" icons ✅

**Custom layout variables:** `0x0100–0x011E`, one word per digit cell (LCD Studio saves which variable feeds which digit in its data folder, `maps\`) ✅

## 4. Flash

### Reading without writing ✅

`0x66 ADDR 4` returns the CRC32 of 4 bytes. A CRC32 over exactly 4 bytes is a bijection, so the
4 bytes can be recovered by GF(2) linear algebra (`flash.bytes_from_crc4`).
- Speed: about 1–1.3 KB/s.
- Checked against the screen's own CRC over 8, 16, 64 and 1024 bytes.
- A CRC over 128 KiB takes about 0.03 s, so mapping the whole chip takes about 30 s.

### Scramble ✅

- Bytes come back XOR-ed with `9d 0a d9 6d` (4-byte key, aligned to address mod 4).
- Erased flash therefore reads `62 f5 26 92`.
- Writes take plain bytes.

### Map ✅

| Range | Contents |
|---|---|
| `0x00000000–0x0001DE89` | layout index, panel config, pinyin dictionary, start-up values, page and widget tables (block 0) |
| `0x0001DE8A–0x0001DE95` | background picture descriptor |
| `0x0001DE96–0x0008E695` | background picture, 480×480 RGB565 LE, uncompressed |
| `0x0008E696–0x0009FFFF` | glyph table and glyph bitmaps (digit fonts); free space after them |
| `0x000A0000–0x00A9FFFF` | 80 empty 128 KiB blocks, each stamped `19852003 00000800 310f1abb` |
| `0x00AA0000–0x012F8E7F` | 8.4 MB high-entropy blob, no header, not referenced by the index (❓ maybe the vendor's encrypted resource package) |
| `0x01AA0000–0x01C7D1FF` | **firmware copy A** (header + LZMA) |
| `0x01EA0000–0x0207D1FF` | **firmware copy B** (same apart from the header) |
| `0x022A0000–0x02AFFFFF` | mirror of the 8.4 MB blob |
| `0x03000000…` | unused; our rehearsal area |
| `0x075E0000` | `RAWB` table |
| `0x07FE0000` | `BMT` bad-block table |
| `0x08000000` | addresses wrap |

**Never write:** the firmware copies, the 8.4 MB blob and its mirror, `RAWB`, `BMT`.

## 5. Layout resource (block 0 onwards)

A LEVETOP UI-Editor resource. Little-endian unless noted.

### Section index at `0x0000` (8-byte entries: u32 addr, u32 value)

| Offset | Entry | Meaning |
|---|---|---|
| `0x00` | `0x11DD0, 0` | start-up values of the variables |
| `0x08` | `0x1DDD0, 1` | page table, **1 page** 🔶 |
| `0x10–0x28` | `0x1DE8A, 0/1` | unused sections: point at the end of the tables |
| `0x30` | `0x8E696, 16` | glyph table, **count** (we use 35) ✅ |
| `0x40` | `0x180, 0x11C50` | pinyin dictionary (Chinese input; unused here) |
| `0x48` | `FFFFFFFF, 0` | ❓ |
| `0x50` | `0x1DE8A, 0` | ❓ |
| `0x58` | `0x1DE84, 1` | background widget list |

### Panel config at `0x0080`

`01 08 1b 13 e7 00 08 00 00 04 00 04 5a a5 03 0f e0 01 e0 01 14 00 0c 00 03 00 8c 00 a0 00 14 00`

It also holds the strings "V3.00000" and "V1.00000", and `32 3f 14 05 00 0a`.
- `e0 01 e0 01` = 480×480.
- `3f` = default brightness 🔶.
- The rest ❓.

### Start-up values at `0x11DD0`

Big-endian words, one per variable starting at 0x0000. In the factory image, words 3, 0xF, 0x23 and
0x27 are 3, hence "3 %" at power-on. The area `0x19DD0–0x1DDCF` is all zero; our widget list lives
at `0x1A000`.

### Page table at `0x1DDD0` ✅

`u32 widget_list | u16 length_in_bytes | u32 background_list (0x1DE84)`

The factory list is at `0x1DDDC` (168 bytes = 8 widgets); ours is at `0x1A000` (651 bytes = 31 widgets).

### Background widget at `0x1DE84` and picture descriptor at `0x1DE8A`

- `0d 00 ff ff 8a de 01 00`: type 0x0D, pointer to the descriptor.
- Descriptor: `00 00 96 de 01 00 e0 01 e0 01 00 08 07 00`, i.e. pixels at `0x1DE96`, 480×480, 460800 bytes.

### Widgets: 21 bytes each

| Type | Layout | Status |
|---|---|---|
| `03` icon | `03 00 FFFF 10 VAR16 X16 Y16 GLYPH16 FFFF VMIN16 VMAX16 FFFF` | ✅ |
| `04` number | `04 00 FFFF 10 VAR16 83 X16 Y16 DIGITS16 01 GLYPH_BASE 00 MINUS_GLYPH16 FFFF` | ✅ fields named; `10`, `83`, `01` ❓ |
| `0D` background picture | in the background list | ✅ |

**Icon behaviour:**
- It draws glyph `GLYPH + (value − VMIN)` with its top-left at (X, Y), and only while VMIN ≤ value ≤ VMAX.
- Outside that range nothing is drawn.
- The factory "%" icons use VMIN = VMAX = 0.
- VAR may be a **system register**: an icon bound to the RTC hour (0x7005) or minute (0x7006) updates by itself, with no PC attached ✅ (2026-12-16). Glyph-table entries that copy another entry's descriptor ("aliases", sharing its pixels) turn this into a lookup table. LCD Studio's 12-hour clock works this way: tens and units of `h % 12 or 12`, tens and units of the minute, and an AM icon (VMIN 0, VMAX 11) and a PM icon (12–23) at the same spot.

**Number behaviour:**
- The value is an int64 at VAR..VAR+3, big-endian.
- Exactly DIGITS digits are shown (7777 → "777", 65536 → "536"), with a minus sign, **centred on X**.

Other widget types (text, bars, animation…): see [CAPABILITIES.md](CAPABILITIES.md).

### Glyph table at `0x8E696`

12-byte entries: `addr32 w16 h16 size16 00 02`. Empty entries are `addr 0 0 0 00 FF`.
- Pixels are RGB565 LE, w×h, at addr.
- More than 16 entries works (35 tested) ✅.
- Factory set: 0–1 empty, 2–11 digits 0–9 (20×42), 12 ".", 13 "-", 14 empty, 15 "%".
- Black is probably transparent 🔶. Our designs keep black wells behind digits, so this doesn't matter.

## 6. Behaviour

- Layout changes in flash show up after an **unplug/replug**, or when the screen **switches to a page** ✅. A page is redrawn from flash each time the screen switches to it: switching to another page and back shows a new layout without a replug (tested 2026-12-16: a new background and a moved clock both appeared). The page **count** is still only read at power-up.
- The firmware has no animated background: the factory "ring" is a static picture ✅

## 7. Backup

A raw dump of flash `0x0–0x9FFFF` as stored (scrambled):
- sha256 `9b2ce4d5b49cd89a50abf9fa0c37070a7b95ffe66eebb9cca705899e0a19a23d`
- all 5 blocks CRC-matched against the screen

`…_descrambled.bin` is the same data in plain form; it is the restore image.

## References

- github.com/gavindi/Aula_L99_Linux: the Aula L99 keyboard screen, same UartTFT-II family (GPL-2.0)
- github.com/kei825/aula-l99-screen-fw: UartTFT-II parser and upload handler
- github.com/ElliottSancrant/Aula-L99-Open-Source-Display
- LEVETOP *LT_UartTFT AP Note V1.0*: describes the older `AA … E4 1B 11 EE` protocol, not this one
