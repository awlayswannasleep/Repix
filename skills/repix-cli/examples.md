# Repix CLI Recipes

All commands assume `repix` on PATH (substitute `target/release/repix.exe`
when running from a source build).

## AI-generated "pixel art" cleanup (the most common use)

Generators (Midjourney, DALL-E, Stable Diffusion) are bad at pixel-perfect
output: a "1024×1024 pixel art sprite" is really a blurry painting with
anti-aliased pseudo-pixels, color noise, and no true palette. Repix turns it
into a real sprite — resamples onto a true pixel grid and clamps the palette:

```bash
repix ai_sprite.png sprite.png --size 64 --colors 16
```

Batch a whole generation folder and keep the evidence in a report:

```bash
repix "ai_gen/*.png" -o sprites/ --size 64 --colors 16 --json --print-palette > sprites/report.json
```

Picking the knobs:

- `--size` is the TRUE sprite resolution you want (16/32/64/128). The AI
  image's own "pixel blocks" are irregular and not aligned to any grid, so
  don't try to match them — pick the target resolution. 64 is the sweet spot
  for 512-2048 px sources.
- `--colors` does the actual idealization. AI output holds thousands of
  near-duplicate colors — check `colors_used` in `--json`: often 3000+ even
  after downscale. 8-32 colors reads as intentional pixel art; the median-cut
  palette keeps the dominant hues.
- Dither stays OFF for crisp flats — it reintroduces checkerboard noise.
  Enable it only for gradient-heavy scenes (skies, glows).
- Character on a flat backdrop: background removal is ON by default, just let
  it work; force the color with `--bg-color FFFFFF` when it is near-white.
  Scene should keep its painted background: pass `--no-bg`.

Proof of cleanup in one number — `colors_used` before and after:

```
before: colors_used=3296    # repix in.png out.png --size 64 --no-bg --json
after:  colors_used=16      # same + --colors 16, palette of exactly 16
```

## Sprites from a photo folder

Recursive batch, 64×64, background removal, JSON log for the pipeline:

```bash
repix photos/ -r -o sprites/ --size 64 --json > sprites/report.json
```

Inspect failures without re-running everything:

```powershell
$r = Get-Content sprites/report.json | ConvertFrom-Json
$r.results | Where-Object { -not $_.ok } | Select-Object input, error
```

## Retro console palette (Game Boy style, 4 colors)

```bash
repix art.png art_gb.png --size 160 --colors 4 --dither --no-bg
```

## Product shot on white → transparent icon

Force the white backdrop so the anchor never misfires, then clamp colors:

```bash
repix product.png -o icons/ --size 128 --bg-color FFFFFF --bg-tolerance 40 --colors 32
```

`background` in the JSON comes back `hybrid`; if the object is very dark the
anchor protects it from the neural mask.

## Tune the threshold once, batch with the winner

Probe a few thresholds on a representative image, then apply the best:

```powershell
0.3, 0.5, 0.7 | ForEach-Object {
  $r = repix sample.png "probe/t_$_.png" --threshold $_ --json | ConvertFrom-Json
  [pscustomobject]@{ t = $_; bg = $r.results[0].background; colors = $r.results[0].colors_used }
} | Format-Table

repix photos/ -o sprites/ --threshold 0.5 --json
```

## Verify a palette contract in CI

Fail the build if the sprite uses more colors than allowed:

```python
import json, subprocess, sys

proc = subprocess.run(
    ["repix", "icon.png", "icon_64.png", "--size", "64", "--colors", "16", "--json"],
    capture_output=True, text=True,
)
report = json.loads(proc.stdout)
item = report["results"][0]
assert proc.returncode == 0, item.get("error")
assert item["colors_used"] <= 16, f"palette blown: {item['colors_used']}"
print("palette ok:", item["palette"] if "palette" in item else item["colors_used"])
```

## Piping (cmd.exe, not PowerShell)

PowerShell re-encodes redirected binary data; run binary pipes through cmd:

```bash
cmd /c "type photo.png | repix - - --size 128 > sprite.png"
```

stdin accepts any supported image format; stdout is always PNG.

## Preview what a batch would touch

```bash
repix "assets/**/*.png" -o out/ --size 32 --dry-run
```

Nothing is processed or created — use it to validate glob coverage before
the real run.

## Exact-name one-off conversions

```bash
repix logo.png logo_64.png --size 64 --colors 16 --dither
```

The exact output path is overwritten silently — do not point it at a source
file you still need.
