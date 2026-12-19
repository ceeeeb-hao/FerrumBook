use std::process::{Command, Output};

fn invoke(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ferrumbook"))
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap()
}

fn report(args: &[&str]) -> String {
    let out = invoke(args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn summary_positions_are_numeric_and_full_run_is_repeatable() {
    let json = report(&["--format", "json"]);
    assert_eq!(json, report(&["docs/priority.csv", "--format", "json"]));
    assert!(json.contains(r#""firstState":4,"firstQueue":4,"firstTrade":6"#));
    assert!(json.contains(r#""source":4,"retry":true"#));
    assert!(json.contains(r#""verdict":"minimum_witness""#));
    let html = report(&["--format", "html"]);
    assert!(html.contains(&json));
    assert!(!html.contains("__REPORT__"));
}

#[test]
fn passive_order_timeline_includes_the_position_change() {
    let text = report(&["--order", "30"]);
    assert!(text.contains("c4  Amend #40"));
    assert!(text.contains("ReductionRequeued"));
    assert!(text.contains("maker #30 x 1"));
    assert!(!text.contains("c1  Sell #40"));
    let first = report(&["--order", "40"]);
    assert!(first.contains("retry of 4 / Accepted, no new effects"));
    assert!(!first.contains("c2  Sell #30"));
}

#[test]
fn bounds_and_prefix_are_independent_of_recorded_fills() {
    let deep = report(&["docs/deep.csv", "--max-lots", "5"]);
    assert!(deep.contains("no_difference_within_bound"));
    assert!(deep.contains("maker #90 x 5"));
    assert!(report(&["docs/deep.csv"]).contains("Tested 6 at 100"));
    let early = report(&["--after", "2"]);
    assert!(early.contains("First fill difference 6"));
    assert!(early.contains("no_difference_within_bound"));
}

#[test]
fn errors_do_not_emit_partial_reports_or_overwrite_files() {
    for args in [
        &["--after", "0"][..],
        &["--after", "7"],
        &["--max-lots", "-1"],
        &["--order", "99"],
        &["--format", "pdf"],
        &["--no-trace", "--format", "html"],
        &["README.md"],
    ] {
        let result = invoke(args);
        assert_eq!(result.status.code(), Some(2), "{args:?}");
        assert!(!result.stderr.is_empty());
        assert!(result.stdout.is_empty());
    }
    let output = report(&["--no-trace"]);
    assert_eq!(output.matches("processed 6 inputs").count(), 2);
    assert!(!output.contains("Synthetic"));
    let dest = std::env::temp_dir().join(format!("ferrumbook-{}-report.json", std::process::id()));
    let args = ["--format", "json", "--out", dest.to_str().unwrap()];
    assert_eq!(report(&args), "");
    assert_eq!(invoke(&args).status.code(), Some(2));
    assert_eq!(
        std::fs::read_to_string(&dest).unwrap(),
        report(&["--format", "json"])
    );
    std::fs::remove_file(dest).unwrap();
}
