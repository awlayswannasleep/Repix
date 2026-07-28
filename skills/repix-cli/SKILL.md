---
name: repix-cli
description: Converts images to pixel art from the command line with the Repix CLI (repix) — downscale to 16-1024 px sprites, CPU background removal (neural + flood anchor), palette limiting with dithering, single/batch/glob/directory/stdin inputs, stdout piping, JSON reports. Use when the user asks to pixelate, downscale, or sprite-ify images, clean up or idealize AI-generated pixel art (Midjourney, DALL-E, Stable Diffusion output is not pixel-perfect), remove image backgrounds, limit color palettes, batch-convert image folders, or script image-to-sprite pipelines on Windows.
---

# Repix CLI

Repix converts images into clean pixel-art sprites: nearest-neighbor downscale,
CPU background removal (neural u2netp + uniform-backdrop flood anchor), and
median-cut palette limiting with optional Floyd-Steinberg dithering. The CLI
exposes every processing feature of the engine; only the interactive pixel
editor is GUI-only.

## Prerequisites

`repix` is on PATH when installed with the official installer (the "Add Repix
to PATH" task is on by default). After installing, open a NEW terminal — PATH
changes do not reach already-open consoles. Verify:

```bash
repix --version
```

If not found: run `installer/RepixSetup-1.1.0.exe`, or build from source
(`cargo build --release`) and substitute `target/release/repix.exe` for
`repix` in every command below.

## Quick start

```bash
repix input.png output.png --size 64 --colors 16 --dither   # one image
repix "shots/*.png" -o out/ --size 32 --json                # glob batch + JSON
repix shots/ -r -o out/                                     # folder, recursive
```

When another program or agent consumes the result, always add `--json`: it
reports per-file status, background method, color counts, palette, and timing.
Check the exit code: 0 = all ok, 1 = usage error, 2 = some inputs failed.

## The #1 use case: AI pixel-art cleanup

AI generators can't do pixel-perfect art — their "pixel art" is a blurry
painting with irregular pseudo-pixels and thousands of near-duplicate colors.
The canonical fix is one command:

```bash
repix ai_sprite.png sprite.png --size 64 --colors 16
```

`--size` sets the true pixel grid, `--colors` does the idealization (keep
dither OFF for crisp flats). Verify with `--json`: `colors_used` drops from
thousands to exactly the palette size. Full decision guide:
[examples.md](examples.md) (first recipe).

## Choosing the invocation form

1. One image, exact output name → `repix in.png out.png [flags]`
   (the output file is overwritten silently).
2. Several images, globs, or folders → inputs + `-o out/` (auto-named
   `<name>_<WxH>.png`; collisions get `_1`, `_2`, ... unless `--overwrite`).
3. Inside a pipeline → `-` as input (stdin) and/or `-` as output (stdout);
   with stdout output ALL text, including JSON, goes to stderr.
4. Unsure what a pattern matches → add `--dry-run` first.

## Core flags

| Flag | Effect |
|------|--------|
| `--size N` | Output N×N px (1-1024, default 64) |
| `--colors N` | Limit palette to N colors (2-256); enables limiting |
| `--dither` | Floyd-Steinberg dithering (with `--colors`) |
| `--no-bg` | Skip background removal entirely |
| `--threshold F` | Neural mask confidence 0.0-1.0 (default 0.5) |
| `--json` / `--verbose` / `--quiet` | Machine / detailed / minimal output |
| `--print-palette` | Applied palette as hex list (with `--colors`) |
| `--dry-run` | Print resolved input → output pairs, process nothing |

Full flag table, JSON schema, naming and collision rules:
[reference.md](reference.md). End-to-end recipes: [examples.md](examples.md).

## Background removal control

Two-stage engine, fully controllable from the CLI:

- neural u2netp mask (`--threshold` tunes its confidence), and
- a uniform-backdrop detector that flood-fills from the borders and anchors
  the neural mask so it cannot eat dark parts of the object.

The method used is reported per file as `hybrid` (anchored), `neural` (mask
alone, busy backgrounds), or `none`. Knobs:

- `--no-flood` — disable the anchor; the mask alone decides.
- `--bg-color RRGGBB` — force the backdrop color, skip auto-detection
  (product shots on white: `--bg-color FFFFFF`).
- `--bg-tolerance F` (default 60) / `--bg-uniformity F` (default 0.65) —
  tune how strictly border pixels must match.

`--no-flood` combined with `--bg-color` is a contradiction and exits 1.
`--no-bg` overrides every background flag.

## Gotchas

- PowerShell corrupts binary stdout redirection (`>` re-encodes bytes). For
  `repix in.png - > out.png` use cmd.exe, or prefer file output (`-o out/` or
  an exact output path).
- Exact-output form overwrites without asking; auto-named batch files never
  overwrite unless `--overwrite`.
- `--bg-color` removes the border-connected region of that color plus
  neural-masked pixels of that color; it is not a general recolor tool.
- The pixel editor (draw/erase/fill/select/undo) is interactive GUI-only and
  has no CLI equivalent.
