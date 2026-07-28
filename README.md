<div align="center">

# <img src="assets/icon.png" width="40" height="40" align="absmiddle" alt=""> Repix

**Lightweight Windows utility for turning any image into clean pixel art —
downscale, CPU background removal, color limiting, and a built-in pixel editor.**

No GPU required. No cloud. One self-contained `.exe`.

</div>

---

## What it does

Repix takes an image — dropped in, pasted from the clipboard, or opened from
disk — and reduces it to a crisp low-resolution sprite (16×16 up to 256×256)
using nearest-neighbor scaling. Along the way it can cut out the background with
a neural segmentation model running entirely on the CPU, clamp the result to a
limited color palette, and let you touch up individual pixels by hand before
you export.

Everything runs locally. The segmentation model and the app icon are embedded
directly into the executable, so a single file is all you need.

## Examples

**Background removal + color limiting.** Left: a raw 64×64 downscale on the
original white background. Right: the same image with neural background removal
and the palette clamped to 21 colors.

![Rifle example — background removal and color limiting](docs/screenshots/example-rifle.png)

**Higher resolution + manual editing.** A wine bottle photo processed at 128×128
with background removal and color limiting, then touched up with the built-in
Draw tool (the palette on the right is auto-populated from the image's own
colors).

![Bottle example — 128×128 with manual editing](docs/screenshots/example-bottle.png)

## Features

- **Multiple import methods** — drag-and-drop anywhere in the window, paste from
  the clipboard with **Ctrl+V**, or use **Open…**.
- **Pixel-perfect downscaling** — nearest-neighbor scaling to 16, 32, 64, 128,
  or 256 px keeps hard pixel edges. Non-square images are fitted into a square
  canvas with transparent padding (no stretching, no cropping).
