# Template design guide

How to add a template to LCD Studio. Read [CONTRIBUTING.md](../CONTRIBUTING.md) first for the workflow and rules.

The screen is a round 480×480 display. A template is one design page, or a few, stored as a JSON file in `studio-rs/templates/`.

## Anatomy of a template

A template file is a full project file. This is `studio-rs/templates/clock.json`, shortened:

```json
{
 "name": "Minimal clock",
 "fonts": {
  "big": { "file": "bahnschrift.ttf", "weight": "SemiBold", "size": 96, "color": "#ffffff" }
 },
 "pages": [
  {
   "name": "Clock",
   "background": { "type": "gradient", "color": "#0c1222", "color2": "#030408", "style": "radial", "preset": "none" },
   "elements": [
    { "type": "clock", "font": "big", "x": 112, "y": 170 },
    { "type": "value", "stat": "cpu", "font": "big", "x": 150, "y": 326, "digits": 3, "decimals": 0,
      "zero_pad": false, "unit": "%", "unit_size": 14, "unit_color": "#6f86b8", "well": false }
   ]
  }
 ],
 "settings": { "brightness": 63, "rotate_seconds": 0 }
}
```

Top level:

| Field | Meaning |
|---|---|
| `name` | Design name. |
| `fonts` | Digit fonts, by id. Order matters: the glyph table follows it. |
| `pages` | 1 to 3 pages. |
| `settings.brightness` | 0-63. Default 63. |
| `settings.rotate_seconds` | Seconds each page stays up. 0 = no rotation. |

Font (`fonts.<id>`): `file` (font file name, default `bahnschrift.ttf`), `weight` (optional, for variable fonts, for example `SemiBold`), `size` (6-240), `color` (`#rrggbb`).

Page:

| Field | Meaning |
|---|---|
| `name` | Page name. |
| `background` | See below. |
| `elements` | Drawn in order. |
| `rotate` | Optional. `false` leaves the page out of rotation. Default `true`. |
| `seconds` | Optional. Seconds for this page. 0 = use `settings.rotate_seconds`. |

Background:

| Field | Meaning |
|---|---|
| `type` | `gradient` or `image`. |
| `color`, `color2` | Gradient colours. |
| `style` | `radial`, `linear` or `solid`. |
| `preset` | Decoration: `none`, `neon`, `scanlines`, `dots`, `rings`, `rim`, `fire`, `hellfire`, `lava`, `embers`, `metal`, `plates`, `bunker`, `synthwave`, `aurora`, `carbon`. |
| `accent` | Optional colour used by some presets. |
| `file` | Picture name, for `type: "image"`. It is cropped to fill the screen. |

All coordinates are pixels on the 480×480 panel. `(0, 0)` is the top-left corner. Colours are `#rrggbb`.

## Elements

Every element has a `type` and `x`, `y`. Numbers can't be negative in a way that puts an element off the screen (see "Ranges" below).

### value

A live number made of digit pictures.

| Field | Meaning |
|---|---|
| `stat` | Which number to show (list below). |
| `font` | Id of an entry in `fonts`. |
| `x` | **Right edge** of the last digit. The digits grow to the left. |
| `y` | Top of the digit cells. |
| `digits` | Number of digit cells. 1-8. |
| `decimals` | Digits after the point. 0 to `digits` − 1. |
| `zero_pad` | Show leading zeros. |
| `unit` | Text after the number, such as `%`. Painted into the background. |
| `unit_size`, `unit_color` | Size and colour of the unit. |
| `well` | `true` adds a black box behind the digits. Default `false`. |

Stats: `cpu`, `gpu`, `ram`, `disk` (all %), `cpu_ghz`, `gpu_temp`, `gpu_w`, `vram_gb`, `ram_gb`, `disk_mbs`, `net_down_mbs`, `net_up_mbs`, `time_h`, `time_h12`, `time_m`, `time_s`, `date_d`, `date_mo`.
The full list with default units and ranges is `STATS` in `studio-rs/src/project.rs`. GPU stats need an NVIDIA card.

### bar

A live progress bar with a gradient fill.

