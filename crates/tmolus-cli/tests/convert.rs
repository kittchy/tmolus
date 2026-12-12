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
    let cases: [&[&str]; 10] = [
        &[],
        &["convert", "a.jsonl"],
        &["convert", "a.jsonl", "b.jsonl", "--to", "xml"],
        // 拡張子から形式が決まらない
        &["convert", "a.jsonl", "b.txt"],
        &["convert", "a.txt", "b.jsonl"],
        &["convert", "a.jsonl.gz", "b.jsonl"],
        // CTM は書かない
        &["convert", "a.jsonl", "b.ctm"],
        &["convert", "a.jsonl", "b.jsonl", "--to", "ctm"],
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
fn stm_rttm_ctm_convert_to_seglst() {
    let dir = temp_dir("text-formats");
    let cases = [
        (
            "ref.stm",
            "s 1 A 0.5 1.25 hello  world\n",
            r#"[{"session_id": "s", "speaker": "A", "start_time": 0.5, "end_time": 1.25,
                 "words": "hello  world", "channel": "1"}]"#,
        ),
        (
            "ref.rttm",
            "SPKR-INFO s 1 <NA> <NA> <NA> unknown A <NA> <NA>\n\
             SPEAKER s 2 0.5 0.75 <NA> <NA> A <NA> <NA>\n",
            r#"[{"session_id": "s", "speaker": "A", "start_time": 0.5, "end_time": 1.25,
                 "channel": "2"}]"#,
        ),
        (
            "spk1.ctm",
            "s 1 0.5 0.75 hello 0.9\n",
            r#"[{"session_id": "s", "speaker": "spk1", "start_time": 0.5, "end_time": 1.25,
                 "words": "hello", "channel": "1", "confidence": "0.9"}]"#,
        ),
    ];
    for (name, body, expected) in cases {
        let input = dir.join(name);
        fs::write(&input, body).unwrap();
        let out = dir.join(format!("{name}.seglst.json"));
        let output = tmolus(&["convert", path_str(&input), path_str(&out)]);
        assert_eq!(output.status.code(), Some(0), "{name}: {output:?}");
        let got: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&out).unwrap()).unwrap();
        let expected: serde_json::Value = serde_json::from_str(expected).unwrap();
        assert_eq!(got, expected, "{name}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        if name.ends_with(".rttm") {
            assert!(stderr.contains("skipped 1 RTTM line(s)"), "{stderr}");
        } else {
            assert_eq!(stderr, "", "{name}");
        }
    }
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn gz_input_suggests_decompressing() {
    let output = tmolus(&["convert", "a.jsonl.gz", "b.jsonl"]);
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("decompress it first"), "{stderr}");
}

#[test]
fn seglst_converts_to_stm_and_rttm() {
    let dir = temp_dir("to-text-formats");
    let input = dir.join("in.jsonl");
    fs::write(
        &input,
        "{\"session_id\": \"s\", \"speaker\": \"A\", \"start_time\": 0.5, \"end_time\": 1.25, \"words\": \"a b\"}\n",
    )
    .unwrap();
    for (name, expected) in [
        ("out.stm", "s 1 A 0.5 1.25 a b\n"),
        ("out.rttm", "SPEAKER s 1 0.5 0.75 <NA> <NA> A <NA> <NA>\n"),
    ] {
        let out = dir.join(name);
        let output = tmolus(&["convert", path_str(&input), path_str(&out)]);
        assert_eq!(output.status.code(), Some(0), "{name}: {output:?}");
        assert_eq!(fs::read_to_string(&out).unwrap(), expected, "{name}");
    }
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
