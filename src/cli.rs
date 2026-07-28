// SPDX-License-Identifier: GPL-3.0-or-later
//! Headless mode: single images, batch runs (files, glob patterns,
//! directories, stdin), stdout piping, and machine-readable JSON reports.
//! Everything here is documented in `repix.exe --help`.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use image::RgbaImage;

use crate::processor::{self, ProcSettings, DEFAULT_BG_TOLERANCE, DEFAULT_BG_UNIFORMITY};

const IMAGE_EXTS: [&str; 8] = ["png", "jpg", "jpeg", "bmp", "webp", "gif", "tif", "tiff"];

const HELP: &str = r#"Lightweight pixel-art converter: downscale, CPU background removal,
color limiting. Run without arguments to launch the GUI.

USAGE:
    repix.exe [FLAGS] <INPUT...> [OUTPUT]

INPUT:
    <INPUT...>          Images: files, glob patterns ("shots/*.png"), or
                        directories (image files inside). With exactly two
                        positional arguments and no --out-dir, the second one
                        is OUTPUT (legacy single-file form).
    -                   Read the image from stdin (must be the only input).

OUTPUT:
    [OUTPUT]            Output PNG file (single input only; overwritten).
                        "-" writes the PNG to stdout.
    -o, --out-dir DIR   Batch mode: auto-name files into DIR
                        ("<name>_<WxH>.png" by default).
    --suffix S          Auto-name suffix instead of "_<WxH>" (e.g. "_sprite").
    --overwrite         Overwrite existing auto-named files.
                        Default: append _1, _2, ... — nothing is overwritten.
    -r, --recursive     Recurse into directory inputs.

PROCESSING:
    --size N            Output resolution in px, 1-1024 (default 64).
    --colors N          Limit palette to N colors, 2-256 (enables limiting).
    --dither            Floyd-Steinberg dithering (with --colors).
    --no-bg             Skip background removal; overrides --threshold and
                        all --bg-* flags.
    --threshold F       Neural mask confidence, 0.0-1.0 (default 0.5).
    --no-flood          Disable the uniform-backdrop flood anchor; the neural
                        mask alone decides. Conflicts with --bg-color.
    --bg-color RRGGBB   Force the backdrop color (skips border auto-detection;
                        removal still flood-fills inward from the borders).
    --bg-tolerance F    Max RGB distance of a "background-colored" pixel,
                        0-442 (default 60).
    --bg-uniformity F   Fraction of border pixels that must match the dominant
                        color, 0.0-1.0 (default 0.65).

REPORTING:
    --json              JSON report (stdout; goes to stderr when the PNG is
                        written to stdout). Implies no human output.
    --verbose           Per-file details: background method, color counts,
                        timing, plus a batch summary line.
    --quiet             Suppress success output (errors are always shown).
    --print-palette     Include the applied palette as hex colors (with
                        --colors), in verbose lines and in JSON.
    --dry-run           Resolve inputs and outputs without processing.

    -h, --help          Show this help and exit.
    -V, --version       Show version and exit.

EXIT CODES:
    0  all inputs processed successfully
    1  usage error (nothing was processed)
    2  one or more inputs failed / IO failure

EXAMPLES:
    repix.exe logo.png logo_64.png --size 64 --colors 16 --dither
    repix.exe "assets/*.png" -o out/ --size 32 --no-bg
    repix.exe shots/ -r -o out/ --colors 8 --json
    repix.exe photo.png -o out/ --bg-color FFFFFF --bg-tolerance 40
    type photo.png | repix.exe - - --size 128 > sprite.png
"#;

/// Parsed command line.
struct Cli {
    inputs_raw: Vec<String>,
    output: Option<String>,
    out_dir: Option<PathBuf>,
    suffix: Option<String>,
    overwrite: bool,
    recursive: bool,
    settings: ProcSettings,
    json: bool,
    quiet: bool,
    verbose: bool,
    print_palette: bool,
    dry_run: bool,
}

/// A resolved input image.
struct Item {
    /// Display name: path, glob pattern, or "<stdin>".
    label: String,
    /// File path; None reads from stdin.
    path: Option<PathBuf>,
    /// Base name for auto-naming.
    stem: String,
}

