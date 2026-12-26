//! Generate controlled order-events/1 inputs. No networking or business oracle.
use ferrumbook_core::{AmendPolicy, Command, CommandResult, OrderStatus, Receipt, Session, Side};
use std::{env, fs, io, path::Path};

const TARGET: i64 = 10;
const ORDER: u64 = 20;
const SESSION: u64 = 7;

#[derive(Clone, Copy)]
enum Delivery {
    Once,
    Duplicate,
    Lost,
    Reconnect,
}

struct Scenario {
    name: &'static str,
    makers: &'static [i64],
    recv: u64,
    start: u64,
    delivery: Delivery,
}

impl Scenario {
    // The clock affects only delivery. All makers rest at 100 before the IOC.
    fn match_once(&self) -> Result<(OrderStatus, Receipt), Box<dyn std::error::Error>> {
        let mut session = Session::identified(SESSION, AmendPolicy::ReduceKeeps);
        for (i, &quantity) in self.makers.iter().enumerate() {
            let seq = i as u64 + 1;
            session.process(
                seq,
                0,
                100 + seq,
                Command::New {
                    order_id: 90 - seq,
                    side: Side::Sell,
                    price: 100,
                    quantity,
                },
            )?;
        }
        let seq = session.watermark() + 1;
        let command = Command::Ioc {
            order_id: ORDER,
            side: Side::Buy,
            price: 100,
            quantity: TARGET,
        };
        let mut delivery = session.process(seq, 0, 200, command)?;
        if matches!(self.delivery, Delivery::Reconnect) {
            session =
                Session::from_snapshot(&session.snapshot(), SESSION, AmendPolicy::ReduceKeeps)?;
            // The transport can redeliver a historical result. The retried
            // command itself generates no new trades or cancellations.
            delivery = session.process(seq + 1, 1, 200, command)?;
        }
        Ok((*session.status(ORDER).ok_or("rejected IOC")?, delivery))
    }