| Field | Meaning |
|---|---|
| `stat` | Which number to show. |
| `x`, `y` | Top-left corner. |
| `w`, `h` | Size. 2-480 each. |
| `color`, `color2` | Gradient from `color` to `color2`. |
| `track` | Colour of the empty part. |
| `max` | The value that fills the bar. Must be above 0. Default 100. |

### clock

The screen's own clock. It keeps running when the app is closed.

| Field | Meaning |
|---|---|
| `font` | Id of an entry in `fonts`. |
| `x`, `y` | **Top-left** corner. |
| `hours` | `"24"` (HH:MM, default) or `"12"` (H:MM with AM/PM). |

The 24-hour clock is `4 × cell width + colon width` wide, and one cell tall. The 12-hour clock also has an AM/PM mark.

### text

A label painted into the page picture. It does not change.

| Field | Meaning |
|---|---|
| `text` | The text. Arabic and other right-to-left text works. |
| `x`, `y` | Anchor point, see `anchor`. |
| `size` | 4-300. |
| `color` | Colour. |
| `file`, `weight` | Font file and optional weight. |
| `anchor` | Two letters, as in Pillow. First: `l`, `m`, `r` (left, middle, right). Second: `a`, `m`, `s` (ascender, middle, baseline). Default `la`. `ms` centres text on `x` and puts the baseline at `y`. |
| `spacing` | Extra pixels between letters. Default 0. |

### shape

Painted into the page picture.

| Field | Meaning |
|---|---|
| `kind` | `rect` (the default for any other value), `ellipse`, `ring` or `arc`. |
| `x`, `y`, `w`, `h` | Top-left corner and size. `w` and `h` 1-2000. |
| `color` | Colour. |
| `width` | Line width. For `rect` and `ellipse`, 0 means filled. A `ring` or `arc` always has a line of at least 1. |
| `radius` | Corner radius, for `rect`. |
| `start`, `end` | Angles in degrees, for `arc`. A full circle is 0 to 360. |

### image

A picture painted into the page picture.

| Field | Meaning |
|---|---|
| `file` | Picture file name. It is looked up in the project's `assets` folder. |
| `x`, `y`, `w`, `h` | Top-left corner and size. `w` and `h` 1-2000. |

A built-in template can't ship its own picture files at the moment. Prefer shapes and text.

## Ranges the app checks

From `validate` and `compile` in `studio-rs/src/compiler.rs`. A design that breaks one is refused, with a message.

- 1 to 3 pages (`MAX_PAGES = 3`).
- Digit font size 6-240. Font file name only, no folders.
- Every `font` in a value or clock must exist in `fonts`.
- Value: 1-8 digits, and fewer decimals than digits.
- Bar: `max` above 0, `w` and `h` 2-480.
- Text: `size` 4-300.
- Shape and image: `w` and `h` 1-2000.
- Values, bars and clocks must be fully inside the 480×480 panel (`on_panel`): `x ≥ 0`, `y ≥ 0`, `x + w ≤ 480`, `y + h ≤ 480`. For a value this is checked for every digit cell. Text, shapes and images are painted, so they are only clipped.
- The design must fit the screen's layout space (the space meter in the app). The error says how many KB are too much.

## How to register a template

1. Put the file in `studio-rs/templates/<id>.json`.
2. Add a line to `TEMPLATES` in `studio-rs/src/project.rs`:

   ```rust
   tpl!("clock", "Minimal clock", "Clocks"),
   ```

   The three arguments are the id (also the file name), the name shown in the app, and the category.

3. A file with several pages can offer a later page as its own template. Use the five-argument form. The last argument is the page number, counting from 0:

   ```rust
   tpl!("neonbars", "Neon bars", "Stats", "neon", 1),
   ```

   This shows page 2 of `neon.json` as the template "Neon bars". Choosing a template puts one page on one screen page.
   Pages with a different font set are merged: fonts are added, and fonts nothing uses are dropped.

Categories are `CATEGORIES` in `project.rs`: `All`, `Stats`, `Clocks`, `Themes`, `Hellfire`, `Sets`. Use an existing one. A new category needs a maintainer decision, so ask in the PR.

### Sets

A Set is a ready-made design of several page templates. Add it to `SETS`:

```rust
Set { name: "Night drive", pages: &["synthwave", "aurora", "carbon"], rotate_seconds: 10 },
```

