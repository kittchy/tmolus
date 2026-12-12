//! `tmolus score` を binary として動かし、出力と終了 code を確かめる。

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

/// 期待する出力を読む。signature の version は `{version}` と書いてあるので置き換える。
fn expected(name: &str) -> String {
    fs::read_to_string(data(name))
        .unwrap()
        .replace("{version}", env!("CARGO_PKG_VERSION"))
}

/// test ごとに空の一時 directory を作る。
fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tmolus-score-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn score(args: &[&str]) -> Output {
    let reference = data("ref.jsonl");
    let hypothesis = data("hyp.jsonl");
    Command::new(env!("CARGO_BIN_EXE_tmolus"))
        .arg("score")
        .arg(reference)
        .arg(hypothesis)
        .args(args)
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    String::from_utf8(output.stdout.clone()).unwrap()
}

#[test]
fn table_matches_expected() {
    let output = score(&["--metrics", "wer,cer"]);
    assert_eq!(stdout(&output), expected("score_table.txt"));
    assert!(output.stderr.is_empty(), "{output:?}");
}

#[test]
fn per_session_table_matches_expected() {
    let output = score(&[
        "--metrics",
        "wer,cer",
        "--normalizer",
        "nfkc",
        "--cer-space",
        "count",
        "--per-session",
    ]);
    assert_eq!(stdout(&output), expected("score_per_session.txt"));
}

#[test]
fn json_matches_expected() {
    let output = score(&["--metrics", "wer,cer", "--format", "json", "--per-session"]);
    assert_eq!(stdout(&output), expected("score.json"));
}

#[test]
fn repeated_metric_is_scored_once() {
    let output = score(&["--metrics", "wer,cer", "--metrics", "wer"]);
    assert_eq!(stdout(&output), expected("score_table.txt"));
}