/// Where processed images go.
enum Sink {
    /// Exact output path (legacy single-file form; overwritten).
    Exact(PathBuf),
    /// PNG bytes to stdout; all text output moves to stderr.
    Stdout,
    /// Auto-named files into this directory.
    Batch(PathBuf),
}

#[derive(serde::Serialize)]
struct JsonItem {
    input: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<String>,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    background: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    colors_used: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    palette: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<u64>,
}

impl JsonItem {
    fn err(input: String, error: String) -> Self {
        Self {
            input,
            output: None,
            ok: false,
            error: Some(error),
            size: None,
            background: None,
            colors_used: None,
            palette: None,
            duration_ms: None,
        }
    }
}

#[derive(serde::Serialize)]
struct JsonReport {
    tool: String,
    version: String,
    ok: bool,
    dry_run: bool,
    total: usize,
    failed: usize,
    results: Vec<JsonItem>,
}

/// Headless entry point. Returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("Repix {} — pixel-art downscaler with CPU background removal", env!("CARGO_PKG_VERSION"));
        print!("{HELP}");
        return 0;
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("repix {}", env!("CARGO_PKG_VERSION"));
        return 0;
    }

    match parse(args) {
        Ok(cli) => execute(&cli),
        Err(msg) => usage(&msg),
    }
}

fn parse(args: &[String]) -> Result<Cli, String> {
    let mut cli = Cli {
        inputs_raw: Vec::new(),
        output: None,
        out_dir: None,
        suffix: None,
        overwrite: false,
        recursive: false,
        settings: ProcSettings {
            target_size: 64,
            remove_bg: true,
            threshold: 0.5,
            limit_colors: false,
            color_count: 16,
            dither: false,
            flood: true,
            bg_color: None,
            bg_tolerance: DEFAULT_BG_TOLERANCE,
            bg_uniformity: DEFAULT_BG_UNIFORMITY,
        },
        json: false,
        quiet: false,
        verbose: false,
        print_palette: false,
        dry_run: false,
    };

    let mut positionals: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        let next = |i: &mut usize| -> Result<String, String> {
            *i += 1;
            args.get(*i)
                .cloned()
                .ok_or_else(|| format!("{arg} requires a value"))
        };
        match arg {
            "--size" => {
                let v = next(&mut i)?;
                cli.settings.target_size = parse_u32(&v, 1, 1024, "--size")?;
            }
            "--colors" => {
                let v = next(&mut i)?;
                cli.settings.color_count = parse_u32(&v, 2, 256, "--colors")?;
                cli.settings.limit_colors = true;
            }
            "--threshold" => {
                let v = next(&mut i)?;
                cli.settings.threshold = parse_f32(&v, 0.0, 1.0, "--threshold")?;
            }
            "--bg-tolerance" => {
                let v = next(&mut i)?;
                cli.settings.bg_tolerance = parse_f32(&v, 0.0, 442.0, "--bg-tolerance")?;
            }
            "--bg-uniformity" => {
                let v = next(&mut i)?;
                cli.settings.bg_uniformity = parse_f32(&v, 0.0, 1.0, "--bg-uniformity")?;
            }
            "--bg-color" => {
                let v = next(&mut i)?;
                cli.settings.bg_color = Some(parse_hex_color(&v)?);
            }
            "-o" | "--out-dir" => {
                let v = next(&mut i)?;
                cli.out_dir = Some(PathBuf::from(v));
            }
            "--suffix" => {
                let v = next(&mut i)?;
                cli.suffix = Some(v);
            }
            "--dither" => cli.settings.dither = true,
            "--no-bg" => cli.settings.remove_bg = false,
            "--no-flood" => cli.settings.flood = false,
            "--overwrite" => cli.overwrite = true,
            "-r" | "--recursive" => cli.recursive = true,
            "--json" => cli.json = true,
            "--quiet" => cli.quiet = true,
            "--verbose" => cli.verbose = true,
            "--print-palette" => cli.print_palette = true,
            "--dry-run" => cli.dry_run = true,
            _ if arg.starts_with('-') && arg.len() > 1 && arg != "-" => {
                return Err(format!("unknown flag: {arg}"));
            }
            _ => positionals.push(arg.to_string()),
        }
        i += 1;
    }

    // Split positionals into inputs and the optional legacy output.
    if cli.out_dir.is_some() {
        cli.inputs_raw = positionals;
    } else {
        match positionals.len() {
            2 => {
                cli.output = Some(positionals.pop().unwrap());
                cli.inputs_raw = positionals;
            }
            1 => return Err("output path required (or use --out-dir)".into()),
            0 => return Err("no input given".into()),
            _ => return Err("batch mode requires --out-dir".into()),
        }
    }
    if cli.inputs_raw.is_empty() {
        return Err("no input given".into());
    }
    if !cli.settings.flood && cli.settings.bg_color.is_some() {
        return Err("--no-flood conflicts with --bg-color".into());
    }
    Ok(cli)
}

