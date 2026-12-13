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

/// DD 5.6 の計算例を書いた ref と hyp を一時 directory に置く。
fn der_example(name: &str) -> (PathBuf, PathBuf) {
    let dir = temp_dir(name);
    let reference = dir.join("ref.jsonl");
    let hypothesis = dir.join("hyp.jsonl");
    fs::write(
        &reference,
        "{\"session_id\": \"s\", \"speaker\": \"A\", \"start_time\": 0, \"end_time\": 10}\n\
         {\"session_id\": \"s\", \"speaker\": \"B\", \"start_time\": 10, \"end_time\": 20}\n",
    )
    .unwrap();
    fs::write(
        &hypothesis,
        "{\"session_id\": \"s\", \"speaker\": \"X\", \"start_time\": 0, \"end_time\": 12}\n\
         {\"session_id\": \"s\", \"speaker\": \"Y\", \"start_time\": 12, \"end_time\": 18}\n",
    )
    .unwrap();
    (reference, hypothesis)
}

#[test]
fn der_table_and_json() {
    let (reference, hypothesis) = der_example("der");
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_tmolus"))
            .arg("score")
            .arg(&reference)
            .arg(&hypothesis)
            .args(args)
            .output()
            .unwrap()
    };
    let table = stdout(&run(&["--metrics", "der", "--der-collar-width", "0.5"]));
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(
        table,
        format!(
            "metric    rate  miss    fa  confusion  total\n\
             der     18.42%  1.75  0.00       1.75  19.00\n\
             \n\
             der  DER | collar=0.50s(±0.25s) | overlap=include | uem=extent | tmolus {version}\n"
        )
    );

    let json = stdout(&run(&[
        "--metrics",
        "der",
        "--format",
        "json",
        "--per-session",
    ]));
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    let der = &value["metrics"][0];
    assert_eq!(der["rate"], 0.2);
    assert_eq!(der["miss"], 2.0);
    assert_eq!(der["false_alarm"], 0.0);
    assert_eq!(der["confusion"], 2.0);
    assert_eq!(der["total"], 20.0);
    assert_eq!(der["sessions"][0]["session_id"], "s");
    assert_eq!(der["sessions"][0]["total"], 20.0);
}

