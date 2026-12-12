//! `tmolus score`：ref と hyp を採点し、表か JSON で出す。

use std::io::Write;
use std::path::PathBuf;

use clap::ValueEnum;
use serde_json::{Value, json};
use tmolus::io::validate::{Side, Warning};
use tmolus::io::{self};
use tmolus::metric::{CpErrorRate, ErrorRate, Metric, SessionScore};
use tmolus::model::Counts;
use tmolus::report::{self, MetricReport, Report, Total, assignment_json, counts_json};
use tmolus::text::{CerSpace, Normalizer};

use clap::CommandFactory;
use clap::error::ErrorKind;

use crate::{Cli, format_from_path};

#[derive(Debug, clap::Args)]
pub struct ScoreArgs {
    /// 正解（ref）の file
    reference: PathBuf,
    /// 推定（hyp）の file
    hypothesis: PathBuf,
    /// 採点する指標。`,` で区切って複数選べる
    #[arg(long, value_enum, value_delimiter = ',', required = true)]
    metrics: Vec<MetricArg>,
    /// text の正規化。`,` で区切って組み合わせられる。適用の順は nfkc、lower、punct で固定
    #[arg(long, value_enum, value_delimiter = ',', default_value = "none")]
    normalizer: Vec<NormalizerArg>,
    /// CER で空白を数えるか
    #[arg(long, value_enum, default_value = "ignore")]
    cer_space: CerSpaceArg,
    /// session ごとの結果も出す
    #[arg(long)]
    per_session: bool,
    /// 出力の形式
    #[arg(long, value_enum, default_value = "table")]
    format: OutputFormat,
}

