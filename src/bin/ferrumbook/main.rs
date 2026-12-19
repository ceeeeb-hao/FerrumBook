//! Offline, bounded policy review. No report code runs in the library.
#![forbid(unsafe_code)]
#[cfg(test)]
mod checks;
mod output;
mod review;
mod scenario;

use review::{replay, Probe, Review, POLICIES};
use std::{
    env, fs,
    io::{self, Write},
    process::ExitCode,
};

const HELP: &str = "FerrumBook   Offline queue review

  ferrumbook [INPUT.csv] [--order ID] [--after SEQ] [--max-lots N]
             [--format text|json|html] [--out FILE]
  ferrumbook [INPUT.csv] --no-trace

Defaults: embedded six-input example, first queue split (otherwise last
input), 100 lots, text on stdout. --order focuses the timeline. --out
creates a new file. --no-trace runs both policies without a report.";

#[derive(Default)]
struct Options {
    input: Option<String>,
    order: Option<u64>,
    after: Option<u64>,
    cap: Option<i64>,
    format: Option<String>,
    out: Option<String>,
    plain: bool,
}

fn parse() -> Result<Options, String> {
    let mut opts = Options::default();
    let mut args = env::args().skip(1);
    while let Some(flag) = args.next() {
        let mut value = || {
            args.next()
                .ok_or_else(|| format!("missing value for {flag}"))
        };
        let err = || format!("invalid number for {flag}");
        match flag.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                std::process::exit(0)
            }
            "--order" => opts.order = Some(value()?.parse().map_err(|_| err())?),
            "--after" => opts.after = Some(value()?.parse().map_err(|_| err())?),
            "--max-lots" => opts.cap = Some(value()?.parse().map_err(|_| err())?),
            "--format" => opts.format = Some(value()?),
            "--out" => opts.out = Some(value()?),
            "--no-trace" => opts.plain = true,
            _ if !flag.starts_with('-') && opts.input.is_none() => opts.input = Some(flag),
            _ => return Err(format!("unexpected argument {flag}. Try --help.")),
        }
    }
    if opts.plain
        && (opts.order.is_some()
            || opts.after.is_some()
            || opts.cap.is_some()
            || opts.format.is_some())
    {
        return Err("--no-trace cannot be combined with review options".into());
    }
    Ok(opts)
}

fn run() -> Result<(), String> {
    let opts = parse()?;
    let csv = match &opts.input {
        Some(path) => fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?,
        None => scenario::DEMO.to_owned(),
    };
    let inputs = scenario::parse(&csv)?;
    let result = if opts.plain {
        POLICIES
            .map(|p| {
                let session = replay(&inputs, p, |_, _| {});
                format!("{p:?}  processed {} inputs\n", session.watermark())
            })
            .concat()
    } else {
        let report = Review::run(&inputs);
        if let Some(id) = opts.order {
            if !report.frames.iter().any(|f| f.touches(id)) {
                return Err(format!("order {id} does not occur in this scenario"));
            }
        }
        let after = opts.after.or(report.queue).unwrap_or(inputs.len() as u64);
        let cap = opts.cap.unwrap_or(100);
        if after == 0 || after > inputs.len() as u64 {
            return Err("--after must name a recorded sequence".into());
        }
        if cap < 1 {
            return Err("--max-lots must be positive".into());
        }
        let probe = Probe::run(&inputs, after, cap);
        match opts.format.as_deref().unwrap_or("text") {
            "text" => output::text(&report, &probe, opts.order),
            "json" => output::json(&report, &probe, opts.order),
            "html" => include_str!("review.html")
                .replace("__REPORT__", &output::json(&report, &probe, opts.order)),
            _ => return Err("expected --format text, json or html".into()),
        }
    };
    if let Some(path) = opts.out {
        let mut file = fs::File::create_new(&path).map_err(|e| format!("{path}: {e}"))?;
        file.write_all(result.as_bytes())
            .map_err(|e| e.to_string())?;
    } else {
        io::stdout()
            .write_all(result.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ferrumbook: {e}");
            ExitCode::from(2)
        }
    }
}
