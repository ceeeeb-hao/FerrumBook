use super::*;
use serde_json::Value;

fn hello(mode: &str) -> Value {
    json!({"type":"hello","protocol":"1","mode":mode,"header":{
        "type":"header","session":"test","instrument":"TEST","format":"1",
        "rules":"0.2.0","price_unit":"tick","quantity_unit":"lot"}})
}

fn sell(seq: u64, id: u64) -> Value {
    json!({"type":"new","seq":seq.to_string(),"time_us":"5","command_id":seq.to_string(),
        "order_id":id.to_string(),"side":"sell","price":"100","quantity":"10"})
}

fn batch(events: &[Value]) -> Value {
    json!({"type":"batch","events":events})
}

fn run(mode: &str, frames: &[Value]) -> Vec<Value> {
    let mut input = format!("{}\n", hello(mode));
    for frame in frames {
        input.push_str(&format!("{frame}\n"));
    }
    let mut output = Vec::new();
    serve(input.as_bytes(), &mut output).unwrap();
    let rows: Vec<Value> = output
        .lines()
        .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
        .collect();
    assert_eq!(rows.len(), 1 + frames.len());
    assert_eq!(
        rows[0],
        json!({"type":"ready","reset":true,"durable":false,"protocol":"1",
        "format":"1","rules":"0.2.0","modes":["trades","full","aggregate"]})
    );
    rows
}

#[test]
fn batch_preserves_intermediate_fifo_and_numeric_index() {
    let mut bid = sell(3, 10);
    bid["side"] = json!("buy");
    bid["price"] = json!("99");
    let mut other = bid.clone();
    other["command_id"] = json!("4");
    other["seq"] = json!("4");
    other["price"] = json!("98");
    other["order_id"] = json!("1");
    let response = run(
        "full",
        &[batch(&[sell(1, u64::MAX), sell(2, 2), bid, other])],
    );
    let items = &response[1]["items"];
    assert_eq!(
        items[0]["view"]["active_ids"],
        json!([u64::MAX.to_string()])
    );
    let view = &items[3]["view"];
    assert_eq!(
        view["active_ids"],
        json!(["1", "2", "10", u64::MAX.to_string()])
    );
    assert_eq!(view["asks"][0]["order_id"], u64::MAX.to_string());
    assert_eq!(view["bids"][0]["order_id"], "10");
}

#[test]
fn late_retry_retains_history_without_repeating_effects() {
    let mut buy = sell(2, 30);
    buy["side"] = json!("buy");
    buy["quantity"] = json!("4");
    let cancel = json!({"type":"cancel","seq":"3","command_id":"3","time_us":"5","order_id":"40"});
    let mut retry = buy.clone();
    retry["seq"] = json!("4");
    retry["time_us"] = json!("6");
    let mut retry_cancel = cancel.clone();
    retry_cancel["seq"] = json!("5");
    retry_cancel["time_us"] = json!("6");
    let frames = [
        batch(&[sell(1, 40), buy, cancel]),
        batch(&[retry, retry_cancel]),
    ];
    let full = run("full", &frames);
    let view = &full[2]["items"][0]["view"];
    assert_eq!(view["asks"], json!([]));
    assert_eq!(view["receipt"]["original_seq"], "2");
    assert_eq!(view["receipt"]["trades"][0]["maker"], "40");
    assert_eq!(view["receipt"]["new_trade_count"], "0");
    let receipt = &full[2]["items"][1]["view"]["receipt"];
    assert_eq!(receipt["cancelled"], "6");
    assert_eq!(receipt["newly_cancelled"], "0");
    let trades = run("trades", &frames);
    assert_eq!(trades[1]["items"][1]["view"]["trades"][0]["quantity"], "4");
    assert_eq!(trades[2]["items"][0]["view"], json!({"trades":[]}));
}

#[test]
fn invalid_lots_reach_the_session_and_reserve_command_identity() {
    let mut invalid = sell(1, 40);
    invalid["quantity"] = json!(i64::MIN.to_string());
    let mut conflict = sell(2, 40);
    conflict["command_id"] = json!("1");
    let rows = run("full", &[batch(&[invalid, conflict, sell(3, 40)])]);
    let items = &rows[1]["items"];
    for (i, status) in ["invalid_order", "command_conflict", "accepted"]
        .iter()
        .enumerate()
    {
        assert_eq!(items[i]["view"]["receipt"]["outcome"], *status);
    }
}

#[test]
fn rejects_incompatible_or_partial_handshakes() {
    for (path, value) in [
        ("/protocol", json!(1)),
        ("/mode", json!("depth")),
        ("/mode", json!({"full": null})),
        ("/header/format", json!("2")),
        ("/header/rules", json!("1")),
        ("/header/instrument", json!("")),
        ("/header/quantity_unit", json!("lot2")),
    ] {
        let mut h = hello("full");
        *h.pointer_mut(path).unwrap() = value;
        assert!(input::handshake(h.to_string().as_bytes()).is_err());
    }
    for field in [json!("1"), Value::Null] {
        let mut h = hello("full");
        h["header"]["generator"] = field;
        assert!(input::handshake(h.to_string().as_bytes()).is_err());
    }
}

fn reject_batch(body: &str, mode: &str) {
    let input = format!("{}\n{body}\n", hello(mode));
    let mut output = Vec::new();
    assert!(serve(input.as_bytes(), &mut output).is_err(), "{body}");
    assert_eq!(output.lines().count(), 1, "only ready may be emitted");
}

#[test]
fn malformed_or_unsupported_events_never_publish_a_partial_batch() {
    for (key, value) in [
        ("seq", json!("3")),
        ("time_us", json!("4")),
        ("command_id", json!(2)),
        ("price", json!("-0")),
        ("quantity", json!("9223372036854775808")),
        ("order_id", json!("02")),
        ("side", json!("ask")),
        ("extra", json!("x")),
    ] {
        let mut bad = sell(2, 1);
        bad[key] = value;
        reject_batch(&batch(&[sell(1, 40), bad]).to_string(), "full");
    }
    let amend = json!({"type":"amend_remaining","seq":"2","command_id":"2",
        "order_id":"40","time_us":"5","remaining":"3"});
    reject_batch(&batch(&[sell(1, 40), amend]).to_string(), "full");
    let duplicate = batch(&[sell(1, 1)])
        .to_string()
        .replace("\"seq\":", "\"seq\":\"1\",\"seq\":");
    reject_batch(&duplicate, "full");
    let many: Vec<_> = (1..=65).map(|i| sell(i, i)).collect();
    reject_batch(&batch(&many).to_string(), "trades");
    reject_batch(&batch(&[]).to_string(), "aggregate");
}

#[test]
fn level_overflow_is_specific_to_aggregate() {
    let mut large = sell(1, 1);
    large["quantity"] = json!(i64::MAX.to_string());
    let frame = batch(&[large, sell(2, 2)]);
    reject_batch(&frame.to_string(), "aggregate");
    run("full", &[frame]);
    let rows = run("aggregate", &[batch(&[sell(1, 1), sell(2, 2)])]);
    assert_eq!(
        rows[1]["items"][1]["view"]["asks"],
        json!([{"price":"100","quantity":"20"}])
    );
}

#[test]
fn frame_limit_includes_lf() {
    let mut bytes = vec![b' '; MAX_FRAME + 1];
    let mut line = Vec::new();
    bytes[MAX_FRAME] = b'\n';
    assert!(read_frame(&mut &bytes[..], &mut line).is_err());
    assert!(read_frame(&mut &bytes[1..], &mut line).unwrap());
    assert!(read_frame(&mut &b"{}"[..], &mut line).is_err());
}
