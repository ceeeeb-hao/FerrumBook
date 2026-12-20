# FerrumBook

**下一笔成交轮到谁？** · [English](README.md) · [兼容范围](docs/compatibility.md) · [验证证据](docs/evidence.md)

FerrumBook 是一个可嵌入的 Rust 限价订单簿。沿着一笔挂单，查看改单、重试和重启前后的排队顺序，找出它在哪一步让出了队首。

## 两边都剩 11 手，成交却给了不同的人

在价格 100，**#40** 先挂卖 10 手，**#30** 随后挂卖 8 手。买方吃掉 #40 的 4 手。#40 把剩余量从 6 手改为 4 手，重发一次改单。此时又来了一笔 1 手的买单。

| [六条输入](docs/priority.csv) | A · 减量保位 | B · 改量排尾 |
| --- | --- | --- |
| 1–3 · 部分成交后 | #40 → #30 | #40 → #30 |
| 4 · 减量 | **#40** → #30 | **#30** → #40 |
| 5 · 重试 | 返回第 4 条回执 | 返回第 4 条回执 |
| 6 · 买入 1 手 | **#40** 成交 | **#30** 成交 |
| 最终卖盘深度 | 11 手 | 11 手 |

在第 4 条后重启 B。若恢复时按下单时间排序，**#40** 会错误地回到队首。若只丢了重试记录，成交仍归 **#30**，但回执会指向第 5 条。[复现两种恢复错误](docs/snapshots.md)。

```sh
cargo run --quiet --locked --offline -- --format html --out review.html
```

准备好 Rust 1.85+ 和本机链接器，在仓库根目录运行后，用浏览器打开 **review.html**。核心库和命令行只用标准库，覆盖单标的、整数价格与数量、限价单、整单撤销和改剩余量。[查看适用范围与局限](docs/compatibility.md)。

![第 4 条之后两边各有 12 手，只有规则 B 下的订单 30 排在队首。](docs/review.zh-CN.png)

点击任一队列中的 **#30**，看看它如何在没有发出指令的情况下前移。前进到第 **6** 条，查看首笔有分歧的实际成交。下方的合成买单只在第 **4** 条后的副本上运行，不计入原始成交。

[导入自己的 CSV](docs/review.md) · [手算撮合规则](docs/priority.md) · [试试更深的队列](docs/deep.csv)

## 换一个进程，从第 4 条继续

每次导出请用新文件名。[终端示例](examples/priority.rs)并排打印两种规则的结果。[恢复示例](examples/recovery.rs)保存 B 后退出，新进程载入快照，只提交最后两条输入。

```sh
cargo run --quiet --locked --offline --example priority
cargo run --quiet --locked --offline --example recovery -- save target/after-four.fb
cargo run --quiet --locked --offline --example recovery -- resume target/after-four.fb
```

```text
saved    #4  30(8)@2 -> 40(4)@4
restored #4  30(8)@2 -> 40(4)@4
retry    #5  original=4 replayed=true new_amendment=false
fill     #6  maker=30 price=100 lots=1
```

`30(8)@2` 表示订单 30 还剩 8 手，在第 2 条取得当前队位。应用负责保存快照，引擎不提供自动崩溃恢复。

## 嵌入 Rust 项目

在 FerrumBook 旁边建一个 Cargo 应用，把依赖加入 `Cargo.toml`，将下面的精简案例粘到 `src/main.rs`，运行 `cargo run --offline`。试着将规则改为 `ReduceKeeps`，最后一行断言会显示实际成交给了 **40**。

```toml
[dependencies]
ferrumbook-core = { path = "../FerrumBook" }
```

```rust
use ferrumbook_core::{AmendPolicy, Command, Session, Side};

fn main() {
    let policy = AmendPolicy::ChangeRequeues;
    let mut s = Session::identified(7, policy);
    let sell = |order_id| Command::New {
        order_id, side: Side::Sell, price: 100, quantity: 8,
    };
    s.process(1, 0, 11, sell(40)).unwrap();
    s.process(2, 0, 12, sell(30)).unwrap();
    let reduce = Command::AmendRemaining { order_id: 40, remaining: 4 };
    s.process(3, 0, 13, reduce).unwrap();

    let mut next = Session::from_snapshot(&s.snapshot(), 7, policy).unwrap();
    let retry = next.process(4, 0, 13, reduce).unwrap();
    assert!(retry.replayed && retry.new_amendment().is_none());
    let buy = Command::New { order_id: 50, side: Side::Buy, price: 100, quantity: 1 };
    let fill = next.process(5, 0, 14, buy).unwrap();
    assert_eq!(fill.new_trades()[0].maker, 30);
}
```

需要处理重试、查询终态时使用 [Session](docs/session.md)，记账只消费本次新增的效果。底层 `OrderBook` 只跟踪活跃订单 ID。

## 如何验证这些结果？

- **同一规则，独立实现。** [列表参考模型](docs/verification.md)对每种规则分别检查 13,550 条有界短历史，并用固定种子生成长历史。运行 `cargo test --locked --offline`。
- **跨引擎对照。** Linux 下可选的 [MarketReplay 验证](adapters/marketreplay/README.md)把人为注入的 FIFO 故障从 1,004 条命令缩减到 3 条。该对照不覆盖改单和快照。
- **性能取舍。** 在一台 Xeon D-1548 上，每价位 10,000 单时，随机撤单和改单延迟中位数分别下降 **7.2%** 和 **9.5%**。深度 100 时，撤销队列中间的订单反而慢了 **4.6%**。[实测数据](bench/results/README.md) · [复现实验](bench/README.md)。

[验证目录与复跑命令](docs/evidence.md) · [独立试用指南](docs/trial.md)
