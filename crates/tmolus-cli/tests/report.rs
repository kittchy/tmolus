//! `tmolus report` を binary として動かし、書き出した HTML と終了 code を確かめる。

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

fn repo(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

/// `tmolus report` を examples/ の ref と hyp で動かし、`out` に書き出す。
fn report(out: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tmolus"))
        .arg("report")
        .arg(repo("examples/ref.seglst.json"))
        .arg(repo("examples/hyp.seglst.json"))
        .arg("-o")
        .arg(out)
        .args(args)
        .output()
        .unwrap()
}

/// HTML に埋め込んだ JSON を取り出す。
fn embedded(html: &str) -> Value {
    let start = r#"<script type="application/json" id="tmolus-data">"#;
    let (_, rest) = html.split_once(start).unwrap();
    let (json, _) = rest.split_once("</script>").unwrap();
    serde_json::from_str(json).unwrap()
}

#[test]
fn examples_produce_report() {
    let dir = std::env::temp_dir().join(format!("tmolus-report-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let out = dir.join("report.html");
    let output = report(
        &out,
        &[
            "--metric",
            "cpcer",
            "--title",
            "examples",
            "--language",
            "ja",
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{output:?}");

    let html = fs::read_to_string(&out).unwrap();
    let data = embedded(&html);
    assert_eq!(data["title"], "examples");
    assert_eq!(data["language"], "ja");
    assert_eq!(data["metric"], "cpcer");
    let ids: Vec<&str> = data["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["session_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["mtg-001", "mtg-002"]);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn metric_without_alignment_is_an_argument_error() {
    let out = std::env::temp_dir().join("tmolus-report-unused.html");
    let output = report(&out, &["--metric", "der"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(!out.exists());
}

#[test]
fn second_hyp_produces_comparison() {
    let dir = std::env::temp_dir().join(format!("tmolus-report-b-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let out = dir.join("report.html");
    let output = report(
        &out,
        &[
            repo("examples/ref.seglst.json").to_str().unwrap(),
            "--metric",
            "cpcer",
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let data = embedded(&fs::read_to_string(&out).unwrap());
    // hyp B が ref と同じなので、B の誤りは無く、差は A の誤り率を負にした値になる
    let comparison = &data["comparison"];
    assert_eq!(comparison["total_b"]["errors"], 0);
    let rate_a = data["total"]["rate"].as_f64().unwrap();
    let difference = comparison["difference"].as_f64().unwrap();
    assert!((difference + rate_a).abs() < 1e-12);
    for session in data["sessions"].as_array().unwrap() {
        for row in session["rows"].as_array().unwrap() {
            assert!(row["b_only"].as_array().unwrap().is_empty());
        }
    }
    fs::remove_dir_all(&dir).unwrap();
}
