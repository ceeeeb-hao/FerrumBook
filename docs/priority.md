# Who gets the next fill?

Two sellers arrive at the same price. The first seller gets a partial
fill and then cuts its remaining quantity. Does it still go first?

This is the hand-calculated specification for [the six inputs](priority.csv).
The current Rust book runs rows **1–3**. Rows **4–6** require a future
amendment command. Sessions already support [retries](session.md) of new
orders and cancellations. These policies are illustrative and make no
claim about a particular venue.

## Terms

- A **tick** is one price unit and a **lot** is one quantity unit.
- The **maker** is the resting order. The **taker** is the incoming order.
  A trade executes at the maker's price. Buy orders take the lowest eligible
  ask first, sell orders take the highest eligible bid first.
- **FIFO** gives the oldest current queue position priority at a price.
  `40(6)@1` means order 40 has six lots left and acquired its position at
  input 1. An order ID carries no time information.
- **Sequence** identifies an input. **Command ID** identifies an intent.
  Resending the same command at a later sequence returns the first receipt
  without producing new effects.
- **Remaining** counts unfilled lots. An amendment sets this number directly.
  Side and price are unchanged. The CSV uses blank cells for inapplicable
  fields. It is a test fixture, not a stable wire format.

## Policy table

| Event at the same price | A · ReduceKeeps | B · ChangeRequeues |
| --- | --- | --- |
| Partial fill | Keep position | Keep position |
| Decrease remaining lots to a positive value | Keep position | Join tail |
| Increase remaining lots | Join tail | Join tail |
| Same remaining lots | No change | No change |
| Zero or negative target | Reject | Reject |
| Retry with identical payload | Original receipt only | Original receipt only |

A full fill or cancellation removes the order. A fresh order joins the tail.
A real requeue takes the amendment's sequence, even at a one-order level.

## Expected state after each input

All prices are 100. Read queues from left to right. Bids are empty after
every row. Each fill below is new, with the maker listed first.

| Seq | Action | A asks | B asks | New trades | Ask lots |
| --- | --- | --- | --- | --- | ---: |
| 1 | Sell 10 on 40 | 40(10)@1 | 40(10)@1 | None | 10 |
| 2 | Sell 8 on 30 | 40(10)@1 → 30(8)@2 | 40(10)@1 → 30(8)@2 | None | 18 |
| 3 | Buy 4 on 20 | 40(6)@1 → 30(8)@2 | 40(6)@1 → 30(8)@2 | 40 → 20 for 4 | 14 |
| 4 | Set 40's remaining lots to 4 | 40(4)@1 → 30(8)@2 | 30(8)@2 → 40(4)@4 | None | 12 |
| 5 | Resend command 4 | 40(4)@1 → 30(8)@2 | 30(8)@2 → 40(4)@4 | None | 12 |
| 6 | Buy 1 on 50 | 40(3)@1 → 30(8)@2 | 30(7)@2 → 40(4)@4 | A selects 40, B selects 30, each for 1 | 11 |

After input 4, order 40 accounts for 10 original lots as 4 filled + 2
removed + 4 remaining. Setting a **total** of 4 would leave zero, which
is a different instruction. Input 5 must not assign priority 5.

The first queue difference is at input 4. The first trade difference is
at input 6. Comparing only price and depth misses both.