/// `--metrics` で選べる指標。core に実装があるものだけを並べる。
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum MetricArg {
    Wer,
    Cer,
    Cpwer,
    Cpcer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum NormalizerArg {
    /// 何もしない
    None,
    /// Unicode の NFKC 正規化
    Nfkc,
    /// 小文字化
    Lower,
    /// 句読点（Unicode の General Category が P で始まる文字）を消す
    Punct,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CerSpaceArg {
    Ignore,
    Count,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum OutputFormat {
    Table,
    Json,
}

/// `--normalizer` の値を組み合わせる。`none` を他と一緒に選ぶと、引数の誤りとして 2 で終了する。
pub(crate) fn parse_normalizer(args: &[NormalizerArg]) -> Normalizer {
    if args.len() > 1 && args.contains(&NormalizerArg::None) {
        Cli::command()
            .error(
                ErrorKind::ArgumentConflict,
                "--normalizer: `none` cannot be combined with other normalizers",
            )
            .exit()
    }
    let mut normalizer = Normalizer::NONE;
    for arg in args {
        match arg {
            NormalizerArg::None => {}
            NormalizerArg::Nfkc => normalizer = normalizer.with_nfkc(),
            NormalizerArg::Lower => normalizer = normalizer.with_lower(),
            NormalizerArg::Punct => normalizer = normalizer.with_punct(),
        }
    }
    normalizer
}

/// file を読んで採点し、結果を標準出力に出す。
///
/// 警告は、表では標準 error に、JSON では `warnings` に出す。
pub fn run(args: &ScoreArgs) -> Result<(), Box<dyn std::error::Error>> {
    let normalizer = parse_normalizer(&args.normalizer);
    let ref_format = format_from_path(&args.reference, None);
    let hyp_format = format_from_path(&args.hypothesis, None);
    let reference = io::read_as(&args.reference, ref_format)?;
    let hypothesis = io::read_as(&args.hypothesis, hyp_format)?;

    let cer_space = match args.cer_space {
        CerSpaceArg::Ignore => CerSpace::Ignore,
        CerSpaceArg::Count => CerSpace::Count,
    };
    let mut selected: Vec<MetricArg> = Vec::new();
    for m in &args.metrics {
        if !selected.contains(m) {
            selected.push(*m);
        }
    }
    let metrics: Vec<Box<dyn Metric>> = selected
        .iter()
        .map(|m| -> Box<dyn Metric> {
            match m {
                MetricArg::Wer => Box::new(ErrorRate::wer(normalizer)),
                MetricArg::Cer => Box::new(ErrorRate::cer(normalizer, cer_space)),
                MetricArg::Cpwer => Box::new(CpErrorRate::cpwer(normalizer)),
                MetricArg::Cpcer => Box::new(CpErrorRate::cpcer(normalizer, cer_space)),
            }
        })
        .collect();
    let metrics: Vec<&dyn Metric> = metrics.iter().map(Box::as_ref).collect();

    let report = report::evaluate(&reference, &hypothesis, &metrics)?;
    let output = match args.format {
        OutputFormat::Table => {
            for w in &report.warnings {
                eprintln!("tmolus: warning: {}", warning_message(w));
            }
            to_table(&report, args.per_session)
        }
        OutputFormat::Json => to_json(&report, args.per_session),
    };
    match std::io::stdout().lock().write_all(output.as_bytes()) {
        // `| head` のように読み手が先に閉じたときは、正常に終える
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => {
            Err(format!("cannot write to stdout: {e}").into())
        }
        _ => Ok(()),
    }
}

/// 合計の件数を返す。CLI は DER をまだ選べないので、text の指標だけが来る。
fn total_counts(m: &MetricReport) -> Counts {
    match m.total {
        Total::Text(c) => c,
        Total::Der(_) => unreachable!("the CLI does not offer DER yet"),
    }
}

/// session の件数を返す。CLI は DER をまだ選べないので、text の指標だけが来る。
fn session_counts(score: &SessionScore) -> Counts {
    match score {
        SessionScore::Text(t) => t.counts,
        SessionScore::Der(_) => unreachable!("the CLI does not offer DER yet"),
    }
}

/// 誤り率を百分率の文字列にする。ref が空で率が無いときは `-` にする。
fn format_rate(counts: &Counts) -> String {
    counts
        .rate()
        .map_or_else(|| "-".to_owned(), |r| format!("{:.2}%", r * 100.0))
}

/// 指標ごとの表と、各指標の signature を返す。
fn to_table(report: &Report, per_session: bool) -> String {
    // session の id は全角文字を含みうるので、桁揃えの要らない最後の列に置く
    let mut header = vec!["metric", "rate", "errors", "n", "sub", "del", "ins"];
    if per_session {
        header.push("session");
    }
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut push = |name: &str, session: Option<&str>, c: &Counts| {
        let mut row = vec![
            name.to_owned(),
            format_rate(c),
            c.errors().to_string(),
            c.n.to_string(),
            c.sub.to_string(),
            c.del.to_string(),
            c.ins.to_string(),
        ];
        if let Some(s) = session {
            row.push(s.to_owned());
        }
        rows.push(row);
    };
    for m in &report.metrics {
        push(&m.name, per_session.then_some("(all)"), &total_counts(m));
        if per_session {
            for (id, score) in &m.sessions {
                push(&m.name, Some(id), &session_counts(score));
            }
        }
    }

    let widths: Vec<usize> = (0..header.len())
        .map(|i| {
            rows.iter()
                .map(|r| r[i].len())
                .chain([header[i].len()])
                .max()
                .unwrap_or(0)
        })
        .collect();
    // metric と session は左寄せ、数値の列は右寄せにする
    let last = header.len() - 1;
    let line = |cells: &[&str]| -> String {
        let padded: Vec<String> = cells
            .iter()
            .zip(&widths)
            .enumerate()
            .map(|(i, (cell, w))| {
                if per_session && i == last {
                    return (*cell).to_owned();
                }
                let pad = " ".repeat(w - cell.len());
                if i == 0 {
                    format!("{cell}{pad}")
                } else {
                    format!("{pad}{cell}")
                }
            })
            .collect();
        padded.join("  ").trim_end().to_owned() + "\n"
    };

    let mut out = line(&header);
    for row in &rows {
        let cells: Vec<&str> = row.iter().map(String::as_str).collect();
        out += &line(&cells);
    }
    out += "\n";
    let name_width = report
        .metrics
        .iter()
        .map(|m| m.name.len())
        .max()
        .unwrap_or(0);
    for m in &report.metrics {
        out += &format!("{:name_width$}  {}\n", m.name, m.signature);
    }
    out
}

/// 結果を JSON にする。session ごとの結果は `per_session` のときだけ入れる。
/// cp 系の session には、話者の対応（ref の話者 → hyp の話者）と、余った話者も入れる。
fn to_json(report: &Report, per_session: bool) -> String {
    let metrics: Vec<Value> = report
        .metrics
        .iter()
        .map(|m| {
            let mut obj = serde_json::Map::new();
            obj.insert("name".into(), m.name.clone().into());
            obj.insert("signature".into(), m.signature.clone().into());
            obj.extend(counts_json(&total_counts(m)));
            if per_session {
                let sessions: Vec<Value> = m
                    .sessions
                    .iter()
                    .map(|(id, score)| {
                        let mut s = serde_json::Map::new();
                        s.insert("session_id".into(), id.clone().into());
                        s.extend(counts_json(&session_counts(score)));
                        if let SessionScore::Text(t) = score {
                            if let Some(a) = &t.assignment {
                                s.extend(assignment_json(a));
                            }
                        }
                        Value::Object(s)
                    })
                    .collect();
                obj.insert("sessions".into(), sessions.into());
            }
            Value::Object(obj)
        })
        .collect();
    let warnings: Vec<String> = report.warnings.iter().map(warning_message).collect();
    let value = json!({ "metrics": metrics, "warnings": warnings });
    let mut out = serde_json::to_string_pretty(&value).expect("a JSON value always serializes");
    out.push('\n');
    out
}

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Reference => "ref",
        Side::Hypothesis => "hyp",
    }
}

/// 警告を 1 行の文にする。
fn warning_message(w: &Warning) -> String {
    match w {
        Warning::MissingHypSession { session_id } => {
            format!("session `{session_id}` is not in hyp; scored with an empty hyp")
        }
        Warning::SpeakerOverlap {
            side,
            session_id,
            speaker,
            overlap,
        } => format!(
            "{} session `{session_id}`: utterances of speaker `{speaker}` overlap for {}s",
            side_name(*side),
            overlap.as_secs_f64()
        ),
        Warning::SegmentOverlap { side, session_id } => format!(
            "{} session `{session_id}`: utterances overlap in time, so their order is ambiguous; \
             consider cp metrics",
            side_name(*side)
        ),
    }
}
