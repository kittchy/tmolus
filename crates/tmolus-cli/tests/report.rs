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

#[test]
fn der_options_change_the_timeline() {
    let dir = std::env::temp_dir().join(format!("tmolus-report-der-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let out = dir.join("report.html");
    let output = report(&out, &["--metric", "cpcer"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let data = embedded(&fs::read_to_string(&out).unwrap());
    assert!(
        data["der"]["signature"]
            .as_str()
            .unwrap()
            .contains("collar=0.00s")
    );
    let regions = data["sessions"][0]["der"]["regions"].as_array().unwrap();
    assert!(regions.iter().all(|r| r["kind"] != "excluded"));

    let output = report(&out, &["--metric", "cpcer", "--der-collar-width", "0.5"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let data = embedded(&fs::read_to_string(&out).unwrap());
    assert!(
        data["der"]["signature"]
            .as_str()
            .unwrap()
            .contains("collar=0.50s")
    );
    let regions = data["sessions"][0]["der"]["regions"].as_array().unwrap();
    assert!(regions.iter().any(|r| r["kind"] == "excluded"));
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn negative_der_collar_is_an_argument_error() {
    let out = std::env::temp_dir().join("tmolus-report-unused-der.html");
    let output = report(&out, &["--metric", "cpcer", "--der-collar-width", "-1"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(!out.exists());
}

#[test]
fn der_uem_warnings_go_to_stderr() {
    let dir = std::env::temp_dir().join(format!("tmolus-report-uem-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let uem = dir.join("only-001.uem");
    fs::write(&uem, "mtg-001 1 0.0 100.0\n").unwrap();
    let out = dir.join("report.html");
    let output = report(&out, &["--metric", "cpcer", "--uem", uem.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("mtg-002"), "{stderr}");
    let data = embedded(&fs::read_to_string(&out).unwrap());
    assert_eq!(data["warnings"].as_array().unwrap().len(), 1);
    fs::remove_dir_all(&dir).unwrap();
}

/// 16 bit mono・`rate` Hz・`secs` 秒の無音の WAV
fn silent_wav(rate: u32, secs: u32) -> Vec<u8> {
    let data_len = rate * secs * 2;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.resize(out.len() + data_len as usize, 0);
    out
}

#[test]
fn embed_audio_errors_reads_wav_next_to_the_html() {
    let dir = std::env::temp_dir().join(format!("tmolus-report-audio-{}", std::process::id()));
    fs::create_dir_all(dir.join("audio")).unwrap();
    fs::write(dir.join("audio/m.wav"), silent_wav(16_000, 10)).unwrap();
    let seg = |speaker: &str, start: f64, words: &str| {
        format!(
            r#"{{"session_id": "m", "speaker": "{speaker}", "start_time": {start}, "end_time": {}, "words": "{words}", "audio_path": "audio/m.wav"}}"#,
            start + 1.0
        )
    };
    let reference = format!("[{}, {}]", seg("A", 0.0, "はい"), seg("A", 4.0, "共有"));
    let hypothesis = format!("[{}, {}]", seg("x", 0.0, "はい"), seg("x", 4.0, "強要"));
    fs::write(dir.join("ref.seglst.json"), reference).unwrap();
    fs::write(dir.join("hyp.seglst.json"), hypothesis).unwrap();
    let out = dir.join("report.html");

    // 作業 folder が別の所でも、HTML の folder から audio_path を探す
    let output = Command::new(env!("CARGO_BIN_EXE_tmolus"))
        .current_dir(std::env::temp_dir())
        .arg("report")
        .arg(dir.join("ref.seglst.json"))
        .arg(dir.join("hyp.seglst.json"))
        .args(["--metric", "cpcer", "--embed-audio", "errors", "-o"])
        .arg(&out)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let data = embedded(&fs::read_to_string(&out).unwrap());
    let clips = data["sessions"][0]["audio"].as_array().unwrap();
    assert_eq!(clips.len(), 1);
    assert_eq!(clips[0]["path"], "audio/m.wav");
    assert_eq!(clips[0]["start"], 4.0);
    assert_eq!(clips[0]["end"], 5.0);

    // 音声が無ければ実行時の error（1）
    fs::remove_file(dir.join("audio/m.wav")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tmolus"))
        .arg("report")
        .arg(dir.join("ref.seglst.json"))
        .arg(dir.join("hyp.seglst.json"))
        .args(["--metric", "cpcer", "--embed-audio", "errors", "-o"])
        .arg(&out)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("m.wav"));
    fs::remove_dir_all(dir).unwrap();
}
