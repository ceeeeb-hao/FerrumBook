mod support;

use ferrumbook_core::{AmendPolicy, Receipt, Session, Side};

fn observation(session: &Session, receipt: &Receipt) -> String {
    let asks = session
        .book()
        .queue(Side::Sell, 100)
        .map(|o| {
            let priority = session.status(o.id).unwrap().priority.unwrap();
            format!("{}({})@{}", o.id, o.remaining, priority.seq)
        })
        .collect::<Vec<_>>()
        .join(" ");
    let effect = if receipt.replayed {
        "retry".to_owned()
    } else if let Some(fill) = receipt.new_trades().first() {
        format!("maker {}", fill.maker)
    } else if let Some(change) = receipt.new_amendment() {
        if change.decision.requeues() {
            "requeue"
        } else {
            "keep"
        }
        .to_owned()
    } else {
        "post".to_owned()
    };
    format!("{asks:<17} {effect}")
}

fn main() -> Result<(), ferrumbook_core::InputError> {
    let mut a = Session::with_policy(AmendPolicy::ReduceKeeps);
    let mut b = Session::with_policy(AmendPolicy::ChangeRequeues);
    println!("seq  {:<27} | B  ChangeRequeues", "A  ReduceKeeps");
    for (seq, id, command) in support::inputs() {
        let left = a.process(seq, 0, id, command)?;
        let right = b.process(seq, 0, id, command)?;
        println!(
            "{seq:>3}  {:<27} | {}",
            observation(&a, &left),
            observation(&b, &right)
        );
    }
    Ok(())
}
