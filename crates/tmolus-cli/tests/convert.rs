//! `tmolus convert` を binary として動かし、出力と終了 code を確かめる。

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "テストの helper では失敗をその場で止めてよい"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name)
}

/// test ごとに空の一時 directory を作る。
fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tmolus-cli-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn tmolus(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tmolus"))
        .args(args)
        .output()
        .unwrap()
}

fn path_str(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn jsonl_to_seglst_matches_expected() {
    let dir = temp_dir("to-seglst");
    let out = dir.join("out.seglst.json");
    let output = tmolus(&["convert", path_str(&data("input.jsonl")), path_str(&out)]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        fs::read_to_string(&out).unwrap(),
        fs::read_to_string(data("expected.seglst.json")).unwrap()
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn seglst_to_jsonl_matches_expected() {
    let dir = temp_dir("to-jsonl");
    let out = dir.join("out.jsonl");
    let output = tmolus(&[
        "convert",
        path_str(&data("expected.seglst.json")),
        path_str(&out),
    ]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        fs::read_to_string(&out).unwrap(),
        fs::read_to_string(data("expected.jsonl")).unwrap()
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn format_flags_override_extension() {
    let dir = temp_dir("flags");
    let input = dir.join("in.txt");
    fs::copy(data("input.jsonl"), &input).unwrap();
    let out = dir.join("out.txt");
    let output = tmolus(&[
        "convert",
        path_str(&input),
        path_str(&out),
        "--from",
        "jsonl",
        "--to",
        "seglst",
    ]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        fs::read_to_string(&out).unwrap(),
        fs::read_to_string(data("expected.seglst.json")).unwrap()
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn runtime_errors_exit_with_1() {
    let dir = temp_dir("runtime-error");
    let missing = dir.join("missing.jsonl");
    let out = dir.join("out.jsonl");
    let output = tmolus(&["convert", path_str(&missing), path_str(&out)]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.starts_with("tmolus: format error:"), "{stderr}");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn argument_errors_exit_with_2() {
    let cases: [&[&str]; 8] = [
        &[],
        &["convert", "a.jsonl"],
        &["convert", "a.jsonl", "b.jsonl", "--to", "xml"],
        // 拡張子から形式が決まらない
        &["convert", "a.jsonl", "b.txt"],
        &["convert", "a.txt", "b.jsonl"],
        // まだ対応していない形式
        &["convert", "a.jsonl", "b.stm"],
        // Lhotse は読むだけ
        &["convert", "a.jsonl", "b.jsonl", "--to", "lhotse"],
        // 知らない形式の名前
        &["convert", "a.jsonl", "b.jsonl", "--from", "supervisions"],
    ];
    for args in cases {
        assert_eq!(tmolus(args).status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn validation_errors_exit_with_1_and_write_nothing() {
    let dir = temp_dir("validation-error");
    let end_before_start = concat!(
        r#"{"session_id": "s", "speaker": "A", "start_time": 2.0, "end_time": 1.0, "words": "a"}"#,
        "\n"
    );
    let too_many_speakers: String = (0..21)
        .map(|i| format!("{{\"session_id\": \"s\", \"speaker\": \"S{i}\", \"words\": \"a\"}}\n"))
        .collect();
    for (name, body, needle) in [
        ("end", end_before_start.to_string(), "before start_time"),
        ("speakers", too_many_speakers, "21 speakers"),
    ] {
        let input = dir.join(format!("{name}.jsonl"));
        fs::write(&input, body).unwrap();
        let out = dir.join(format!("{name}.seglst.json"));
        let output = tmolus(&["convert", path_str(&input), path_str(&out)]);
        assert_eq!(output.status.code(), Some(1), "{name}: {output:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains(needle), "{name}: {stderr}");
        assert!(!out.exists(), "{name}: output must not be written");
    }
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn speaker_overlap_warns_and_still_converts() {
    let dir = temp_dir("overlap-warning");
    let input = dir.join("in.jsonl");
    fs::write(
        &input,
        concat!(
            r#"{"session_id": "s", "speaker": "A", "start_time": 0.0, "end_time": 2.0, "words": "a"}"#,
            "\n",
            r#"{"session_id": "s", "speaker": "A", "start_time": 1.5, "end_time": 3.0, "words": "b"}"#,
            "\n"
        ),
    )
    .unwrap();
    let out = dir.join("out.seglst.json");
    let output = tmolus(&["convert", path_str(&input), path_str(&out)]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(
        stderr,
        "tmolus: warning: session `s`: utterances of speaker `A` overlap for 0.5s\n"
    );
    assert!(out.exists());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn lhotse_to_seglst_keeps_lhotse_keys() {
    let dir = temp_dir("from-lhotse");
    let out = dir.join("out.seglst.json");
    let output = tmolus(&[
        "convert",
        path_str(&data("ref_lhotse.jsonl")),
        path_str(&out),
        "--from",
        "lhotse",
    ]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        fs::read_to_string(&out).unwrap(),
        fs::read_to_string(data("ref_lhotse.seglst.json")).unwrap()
    );
    fs::remove_dir_all(&dir).unwrap();
}
