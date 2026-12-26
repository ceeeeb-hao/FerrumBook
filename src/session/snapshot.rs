//! Canonical session checkpoints. All ordering and integer encodings are
//! explicit so the same state yields identical bytes across machines.
use super::{AmendDecision, AmendPolicy, Command, CommandResult, Outcome, Priority, Session, Side};
use std::{
    fmt::{self, Write},
    str::FromStr,
    sync::Arc,
};

/// Highest supported checkpoint format. Legacy histories still emit format 1.
pub const SNAPSHOT_VERSION: u32 = 2;
/// Session semantics including IOC. The amendment table itself is unchanged.
pub const SESSION_RULE_VERSION: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotError {
    InvalidFormat,
    ChecksumMismatch,
    UnsupportedVersion,
    RuleMismatch,
    SessionMismatch,
    PolicyMismatch,
    InvalidHistory,
    InconsistentState,
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidFormat => "invalid or truncated FerrumBook snapshot",
            Self::ChecksumMismatch => "snapshot checksum mismatch",
            Self::UnsupportedVersion => "unsupported snapshot format version",
            Self::RuleMismatch => "incompatible session rule version",
            Self::SessionMismatch => "snapshot belongs to another session",
            Self::PolicyMismatch => "snapshot amendment policy differs",
            Self::InvalidHistory => "invalid first-command history or watermark",
            Self::InconsistentState => {
                "snapshot does not match its canonical receipts, orders or queues"
            }
        })
    }
}
impl std::error::Error for SnapshotError {}

use SnapshotError::*;
type Result<T> = std::result::Result<T, SnapshotError>;

fn policy_code(policy: AmendPolicy) -> &'static str {
    match policy {
        AmendPolicy::ReduceKeeps => "keep",
        AmendPolicy::ChangeRequeues => "requeue",
    }
}

fn side_code(side: Side) -> &'static str {
    match side {
        Side::Buy => "B",
        Side::Sell => "S",
    }
}

// CRC-32/ISO-HDLC detects accidental damage, including edits to the clock.
// It does not establish authenticity.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

fn write_command(out: &mut String, seq: u64, id: u64, command: Command) {
    write!(out, "C {seq} {id} ").unwrap();
    match command {
        Command::Ioc {
            order_id,
            side,
            price,
            quantity,
        } => writeln!(out, "ioc {order_id} {} {price} {quantity}", side_code(side)),
        Command::New {
            order_id,
            side,
            price,
            quantity,
        } => writeln!(out, "new {order_id} {} {price} {quantity}", side_code(side)),
        Command::Cancel { order_id } => writeln!(out, "cancel {order_id}"),
        Command::AmendRemaining {
            order_id,
            remaining,
        } => writeln!(out, "amend {order_id} {remaining}"),
    }
    .unwrap();
}

fn write_result(out: &mut String, r: &CommandResult) {
    let outcome = match r.outcome {
        Outcome::Accepted => "accepted",
        Outcome::InvalidOrder => "invalid_order",
        Outcome::InvalidRemaining => "invalid_remaining",
        Outcome::DuplicateOrder => "duplicate_order",
        Outcome::UnknownOrder => "unknown_order",
        Outcome::AlreadyFilled => "already_filled",
        Outcome::AlreadyCancelled => "already_cancelled",
        Outcome::CommandConflict => unreachable!("conflicts never replace the first result"),
    };
    writeln!(
        out,
        "R {} {outcome} {} {} {}",
        r.seq,
        r.remaining,
        r.cancelled,
        r.trades.len()
    )
    .unwrap();
    for t in &r.trades {
        writeln!(out, "T {} {} {} {}", t.maker, t.taker, t.price, t.quantity).unwrap();
    }
    if let Some(a) = &r.amendment {
        let decision = match a.decision {
            AmendDecision::Unchanged => "unchanged",
            AmendDecision::ReductionKept => "kept",
            AmendDecision::ReductionRequeued => "reduced",
            AmendDecision::IncreaseRequeued => "increased",
        };
        writeln!(
            out,
            "A {} {} {} {} {} {} {} {} {} {decision}",
            a.seq,
            a.command_id,
            a.order_id,
            a.previous_remaining,
            a.remaining,
            a.previous_priority.seq,
            a.previous_priority.command_id,
            a.priority.seq,
            a.priority.command_id
        )
        .unwrap();
    }
}

