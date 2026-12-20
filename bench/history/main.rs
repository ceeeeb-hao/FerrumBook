//! Measure retained heap at actual history lengths, without timing the allocator.
#[path = "../memory.rs"]
mod memory;
use ferrumbook_core::{Command, Session, Side};

fn main() {
    println!("case,deliveries,first_results,allocations,requested_bytes,retained_bytes");
    for case in ["reject", "retry", "post-cancel"] {
        let mut session = Session::new();
        let (calls, requested, live) = memory::counters();
        for seq in 1..=1_000_000 {
            let id = if case == "retry" { 1 } else { seq };
            let command = match case {
                "post-cancel" if seq % 2 == 1 => Command::New {
                    order_id: seq,
                    side: Side::Buy,
                    price: 100,
                    quantity: 1,
                },
                "post-cancel" => Command::Cancel { order_id: seq - 1 },
                _ => Command::Cancel { order_id: 0 },
            };
            let receipt = session.process(seq, 0, id, command).unwrap();
            assert_eq!(receipt.replayed, id != seq);
            drop(receipt);
            if matches!(seq, 10_000 | 100_000 | 1_000_000) {
                let (end, bytes, retained) = memory::counters();
                println!(
                    "{case},{seq},{id},{},{},{}",
                    end - calls,
                    bytes - requested,
                    retained - live
                );
            }
        }
        std::hint::black_box(session);
    }
}
