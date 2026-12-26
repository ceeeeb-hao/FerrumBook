<div align="center">

![FerrumBook · FIFO](docs/ferrumbook.svg)

[![Rust 1.85+](https://img.shields.io/badge/Rust-1.85%2B-b64e23)](Cargo.toml)
[![Linux and Windows](https://img.shields.io/badge/Linux_%7C_Windows-284675)](docs/compatibility.md)
[![MIT](https://img.shields.io/badge/license-MIT-007a70)](LICENSE)

**可嵌入的 Rust 限价订单簿。从排队撮合到客户端补单，跟踪一笔成交。**

[快速开始](#快速开始) · [Rust 示例](#嵌入-rust-项目) · [IOC 回放](docs/order-events.md) · [验证证据](docs/evidence.md) · [English](README.md)

</div>

## 价格和深度都一样，下一手成交归谁？

在价格 100，卖单 **#40** 先挂 10 手，**#30** 后挂 8 手。#40 成交 4 手后，卖家把余量从 6 手减到 4 手。两边的盘口都显示 **12 手**，#40 还排第一吗？

[![第 3 到 6 条输入。减量后只有 B 的队列发生变化，重试不改变队位。下一手在 A 成交给 40，在 B 成交给 30。](docs/queue.zh-CN.gif)](https://github.com/ceeeeb-hao/FerrumBook/raw/refs/heads/main/docs/ferrumbook-demo.zip)

**[下载两份交互演示 · ZIP，22 KiB](https://github.com/ceeeeb-hao/FerrumBook/raw/refs/heads/main/docs/ferrumbook-demo.zip)** · [静态截图](docs/review.zh-CN.png) · [六条原始输入](docs/priority.csv)

解压后用浏览器打开 **queue.html**。在第 **4** 条点选 **#30**，看看它为什么没发出任何指令就能前移。切回「**全部订单**」，查看第 **5** 条重试和第 **6** 条买入。A 允许减量保位，成交给 **#40**。B 要求改量排尾，成交给 **#30**。两个订单簿最后都剩 **11 手**。[逐步推演规则](docs/priority.md)

## 已经成交 4 手，客户端怎么还打算再买 10 手？

一笔 **10 手**的限价 IOC 订单进入 FerrumBook，立即成交 **4 手**，撤销剩余 **6 手**，挂单量为 **0**。如果客户端在第 4 毫秒处理撤单通知时还没把成交明细记入账，会怎样？

| 模拟投递场景 | 收到成交明细 | 明细入账 | 立即决策拟补 | 等待核对后拟补 |
| --- | ---: | ---: | ---: | ---: |
| A · 顺序正常 | 1 ms | 2 ms | 6 手 | 6 手 |
| B · 明细晚到 | 6 ms | 7 ms | **10 手** | 6 手 |
| C · 明细已到，排队 5 ms | 1 ms | 7 ms | **10 手** | 6 手 |

打开压缩包里的 **ioc.html**，对照 B 和 C。在 C 的「**同刻实验**」中切换「明细先入账」和「终态先发布」。排队时长缩短为 2 ms 后，两个回调都在第 4 毫秒执行，立即决策的客户端会从拟补 6 手变为拟补 10 手。[MarketReplay](https://github.com/ceeeeb-hao/MarketReplay) 会用 FerrumBook 的成交记录检查客户端拟补的数量。两份报告都支持中英文离线交互，演示不会实际下单。

## 快速开始

准备 Git、Rust 1.85+ 和本机链接器。核心库、命令行和示例仅依赖 Rust 标准库。**体验 IOC 请使用 `main`**，早期的 [v0.0.1 标签](https://github.com/ceeeeb-hao/FerrumBook/tree/v0.0.1) 尚未包含该功能。

```sh
git clone --depth 1 https://github.com/ceeeeb-hao/FerrumBook.git
cd FerrumBook
cargo run --quiet --locked --offline -- --format html --out review.html
cargo run --quiet --locked --offline --example order_events -- target/ioc
```

- **`review.html`** 比较两种改单规则。可以[导入自己的 CSV](docs/review.md)，也可以[试试更深的队列](docs/deep.csv)。底部的试探买单只作用于副本。筛选不会删除报告内的原始输入。
- **`target/ioc/`** 包含[九组投递场景](examples/order_events.rs)，覆盖重复投递、明细丢失和断线重连等情况。用可选的 C++ 工具[生成第二份报告并检验三种消费策略](docs/order-events.md)。重新运行时请使用新的输出路径。

<details>
<summary><strong>在改单后重启订单簿</strong></summary>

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

</details>

## 嵌入 Rust 项目

在 FerrumBook 旁边建一个 Cargo 应用，将依赖加入 `Cargo.toml`，把下面的精简案例粘到 `src/main.rs`，运行 `cargo run --offline`。若改用 `ReduceKeeps`，请把最后一行预期的成交订单改为 **40**。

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

| 组件 | 观察重点 |
| --- | --- |
| [OrderBook](src/lib.rs) | 单标的价格时间优先撮合，支持普通限价、限价 IOC 和整单撤销 |
| [Session](docs/session.md) | 改单、订单终态和首次回执，重试同一指令不会再次产生成交 |
| [快照](docs/snapshots.md) | 恢复排队顺序和去重记录，含 IOC 的历史需要格式 2 |
| [命令行](docs/review.md) | 最多比较 512 条 CSV 输入，输出文本、JSON 或离线 HTML。IOC 使用独立的事件导出示例 |

价格和数量用整数表示。两种改单规则仅用于演示，长会话的历史记录会持续占用内存。[兼容性与适用范围](docs/compatibility.md)

## 如何验证这些结果？

- **同一规则，独立实现。** [列表参考模型](docs/verification.md)对每种规则分别检查 13,550 条有界短历史，并用固定种子生成长历史。运行 `cargo test --locked --offline`。
- **跨引擎对照。** Linux 下可选的 [MarketReplay 验证](adapters/marketreplay/README.md)把人为注入的 FIFO 故障从 1,004 条命令缩减到 3 条。该对照不覆盖 IOC、改单和快照。
- **性能取舍。** 在一台 Xeon D-1548 上，每价位 10,000 单时，随机撤单和改单延迟中位数分别下降 **7.2%** 和 **9.5%**。深度 100 时，撤销队列中间的订单反而慢了 **4.6%**。[实测数据](bench/results/README.md) · [复现实验](bench/README.md)。

[复跑检查](docs/evidence.md) · [后续独立试用](docs/trial.md) · [MIT 许可证](LICENSE) © 2026 ceeeeb-hao