impl Session {
    /// Explicit legacy export. Even rejected first IOC commands need their
    /// original operation to distinguish an exact retry from a conflict.
    pub fn snapshot_v1(&self) -> Result<Vec<u8>> {
        if self.has_ioc() {
            return Err(UnsupportedVersion);
        }
        Ok(self.snapshot())
    }

    fn has_ioc(&self) -> bool {
        self.history
            .values()
            .any(|(cmd, _)| matches!(cmd, Command::Ioc { .. }))
    }

    /// Capture the state between commands. Persist the returned bytes verbatim.
    pub fn snapshot(&self) -> Vec<u8> {
        let mut out = self.snapshot_body();
        let checksum = crc32(out.as_bytes());
        writeln!(out, "CRC {checksum:08x}").unwrap();
        out.into_bytes()
    }

    fn snapshot_body(&self) -> String {
        let mut out = String::new();
        let (format, rules) = if self.has_ioc() {
            (SNAPSHOT_VERSION, SESSION_RULE_VERSION)
        } else {
            (1, 1)
        };
        writeln!(
            out,
            "FB {format} {rules} {} {} {} {} {}",
            self.session_id,
            policy_code(self.policy),
            self.watermark,
            self.time_us,
            self.history.len()
        )
        .unwrap();
        // Keep original sequence numbers. Retries and conflicts leave gaps.
        let mut history: Vec<_> = self.history.iter().collect();
        history.sort_unstable_by_key(|(_, (_, result))| result.seq);
        for (&id, (command, result)) in &history {
            write_command(&mut out, result.seq, id, *command);
        }
        for (_, (_, result)) in history {
            write_result(&mut out, result);
        }
        let mut orders: Vec<_> = self.orders.values().collect();
        orders.sort_unstable_by_key(|o| o.order_id);
        for o in orders {
            // Sequence zero is reserved for an order that never rested.
            let p = o.priority.unwrap_or(Priority {
                seq: 0,
                command_id: 0,
            });
            writeln!(
                out,
                "O {} {} {} {} {} {} {} {} {} {} {} {}",
                o.order_id,
                side_code(o.side),
                o.price,
                o.quantity,
                o.created_seq,
                p.seq,
                p.command_id,
                o.increased,
                o.reduced,
                o.filled,
                o.cancelled,
                o.remaining()
            )
            .unwrap();
        }
        for side in [Side::Buy, Side::Sell] {
            for price in self.book.prices(side) {
                for order in self.book.queue(side, price) {
                    writeln!(
                        out,
                        "Q {} {price} {} {}",
                        side_code(side),
                        order.id,
                        order.remaining
                    )
                    .unwrap();
                }
            }
        }
        out
    }

    /// Restore only if the caller's namespace and policy match the snapshot.
    /// The first execution of each distinct command is checked in isolation
    /// from any live session. No delivery effects are published.
    pub fn from_snapshot(bytes: &[u8], session_id: u64, policy: AmendPolicy) -> Result<Self> {
        let body = checked_body(bytes)?;
        let mut lines = body.split_terminator('\n');
        let mut header = lines.next().ok_or(InvalidFormat)?.split(' ');
        if header.next() != Some("FB") {
            return Err(InvalidFormat);
        }
        let format = number::<u32>(header.next())?;
        let rules = match format {
            1 => 1,
            SNAPSHOT_VERSION => SESSION_RULE_VERSION,
            _ => return Err(UnsupportedVersion),
        };
        if number::<u32>(header.next())? != rules {
            return Err(RuleMismatch);
        }
        if number::<u64>(header.next())? != session_id {
            return Err(SessionMismatch);
        }
        if header.next() != Some(policy_code(policy)) {
            return Err(PolicyMismatch);
        }
        let watermark = number::<u64>(header.next())?;
        let time_us = number::<u64>(header.next())?;
        let count = number::<u64>(header.next())?;
        if header.next().is_some() {
            return Err(InvalidFormat);
        }
        if count > watermark || (count == 0 && (watermark != 0 || time_us != 0)) {
            return Err(InvalidHistory);
        }

        let mut candidate = Self::identified(session_id, policy);
        // Never allocate from the declared count or iterate over missing deliveries.
        // Only the first use of an ID changes business state. The first input
        // must be present, and every later gap can only be a retry or conflict.
        for _ in 0..count {
            let (seq, id, cmd) = parse_command(lines.next().ok_or(InvalidHistory)?, format)?;
            if seq <= candidate.watermark
                || seq > watermark
                || (candidate.watermark == 0 && seq != 1)
                || candidate.history.contains_key(&id)
            {
                return Err(InvalidHistory);
            }
            let decision = candidate.apply(seq, id, cmd);
            candidate.history.insert(id, (cmd, Arc::new(decision)));
            candidate.watermark = seq;
        }
        candidate.watermark = watermark;
        candidate.time_us = time_us;

        // Verify every byte, including all original receipts, i128 quantities,
        // ordered levels and terminal orders. Never install unchecked counters.
        if candidate.snapshot_body() != body || !candidate.valid_queues() {
            return Err(InconsistentState);
        }
        Ok(candidate)
    }

