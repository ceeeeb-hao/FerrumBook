//! Standalone measurement client. See bench/README.md for the timing boundaries.
#![cfg_attr(not(meter), forbid(unsafe_code))]
mod cases;
#[cfg(meter)]
mod memory;
#[allow(dead_code)]
#[path = "../src/bin/ferrumbook/output.rs"]
mod output;
#[path = "../src/bin/ferrumbook/review.rs"]
mod review;
#[path = "../src/bin/ferrumbook/scenario.rs"]
mod scenario;

use cases::Case;
use ferrumbook_core::{AmendPolicy, Command, Outcome, Session, Side};
use std::{env, fs, hint::black_box, io::Write, time::Instant};

fn main() {
    let args: Vec<_> = env::args().collect();
    let count = args[2].parse().unwrap();
    let seed = args[3].parse().unwrap();
    match args[1].as_str() {
        "check" => cases::visit(count, seed, check),
        #[cfg(meter)]
        "memory" => cases::visit(count, seed, memory_case),
        "time" if !cfg!(meter) => {
            cases::visit(count, seed, measure);
            extras();
        }
        _ => panic!("expected check|memory|time, cycles and seed"),
    }
}

fn check(case: Case) {
    let mut session = case.session();
    let mut fills = 0;
    for &(id, cmd) in &case.inputs {
        let r = session
            .process(session.watermark() + 1, 0, id, cmd)
            .unwrap();
        assert_eq!(r.replayed, case.name == "retry");
        let rejected = case.name == "retry" || case.name == "reject";
        assert_eq!(
            r.result.outcome,
            if rejected {
                Outcome::UnknownOrder
            } else {
                Outcome::Accepted
            }
        );
        fills += r.new_trades().len();
    }
    assert_eq!(fills, case.inputs.len() / case.stride * case.fills);
    let depth = if case.name == "post" {
        case.inputs.len()
    } else {
        case.depth
    };
    assert_eq!(session.book().active_ids().len(), depth);
    // This includes input identities, historical fills, priority and the final FIFO.
    fs::write(format!("{}.fb", case.name), session.snapshot()).unwrap();
}

// Throughput never reads the clock inside this loop. The returned receipt
// is consumed and dropped here, as it would be by an in-process caller.
fn run(session: &mut Session, work: &[(u64, Command)]) {
    let base = session.watermark();
    for (i, &(id, cmd)) in work.iter().enumerate() {
        black_box(session.process(base + i as u64 + 1, 0, id, cmd).unwrap());
    }
}

#[cfg(meter)]
fn memory_case(case: Case) {
    let mut session = case.session();
    let (calls, bytes, live) = memory::counters();
    run(&mut session, &case.inputs);
    let (end, requested, retained) = memory::counters();
    println!(
        "{},{},{},{},{}",
        case.name,
        case.inputs.len(),
        end - calls,
        requested - bytes,
        retained as i128 - live as i128
    );
    black_box(session);
}

fn measure(case: Case) {
    let commands = case.inputs.len();
    let cycles = commands / case.stride;
    let mut warm = case.session();
    run(&mut warm, &case.inputs[..cycles.min(1024) * case.stride]);
    drop(warm);

    // A fresh session for each pass. Inclusive time adds preload and teardown
    // but still excludes generating commands, warm-up, and writing the results.
    let all = Instant::now();
    let mut session = case.session();
    let start = Instant::now();
    run(&mut session, &case.inputs);
    let elapsed = start.elapsed().as_nanos();
    drop(session);
    let inclusive = all.elapsed().as_nanos();

    let mut session = case.session();
    let mut samples = Vec::with_capacity(cycles);
    for cycle in case.inputs.chunks_exact(case.stride) {
        run(&mut session, &cycle[..case.target]);
        let (id, cmd) = cycle[case.target];
        let seq = session.watermark() + 1;
        let start = Instant::now();
        let r = session.process(seq, 0, id, cmd).unwrap();
        samples.push(start.elapsed().as_nanos() as u64);
        black_box(r);
        run(&mut session, &cycle[case.target + 1..]);
    }
    save(
        &case.name,
        &samples,
        commands,
        cycles * case.fills,
        elapsed,
        inclusive,
    );
}

fn save(name: &str, samples: &[u64], commands: usize, fills: usize, ns: u128, inclusive: u128) {
    let mut raw = Vec::with_capacity(samples.len() * 8);
    for sample in samples {
        raw.extend_from_slice(&sample.to_le_bytes());
    }
    fs::write(format!("{name}.ns"), raw).unwrap();
    println!(
        "{name},{},{commands},{fills},{ns},{inclusive}",
        samples.len()
    );
}

// These samples have independent units (one report or one checkpoint).
// Timings end when the result is ready, before its destructor runs.
fn sample<T>(name: &str, n: usize, mut f: impl FnMut() -> T) {
    let mut samples = Vec::with_capacity(n);
    for _ in 0..5 {
        black_box(f());
    }
    for _ in 0..n {
        let start = Instant::now();
        let result = black_box(f());
        samples.push(start.elapsed().as_nanos() as u64);
        drop(result);
    }
    save(name, &samples, 0, 0, 0, 0);
}

fn extras() {
    let inputs = scenario::parse(scenario::DEMO).unwrap();
    sample("clock", 10_000, || ());
    sample("review-off", 1_000, || {
        review::POLICIES.map(|p| review::replay(&inputs, p, |_, _| {}))
    });
    sample("review-decisions", 1_000, || {
        review::POLICIES.map(|p| {
            let mut decisions = Vec::with_capacity(inputs.len());
            let session = review::replay(&inputs, p, |_, r| decisions.push(r.clone()));
            (session, decisions)
        })
    });
    let report = review::Review::run(&inputs);
    let probe = review::Probe::run(&inputs, 4, 100);
    let html = |r: &review::Review, p: &review::Probe| {
        include_str!("../src/bin/ferrumbook/review.html")
            .replace("__REPORT__", &output::json(r, p, None))
    };
    sample("render-only", 1000, || html(&report, &probe));
    sample("review-html", 1000, || {
        html(
            &review::Review::run(&inputs),
            &review::Probe::run(&inputs, 4, 100),
        )
    });

    let mut s = Session::new();
    for seq in 1..=1000 {
        s.process(
            seq,
            0,
            seq,
            Command::New {
                order_id: seq,
                side: Side::Buy,
                price: 100,
                quantity: 1,
            },
        )
        .unwrap();
    }
    let bytes = s.snapshot();
    sample("snapshot-copy", 100, || bytes.clone());
    sample("snapshot-export", 100, || s.snapshot());
    sample("snapshot-restore", 100, || {
        Session::from_snapshot(&bytes, 0, AmendPolicy::ReduceKeeps).unwrap()
    });
    let path = "scratch.fb";
    let mut file = fs::File::create_new(path).unwrap();
    use std::io::Seek;
    sample("snapshot-write-sync", 100, || {
        file.rewind().unwrap();
        file.write_all(&bytes).unwrap();
        file.sync_data().unwrap();
    });
    drop(file);
    sample("snapshot-read-cached", 100, || fs::read(path).unwrap());
    fs::remove_file(path).unwrap();
}