`pages` lists template ids, 1 to 3 of them. `rotate_seconds` is how long each page stays up (the app clamps a page's time to 2-3600 s). A Set page must come from a template that is already registered.

### Generated templates

Some templates are generated by `studio-rs/tools/make_templates.py`. It uses Pillow and the real font metrics from `C:/Windows/Fonts`, so values and clocks can be centred exactly. Add a function that returns a `Design` and list it in its `TEMPLATES` dict. Running the script rewrites those templates' JSON files. Only the ones listed there are generated; the others are written by hand or exported from the app.

You can also design in the app and copy the JSON out of the project file (`%LOCALAPPDATA%\LCDStudio\project\project.json`).

## Design rules

The screen is round.

- Keep content inside the circle. It has radius 240 around (240, 240). Leave a margin of about 20 px. A point `(x, y)` is inside when `(x − 240)² + (y − 240)² ≤ 220²`. Check all four corners of a value, bar or clock, not only the centre.
- Use at most 3 pages. The screen draws values, bars and clocks only on pages 1-3.
- **Values, bars and clocks** are drawn by the screen. They must be fully on screen.
- **Text, shapes and images** are painted into the page picture on the PC. They can't change while the screen runs.
- **Digit fonts are pre-rendered pictures.** Each distinct font (typeface, weight, size and colour) is stored in flash. A design with many fonts runs out of space. Reuse fonts across values and pages. Prefer 2-3 fonts per design. A font only stores the pictures it needs: a font used for values only has no colon.
- **Stay inside the space meter.** The app shows how much layout space the design uses. A 3-page design with many fonts and bars can be too big.
- **Bars cost space too.** Each bar stores two pictures the size of the bar.
- **Contrast.** Light digits on a dark background, or the reverse. Check the screen in a lit room. Avoid thin fonts at small sizes.
- **Units.** Use the unit the stat is in. `%` for usage, `GHz`, `°C`, `W`, `GB`, `MB/s`.
- **Digits.** Size the value for its stat. A percentage needs 3 digits (up to 100). A temperature needs 3. A clock speed like `4.3` needs 2 digits and 1 decimal. A bar's `max` should be a sensible top for the stat.
- **Clocks.** Say whether it is 12-hour (`"12"`) or 24-hour (`"24"`). A 12-hour clock also needs room for AM/PM.
- **Labels.** Put labels in text elements near their value. Keep them short.

## Originality and licensing

- Submit original designs only.
- No game, brand or film logos, names or artwork. No copyrighted pictures.
- "Inspired by a genre" is fine: a retro terminal, synthwave, a military bunker. Copying a specific product's look is not.
- **Fonts.** Templates refer to fonts by file name. The app looks in the project's `fonts` folder first, then in the Windows `Fonts` folder. If the file isn't found, it falls back to `bahnschrift.ttf`, `segoeui.ttf` or `arial.ttf`. Fonts are not embedded in a template file.
  - Use fonts that ship with Windows, referenced by name. `bahnschrift.ttf` is the default.
  - Don't commit font files to the repository unless their licence allows redistribution. Say which licence in the PR.
- No picture files unless you made them or they are public domain or equivalent. Say where they come from.

## Testing a template

1. `cd studio-rs && ./build.sh test`. This loads every template and checks that each round-trips through JSON. With a factory backup in `backups/`, it also compiles every template into a flash image. Without one, that test skips.
2. Preview it in the app. Check every page, and check that the space meter is not over the limit.
3. If you can, push it to a real screen and look at it. Attach a photo or screenshot to the PR.
4. If you tested on hardware, say which screen and which Windows version.

## PR checklist

- [ ] The JSON is in `studio-rs/templates/<id>.json`, with a registered `tpl!` line (and a Set if you made one).
- [ ] 3 pages at most.
- [ ] All values, bars and clocks are fully on screen, and inside the circle with a margin.
- [ ] Few distinct digit fonts, reused where possible. Space meter is within the limit.
- [ ] Contrast and units are checked.
- [ ] The design is original. No logos, brands or copyrighted images.
- [ ] Fonts are system fonts by name, or redistributable.
- [ ] `./build.sh test` passes.
- [ ] A screenshot of the preview is attached. A photo of the real screen is attached, if you have one.
- [ ] The PR says whether it was tested on hardware.
