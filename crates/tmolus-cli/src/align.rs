//! `tmolus align`：ref と hyp の alignment を、発話ごとの行か JSON で出す。

use std::io::{IsTerminal, Write};
use std::path::PathBuf;

use clap::error::ErrorKind;
use clap::{CommandFactory, ValueEnum};
use serde_json::{Value, json};
use tmolus::align::{AlignedOp, AlignedToken, Line, SessionAlignment};
use tmolus::io;
use tmolus::metric::{CpErrorRate, ErrorRate, Metric};
use tmolus::model::Counts;
use tmolus::report::{self, AlignReport, alignment_json};
use tmolus::text::CerSpace;

use crate::score::{CerSpaceArg, NormalizerArg, check_collar, parse_normalizer, tcp_metric};
use crate::{Cli, ReadFormatArg, read_format, warning_message};

#[derive(Debug, clap::Args)]
pub struct AlignArgs {
    #[command(flatten)]
    input: AlignInput,
    /// この session だけを出す
    #[arg(long)]
    session: Option<String>,
    /// 誤りを含む行（JSON では誤りの操作）だけを出す
    #[arg(long)]
    only_errors: bool,
    /// 色を付けるか。auto は端末に出すときだけ付け、環境変数 NO_COLOR があれば付けない
    #[arg(long, value_enum, default_value = "auto")]
    color: ColorArg,
    /// 出力の形式
    #[arg(long, value_enum, default_value = "text")]
    format: OutputFormat,
}

/// alignment を求めるための入力と設定。`align` と `report` で共有する。
#[derive(Debug, clap::Args)]
pub(crate) struct AlignInput {
    /// 正解（ref）の file
    reference: PathBuf,
    /// 推定（hyp）の file
    hypothesis: PathBuf,
    /// ref の形式。省略すると拡張子で決める
    #[arg(long, value_enum)]
    ref_format: Option<ReadFormatArg>,
    /// hyp の形式。省略すると拡張子で決める
    #[arg(long, value_enum)]
    hyp_format: Option<ReadFormatArg>,
    /// alignment を求める指標
    #[arg(long, value_enum)]
    metric: AlignMetricArg,
    /// text の正規化。`,` で区切って組み合わせられる。適用の順は nfkc、lower、punct で固定
    #[arg(long, value_enum, value_delimiter = ',', default_value = "none")]
    normalizer: Vec<NormalizerArg>,
    /// CER で空白を数えるか
    #[arg(long, value_enum, default_value = "ignore")]
    cer_space: CerSpaceArg,
    /// tcp 系で hyp の token の時刻を前後に広げる秒数。tcp 系を選んだときは必須
    #[arg(long)]
    collar: Option<f64>,
}