fn parse_u32(v: &str, lo: u32, hi: u32, flag: &str) -> Result<u32, String> {
    match v.parse::<u32>() {
        Ok(n) if (lo..=hi).contains(&n) => Ok(n),
        _ => Err(format!("invalid {flag} value '{v}' (expected {lo}-{hi})")),
    }
}

fn parse_f32(v: &str, lo: f32, hi: f32, flag: &str) -> Result<f32, String> {
    match v.parse::<f32>() {
        Ok(n) if (lo..=hi).contains(&n) => Ok(n),
        _ => Err(format!("invalid {flag} value '{v}' (expected {lo}-{hi})")),
    }
}

fn parse_hex_color(v: &str) -> Result<[u8; 3], String> {
    let s = v.strip_prefix('#').unwrap_or(v);
    let bad = || format!("invalid --bg-color '{v}' (expected RRGGBB, e.g. FFFFFF)");
    if s.len() != 6 {
        return Err(bad());
    }
    let ch = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| bad());
    Ok([ch(0)?, ch(2)?, ch(4)?])
}

fn usage(msg: &str) -> i32 {
    eprintln!("error: {msg}");
    eprintln!("run repix.exe --help for usage");
    1
}

fn push_file(items: &mut Vec<Item>, seen: &mut HashSet<PathBuf>, p: PathBuf) {
    let key = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
    if !seen.insert(key) {
        return;
    }
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "image".into());
    items.push(Item {
        label: p.display().to_string(),
        path: Some(p),
        stem,
    });
}

fn scan_dir(dir: &Path, recursive: bool, items: &mut Vec<Item>, seen: &mut HashSet<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for e in entries {
        if e.is_dir() {
            if recursive {
                scan_dir(&e, recursive, items, seen);
            }
        } else if e
            .extension()
            .map(|x| IMAGE_EXTS.contains(&x.to_string_lossy().to_lowercase().as_str()))
            .unwrap_or(false)
        {
            push_file(items, seen, e);
        }
    }
}

/// Expands raw inputs into concrete items. Patterns and directories that
/// resolve to nothing become per-item errors, not fatal usage errors.
fn resolve_inputs(cli: &Cli) -> (Vec<Item>, Vec<JsonItem>) {
    let mut items = Vec::new();
    let mut failed = Vec::new();
    let mut seen = HashSet::new();

    for raw in &cli.inputs_raw {
        if raw == "-" {
            items.push(Item {
                label: "<stdin>".into(),
                path: None,
                stem: "stdin".into(),
            });
            continue;
        }
        if raw.contains('*') || raw.contains('?') {
            // glob treats '\' as an escape; normalize Windows separators.
            let pattern = raw.replace('\\', "/");
            match glob::glob(&pattern) {
                Ok(paths) => {
                    let mut matched: Vec<PathBuf> = paths.flatten().filter(|p| p.is_file()).collect();
                    matched.sort();
                    if matched.is_empty() {
                        failed.push(JsonItem::err(raw.clone(), "no files match the pattern".into()));
                    }
                    for p in matched {
                        push_file(&mut items, &mut seen, p);
                    }
                }
                Err(e) => failed.push(JsonItem::err(raw.clone(), format!("invalid pattern: {e}"))),
            }
            continue;
        }
        let p = PathBuf::from(raw);
        if p.is_dir() {
            scan_dir(&p, cli.recursive, &mut items, &mut seen);
        } else if p.is_file() {
            push_file(&mut items, &mut seen, p);
        } else {
            failed.push(JsonItem::err(raw.clone(), "input not found".into()));
        }
    }
    (items, failed)
}

