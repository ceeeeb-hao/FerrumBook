use ferrumbook_core::{AmendPolicy, Command, Session, Side};
use std::collections::VecDeque;

pub struct Case {
    pub name: String,
    pub depth: usize,
    pub setup: Vec<Command>,
    pub inputs: Vec<(u64, Command)>,
    // One target per cycle. Other messages maintain depth or create sweep liquidity.
    pub stride: usize,
    pub target: usize,
    pub fills: usize,
}

fn post(order_id: u64, price: i64) -> Command {
    Command::New {
        order_id,
        side: Side::Sell,
        price,
        quantity: 1,
    }
}

impl Case {
    pub fn session(&self) -> Session {
        let mut s = Session::with_policy(AmendPolicy::ChangeRequeues);
        for (i, &cmd) in self.setup.iter().enumerate() {
            let seq = i as u64 + 1;
            s.process(seq, 0, seq, cmd).unwrap();
        }
        s
    }

    fn empty(name: String, n: usize) -> Self {
        Self {
            name,
            depth: 0,
            setup: vec![],
            inputs: Vec::with_capacity(n),
            stride: 1,
            target: 0,
            fills: 0,
        }
    }

    fn push(&mut self, cmd: Command) {
        let id = (self.setup.len() + self.inputs.len() + 1) as u64;
        self.inputs.push((id, cmd));
    }

    fn level(depth: usize, position: &str, operation: &str, n: usize, mut seed: u64) -> Self {
        let mut case = Self::empty(format!("{operation}-{position}-{depth}"), n);
        case.depth = depth;
        let mut ids: VecDeque<_> = (1..=depth as u64).collect();
        case.setup = ids.iter().map(|&id| post(id, 100)).collect();
        for i in 0..n {
            let index = match position {
                "head" => 0,
                "middle" => depth / 2,
                "tail" => depth - 1,
                "random" => {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    ((seed as u128 * depth as u128) >> 64) as usize
                }
                _ => unreachable!(),
            };
            let order_id = ids.remove(index).unwrap();
            if operation == "cancel" {
                case.stride = 2;
                case.push(Command::Cancel { order_id });
                let next = (depth + i + 1) as u64;
                case.push(post(next, 100));
                ids.push_back(next);
            } else {
                // Strictly increasing targets always acquire a new priority,
                // even for the same order at the tail on consecutive inputs.
                case.push(Command::AmendRemaining {
                    order_id,
                    remaining: i as i64 + 2,
                });
                ids.push_back(order_id);
            }
        }
        case
    }

    fn sweep(levels: usize, n: usize) -> Self {
        let mut case = Self::empty(format!("sweep-{levels}"), n);
        case.stride = levels + 1;
        case.target = levels;
        case.fills = levels;
        for _ in 0..n {
            for i in 0..levels {
                case.push(post(case.inputs.len() as u64, 100 + i as i64));
            }
            case.push(Command::New {
                order_id: case.inputs.len() as u64,
                side: Side::Buy,
                price: 200,
                quantity: levels as i64,
            });
        }
        case
    }

    fn history(kind: &str, n: usize) -> Self {
        let mut case = Self::empty(kind.to_owned(), n);
        let invalid = Command::Cancel { order_id: u64::MAX };
        case.setup.push(invalid);
        for i in 0..n {
            match kind {
                "reject" => case.push(invalid),
                "retry" => case.inputs.push((1, invalid)),
                "post" => case.push(post(i as u64, 100)),
                _ => unreachable!(),
            }
        }
        case
    }
}

pub fn visit(n: usize, seed: u64, mut run: impl FnMut(Case)) {
    for depth in [10, 100, 1_000, 10_000] {
        for pos in ["head", "middle", "tail", "random"] {
            for op in ["cancel", "amend"] {
                run(Case::level(depth, pos, op, n, seed));
            }
        }
    }
    for levels in [1, 100] {
        run(Case::sweep(levels, n.div_ceil(10)));
    }
    for kind in ["reject", "retry", "post"] {
        run(Case::history(kind, n * 5));
    }
}