/// `--metric` で選べる指標。alignment を持つ text の指標だけを並べる。
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum AlignMetricArg {
    Wer,
    Cer,
    Cpwer,
    Cpcer,
    Tcpwer,
    Tcpcer,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ColorArg {
    Auto,
    Always,
    Never,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum OutputFormat {
    Text,
    Json,
}

/// file を読んで alignment を求め、標準出力に出す。
///
/// 警告は、text では標準 error に、JSON では `warnings` に出す。
pub fn run(args: &AlignArgs) -> Result<(), Box<dyn std::error::Error>> {
    let (report, words) = load_and_align(&args.input, args.session.as_deref())?;
    let output = match args.format {
        OutputFormat::Text => {
            for w in &report.warnings {
                eprintln!("tmolus: warning: {}", warning_message(w, true));
            }
            let style = Style {
                color: use_color(args.color),
                separator: if words { " " } else { "" },
            };
            to_text(&report, args.only_errors, style)
        }
        OutputFormat::Json => to_json(&report, args.only_errors)?,
    };
    match std::io::stdout().lock().write_all(output.as_bytes()) {
        // `| head` のように読み手が先に閉じたときは、正常に終える
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => {
            Err(format!("cannot write to stdout: {e}").into())
        }
        _ => Ok(()),
    }
}

/// file を読んで alignment を求める。読み込みの警告は結果の `warnings` の先頭に入れる。
/// 単語の指標なら 2 つ目の値が `true`。
///
/// ref に無い session を `session` に渡したときと、引数の組み合わせが不正なときは、引数の誤りとして 2 で終了する。
pub(crate) fn load_and_align(
    input: &AlignInput,
    session: Option<&str>,
) -> Result<(AlignReport, bool), Box<dyn std::error::Error>> {
    let ref_format = read_format(&input.reference, input.ref_format, "--ref-format");
    let hyp_format = read_format(&input.hypothesis, input.hyp_format, "--hyp-format");
    let reference = io::load(&input.reference, Some(ref_format))?;
    let hypothesis = io::load(&input.hypothesis, Some(hyp_format))?;
    let load_warnings: Vec<_> = reference
        .warnings
        .into_iter()
        .chain(hypothesis.warnings)
        .collect();
    let (reference, hypothesis) = (reference.segments, hypothesis.segments);
    if let Some(id) = session {
        if !reference.iter().any(|s| s.session_id == id) {
            Cli::command()
                .error(
                    ErrorKind::InvalidValue,
                    format!("session `{id}` is not in ref"),
                )
                .exit();
        }
    }

    let normalizer = parse_normalizer(&input.normalizer);
    let cer_space = match input.cer_space {
        CerSpaceArg::Ignore => CerSpace::Ignore,
        CerSpaceArg::Count => CerSpace::Count,
    };
    let (metric, words): (Box<dyn Metric>, bool) = match input.metric {
        AlignMetricArg::Wer => (Box::new(ErrorRate::wer(normalizer)), true),
        AlignMetricArg::Cer => (Box::new(ErrorRate::cer(normalizer, cer_space)), false),
        AlignMetricArg::Cpwer => (Box::new(CpErrorRate::cpwer(normalizer)), true),
        AlignMetricArg::Cpcer => (Box::new(CpErrorRate::cpcer(normalizer, cer_space)), false),
        AlignMetricArg::Tcpwer => (tcp_metric(true, normalizer, cer_space, input.collar), true),
        AlignMetricArg::Tcpcer => (
            tcp_metric(false, normalizer, cer_space, input.collar),
            false,
        ),
    };
    check_collar(input.collar, &[metric.as_ref()]);
    let mut report = report::align(&reference, &hypothesis, metric.as_ref(), session)?;
    report.warnings.splice(0..0, load_warnings);
    Ok((report, words))
}

/// 色を付けるかを決める。auto は、標準出力が端末で、NO_COLOR が空でない値で無いときだけ付ける。
fn use_color(arg: ColorArg) -> bool {
    match arg {
        ColorArg::Always => true,
        ColorArg::Never => false,
        ColorArg::Auto => {
            let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
            !no_color && std::io::stdout().is_terminal()
        }
    }
}

/// text の出し方。
#[derive(Debug, Clone, Copy)]
struct Style {
    /// ANSI の色を付けるか
    color: bool,
    /// token の間に入れる文字列。単語なら空白、文字なら空
    separator: &'static str,
}

const RED: &str = "\x1b[31m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const RESET: &str = "\x1b[0m";

/// session ごとに、見出しと発話ごとの行を出す。最後に signature を出す。
fn to_text(report: &AlignReport, only_errors: bool, style: Style) -> String {
    let name = report
        .signature
        .split(" | ")
        .next()
        .unwrap_or(&report.metric);
    let mut out = String::new();
    for a in &report.sessions {
        out += &header(&a.session_id, name, &a.counts);
        let lines: Vec<&Line> = a
            .lines
            .iter()
            .filter(|l| !only_errors || l.has_error())
            .collect();
        let labels: Vec<(String, String)> = lines.iter().map(|l| label(a, l)).collect();
        let time_width = labels.iter().map(|(t, _)| t.len()).max().unwrap_or(0);
        let speaker_width = labels
            .iter()
            .map(|(_, s)| s.chars().count())
            .max()
            .unwrap_or(0);
        for (line, (time, speaker)) in lines.iter().zip(&labels) {
            let mut prefix = String::new();
            if time_width > 0 {
                prefix += &format!(" {time:>time_width$}");
            }
            if speaker_width > 0 {
                let pad = " ".repeat(speaker_width - speaker.chars().count());
                prefix += &format!(" {speaker}{pad}");
            }
            if !prefix.is_empty() {
                prefix += "  ";
            }
            out += &format!("{prefix}{}\n", render(&line.ops, style));
        }
        out += "\n";
    }
    out += &report.signature;
    out += "\n";
    out
}

/// session の見出し。例: `mtg-001   cpCER 52.8%   (S 2 / D 8 / I 9 / N 36)`
fn header(session_id: &str, name: &str, c: &Counts) -> String {
    let rate = c
        .rate()
        .map_or_else(|| "-".to_owned(), |r| format!("{:.1}%", r * 100.0));
    format!(
        "{session_id}   {name} {rate}   (S {} / D {} / I {} / N {})\n",
        c.sub, c.del, c.ins, c.n
    )
}

/// 行の持ち主の segment の、始まりの時刻（例: `12.3s`）と話者。無ければ空にする。
fn label(a: &SessionAlignment, line: &Line) -> (String, String) {
    let Some(seg) = a.owner(line) else {
        return (String::new(), String::new());
    };
    let time = seg
        .start_time
        .map(|t| format!("{:.1}s", t.as_secs_f64()))
        .unwrap_or_default();
    (time, seg.speaker.clone().unwrap_or_default())
}

/// 同じ種類の操作が続く所をまとめ、置換を `[a→b]`、削除を `[-a-]`、挿入を `{+a+}` で表す。
fn render(ops: &[AlignedOp], style: Style) -> String {
    let join = |tokens: &[&AlignedToken]| -> String {
        tokens
            .iter()
            .map(|t| t.text.as_str())
            .collect::<Vec<_>>()
            .join(style.separator)
    };
    let paint = |color: &str, text: String| -> String {
        if style.color {
            format!("{color}{text}{RESET}")
        } else {
            text
        }
    };
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < ops.len() {
        let kind = std::mem::discriminant(&ops[i]);
        let end = ops[i..]
            .iter()
            .position(|op| std::mem::discriminant(op) != kind)
            .map_or(ops.len(), |n| i + n);
        let run = &ops[i..end];
        let refs: Vec<&AlignedToken> = run.iter().filter_map(AlignedOp::reference).collect();
        let hyps: Vec<&AlignedToken> = run.iter().filter_map(AlignedOp::hypothesis).collect();
        parts.push(match &ops[i] {
            AlignedOp::Match { .. } => join(&hyps),
            AlignedOp::Sub { .. } => paint(YELLOW, format!("[{}→{}]", join(&refs), join(&hyps))),
            AlignedOp::Del { .. } => paint(RED, format!("[-{}-]", join(&refs))),
            AlignedOp::Ins { .. } => paint(GREEN, format!("{{+{}+}}", join(&hyps))),
        });
        i = end;
    }
    parts.join(style.separator)
}

/// 結果を JSON にする。`alignments` に session ごとの alignment、`warnings` に警告を入れる。
fn to_json(report: &AlignReport, only_errors: bool) -> serde_json::Result<String> {
    let alignments: Vec<Value> = report
        .sessions
        .iter()
        .map(|a| {
            Value::Object(alignment_json(
                &report.metric,
                &report.signature,
                a,
                only_errors,
            ))
        })
        .collect();
    let warnings: Vec<String> = report
        .warnings
        .iter()
        .map(|w| warning_message(w, true))
        .collect();
    let value = json!({ "alignments": alignments, "warnings": warnings });
    let mut out = serde_json::to_string_pretty(&value)?;
    out.push('\n');
    Ok(out)
}