#[test]
fn warnings_go_to_stderr() {
    let dir = temp_dir("warning");
    let hyp = dir.join("hyp.jsonl");
    // mtg-002 を hyp から除く
    let text = fs::read_to_string(data("hyp.jsonl")).unwrap();
    let lines: Vec<&str> = text.lines().filter(|l| !l.contains("mtg-002")).collect();
    fs::write(&hyp, lines.join("\n")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tmolus"))
        .arg("score")
        .arg(data("ref.jsonl"))
        .arg(&hyp)
        .args(["--metrics", "wer"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(
        stderr,
        "tmolus: warning: session `mtg-002` is not in hyp; scored with an empty hyp\n"
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn missing_key_names_metric_and_key() {
    let dir = temp_dir("missing-key");
    let hyp = dir.join("hyp.jsonl");
    fs::write(&hyp, "{\"session_id\": \"mtg-001\"}\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tmolus"))
        .arg("score")
        .arg(data("ref.jsonl"))
        .arg(&hyp)
        .args(["--metrics", "cer"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "tmolus: metric `cer` requires key `words`\n"
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn cp_metrics_report_the_speaker_assignment() {
    let dir = temp_dir("cp");
    let hyp = dir.join("hyp.jsonl");
    // hyp の話者の名前を A → y、B → x に付け替える
    let text = fs::read_to_string(data("hyp.jsonl"))
        .unwrap()
        .replace("\"speaker\": \"A\"", "\"speaker\": \"y\"")
        .replace("\"speaker\": \"B\"", "\"speaker\": \"x\"");
    fs::write(&hyp, text).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tmolus"))
        .arg("score")
        .arg(data("ref.jsonl"))
        .arg(&hyp)
        .args([
            "--metrics",
            "wer,cpwer",
            "--format",
            "json",
            "--per-session",
        ])
        .output()
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    let wer = &value["metrics"][0];
    let cpwer = &value["metrics"][1];
    assert_eq!(cpwer["name"], "cpwer");
    // 話者の名前が違っても、対応を取るので WER と同じ件数になる
    assert_eq!(cpwer["errors"], wer["errors"]);
    assert_eq!(cpwer["n"], wer["n"]);
    let session = &cpwer["sessions"][0];
    assert_eq!(session["session_id"], "mtg-001");
    assert_eq!(
        session["assignment"],
        serde_json::json!({"A": "y", "B": "x"})
    );
    assert_eq!(session["unmatched_ref"], serde_json::json!([]));
    assert_eq!(session["unmatched_hyp"], serde_json::json!([]));
    assert!(wer["sessions"][0].get("assignment").is_none());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn normalizers_combine_in_fixed_order() {
    let dir = temp_dir("normalizer");
    let reference = dir.join("ref.jsonl");
    let hyp = dir.join("hyp.jsonl");
    fs::write(
        &reference,
        "{\"session_id\": \"s\", \"words\": \"Hello, ＷＯＲＬＤ.\"}\n",
    )
    .unwrap();
    fs::write(
        &hyp,
        "{\"session_id\": \"s\", \"words\": \"hello world\"}\n",
    )
    .unwrap();
    let run = |normalizer: &str| -> serde_json::Value {
        let output = Command::new(env!("CARGO_BIN_EXE_tmolus"))
            .arg("score")
            .arg(&reference)
            .arg(&hyp)
            .args(["--metrics", "wer", "--format", "json"])
            .args(["--normalizer", normalizer])
            .output()
            .unwrap();
        serde_json::from_str(&stdout(&output)).unwrap()
    };

    let none = run("none");
    assert_eq!(none["metrics"][0]["errors"], 2);

    // 指定の順に依らず nfkc → lower → punct の順に適用し、signature もその順に出す
    let all = run("punct,lower,nfkc");
    let wer = &all["metrics"][0];
    assert_eq!(wer["errors"], 0);
    assert_eq!(
        wer["signature"],
        format!(
            "WER | tok=word | norm=nfkc+lower+punct | tmolus {}",
            env!("CARGO_PKG_VERSION")
        )
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn argument_errors_exit_with_2() {
    let ref_path = data("ref.jsonl");
    let reference = ref_path.to_str().unwrap();
    let cases: [&[&str]; 7] = [
        // --metrics が無い
        &["score", reference, reference],
        // まだ実装していない指標
        &["score", reference, reference, "--metrics", "tcpwer"],
        &[
            "score",
            reference,
            reference,
            "--metrics",
            "wer",
            "--format",
            "csv",
        ],
        // 拡張子から形式が決まらない
        &["score", reference, "hyp.txt", "--metrics", "wer"],
        &["score", reference, "hyp.jsonl.gz", "--metrics", "wer"],
        // none は他の normalizer と組み合わせられない
        &[
            "score",
            reference,
            reference,
            "--metrics",
            "wer",
            "--normalizer",
            "none,lower",
        ],
        // 未対応の normalizer
        &[
            "score",
            reference,
            reference,
            "--metrics",
            "wer",
            "--normalizer",
            "upper",
        ],
    ];
    for args in cases {
        let output = Command::new(env!("CARGO_BIN_EXE_tmolus"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn lhotse_inputs_are_read_with_format_flags() {
    let output = Command::new(env!("CARGO_BIN_EXE_tmolus"))
        .arg("score")
        .arg(data("ref_lhotse.jsonl"))
        .arg(data("hyp_lhotse.jsonl"))
        .args([
            "--ref-format",
            "lhotse",
            "--hyp-format",
            "lhotse",
            "--metrics",
            "wer,cer",
        ])
        .output()
        .unwrap();
    assert_eq!(stdout(&output), expected("score_table.txt"));
}

#[test]
fn lhotse_without_format_flag_suggests_lhotse() {
    let output = Command::new(env!("CARGO_BIN_EXE_tmolus"))
        .arg("score")
        .arg(data("ref_lhotse.jsonl"))
        .arg(data("hyp.jsonl"))
        .args(["--metrics", "wer"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("format `lhotse`"), "{stderr}");
}

#[test]
fn unknown_format_flag_exits_with_2() {
    let output = score(&["--metrics", "wer", "--hyp-format", "xml"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
}

#[test]
fn format_hint_lists_values_only_when_extension_is_unknown() {
    let hyp = data("hyp.jsonl");
    let run = |reference: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_tmolus"))
            .args(["score", reference])
            .arg(&hyp)
            .args(["--metrics", "wer"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        String::from_utf8(output.stderr).unwrap()
    };
    let unknown = run("ref.txt");
    assert!(
        unknown.contains(
            "use --ref-format seglst, --ref-format jsonl, --ref-format stm, --ref-format rttm, \
             --ref-format ctm or --ref-format lhotse"
        ),
        "{unknown}"
    );
    let gzip = run("ref.jsonl.gz");
    assert!(gzip.contains("decompress it first"), "{gzip}");
}

#[test]
fn stm_ref_and_ctm_hyp_are_scored() {
    let dir = temp_dir("stm-ctm");
    let reference = dir.join("ref.stm");
    fs::write(&reference, ";; ref\nmtg 1 A 0 2 a b c\nmtg 1 B 2.5 4 d e\n").unwrap();
    // CTM は 1 file 1 話者。話者は file 名から拡張子を除いた spk1
    let hypothesis = dir.join("spk1.ctm");
    fs::write(
        &hypothesis,
        "mtg 1 0.1 0.3 a 0.9\nmtg 1 0.5 0.3 x\nmtg 1 1.0 0.3 c\nmtg 1 2.6 0.3 d\nmtg 1 3.0 0.3 e\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tmolus"))
        .arg("score")
        .arg(&reference)
        .arg(&hypothesis)
        .args(["--metrics", "wer,cpwer", "--format", "json"])
        .output()
        .unwrap();
    let json: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    // WER は置換 1（b→x）。cpWER は A と spk1 が対応し、B の 2 語が削除、spk1 の d e が挿入になる
    let (wer, cpwer) = (&json["metrics"][0], &json["metrics"][1]);
    assert_eq!(
        (&wer["errors"], &wer["n"]),
        (&1.into(), &5.into()),
        "{json}"
    );
    assert_eq!(cpwer["errors"], 5, "{json}");
    assert_eq!(cpwer["deletions"], 2, "{json}");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn rttm_has_no_words_for_text_metrics() {
    let dir = temp_dir("rttm");
    let hyp = dir.join("hyp.rttm");
    fs::write(&hyp, "SPEAKER mtg-001 1 0 2 <NA> <NA> A <NA> <NA>\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tmolus"))
        .arg("score")
        .arg(data("ref.jsonl"))
        .arg(&hyp)
        .args(["--metrics", "wer"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "tmolus: metric `wer` requires key `words`\n"
    );
    fs::remove_dir_all(&dir).unwrap();
}