fn unique_path(dir: &Path, stem: &str, suffix: &str, overwrite: bool) -> PathBuf {
    let base = format!("{stem}{suffix}");
    let path = dir.join(format!("{base}.png"));
    if overwrite {
        return path;
    }
    let mut i = 1;
    let mut candidate = path;
    while candidate.exists() {
        candidate = dir.join(format!("{base}_{i}.png"));
        i += 1;
    }
    candidate
}

fn count_colors(img: &RgbaImage) -> usize {
    let mut set = HashSet::new();
    for p in img.pixels() {
        if p.0[3] != 0 {
            set.insert([p.0[0], p.0[1], p.0[2]]);
        }
    }
    set.len()
}

fn hex_color(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

fn load_item(item: &Item) -> Result<RgbaImage, String> {
    match &item.path {
        Some(p) => image::open(p)
            .map(|i| i.to_rgba8())
            .map_err(|e| format!("cannot open {}: {e}", p.display())),
        None => {
            let mut buf = Vec::new();
            std::io::stdin()
                .lock()
                .read_to_end(&mut buf)
                .map_err(|e| format!("cannot read stdin: {e}"))?;
            image::load_from_memory(&buf)
                .map(|i| i.to_rgba8())
                .map_err(|e| format!("cannot decode stdin image: {e}"))
        }
    }
}

fn write_png_stdout(img: &RgbaImage) -> Result<(), String> {
    let mut cur = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img.clone())
        .write_to(&mut cur, image::ImageFormat::Png)
        .map_err(|e| format!("cannot encode PNG: {e}"))?;
    std::io::stdout()
        .lock()
        .write_all(&cur.into_inner())
        .map_err(|e| format!("cannot write to stdout: {e}"))
}

/// Text channel: stdout normally, stderr when stdout carries the PNG.
fn emit(binary_stdout: bool, msg: &str) {
    if binary_stdout {
        eprintln!("{msg}");
    } else {
        println!("{msg}");
    }
}

