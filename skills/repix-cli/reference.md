# Repix CLI Reference

```
repix [FLAGS] <INPUT...> [OUTPUT]
```

Run without arguments to launch the GUI. `repix --help` prints the same
summary; `repix --version` prints the version.

## Input resolution

- Literal file path — used as-is; a missing file becomes a per-item error
  (exit code 2), not a usage error.
- Argument contains `*` or `?` — treated as a glob pattern; both `/` and `\`
  separators work. Zero matches becomes a per-item error.
- Existing directory — every image inside (extensions: png, jpg, jpeg, bmp,
  webp, gif, tif, tiff), sorted by path; `-r/--recursive` descends into
  subdirectories.
- `-` — read an encoded image (any supported format) from stdin; must be the
  only input.
- Duplicates are deduplicated by canonical path — the same file is never
  processed twice in one run.

## Output selection

| Form | Condition | Behavior |
|------|-----------|----------|
| Two positionals, no `-o` | legacy single-file form | second positional is the output path; overwritten silently |
| `-o, --out-dir DIR` | any number of inputs | auto-named `<stem>_<WxH>.png` per input |
| Output `-` | exactly one input | PNG bytes to stdout; all text (human or JSON) to stderr |

Auto-naming: `--suffix S` replaces the `_<WxH>` part (e.g. `--suffix _sprite`
→ `<stem>_sprite.png`; stem for stdin is `stdin`). If the target file exists,
`_1`, `_2`, ... is appended unless `--overwrite`. The `-o` directory is
created if missing (not created in `--dry-run`).

## Complete flag table

| Flag | Values | Default | Meaning |
|------|--------|---------|---------|
| `--size N` | 1-1024 | 64 | Output resolution N×N px (fit, not stretch) |
| `--colors N` | 2-256 | off | Limit palette to N colors; enables limiting |
| `--dither` | — | off | Floyd-Steinberg dithering (with `--colors`) |
| `--no-bg` | — | off | Skip background removal; overrides `--threshold` and all `--bg-*` |
| `--threshold F` | 0.0-1.0 | 0.5 | Neural mask confidence threshold |
| `--no-flood` | — | off | Disable uniform-backdrop anchor; conflicts with `--bg-color` |
| `--bg-color RRGGBB` | hex | auto | Force backdrop color, skip border auto-detection |
| `--bg-tolerance F` | 0-442 | 60 | Max RGB distance of a background-colored pixel |
| `--bg-uniformity F` | 0.0-1.0 | 0.65 | Border fraction that must match the dominant color |
| `-o, --out-dir DIR` | path | — | Batch output directory |
| `--suffix S` | string | `_<WxH>` | Auto-name suffix |
| `--overwrite` | — | off | Overwrite auto-named files |
| `-r, --recursive` | — | off | Recurse into directory inputs |
| `--json` | — | off | JSON report instead of human output |
| `--verbose` | — | off | Per-file details + batch summary line |
| `--quiet` | — | off | Suppress success output; errors still print |
| `--print-palette` | — | off | Applied palette as `#RRGGBB` list (with `--colors`) |
| `--dry-run` | — | off | Resolve inputs/outputs, process nothing |
| `-h, --help` | — | — | Full usage |
| `-V, --version` | — | — | Version |

## Exit codes

| Code | Meaning |
|------|---------|
| 0 | All inputs processed successfully |
| 1 | Usage error (unknown flag, bad value, conflicting flags, no input) — nothing was processed |
| 2 | One or more inputs failed (unreadable file, decode/processing/IO error) or ONNX runtime failed to start |

## JSON report schema

`--json` prints one object to stdout (to stderr when the PNG goes to stdout):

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
      "colors_used": 12,
      "palette": ["#C82828"],
      "duration_ms": 88
    }
  ]
}
```

Top level: `ok` = no failures, `total`/`failed` counts, `results` one entry
per resolved input (plus one per pattern/path that resolved to nothing).

Per item:

| Field | Present | Meaning |
|-------|---------|---------|
| `input` | always | Path, glob pattern, or `<stdin>` |
| `output` | always | Resolved output path, or `<stdout>` |
| `ok` | always | Item processed without error |
| `error` | on failure | Human-readable failure reason |
| `size` | on success | Output resolution (N×N) |
| `background` | on success | `hybrid` / `neural` / `none` |
| `colors_used` | on success | Distinct opaque colors in the result |
| `palette` | with `--print-palette` + `--colors` | Applied palette as `#RRGGBB` |
| `duration_ms` | on success | Processing time for this item |

In `--dry-run` mode items contain only `input`, `output`, `ok`, and the
top-level `dry_run` is `true`.

## Batch behavior notes

- The ONNX model loads once per invocation, not per image.
- Processing continues after per-item failures; the report carries the
  details and the exit code is 2.
- Per-file `duration_ms` excludes model load; the first processed image pays
  it once.
