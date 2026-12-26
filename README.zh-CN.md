![FerrumBook · 同价 12 手，A 的队首是 40，B 的队首是 30](docs/ferrumbook.svg)

[English](README.md) · **简体中文**　 | 　v0.0.1 预览版 · [MIT](LICENSE) · [兼容范围](docs/compatibility.md) · [验证证据](docs/evidence.md) · [性能实测](bench/results/README.md)

## 两边都剩 11 手，为什么成交给了不同的人？

**FerrumBook 是一个可嵌入的 Rust 限价订单簿。** 它能把同一批指令按两种规则逐条回放，让你看到哪笔改单改变了队位，以及重试和重启后谁能拿到下一笔成交。

在价格 100，卖单 **#40** 先挂 10 手，**#30** 后挂 8 手。买方吃掉 #40 的 4 手。现在 #40 把余量从 6 手减至 4 手，还排第一吗？

| [六条输入](docs/priority.csv) | A · 减量保位 | B · 改量排尾 |
| --- | --- | --- |
| 1–3 · 部分成交后 | #40 → #30 | #40 → #30 |
| 4 · 减量 | **#40** → #30 | **#30** → #40 |
| 5 · 重试改单 | 返回第 4 条回执 | 返回第 4 条回执 |
| 6 · 再买 1 手 | **#40** 成交，剩 11 手 | **#30** 成交，剩 11 手 |

## 本地打开交互报告

准备好 Git、Rust 1.85+ 和本机链接器。克隆后可离线运行，核心库和命令行只依赖 Rust 标准库。

```sh
git clone --branch v0.0.1 --depth 1 https://github.com/ceeeeb-hao/FerrumBook.git
cd FerrumBook
cargo run --quiet --locked --offline -- --format html --out review.html
```

用浏览器打开 **review.html**。点击任一队列中的 **#30**，看它如何在没有发出指令的情况下前移。前进到第 **6** 条，查看首次成交分歧。

![第 4 条之后两边各有 12 手，只有规则 B 下的订单 30 排在队首。](docs/review.zh-CN.png)

底部的合成买单只在第 **4** 条后的副本上运行，不计入原始成交。报告包含全部输入，分享前请检查数据。

[导入自己的 CSV](docs/review.md) · [手算撮合规则](docs/priority.md) · [试试更深的队列](docs/deep.csv)

## 重启后，成交正确就够了吗？

在第 4 条后保存 B。若恢复时按下单时间排序，**#40** 会错误地回到队首。若只丢了重试记录，成交仍归 **#30**，但回执会错误地指向第 5 条。[复现两种恢复错误](docs/snapshots.md)。

[终端示例](examples/priority.rs)并排打印两种规则的结果。[恢复示例](examples/recovery.rs)在另一个进程中只提交最后两条输入。每次导出请用新文件名。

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

在 FerrumBook 旁边建一个 Cargo 应用，将依赖加入 `Cargo.toml`，把下面的精简案例粘到 `src/main.rs`，运行 `cargo run --offline`。把规则改为 `ReduceKeeps`，最后一行断言会显示实际成交给了 **40**。

<details>
<summary>展开完整示例 · 改单、恢复、重试和下一笔成交</summary>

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

</details>

## 代码导览

| 想看什么 | 从这里开始 |
| --- | --- |
| 单标的限价撮合与整单撤销 | [OrderBook](src/lib.rs) 按价格和时间排序，只跟踪活跃订单 ID |
| 改剩余量、重试与恢复 | [Session](docs/session.md) 保存首次回执和订单终态，[快照](src/session/snapshot.rs)保留队位 |
| 晚到的成交明细会让客户端多补单吗？ | 用九组受控场景[回放一笔 10 手 IOC](docs/order-events.md) |
| 比较两种规则 | [命令行](src/bin/ferrumbook/main.rs) 输出文本、JSON 或离线 HTML，最多 512 条输入 |
| 核对撮合实现 | [独立参考模型](tests/verification/model.rs)与可选的 [MarketReplay 适配器](adapters/marketreplay/README.md) |

使用整数价格和数量。两种改单规则仅用于演示。聚合行情无法还原真实排队位置，长会话的历史记录会持续占用内存。[适用范围与局限](docs/compatibility.md)。

## 如何验证这些结果？

- **同一规则，独立实现。** [列表参考模型](docs/verification.md)对每种规则分别检查 13,550 条有界短历史，并用固定种子生成长历史。运行 `cargo test --locked --offline`。
- **跨引擎对照。** Linux 下可选的 [MarketReplay 验证](adapters/marketreplay/README.md)把人为注入的 FIFO 故障从 1,004 条命令缩减到 3 条。该对照不覆盖改单和快照。
- **性能取舍。** 在一台 Xeon D-1548 上，每价位 10,000 单时，随机撤单和改单延迟中位数分别下降 **7.2%** 和 **9.5%**。深度 100 时，撤销队列中间的订单反而慢了 **4.6%**。[实测数据](bench/results/README.md) · [复现实验](bench/README.md)。

[复跑检查](docs/evidence.md) · [后续独立试用](docs/trial.md) · [MIT 许可证](LICENSE) © 2026 ceeeeb-hao