    /// Replace this session only after full validation. This can intentionally
    /// roll the session back to an earlier watermark.
    pub fn restore(&mut self, bytes: &[u8]) -> Result<()> {
        let restored = Self::from_snapshot(bytes, self.session_id, self.policy)?;
        *self = restored;
        Ok(())
    }

    fn valid_queues(&self) -> bool {
        let book = &self.book;
        if matches!((book.best_price(Side::Buy),book.best_price(Side::Sell)),(Some(b),Some(a)) if b>=a)
        {
            return false;
        }
        let mut visible = 0;
        for side in [Side::Buy, Side::Sell] {
            for price in book.prices(side) {
                let mut last = 0;
                for row in book.queue(side, price) {
                    let Some(order) = self.orders.get(&row.id) else {
                        return false;
                    };
                    let Some(p) = order.priority else {
                        return false;
                    };
                    if order.side != side
                        || order.price != price
                        || p.seq <= last
                        || row.remaining <= 0
                        || row.remaining != order.remaining()
                        || book.active.get(&row.id) != Some(&(side, price))
                    {
                        return false;
                    }
                    last = p.seq;
                    visible += 1;
                }
                if last == 0 {
                    return false;
                }
            }
        }
        visible == book.active.len()
            && visible == self.orders.values().filter(|o| o.remaining() > 0).count()
    }
}

fn checked_body(bytes: &[u8]) -> Result<&str> {
    let text = std::str::from_utf8(bytes).map_err(|_| InvalidFormat)?;
    let (body, checksum) = text
        .strip_suffix('\n')
        .and_then(|s| s.rsplit_once("CRC "))
        .ok_or(InvalidFormat)?;
    if !body.ends_with('\n') || checksum.len() != 8 {
        return Err(InvalidFormat);
    }
    if format!("{:08x}", crc32(body.as_bytes())) != checksum {
        return Err(ChecksumMismatch);
    }
    Ok(body)
}

fn number<T: FromStr>(value: Option<&str>) -> Result<T> {
    value
        .ok_or(InvalidFormat)?
        .parse()
        .map_err(|_| InvalidFormat)
}

fn parse_command(line: &str, format: u32) -> Result<(u64, u64, Command)> {
    let mut fields = line.split(' ');
    if fields.next() != Some("C") {
        return Err(InvalidHistory);
    }
    let seq = number(fields.next())?;
    let id = number(fields.next())?;
    let op = fields.next().ok_or(InvalidFormat)?;
    let order_id = number(fields.next())?;
    let cmd = match op {
        "new" | "ioc" => {
            let side = match fields.next() {
                Some("B") => Side::Buy,
                Some("S") => Side::Sell,
                _ => return Err(InvalidFormat),
            };
            let price = number(fields.next())?;
            let quantity = number(fields.next())?;
            if op == "new" {
                Command::New {
                    order_id,
                    side,
                    price,
                    quantity,
                }
            } else if format == SNAPSHOT_VERSION {
                Command::Ioc {
                    order_id,
                    side,
                    price,
                    quantity,
                }
            } else {
                return Err(InvalidFormat);
            }
        }
        "cancel" => Command::Cancel { order_id },
        "amend" => Command::AmendRemaining {
            order_id,
            remaining: number(fields.next())?,
        },
        _ => return Err(InvalidFormat),
    };
    if fields.next().is_some() {
        return Err(InvalidFormat);
    }
    Ok((seq, id, cmd))
}
