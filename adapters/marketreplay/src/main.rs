#![forbid(unsafe_code)]

mod input;
#[cfg(test)]
mod tests;
mod view;

use ferrumbook_core::Session;
use serde_json::json;
use std::io::{self, BufRead, Read, Write};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const MAX_FRAME: usize = 8 * 1024 * 1024;

fn read_frame(input: &mut impl BufRead, line: &mut Vec<u8>) -> Result<bool> {
    line.clear();
    if input.take(MAX_FRAME as u64).read_until(b'\n', line)? == 0 {
        return Ok(false);
    }
    if !line.ends_with(b"\n") {
        return Err("truncated or oversized protocol frame".into());
    }
    Ok(true)
}

#[derive(serde::Serialize)]
struct Item {
    seq: String,
    view: serde_json::Value,
}

fn serve(mut input: impl BufRead, mut output: impl Write) -> Result<()> {
    let mut line = Vec::new();
    if !read_frame(&mut input, &mut line)? {
        return Err("expected hello".into());
    }
    let mode = input::handshake(&line)?;
    let mut session = Session::new();
    writeln!(
        output,
        "{}",
        json!({"type":"ready","protocol":"1","format":"1",
        "rules":"0.2.0","reset":true,"durable":false,"modes":["trades","full","aggregate"]})
    )?;
    output.flush()?;

    let mut frame = Vec::new();
    while read_frame(&mut input, &mut line)? {
        frame.clear();
        frame.extend_from_slice(br#"{"type":"applied","items":["#);
        for (i, d) in input::batch(&line)?.into_iter().enumerate() {
            let receipt = session.process(d.seq, d.time, d.id, d.command)?;
            // Freeze each view before the next mutation, but emit only a complete batch.
            let snapshot = view::project(mode, session.book(), &d, &receipt)?;
            if i != 0 {
                frame.push(b',')
            }
            serde_json::to_writer(
                &mut frame,
                &Item {
                    seq: d.seq.to_string(),
                    view: snapshot,
                },
            )?;
            if frame.len() + 3 > MAX_FRAME {
                return Err("response exceeds 8 MiB".into());
            }
        }
        frame.extend_from_slice(b"]}\n");
        output.write_all(&frame)?;
        output.flush()?;
    }
    Ok(())
}

fn main() {
    if let Err(error) = serve(io::stdin().lock(), io::stdout().lock()) {
        eprintln!("ferrumbook-marketreplay: {error}");
        std::process::exit(1)
    }
}
