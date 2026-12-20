//! Save and resume in separate processes. Only the suffix is delivered on resume.
mod support;

use ferrumbook_core::{AmendPolicy, Session, Side};
use std::{
    env,
    error::Error,
    fs::{self, OpenOptions},
    io::Write,
};

const SESSION: u64 = 7;
const POLICY: AmendPolicy = AmendPolicy::ChangeRequeues;

fn queue(s: &Session) -> String {
    s.book()
        .queue(Side::Sell, 100)
        .map(|o| {
            let stamp = s.status(o.id).unwrap().priority.unwrap();
            format!("{}({})@{}", o.id, o.remaining, stamp.seq)
        })
        .collect::<Vec<_>>()
        .join(" -> ")
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let usage = "usage: recovery <save|resume> <file>";
    let action = args.next().ok_or(usage)?;
    let path = args.next().ok_or(usage)?;
    if args.next().is_some() {
        return Err(usage.into());
    }
    if action == "save" {
        let mut session = Session::identified(SESSION, POLICY);
        for (seq, id, cmd) in support::inputs().take(4) {
            session.process(seq, seq * 10, id, cmd)?;
        }
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        file.write_all(&session.snapshot())?;
        println!("saved    #4  {}", queue(&session));
    } else if action == "resume" {
        let mut session = Session::from_snapshot(&fs::read(path)?, SESSION, POLICY)?;
        if session.watermark() != 4 {
            return Err("expected the example checkpoint at input 4".into());
        }
        println!("restored #4  {}", queue(&session));
        for (seq, id, cmd) in support::inputs().skip(4) {
            let r = session.process(seq, seq * 10, id, cmd)?;
            if seq == 5 {
                println!(
                    "retry    #5  original={} replayed={} new_amendment={}",
                    r.result.seq,
                    r.replayed,
                    r.new_amendment().is_some()
                );
            } else {
                let fill = r.new_trades().first().ok_or("expected a fill")?;
                println!(
                    "fill     #6  maker={} price={} lots={}",
                    fill.maker, fill.price, fill.quantity
                );
            }
        }
    } else {
        return Err(usage.into());
    }
    Ok(())
}
