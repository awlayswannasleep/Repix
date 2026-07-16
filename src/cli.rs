// SPDX-License-Identifier: GPL-3.0-or-later
use crate::processor::{process_single, ProcSettings};

/// Headless mode: `repix <input> <output> [--size N] [--colors N] [--dither]
/// [--no-bg] [--threshold F]`. Returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    let mut input: Option<&str> = None;
    let mut output: Option<&str> = None;
    let mut settings = ProcSettings {
        target_size: 64,
        remove_bg: true,
        threshold: 0.5,
        limit_colors: false,
        color_count: 16,
        dither: false,
    };

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        let next = |i: &mut usize| -> Option<String> {
            *i += 1;
            args.get(*i).cloned()
        };
        match arg {
            "--size" => match next(&mut i).and_then(|v| v.parse().ok()) {
                Some(v @ 1..=1024) => settings.target_size = v,
                _ => return usage("invalid --size"),
            },
            "--colors" => match next(&mut i).and_then(|v| v.parse().ok()) {
                Some(v @ 2..=256) => {
                    settings.limit_colors = true;
                    settings.color_count = v;
                }
                _ => return usage("invalid --colors"),
            },
            "--threshold" => match next(&mut i).and_then(|v| v.parse::<f32>().ok()) {
                Some(v) if (0.0..=1.0).contains(&v) => settings.threshold = v,
                _ => return usage("invalid --threshold"),
            },
            "--dither" => settings.dither = true,
            "--no-bg" => settings.remove_bg = false,
            _ if input.is_none() => input = Some(arg),
            _ if output.is_none() => output = Some(arg),
            _ => return usage(&format!("unexpected argument: {arg}")),
        }
        i += 1;
    }

    let (Some(input), Some(output)) = (input, output) else {
        return usage("input and output paths are required");
    };

    let img = match image::open(input) {
        Ok(img) => img.to_rgba8(),
        Err(e) => {
            eprintln!("error: cannot open {input}: {e}");
            return 2;
        }
    };

    match process_single(&img, settings) {
        Ok(result) => match result.save(output) {
            Ok(()) => {
                println!("ok: {output}");
                0
            }
            Err(e) => {
                eprintln!("error: cannot save {output}: {e}");
                2
            }
        },
        Err(e) => {
            eprintln!("error: {e}");
            2
        }
    }
}

fn usage(msg: &str) -> i32 {
    eprintln!(
        "error: {msg}\n\
         usage: repix <input> <output> [--size N] [--colors N] [--dither] [--no-bg] [--threshold F]"
    );
    1
}
