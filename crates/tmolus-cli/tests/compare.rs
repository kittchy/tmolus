//! `tmolus compare` を binary として動かし、出力と終了 code を確かめる。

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

/// test ごとに空の一時 directory を作り、ref・hyp A・hyp B を書く。
fn files(name: &str, a: &str, b: &str) -> (PathBuf, PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("tmolus-compare-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let write = |file: &str, body: &str| {
        let path = dir.join(file);
        fs::write(&path, body).unwrap();
        path
    };
    let reference = "{\"session_id\": \"s1\", \"words\": \"a b c d\"}\n\
                     {\"session_id\": \"s2\", \"words\": \"a b\"}\n\
                     {\"session_id\": \"s3\", \"words\": \"a b c\"}\n";
    (
        write("ref.jsonl", reference),
        write("a.jsonl", a),
        write("b.jsonl", b),
    )
}

fn compare(paths: &(PathBuf, PathBuf, PathBuf), args: &[&str]) -> Output {
    let (r, a, b): (&Path, &Path, &Path) = (&paths.0, &paths.1, &paths.2);
    Command::new(env!("CARGO_BIN_EXE_tmolus"))
        .arg("compare")
        .args([r, a, b])
        .args(args)
        .output()
        .unwrap()
}

fn json(output: &Output) -> Value {
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

const A: &str = "{\"session_id\": \"s1\", \"words\": \"a b x x\"}\n\
                 {\"session_id\": \"s2\", \"words\": \"a\"}\n\
                 {\"session_id\": \"s3\", \"words\": \"x b c\"}\n";
const B: &str = "{\"session_id\": \"s1\", \"words\": \"a b c x\"}\n\
                 {\"session_id\": \"s2\", \"words\": \"a b\"}\n\
                 {\"session_id\": \"s3\", \"words\": \"a b c\"}\n";

#[test]
fn difference_is_b_minus_a_with_interval() {
    let paths = files("diff", A, B);
    let value = json(&compare(&paths, &["--metrics", "wer", "--format", "json"]));
    let m = &value["metrics"][0];
    assert_eq!(m["name"], "wer");
    assert_eq!(m["a"]["errors"], 4);
    assert_eq!(m["b"]["errors"], 1);
    let d = m["difference"].as_f64().unwrap();
    assert!((d - (1.0 / 9.0 - 4.0 / 9.0)).abs() < 1e-12, "{d}");
    assert_eq!(m["interval"]["resamples"], 1000);
    assert_eq!(m["interval"]["seed"], 12345);
    assert!(m["interval"]["high"].as_f64().unwrap() <= 0.0, "{m}");
    assert!(m["a"]["interval"]["low"].is_f64(), "{m}");
    // 同じ種なら同じ区間
    assert_eq!(
        value,
        json(&compare(&paths, &["--metrics", "wer", "--format", "json"]))
    );
}

#[test]
fn same_hyp_gives_zero_interval() {
    let paths = files("same", A, A);
    let value = json(&compare(&paths, &["--metrics", "wer", "--format", "json"]));
    let m = &value["metrics"][0];
    assert_eq!(m["difference"], 0.0);
    assert_eq!(m["interval"]["low"], 0.0);
    assert_eq!(m["interval"]["high"], 0.0);
}

#[test]
fn table_shows_rates_and_difference() {
    let paths = files("table", A, B);
    let output = compare(&paths, &["--metrics", "wer", "--bootstrap", "200"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let out = String::from_utf8(output.stdout).unwrap();
    let mut lines = out.lines();
    assert!(lines.next().unwrap().starts_with("metric"), "{out}");
    let row = lines.next().unwrap();
    assert!(
        row.contains("44.44%") && row.contains("11.11%") && row.contains("-33.33pt"),
        "{out}"
    );
    assert!(
        out.contains("ci: paired percentile bootstrap over sessions, confidence=0.95, resamples=200, seed=12345"),
        "{out}"
    );
}

#[test]
fn session_missing_in_one_hyp_is_named() {
    let only_s1 = "{\"session_id\": \"s1\", \"words\": \"a b c d\"}\n";
    let paths = files("missing", only_s1, B);
    let value = json(&compare(&paths, &["--metrics", "wer", "--format", "json"]));
    let warnings: Vec<&str> = value["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap())
        .collect();
    assert!(
        warnings.contains(&"hyp A: session `s2` is not in hyp; scored with an empty hyp"),
        "{warnings:?}"
    );
    assert!(
        !warnings.iter().any(|w| w.starts_with("hyp B:")),
        "{warnings:?}"
    );
}

#[test]
fn argument_errors_exit_with_2() {
    let paths = files("args", A, B);
    for args in [
        &["--metrics", "wer", "--bootstrap", "0"][..],
        &["--metrics", "wer", "--confidence", "1.5"],
        &["--bootstrap", "10"],
    ] {
        let output = compare(&paths, args);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
    }
}