    fn generate(&self, root: &Path) -> Result<(), Box<dyn std::error::Error>> {
        let (status, delivery) = self.match_once()?;
        // Use the original execution sequence, never the retry delivery sequence.
        let receipt = delivery.result.as_ref();
        let dir = root.join(self.name);
        fs::create_dir(&dir)?;
        // Only fixed profile names and integers enter the JSON. No user text
        // or filesystem paths are interpolated into protocol fields.
        let name = self.name;
        let identity = format!(
            r#""run_id":"fb-{name}","order_key":{{"venue":"ferrumbook","account":"sim","session":"{SESSION}","order_id":"{ORDER}","generation":"1"}}"#
        );
        let fills = receipt
            .trades
            .iter()
            .enumerate()
            .map(|(i, trade)| {
                format!(
                    r#"{{"trade_id":"{}-{i}","qty":"{}"}}"#,
                    receipt.seq, trade.quantity
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let manifest = format!(
            r#"{{
  "schema":"order-events/1",{identity},
  "origin":"FerrumBook/order_events/1","mode":"synthetic","unit":"lot","clock":"virtual-ms",
  "contract":"ioc-details-before-terminal/1","consumer":"eager/1",
  "checks":["Q1","Q2","Q3","Q4"],"initial":{{"target":"{TARGET}"}},
  "facts":{{"requested":"{}","cumulative":"{}","fills":[{fills}],"canceled":"{}","active":"{}"}}
}}
"#,
            status.quantity, status.filled, receipt.cancelled, receipt.remaining
        );
        fs::write(dir.join("case.json"), manifest)?;

        let mut rows = vec![];
        if !matches!(self.delivery, Delivery::Lost) {
            details(&mut rows, receipt, "details", 1, self.recv, self.start);
        }
        let terminal = format!(r#""kind":"terminal","cumulative":"{}""#, status.filled);
        rows.push(Row::new("T", "status", 1, 4, terminal.clone()));
        match self.delivery {
            Delivery::Once => (),
            Delivery::Duplicate => {
                details(
                    &mut rows,
                    receipt,
                    "details",
                    receipt.trades.len() + 1,
                    2,
                    2,
                );
                rows.push(Row::new("T2", "status", 2, 5, terminal));
            }
            Delivery::Lost => {
                rows.push(Row::new(
                    "X",
                    "timer",
                    1,
                    8,
                    r#""kind":"timeout","requires":[{"event_id":"T","basis":"armed on terminal"}]"#
                        .into(),
                ));
            }
            Delivery::Reconnect => {
                rows.push(Row::new("T2", "resumed-status", 1, 5, terminal));
                details(&mut rows, receipt, "resumed-details", 1, 7, 7);
            }
        }
        write_rows(&dir, &identity, rows)?;
        Ok(())
    }
}

struct Row {
    id: String,
    at: u64,
    fields: String,
}

impl Row {
    fn new(id: &str, source: &str, seq: usize, at: u64, body: String) -> Self {
        let fields = format!(
            r#""source":"{source}","source_seq":"{seq}","work_id":"w-{id}","end_ts":"{at}",{body}"#
        );
        Self {
            id: id.into(),
            at,
            fields,
        }
    }
}

fn details(
    rows: &mut Vec<Row>,
    receipt: &CommandResult,
    source: &str,
    first: usize,
    recv: u64,
    start: u64,
) {
    for (index, trade) in receipt.trades.iter().enumerate() {
        let seq = first + index;
        let id = format!("{source}-{seq}");
        let body = format!(
            r#""kind":"trade","trade_id":"{}-{index}","qty":"{}","send_ts":"0","recv_ts":"{recv}","ready_ts":"{recv}","start_ts":"{start}""#,
            receipt.seq, trade.quantity
        );
        rows.push(Row::new(&id, source, seq, start + 1, body));
    }
}

fn write_rows(dir: &Path, identity: &str, mut rows: Vec<Row>) -> io::Result<()> {
    let mut events = String::new();
    for row in &rows {
        events.push_str(&format!(
            r#"{{"event_id":"{}",{identity},{}}}
"#,
            row.id, row.fields
        ));
    }
    // A stable sort preserves execution order for simultaneous trade details.
    rows.sort_by_key(|row| row.at);
    let mut schedule = String::new();
    let mut last = None;
    let mut tie = 0;
    for row in rows {
        tie = if last == Some(row.at) { tie + 1 } else { 0 };
        last = Some(row.at);
        schedule.push_str(&format!(
            r#"{{"event_id":"{}","at":"{}","tie":"{tie}"}}
"#,
            row.id, row.at
        ));
    }
    fs::write(dir.join("events.jsonl"), events)?;
    fs::write(dir.join("schedule.jsonl"), schedule)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [directory] = args.as_slice() else {
        return Err("usage: order_events NEW_DIRECTORY".into());
    };
    let root = Path::new(directory);
    fs::create_dir(root)?;
    use Delivery::*;
    let normal = Scenario {
        name: "A",
        makers: &[4],
        recv: 1,
        start: 1,
        delivery: Once,
    };
    for profile in [
        Scenario {
            name: "B",
            recv: 6,
            start: 6,
            ..normal
        },
        Scenario {
            name: "C",
            start: 6,
            ..normal
        },
        Scenario {
            name: "duplicate",
            delivery: Duplicate,
            ..normal
        },
        Scenario {
            name: "lost",
            delivery: Lost,
            ..normal
        },
        Scenario {
            name: "reconnect",
            delivery: Reconnect,
            recv: 6,
            start: 6,
            ..normal
        },
        Scenario {
            name: "split",
            makers: &[1, 3],
            ..normal
        },
        Scenario {
            name: "empty",
            makers: &[],
            ..normal
        },
        Scenario {
            name: "full",
            makers: &[12],
            ..normal
        },
        normal,
    ] {
        profile.generate(root)?;
    }
    Ok(())
}
