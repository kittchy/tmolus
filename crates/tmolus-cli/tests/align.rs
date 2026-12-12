//! `tmolus align` を binary として動かし、出力と終了 code を確かめる。

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "テストの helper では失敗をその場で止めてよい"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name)
}

/// `tmolus align` を、PRD 9 章の例の ref と hyp で動かす。NO_COLOR は外しておく。
fn align(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tmolus"))
        .arg("align")
        .arg(data("align_ref.jsonl"))
        .arg(data("align_hyp.jsonl"))
        .args(args)
        .env_remove("NO_COLOR")
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    String::from_utf8(output.stdout.clone()).unwrap()
}

#[test]
fn prd_example_matches_expected() {
    let output = align(&["--metric", "cpcer"]);
    let expected = fs::read_to_string(data("align_cpcer.txt"))
        .unwrap()
        .replace("{version}", env!("CARGO_PKG_VERSION"));
    assert_eq!(stdout(&output), expected);
    assert!(output.stderr.is_empty(), "{output:?}");
}

#[test]
fn only_errors_and_session() {
    let out = stdout(&align(&[
        "--metric",
        "cer",
        "--only-errors",
        "--session",
        "mtg-001",
    ]));
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines[..3],
        [
            "mtg-001   CER 8.3%   (S 2 / D 0 / I 1 / N 36)",
            " 12.3s A  来週の定例は木曜{+日+}に変更します",
            " 15.1s B  資料は明日までに[共有→強要]しますね",
        ]
    );
    assert!(!out.contains("mtg-002"));
}

#[test]
fn color_follows_flag() {
    let always = stdout(&align(&["--metric", "cpcer", "--color", "always"]));
    assert!(always.contains("\x1b[32m{+日+}\x1b[0m"));
    assert!(always.contains("\x1b[33m[共有→強要]\x1b[0m"));
    assert!(always.contains("\x1b[31m[-はいお願いします-]\x1b[0m"));
    // 出力先が pipe なので、auto では色を付けない
    let auto = stdout(&align(&["--metric", "cpcer"]));
    assert!(!auto.contains('\x1b'));
    let never = stdout(&align(&["--metric", "cpcer", "--color", "never"]));
    assert!(!never.contains('\x1b'));
}

#[test]
fn json_has_positions_and_assignment() {
    let out = stdout(&align(&[
        "--metric",
        "cpcer",
        "--format",
        "json",
        "--only-errors",
    ]));
    let value: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(value["warnings"], Value::Array(vec![]));
    let first = &value["alignments"][0];
    assert_eq!(first["session_id"], "mtg-001");
    assert_eq!(first["metric"], "cpcer");
    assert_eq!(first["assignment"], serde_json::json!({"A": "A", "B": "B"}));
    let ops = first["ops"].as_array().unwrap();
    assert_eq!(ops.len(), 19);
    assert_eq!(
        ops[0],
        serde_json::json!({"op": "ins", "hyp": [0, 8], "hyp_token": "日"})
    );
    assert_eq!(
        ops[3],
        serde_json::json!({"op": "del", "ref": [2, 0], "ref_token": "は"})
    );
    assert_eq!(value["alignments"][1]["ops"], Value::Array(vec![]));
}

#[test]
fn word_tokens_are_joined_with_spaces() {
    let out = stdout(&align(&["--metric", "wer", "--session", "mtg-001"]));
    // 空白で区切っていない text なので、発話 1 つが 1 単語になる
    assert!(out.contains("[来週の定例は木曜に変更します→来週の定例は木曜日に変更します]"));
}

#[test]
fn unknown_session_is_argument_error() {
    let output = align(&["--metric", "cpcer", "--session", "nope"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("session `nope` is not in ref"), "{stderr}");
}

#[test]
fn tcp_metric_with_collar() {
    let output = align(&["--metric", "tcpcer"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let output = align(&["--metric", "cpcer", "--collar", "5"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");

    // PRD 9 章の例は時刻がずれていないので、collar が広ければ cpCER と同じ行になる
    let cp = stdout(&align(&["--metric", "cpcer", "--color", "never"]));
    let tcp = stdout(&align(&[
        "--metric", "tcpcer", "--collar", "5", "--color", "never",
    ]));
    let body = |s: &str| {
        s.lines()
            .filter(|l| !l.contains("tmolus "))
            .map(|l| l.replace("tcpCER", "cpCER"))
            .collect::<Vec<_>>()
    };
    assert_eq!(body(&tcp), body(&cp));
    assert!(tcp.contains("collar=5.0s"), "{tcp}");
}

#[test]
fn lhotse_inputs_give_same_alignment() {
    let run = |reference: &str, hypothesis: &str, extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_tmolus"))
            .arg("align")
            .arg(data(reference))
            .arg(data(hypothesis))
            .args(["--metric", "cpwer", "--format", "json"])
            .args(extra)
            .output()
            .unwrap()
    };
    let jsonl = run("ref.jsonl", "hyp.jsonl", &[]);
    let lhotse = run(
        "ref_lhotse.jsonl",
        "hyp_lhotse.jsonl",
        &["--ref-format", "lhotse", "--hyp-format", "lhotse"],
    );
    assert_eq!(stdout(&lhotse), stdout(&jsonl));
}
