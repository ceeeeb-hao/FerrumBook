use ferrumbook_core::{
    OrderBook,
    Side::{Buy, Sell},
};

fn main() -> Result<(), ferrumbook_core::BookError> {
    let mut book = OrderBook::new();
    for (id, side, lots) in [(40, Sell, 10), (30, Sell, 8), (20, Buy, 4)] {
        let execution = book.submit(id, side, 100, lots)?;
        for trade in execution.trades {
            println!(
                "fill   maker={} taker={} price={} lots={}",
                trade.maker, trade.taker, trade.price, trade.quantity
            );
        }
        print!("asks   100");
        for order in book.queue(Sell, 100) {
            print!("  {}({})", order.id, order.remaining);
        }
        println!();
    }
    Ok(())
}
