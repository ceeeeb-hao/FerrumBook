use ferrumbook_core::{Command, Side};

// Deliberately limited to the frozen CSV. This is not a public input format.
pub fn inputs() -> impl Iterator<Item = (u64, u64, Command)> {
    include_str!("../../docs/priority.csv")
        .lines()
        .skip(1)
        .map(|line| {
            let fields: Vec<_> = line.split(',').collect();
            let [seq, id, operation, order, side, price, quantity, remaining] = fields[..] else {
                panic!("expected eight fields in {line}");
            };
            let order_id = order.parse().unwrap();
            let command = match (operation, side, price, quantity, remaining) {
                ("new", "buy" | "sell", price, quantity, "") => Command::New {
                    order_id,
                    side: if side == "buy" { Side::Buy } else { Side::Sell },
                    price: price.parse().unwrap(),
                    quantity: quantity.parse().unwrap(),
                },
                ("amend_remaining", "", "", "", lots) => Command::AmendRemaining {
                    order_id,
                    remaining: lots.parse().unwrap(),
                },
                _ => panic!("unexpected priority fixture row {line}"),
            };
            (seq.parse().unwrap(), id.parse().unwrap(), command)
        })
}
