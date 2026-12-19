//! Protocol 1 accepts decimal strings only. Validate the wire representation
//! separately from the business rules, including for rejected orders.
use crate::Result;
use ferrumbook_core::{Command, Side};
use serde::{Deserialize, Deserializer};
use std::{fmt::Display, str::FromStr};

#[derive(Clone, Copy)]
pub enum Mode {
    Trades,
    Full,
    Aggregate,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum Hello {
    Hello {
        protocol: String,
        mode: String,
        header: Header,
    },
}

// Missing generator fields are allowed, explicit nulls are not.
fn present<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum Header {
    Header {
        format: String,
        rules: String,
        session: String,
        instrument: String,
        price_unit: String,
        quantity_unit: String,
        #[serde(default, deserialize_with = "present")]
        generator: Option<String>,
        #[serde(default, deserialize_with = "present")]
        scenario: Option<String>,
        #[serde(default, deserialize_with = "present")]
        seed: Option<String>,
        #[serde(default, deserialize_with = "present")]
        rounds: Option<String>,
    },
}

fn decimal<T: FromStr + Display>(value: &str, field: &str) -> Result<T> {
    value
        .parse::<T>()
        .ok()
        .filter(|n| n.to_string() == value)
        .ok_or_else(|| format!("{field}: expected a canonical decimal string in range").into())
}

pub fn handshake(line: &[u8]) -> Result<Mode> {
    let Hello::Hello {
        protocol,
        mode,
        header,
    } = serde_json::from_slice(line)?;
    let Header::Header {
        format,
        rules,
        session,
        instrument,
        price_unit,
        quantity_unit,
        generator,
        scenario,
        seed,
        rounds,
    } = header;
    if protocol != "1"
        || format != "1"
        || rules != "0.2.0"
        || price_unit != "tick"
        || quantity_unit != "lot"
        || session.is_empty()
        || instrument.is_empty()
    {
        return Err("unsupported protocol, header or matching rules".into());
    }
    match (generator, scenario, seed, rounds) {
        (None, None, None, None) => (),
        (Some(v), Some(name), Some(seed), Some(rounds)) if v == "1" && !name.is_empty() => {
            decimal::<u64>(&seed, "seed")?;
            decimal::<u64>(&rounds, "rounds")?;
        }
        _ => return Err("invalid generator metadata".into()),
    }
    // A JSON object such as {"full": null} is not a wire mode.
    match mode.as_str() {
        "trades" => Ok(Mode::Trades),
        "full" => Ok(Mode::Full),
        "aggregate" => Ok(Mode::Aggregate),
        _ => Err("unsupported observation mode".into()),
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum Batch {
    Batch { events: Vec<Event> },
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum Event {
    New {
        seq: String,
        time_us: String,
        command_id: String,
        order_id: String,
        side: String,
        price: String,
        quantity: String,
    },
    Cancel {
        seq: String,
        time_us: String,
        command_id: String,
        order_id: String,
    },
}

pub struct Delivery {
    pub seq: u64,
    pub time: u64,
    pub id: u64,
    pub command: Command,
}

impl Event {
    fn parse(self) -> Result<Delivery> {
        let (seq, time, id, command) = match self {
            Event::New {
                seq,
                time_us,
                command_id,
                order_id,
                side,
                price,
                quantity,
            } => {
                let side = match side.as_str() {
                    "buy" => Side::Buy,
                    "sell" => Side::Sell,
                    _ => return Err("invalid side".into()),
                };
                (
                    seq,
                    time_us,
                    command_id,
                    Command::New {
                        order_id: decimal(&order_id, "order_id")?,
                        side,
                        price: decimal(&price, "price")?,
                        quantity: decimal(&quantity, "quantity")?,
                    },
                )
            }
            Event::Cancel {
                seq,
                time_us,
                command_id,
                order_id,
            } => (
                seq,
                time_us,
                command_id,
                Command::Cancel {
                    order_id: decimal(&order_id, "order_id")?,
                },
            ),
        };
        Ok(Delivery {
            seq: decimal(&seq, "seq")?,
            time: decimal(&time, "time_us")?,
            id: decimal(&id, "command_id")?,
            command,
        })
    }
}

pub fn batch(line: &[u8]) -> Result<Vec<Delivery>> {
    let Batch::Batch { events } = serde_json::from_slice(line)?;
    if !(1..=64).contains(&events.len()) {
        return Err("expected 1 to 64 events".into());
    }
    events.into_iter().map(Event::parse).collect()
}