fn execute(cli: &Cli) -> i32 {
    let (items, mut failed_items) = resolve_inputs(cli);
    if items.len() > 1 && items.iter().any(|i| i.path.is_none()) {
        return usage("stdin input ('-') cannot be combined with other inputs");
    }
    if items.is_empty() && failed_items.is_empty() {
        return usage("no input images resolved");
    }

    // The CLI form guarantees Exact/Stdout have at most one input; a missing
    // input file is a per-item failure (exit 2), not a usage error.
    let sink = match &cli.output {
        Some(out) if out == "-" => Sink::Stdout,
        Some(out) => Sink::Exact(PathBuf::from(out)),
        None => Sink::Batch(cli.out_dir.clone().expect("out-dir checked in parse")),
    };
    let binary_stdout = matches!(sink, Sink::Stdout);

    if let Sink::Batch(dir) = &sink {
        if !cli.dry_run && !dir.exists() {
            if let Err(e) = std::fs::create_dir_all(dir) {
                eprintln!("error: cannot create {}: {e}", dir.display());
                return 2;
            }
        }
    }

    // The model loads once for the whole batch, not per image.
    let mut session = if cli.settings.remove_bg && !cli.dry_run {
        match processor::build_session() {
            Ok(s) => Some(s),
            Err(e) => {
                eprintln!("error: ONNX init failed: {e}");
                return 2;
            }
        }
    } else {
        None
    };

    let suffix = cli
        .suffix
        .clone()
        .unwrap_or_else(|| format!("_{0}x{0}", cli.settings.target_size));

    let mut results: Vec<JsonItem> = Vec::new();
    for f in failed_items.drain(..) {
        if !cli.quiet && !cli.json {
            eprintln!("error: {}: {}", f.input, f.error.as_deref().unwrap_or("failed"));
        }
        results.push(f);
    }

    for item in &items {
        let out_path = match &sink {
            Sink::Exact(p) => p.clone(),
            Sink::Stdout => PathBuf::from("-"),
            Sink::Batch(dir) => unique_path(dir, &item.stem, &suffix, cli.overwrite),
        };
        let out_label = if matches!(sink, Sink::Stdout) {
            "<stdout>".to_string()
        } else {
            out_path.display().to_string()
        };

        if cli.dry_run {
            if !cli.quiet && !cli.json {
                emit(binary_stdout, &format!("dry: {} -> {}", item.label, out_label));
            }
            results.push(JsonItem {
                input: item.label.clone(),
                output: Some(out_label),
                ok: true,
                error: None,
                size: None,
                background: None,
                colors_used: None,
                palette: None,
                duration_ms: None,
            });
            continue;
        }

        let img = match load_item(item) {
            Ok(i) => i,
            Err(e) => {
                eprintln!("error: {}: {e}", item.label);
                results.push(JsonItem::err(item.label.clone(), e));
                continue;
            }
        };

        match processor::process_with_session(session.as_mut(), &img, cli.settings) {
            Ok(rep) => {
                let colors_used = count_colors(&rep.img);
                let palette: Option<Vec<String>> = if cli.print_palette {
                    rep.palette.as_ref().map(|p| p.iter().map(|c| hex_color(*c)).collect())
                } else {
                    None
                };
                let save_result = match &sink {
                    Sink::Stdout => write_png_stdout(&rep.img),
                    _ => rep
                        .img
                        .save(&out_path)
                        .map_err(|e| format!("cannot save {}: {e}", out_path.display())),
                };
                match save_result {
                    Ok(()) => {
                        if !cli.quiet && !cli.json {
                            if cli.verbose {
                                let pal = palette
                                    .as_ref()
                                    .map(|p| format!(", palette=[{}]", p.join(", ")))
                                    .unwrap_or_default();
                                emit(
                                    binary_stdout,
                                    &format!(
                                        "ok: {} -> {} ({}x{}, bg={}, colors={}{}, {}ms)",
                                        item.label,
                                        out_label,
                                        cli.settings.target_size,
                                        cli.settings.target_size,
                                        rep.bg.as_str(),
                                        colors_used,
                                        pal,
                                        rep.duration_ms
                                    ),
                                );
                            } else {
                                emit(binary_stdout, &format!("ok: {out_label}"));
                            }
                        }
                        results.push(JsonItem {
                            input: item.label.clone(),
                            output: Some(out_label),
                            ok: true,
                            error: None,
                            size: Some(cli.settings.target_size),
                            background: Some(rep.bg.as_str().to_string()),
                            colors_used: Some(colors_used),
                            palette,
                            duration_ms: Some(rep.duration_ms),
                        });
                    }
                    Err(e) => {
                        eprintln!("error: {}: {e}", item.label);
                        results.push(JsonItem::err(item.label.clone(), e));
                    }
                }
            }
            Err(e) => {
                eprintln!("error: {}: {e}", item.label);
                results.push(JsonItem::err(item.label.clone(), e));
            }
        }
    }

    let n_failed = results.iter().filter(|r| !r.ok).count();
    if cli.verbose && !cli.quiet && !cli.json && results.len() > 1 && !cli.dry_run {
        emit(
            binary_stdout,
            &format!("done: {} ok, {} failed", results.len() - n_failed, n_failed),
        );
    }
    if cli.json {
        let report = JsonReport {
            tool: "repix".into(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            ok: n_failed == 0,
            dry_run: cli.dry_run,
            total: results.len(),
            failed: n_failed,
            results,
        };
        match serde_json::to_string_pretty(&report) {
            Ok(text) => emit(binary_stdout, &text),
            Err(e) => {
                eprintln!("error: cannot serialize report: {e}");
                return 2;
            }
        }
    }
    if n_failed > 0 {
        2
    } else {
        0
    }
}