#[test]
fn jer_table_and_json() {
    let (reference, hypothesis) = der_example("jer");
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_tmolus"))
            .arg("score")
            .arg(&reference)
            .arg(&hypothesis)
            .args(args)
            .output()
            .unwrap()
    };
    // A と X は誤り 2 秒 / 和 12 秒、B と Y は誤り 4 秒 / 和 10 秒。平均は 28.33%
    let table = stdout(&run(&["--metrics", "der,jer"]));
    let version = env!("CARGO_PKG_VERSION");
    assert!(
        table.contains("metric    rate  speakers\njer     28.33%         2\n"),
        "{table}"
    );
    assert!(
        table.contains(&format!(
            "jer  JER | collar=0.00s(±0.00s) | overlap=include | uem=extent | tmolus {version}\n"
        )),
        "{table}"
    );

    let json = stdout(&run(&[
        "--metrics",
        "jer",
        "--format",
        "json",
        "--per-session",
    ]));
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    let jer = &value["metrics"][0];
    assert_eq!(jer["speaker_count"], 2);
    assert!(jer.get("speakers").is_none());
    let speakers = &jer["sessions"][0]["speakers"];
    assert_eq!(
        speakers[1],
        serde_json::json!({"reference": "B", "hypothesis": "Y", "rate": 0.4, "intersection": 6.0, "union": 10.0})
    );

    // --uem は JER だけを選んでも使える
    let uem = reference.with_file_name("eval.uem");
    fs::write(&uem, "s 1 0 10\n").unwrap();
    let output = run(&["--metrics", "jer", "--uem", uem.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
}

#[test]
fn der_and_text_metrics_get_separate_tables() {
    let output = score(&["--metrics", "wer,der"]);
    let text = stdout(&output);
    let headers: Vec<&str> = text.lines().filter(|l| l.starts_with("metric")).collect();
    assert_eq!(headers.len(), 2, "{text}");
    assert!(headers[1].contains("confusion"), "{text}");
}

#[test]
fn der_argument_errors_exit_with_2() {
    let ref_path = data("ref.jsonl");
    let reference = ref_path.to_str().unwrap();
    let cases: [&[&str]; 3] = [
        &[
            "score",
            reference,
            reference,
            "--metrics",
            "der",
            "--der-collar-width=-1",
        ],
        &[
            "score",
            reference,
            reference,
            "--metrics",
            "der",
            "--der-overlap",
            "skip",
        ],
        // DER は alignment を持たない
        &["align", reference, reference, "--metric", "der"],
    ];
    for args in cases {
        let output = Command::new(env!("CARGO_BIN_EXE_tmolus"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
    }
}

#[test]
fn der_arguments_are_checked_only_for_der() {
    let output = score(&["--metrics", "wer", "--der-collar-width=-1"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
}

#[test]
fn tcp_metrics_need_collar() {
    let output = score(&["--metrics", "tcpwer"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("requires collar"), "{stderr}");

    let output = score(&["--metrics", "tcpwer", "--collar", "-1"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");

    // tcp 系を選ばずに --collar を渡すと、DER の collar との取り違えとして 2 で終了する
    let output = score(&["--metrics", "wer", "--collar", "5"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");

    let output = score(&[
        "--metrics",
        "cpwer,tcpwer",
        "--collar",
        "5",
        "--format",
        "json",
        "--per-session",
    ]);
    let value: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    let cpwer = &value["metrics"][0];
    let tcpwer = &value["metrics"][1];
    assert_eq!(tcpwer["name"], "tcpwer");
    assert!(
        tcpwer["signature"]
            .as_str()
            .unwrap()
            .contains("| collar=5.0s |")
    );
    // 時刻のずれが collar より小さいので cpWER と同じ件数になる
    assert_eq!(tcpwer["errors"], cpwer["errors"]);
    assert_eq!(
        tcpwer["sessions"][0]["assignment"],
        cpwer["sessions"][0]["assignment"]
    );
}

#[test]
fn der_with_uem_scores_only_inside_intervals() {
    let (reference, hypothesis) = der_example("der-uem");
    let uem = reference.with_file_name("eval.uem");
    // 発話は UEM の端（5 秒と 15 秒）で切れる。other は ref に無い session
    fs::write(&uem, ";; comment\ns 1 5 15\nother 1 0 1\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tmolus"))
        .arg("score")
        .arg(&reference)
        .arg(&hypothesis)
        .args(["--metrics", "der", "--format", "json", "--uem"])
        .arg(&uem)
        .output()
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    let der = &value["metrics"][0];
    assert_eq!(der["total"], 10.0);
    assert_eq!(der["confusion"], 2.0);
    assert_eq!(der["miss"], 0.0);
    assert_eq!(der["rate"], 0.2);
    assert!(
        der["signature"].as_str().unwrap().contains("| uem=given |"),
        "{der}"
    );
    assert_eq!(
        value["warnings"],
        serde_json::json!(["session `other` is in UEM but not in ref; ignored"])
    );
}

#[test]
fn uem_errors() {
    let (reference, hypothesis) = der_example("uem-errors");
    let uem = reference.with_file_name("bad.uem");
    fs::write(&uem, "s 1 5\n").unwrap();
    let run = |metrics: &str| {
        Command::new(env!("CARGO_BIN_EXE_tmolus"))
            .arg("score")
            .arg(&reference)
            .arg(&hypothesis)
            .args(["--metrics", metrics, "--uem"])
            .arg(&uem)
            .output()
            .unwrap()
    };
    // 形式の誤りは実行時の error
    let output = run("der");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("bad.uem line 1: "), "{stderr}");
    // DER を選ばずに --uem を渡すのは引数の誤り
    assert_eq!(run("wer").status.code(), Some(2));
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
        .args([
            "--metrics",
            "wer,cpwer,tcpwer",
            "--collar",
            "5",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    let json: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    // WER は置換 1（b→x）。cpWER は A と spk1 が対応し、B の 2 語が削除、spk1 の d e が挿入になる
    let (wer, cpwer, tcpwer) = (
        &json["metrics"][0],
        &json["metrics"][1],
        &json["metrics"][2],
    );
    // CTM の 1 行は 1 発話として推定するので、単語ごとの時刻（timing=word）にはしない
    let signature = tcpwer["signature"].as_str().unwrap();
    assert!(
        signature.contains("| timing=ref:segment,hyp:segment |"),
        "{signature}"
    );
    // 時刻のずれは collar 5 秒より小さいので cpWER と同じ件数になる
    assert_eq!(tcpwer["errors"], cpwer["errors"], "{json}");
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

#[test]
fn rttm_is_scored_with_der_and_warns_skipped_lines() {
    let dir = temp_dir("rttm-der");
    let reference = dir.join("ref.rttm");
    fs::write(
        &reference,
        "SPKR-INFO s 1 <NA> <NA> <NA> unknown A <NA> <NA>\n\
         SPEAKER s 1 0 10 <NA> <NA> A <NA> <NA>\n",
    )
    .unwrap();
    let hypothesis = dir.join("hyp.rttm");
    fs::write(&hypothesis, "SPEAKER s 1 0 8 <NA> <NA> x <NA> <NA>\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tmolus"))
        .arg("score")
        .arg(&reference)
        .arg(&hypothesis)
        .args(["--metrics", "der", "--format", "json"])
        .output()
        .unwrap();
    let json: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    // ref 10 秒のうち hyp が覆わない 2 秒が miss
    assert_eq!(json["metrics"][0]["miss"], 2.0, "{json}");
    let warnings = json["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{json}");
    assert!(
        warnings[0]
            .as_str()
            .unwrap()
            .contains("skipped 1 RTTM line(s)"),
        "{json}"
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn bootstrap_adds_interval_and_is_reproducible() {
    let args = ["--metrics", "wer", "--bootstrap", "200", "--format", "json"];
    let first = stdout(&score(&args));
    assert_eq!(first, stdout(&score(&args)));
    let value: serde_json::Value = serde_json::from_str(&first).unwrap();
    let interval = &value["metrics"][0]["interval"];
    assert_eq!(interval["resamples"], 200);
    assert_eq!(interval["seed"], 12345);
    assert_eq!(interval["confidence"], 0.95);
    let (low, high) = (
        interval["low"].as_f64().unwrap(),
        interval["high"].as_f64().unwrap(),
    );
    assert!(low <= 4.0 / 7.0 && 4.0 / 7.0 <= high, "{interval}");

    let table = stdout(&score(&["--metrics", "wer", "--bootstrap", "200"]));
    assert!(table.lines().next().unwrap().contains("ci"), "{table}");
    assert!(
        table.contains(
            "ci: percentile bootstrap over sessions, confidence=0.95, resamples=200, seed=12345"
        ),
        "{table}"
    );
}

#[test]
fn bootstrap_without_flag_leaves_output_unchanged() {
    let output = score(&["--metrics", "wer,cer"]);
    assert_eq!(stdout(&output), expected("score_table.txt"));
}

#[test]
fn bootstrap_with_one_session_warns() {
    let dir = temp_dir("bootstrap-one");
    let reference = dir.join("ref.jsonl");
    let hypothesis = dir.join("hyp.jsonl");
    fs::write(&reference, r#"{"session_id": "s", "words": "a b"}"#).unwrap();
    fs::write(&hypothesis, r#"{"session_id": "s", "words": "a c"}"#).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tmolus"))
        .args([
            "score",
            "--metrics",
            "wer",
            "--bootstrap",
            "100",
            "--format",
            "json",
        ])
        .arg(&reference)
        .arg(&hypothesis)
        .output()
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(
        value["metrics"][0]["interval"]["low"],
        serde_json::Value::Null
    );
    assert!(
        value["warnings"][0]
            .as_str()
            .unwrap()
            .contains("at least 2 sessions"),
        "{value}"
    );
}

#[test]
fn bootstrap_argument_errors_exit_with_2() {
    for args in [
        &["--metrics", "wer", "--seed", "1"][..],
        &["--metrics", "wer", "--confidence", "0.9"],
        &["--metrics", "wer", "--bootstrap", "0"],
        &["--metrics", "wer", "--bootstrap", "10", "--confidence", "1"],
        &["--metrics", "wer", "--bootstrap", "4294967295"],
    ] {
        let output = score(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
    }
}