- **Hybrid background removal (CPU only)** — a [u2netp](#credits) ONNX
  segmentation model runs through ONNX Runtime with the CPU execution provider.
  For images on a near-uniform backdrop (a white product shot, for example),
  Repix additionally detects the border color and flood-fills it, so the neural
  net can only erase background-colored pixels and never eats dark parts of the
  object. On busy photographic backgrounds it falls back to the neural mask
  alone.
- **Adjustable threshold** — a slider controls how confident the mask has to be
  before a pixel is treated as background. The segmentation mask is cached, so
  moving the slider re-thresholds instantly without re-running the network.
- **Color limiting (posterize / indexed palette)** — reduce the image to
  2–64 colors with a median-cut palette (the same idea as Photoshop's *Indexed
  Color*). Transparent pixels are excluded from palette selection.
- **Dithering** — optional Floyd–Steinberg error diffusion for smooth gradients
  in a limited palette. Error never bleeds across transparent pixels, so the
  silhouette stays clean.
- **Built-in pixel editor** — Draw, Erase, **Fill** (paint bucket), Pick
  (eyedropper), and a rectangular Select tool. Selection constrains every tool
  and can be cleared with **Del**; **Esc** deselects. Full-color picker plus
  swatches auto-generated from the image. **Ctrl+Z** undoes up to 64 steps.
  Optional pixel **Grid** overlay.
- **Paint bucket with tolerance** — Fill recolors the connected area you click;
  a **Tol** slider controls how similar neighboring colors must be to be
  included (useful on unquantized photos where no two pixels match exactly).
  **Ctrl+click** recolors every matching pixel in the image instead of only the
  connected region. Transparency counts as its own color, so filling the
  background never bleeds into the object — and you can fill the transparent
  background with a solid color in one click.
- **Settings persistence** — resolution, export folder, and all toggles are
  remembered between runs.
- **Full command-line mode** — single images or batches (glob patterns,
  folders, stdin), stdout piping, JSON reports for scripting, and control over
  every processing knob — all without opening the GUI (see below).

## Installation

Download **`RepixSetup-1.1.0.exe`** and run it. The wizard installs Repix,
creates Start Menu (and optionally desktop) shortcuts, **adds Repix to PATH**
(the *Add Repix to PATH* task is on by default, so `repix` works from any
console — open a new terminal after installing), and registers an uninstaller
that also cleans up the PATH entry. The required Visual C++ runtime is bundled
and installed silently only if it is missing, so Repix runs on a clean
Windows 10/11 machine with no extra steps.

Prefer no installer? The standalone `repix.exe` from a release build is fully
self-contained and can be run or moved anywhere on its own. Add its folder to
PATH yourself if you want to call it as `repix`.

## Usage

### GUI

1. Bring in an image (drop / **Ctrl+V** / **Open…**).
2. Pick a resolution, toggle **Remove background**, and tune **Threshold**.
3. Optionally enable **Limit colors** (and **Dither**).
4. Touch up pixels with the editor tools if you like.
5. Press **Save PNG**. Output always uses `.png` to preserve transparency.

Editor tools and shortcuts:

| Tool / key | Action |
|------------|--------|
| **✏ Draw** | Paint pixels with the current color |
| **◻ Erase** | Make pixels transparent |
| **▩ Fill** | Bucket-fill the connected clicked color (**Ctrl+click** = all matching pixels; **Tol** slider sets color similarity) |
| **💧 Pick** | Eyedropper — grabs a pixel's color and switches to Draw |
| **Right-click** | Pick the color under the cursor — works with any tool, never switches tools |
| **▭ Select** | Rectangular selection; constrains all other tools |
| **Del** | Erase the selection |
| **Esc** | Deselect |
| **Ctrl+Z** | Undo (up to 64 steps) |
| **Ctrl+V** | Paste an image from the clipboard |

Manual edits are applied on top of the processed result. Changing the
resolution, threshold, or loading a new image reprocesses from the source and
discards them — the status bar says so when it happens.

Output file names:

- Type a base name in the **File name** field (next to the export folder) to
  override the auto name — the resolved path previews live, no dialogs.
  Characters Windows forbids are stripped; a typed `.png` extension is fine.
- From a file: `<original-name>_<res>x<res>.png` (e.g. `banana_64x64.png`).
- From the clipboard: `clipboard_YYYYMMDD_HHMMSS_<res>x<res>.png`.
- Name collisions get a numeric suffix (`_1`, `_2`, …) — nothing is overwritten.

### Command line

Running `repix` with arguments processes images headlessly and exits (no
window). The installer puts it on PATH by default; from a source build use
`target/release/repix.exe` instead.

```
repix [FLAGS] <INPUT...> [OUTPUT]
```

Inputs can be files, glob patterns (`"assets/*.png"`), or directories
(`-r` recurses); `-` reads an image from stdin. With exactly two positional
arguments the second one is the output file (legacy single-file form,
overwritten in place); batch mode uses `-o/--out-dir` and auto-names files
`<name>_<WxH>.png`. Output `-` writes the PNG to stdout (all text then moves
to stderr).

| Flag | Meaning | Default |
|------|---------|---------|
| `--size N` | Output resolution in pixels (1–1024) | 64 |
| `--colors N` | Limit palette to N colors (2–256); enables color limiting | off |
| `--dither` | Floyd–Steinberg dithering (with `--colors`) | off |
| `--no-bg` | Skip background removal; overrides all `--bg-*` and `--threshold` | off |
| `--threshold F` | Neural mask confidence threshold, 0.0–1.0 | 0.5 |
| `--no-flood` | Disable the uniform-backdrop flood anchor (neural mask alone) | off |
| `--bg-color RRGGBB` | Force the backdrop color; skips border auto-detection | auto |
| `--bg-tolerance F` | Max RGB distance of a background-colored pixel (0–442) | 60 |
| `--bg-uniformity F` | Border fraction that must match the dominant color (0.0–1.0) | 0.65 |
| `-o, --out-dir DIR` | Batch output directory (auto-named files) | — |
| `--suffix S` | Auto-name suffix instead of `_<WxH>` | — |
| `--overwrite` | Overwrite auto-named files instead of appending `_1`, `_2`, … | off |
| `-r, --recursive` | Recurse into directory inputs | off |
| `--json` | Machine-readable JSON report | off |
| `--verbose` | Per-file details (background method, colors, timing) + batch summary | off |
| `--quiet` | Suppress success output (errors are always shown) | off |
| `--print-palette` | Include the applied palette as hex colors (with `--colors`) | off |
| `--dry-run` | Resolve inputs and outputs without processing | off |
| `-h, --help` / `-V, --version` | Full usage / version | — |

Exit codes: `0` — all inputs processed; `1` — usage error (nothing ran);
`2` — one or more inputs failed.

`--json` prints a report to stdout (to stderr when the PNG goes to stdout):

```json
{
  "tool": "repix",
  "version": "1.1.0",
  "ok": true,
  "dry_run": false,
  "total": 1,
  "failed": 0,
  "results": [
    {
      "input": "photo.png",
      "output": "out/photo_64x64.png",
      "ok": true,
      "size": 64,
      "background": "hybrid",
      "colors_used": 1,
      "palette": ["#C82828"],
      "duration_ms": 88
    }
  ]
}
```

`background` is `hybrid` (neural mask anchored to a uniform backdrop),
`neural` (mask alone), or `none` (`--no-bg`). Failed inputs appear in the same
`results` array with `"ok": false` and an `error` message, so scripts can
retry selectively.

Examples:

```
repix ai_art.png sprite.png --size 64 --colors 16   # idealize AI "pixel art"
repix logo.png logo_64.png --size 64 --colors 16 --dither
repix "assets/*.png" -o out/ --size 32 --no-bg
repix shots/ -r -o out/ --colors 8 --json
repix photo.png -o out/ --bg-color FFFFFF --bg-tolerance 40
type photo.png | repix - - --size 128 > sprite.png
```

The first example is the most common one: AI generators can't do
pixel-perfect output (irregular pseudo-pixels, thousands of near-duplicate
colors), and `--size` + `--colors` snaps their images onto a true grid with a
true palette.

## Building from source

Requires the **Rust** toolchain (MSVC target) and the Visual Studio C++ build
tools.

```
cargo build --release
```

The output is `target/release/repix.exe`. The ONNX model
(`assets/u2netp.onnx`) and the icon are embedded at compile time, so the exe
has no runtime asset dependencies.

To rebuild the Windows installer, compile `installer/repix.iss` with
[Inno Setup 6](https://jrsoftware.org/isinfo.php) (`ISCC.exe installer\repix.iss`).
Keep `installer/vc_redist.x64.exe` in place — it is bundled by the installer.

## Architecture

| File | Responsibility |
|------|----------------|
| `src/main.rs` | Entry point; CLI dispatch, window + icon setup |
| `src/app.rs` | egui GUI, pixel editor, settings persistence |
| `src/processor.rs` | Worker thread: segmentation, hybrid background removal, nearest-neighbor downscale (mask + flood-fill cached per image) |
| `src/quantize.rs` | Median-cut color quantization and Floyd–Steinberg dithering |
| `src/clipboard.rs` | Clipboard image capture (arboard) |
| `src/cli.rs` | Headless CLI: single/batch (files, globs, directories, stdin), stdout piping, JSON reports |
| `build.rs` | Embeds the icon; delay-loads `DirectML.dll` so the exe starts without it |

Processing runs on a dedicated worker thread so the UI never freezes while the
network runs. Background removal happens at the source resolution (for a
high-quality mask) and only then is the image downscaled, giving the sharpest
possible result. Color quantization is applied after downscaling, so the palette
is fitted to the final pixels.

## License

Repix is licensed under the **GNU General Public License v3.0 or later**
(GPL-3.0-or-later). See [LICENSE](LICENSE) for the full text.

In short: you are free to use, study, share, and modify Repix, but if you
distribute it or a derivative, you must make your source available under the
same license.

## Credits

- **[U²-Net (u2netp)](https://github.com/xuebinqin/U-2-Net)** — the segmentation
  model, licensed under Apache-2.0.
- **[egui / eframe](https://github.com/emilk/egui)** — immediate-mode GUI.
- **[ort](https://github.com/pykeio/ort)** — Rust bindings for ONNX Runtime.
- **[image](https://github.com/image-rs/image)**, **[ndarray](https://github.com/rust-ndarray/ndarray)**,
  **[arboard](https://github.com/1Password/arboard)**, **[rfd](https://github.com/PolyMeilex/rfd)**
  and the rest of the Rust ecosystem.
