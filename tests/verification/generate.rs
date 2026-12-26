use super::{
    amend, cancel, compare, model::Model, new, AmendPolicy, Command, Input, Outcome, Side::*,
    POLICIES,
};

// Each prefix is checked before using its live IDs to extend the tree.
// IDs decrease to expose implementations that break ties by numeric ID.
fn enumerate(policy: AmendPolicy, prefix: &mut Vec<Input>, counts: &mut [usize; 4]) {
    let state = compare("enumerated", policy, prefix);
    let depth = prefix.len();
    if depth > 0 {
        counts[depth - 1] += 1;
    }
    if depth == 4 {
        return;
    }
    let command_id = depth as u64 + 1;
    let order_id = [40, 30, 20, 10][depth];
    let mut visit = |command| {
        prefix.push((command_id, command));
        enumerate(policy, prefix, counts);
        prefix.pop();
    };
    for side in [Buy, Sell] {
        for price in [99, 100] {
            // At three active orders a crossing submission still fits.
            let crosses = match side {
                Buy => state.best_price(Sell).is_some_and(|ask| price >= ask),
                Sell => state.best_price(Buy).is_some_and(|bid| price <= bid),
            };
            if state.live.len() < 3 || crosses {
                for lots in [1, 2] {
                    visit(new(order_id, side, price, lots));
                }
            }
        }
    }
    for id in state.live {
        visit(cancel(id));
        visit(amend(id, 1));
        visit(amend(id, 2));
    }
}

#[test]
fn bounded_histories() {
    for policy in POLICIES {
        let mut counts = [0; 4];
        enumerate(policy, &mut vec![], &mut counts);
        println!("{policy:?} histories by depth {counts:?}");
        assert_eq!(counts, [8, 88, 1028, 12426]);
    }
}

// Fixed xorshift64 stream. Keep generation independent of the production
// engine and run the same concrete inputs against both policies.
struct Stream(u64);

impl Stream {
    fn pick(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

fn history(seed: u64) -> Vec<Input> {
    let mut rng = Stream(seed);
    let mut rows: Vec<Input> = Vec::new();
    // One reference state biases draws toward live orders. The second
    // policy can see a different live set after the first divergent fill.
    let mut guide = Model::new(AmendPolicy::ReduceKeeps);
    for seq in 1..=384u64 {
        let fresh = 10_000 - seq;
        let active = if guide.live.is_empty() {
            fresh
        } else {
            guide.live[rng.pick(guide.live.len() as u64) as usize]
        };
        let side = if rng.pick(2) == 0 { Buy } else { Sell };
        let price = 98 + rng.pick(5) as i64;
        let lots = 1 + rng.pick(10) as i64;
        let input = match rng.pick(20) {
            0..=2 if !rows.is_empty() => rows[rng.pick(rows.len() as u64) as usize],
            3 if !rows.is_empty() => {
                let (prior, _) = rows[rng.pick(rows.len() as u64) as usize];
                (prior, new(fresh, side, price, lots))
            }
            4 => (seq, new(active, side, price, lots)),
            5 => (seq, new(fresh, side, price, 0)),
            6 => (seq, amend(active, 0)),
            7 => (seq, cancel(fresh)),
            8..=9 => (seq, cancel(active)),
            10..=13 => (seq, amend(active, lots)),
            _ => (seq, new(fresh, side, price, lots)),
        };
        guide.deliver(seq, input.0, input.1);
        rows.push(input);
    }
    rows
}

const SEEDS: [u64; 6] = [1, 42, 20261219, 0xfeed_beef, 0x5eed_0011, u64::MAX];

#[test]
fn mixed_ioc_histories_with_restarts() {
    // Preserve the original corpus and replace a deterministic subset of
    // limit submissions, including any retries with the same order ID.
    for seed in SEEDS {
        let mut rows = history(seed);
        for (_, cmd) in &mut rows {
            if let Command::New {
                order_id,
                side,
                price,
                quantity,
            } = *cmd
            {
                if order_id % 3 == 0 {
                    *cmd = Command::Ioc {
                        order_id,
                        side,
                        price,
                        quantity,
                    };
                }
            }
        }
        for policy in POLICIES {
            let m = super::check::compare_with_checkpoints(
                &format!("ioc seed={seed}"),
                policy,
                &rows,
                &[1, 31, 97, 193, 257, 383, 384],
            );
            let iocs: Vec<_> = m
                .history
                .values()
                .filter(|(cmd, r)| {
                    matches!(cmd, Command::Ioc { .. }) && r.outcome == Outcome::Accepted
                })
                .collect();
            assert!(iocs.iter().any(|(_, r)| !r.fills.is_empty()));
            assert!(iocs.iter().any(|(_, r)| r.cancelled > 0));
        }
    }
}

#[test]
fn checkpointed_histories_against_continuous_model() {
    for seed in SEEDS {
        let rows = history(seed);
        for policy in POLICIES {
            super::check::compare_with_checkpoints(
                &format!("restart seed={seed}"),
                policy,
                &rows,
                &[1, 31, 97, 193, 257, 383, 384],
            );
        }
    }
}

#[test]
fn seeded_histories() {
    for policy in POLICIES {
        let (mut retries, mut conflicts, mut sweeps, mut increases, mut reductions) =
            (0, 0, 0, 0, 0);
        for seed in SEEDS {
            let rows = history(seed);
            let m = compare(&format!("seed={seed}"), policy, &rows);
            let changed = rows
                .iter()
                .filter(|(id, cmd)| m.history[id].0 != *cmd)
                .count();
            conflicts += changed;
            retries += rows.len() - m.history.len() - changed;
            for (cmd, r) in m.history.values() {
                if r.fills.len() > 1 {
                    sweeps += 1;
                }
                if matches!(cmd, Command::AmendRemaining { .. }) && r.outcome == Outcome::Accepted {
                    let a = r.amendment.as_ref().unwrap();
                    if a.remaining > a.previous_remaining {
                        increases += 1;
                    }
                    if a.remaining < a.previous_remaining {
                        reductions += 1;
                    }
                }
            }
        }
        println!("{policy:?}: retries={retries}, conflicts={conflicts}, sweeps={sweeps}, increases={increases}, reductions={reductions}");
        assert!([retries, conflicts, sweeps, increases, reductions]
            .into_iter()
            .all(|n| n > 0));
    }
}
