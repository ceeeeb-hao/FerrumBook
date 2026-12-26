use crate::review::{Probe, Review, View};
use ferrumbook_core::{AmendPolicy, Command, Trade};
use std::fmt::Write;

fn seq(n: Option<u64>) -> String {
    n.map_or_else(|| "none".into(), |v| v.to_string())
}

fn queue(view: &View) -> String {
    let rows: Vec<_> = view
        .queue
        .iter()
        .map(|s| {
            format!(
                "{:?} {} #{}({})@{}",
                s.side, s.price, s.id, s.lots, s.priority
            )
        })
        .collect();
    if rows.is_empty() {
        "empty".into()
    } else {
        rows.join(" > ")
    }
}

fn trades(fills: &[Trade]) -> String {
    fills
        .iter()
        .map(|t| format!("maker #{} x {} at {}", t.maker, t.quantity, t.price))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn text(r: &Review, p: &Probe, order: Option<u64>) -> String {
    let mut out = format!(
        "FerrumBook / {}    A ReduceKeeps    B ChangeRequeues    rules v{}\n\n",
        r.verdict,
        AmendPolicy::VERSION
    );
    writeln!(
        out,
        "First state {}    First queue {}    First fill difference {}\n",
        seq(r.state),
        seq(r.queue),
        seq(r.trade)
    )
    .unwrap();
    if let Some(id) = order {
        writeln!(
            out,
            "Order #{id}   (summary and probe cover the whole scenario)"
        )
        .unwrap()
    }
    for f in &r.frames {
        if order.is_some_and(|id| !f.touches(id)) {
            continue;
        }
        writeln!(
            out,
            "{:>3}  c{}  {}",
            f.input.seq,
            f.input.id,
            f.input.action()
        )
        .unwrap();
        for (i, (label, v)) in [("A", &f.a), ("B", &f.b)].into_iter().enumerate() {
            let receipt = &v.receipt;
            let effect = if receipt.replayed {
                format!(
                    "retry of {} / {:?}, no new effects",
                    receipt.result.seq, receipt.result.outcome
                )
            } else if let Some(a) = &receipt.result.amendment {
                format!(
                    "{:?} {} -> {} lots, priority {} -> {}",
                    a.decision,
                    a.previous_remaining,
                    a.remaining,
                    a.previous_priority.seq,
                    a.priority.seq
                )
            } else if !receipt.new_trades().is_empty() {
                trades(receipt.new_trades())
            } else if receipt.newly_cancelled() > 0 {
                format!("cancelled {}", receipt.newly_cancelled())
            } else {
                format!("{:?}", receipt.result.outcome)
            };
            writeln!(out, "     {label}  {effect}").unwrap();
            if let Some(j) = (f.input.seq as usize).checked_sub(2) {
                let prev = &r.frames[j];
                writeln!(out, "        before  {}", queue([&prev.a, &prev.b][i])).unwrap();
            }
            writeln!(out, "        after   {}", queue(v)).unwrap();
        }
    }
    writeln!(
        out,
        "\nSynthetic buy after {}   cap {}   {}",
        p.after, p.cap, p.verdict
    )
    .unwrap();
    if let (Some(price), Some(qty)) = (p.price, p.quantity) {
        writeln!(
            out,
            "Tested {qty} at {price} on separate copies\nA  {}\nB  {}",
            trades(&p.fills[0]),
            trades(&p.fills[1])
        )
        .unwrap();
    }
    out
}

// Only typed integers, closed enum names and compile-time labels enter the
// JSON/HTML, never untrusted CSV strings or paths. Quote 64-bit values for JS.
fn number<T: std::fmt::Display>(value: Option<T>) -> String {
    value.map_or_else(|| "null".into(), |v| format!(r#""{v}""#))
}

fn list<T>(items: &[T], item: impl Fn(&T) -> String) -> String {
    format!("[{}]", items.iter().map(item).collect::<Vec<_>>().join(","))
}

fn fill(t: &Trade) -> String {
    format!(
        r#"{{"maker":"{}","taker":"{}","price":"{}","lots":"{}"}}"#,
        t.maker, t.taker, t.price, t.quantity
    )
}

fn view(v: &View) -> String {
    let r = &v.receipt;
    let slots = list(&v.queue, |s| {
        format!(
            r#"{{"id":"{}","side":"{:?}","price":"{}","lots":"{}","priority":{},"command":"{}"}}"#,
            s.id, s.side, s.price, s.lots, s.priority, s.command_id
        )
    });
    let amend=r.result.amendment.as_ref().map_or_else(||"null".into(),|a|format!(
        r#"{{"decision":"{:?}","before":"{}","after":"{}","oldPriority":{},"priority":{}}}"#,
        a.decision,a.previous_remaining,a.remaining,a.previous_priority.seq,a.priority.seq));
    format!(
        r#"{{"outcome":"{:?}","source":{},"retry":{},"amendment":{},"newAmendment":{},"newCancelled":"{}","newTrades":{},"queue":{}}}"#,
        r.result.outcome,
        r.result.seq,
        r.replayed,
        amend,
        r.new_amendment().is_some(),
        r.newly_cancelled(),
        list(r.new_trades(), fill),
        slots
    )
}

pub fn json(r: &Review, p: &Probe, order: Option<u64>) -> String {
    // Sequences are bounded by the scenario size. Keep them numeric in
    // both the summary and timeline so the viewer can match them directly.
    let position = |seq: Option<u64>| seq.map_or_else(|| "null".into(), |n| n.to_string());
    let frames = list(&r.frames, |f| {
        let fields = match f.input.command {
            Command::Ioc { .. } => unreachable!("priority-csv-v1 excludes IOC"),
            Command::New {
                side,
                price,
                quantity,
                ..
            } => format!(
                r#""operation":"new","side":"{}","price":"{price}","quantity":"{quantity}""#,
                if side == ferrumbook_core::Side::Buy {
                    "buy"
                } else {
                    "sell"
                }
            ),
            Command::AmendRemaining { remaining, .. } => {
                format!(r#""operation":"amend_remaining","remaining":"{remaining}""#)
            }
            Command::Cancel { .. } => r#""operation":"cancel""#.to_string(),
        };
        format!(
            r#"{{"seq":{},"command":"{}","order":"{}",{fields},"action":"{}","affected":[{}],"a":{},"b":{}}}"#,
            f.input.seq,
            f.input.id,
            f.input.order(),
            f.input.action(),
            f.affected
                .iter()
                .map(|id| format!(r#""{id}""#))
                .collect::<Vec<_>>()
                .join(","),
            view(&f.a),
            view(&f.b)
        )
    });
    format!(
        r#"{{"schema":1,"engine":"{}","rules":{},"policies":["ReduceKeeps","ChangeRequeues"],"initial":"empty","time_us":"0","input":"priority-csv-v1","scope":"order-level","focus":{},"verdict":"{}","firstState":{},"firstQueue":{},"firstTrade":{},"frames":{},"probe":{{"after":{},"cap":"{}","verdict":"{}","side":"Buy","id":"{}","price":{},"lots":{},"a":{},"b":{}}}}}
"#,
        env!("CARGO_PKG_VERSION"),
        AmendPolicy::VERSION,
        number(order),
        r.verdict,
        position(r.state),
        position(r.queue),
        position(r.trade),
        frames,
        p.after,
        p.cap,
        p.verdict,
        p.synthetic_id,
        number(p.price),
        number(p.quantity),
        list(&p.fills[0], fill),
        list(&p.fills[1], fill)
    )
}
