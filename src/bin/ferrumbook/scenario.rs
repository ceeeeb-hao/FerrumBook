use ferrumbook_core::{Command, Side};

pub const DEMO: &str = include_str!("../../../docs/priority.csv");
const HEADER: &str = "seq,command_id,operation,order_id,side,price,quantity,remaining";

#[derive(Debug, Clone, Copy)]
pub struct Input {
    pub seq: u64,
    pub id: u64,
    pub command: Command,
}

impl Input {
    pub fn order(self) -> u64 {
        match self.command {
            Command::New { order_id, .. }
            | Command::Ioc { order_id, .. }
            | Command::Cancel { order_id }
            | Command::AmendRemaining { order_id, .. } => order_id,
        }
    }

    pub fn action(self) -> String {
        match self.command {
            Command::Ioc { .. } => unreachable!("priority-csv-v1 excludes IOC"),
            Command::New {
                order_id,
                side,
                price,
                quantity,
            } => format!("{side:?} #{order_id} {quantity} @ {price}"),
            Command::Cancel { order_id } => format!("Cancel #{order_id}"),
            Command::AmendRemaining {
                order_id,
                remaining,
            } => format!("Amend #{order_id} to {remaining} remaining"),
        }
    }
}

// A deliberately narrow numeric CSV dialect. Parse the entire scenario
// before running either policy. Negative lots are valid rejection cases.
fn row(line: &str) -> Option<Input> {
    let fields: Vec<_> = line.split(',').collect();
    let [seq, id, op, order, side, price, qty, leaves] = fields[..] else {
        return None;
    };
    let order_id = order.parse().ok()?;
    let command = match (op, side, price, qty, leaves) {
        ("new", "buy" | "sell", price, qty, "") => Command::New {
            order_id,
            side: if side == "buy" { Side::Buy } else { Side::Sell },
            price: price.parse().ok()?,
            quantity: qty.parse().ok()?,
        },
        ("amend_remaining", "", "", "", lots) => Command::AmendRemaining {
            order_id,
            remaining: lots.parse().ok()?,
        },
        ("cancel", "", "", "", "") => Command::Cancel { order_id },
        _ => return None,
    };
    Some(Input {
        seq: seq.parse().ok()?,
        id: id.parse().ok()?,
        command,
    })
}

pub fn parse(csv: &str) -> Result<Vec<Input>, String> {
    let mut lines = csv.trim_start_matches('\u{feff}').lines();
    if lines.next() != Some(HEADER) {
        return Err(format!(
            "insufficient evidence: expected order-level CSV header {HEADER}"
        ));
    }
    let mut inputs = Vec::new();
    for (i, line) in lines.enumerate() {
        if i >= 512 {
            return Err("review supports at most 512 inputs".into());
        }
        let input =
            row(line).ok_or_else(|| format!("line {}: invalid command or fields", i + 2))?;
        if input.seq != i as u64 + 1 {
            return Err(format!("line {}: expected sequence {}", i + 2, i + 1));
        }
        inputs.push(input);
    }
    if inputs.is_empty() {
        return Err("scenario contains no commands".into());
    }
    Ok(inputs)
}
