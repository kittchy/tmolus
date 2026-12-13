//! `tmolus compare`：同じ ref で 2 つの hyp を採点し、誤り率の差（B − A）とその信頼区間を出す。

use std::path::PathBuf;

use clap::CommandFactory;
use clap::error::ErrorKind;
use serde_json::json;
use tmolus::bootstrap::{Bootstrap, DEFAULT_CONFIDENCE, DEFAULT_RESAMPLES, DEFAULT_SEED};
use tmolus::metric::Metric;
use tmolus::report::{self, Comparison, comparison_json};

use crate::score::{MetricOptions, OutputFormat, format_rate, load, write_stdout};
use crate::{Cli, ReadFormatArg, warning_message};

#[derive(Debug, clap::Args)]
pub struct CompareArgs {
    /// 正解（ref）の file
    reference: PathBuf,
    /// 比べる元の推定（hyp A）の file
    hyp_a: PathBuf,
    /// 比べる先の推定（hyp B）の file。差は B − A
    hyp_b: PathBuf,
    /// ref の形式。省略すると拡張子で決める
    #[arg(long, value_enum)]
    ref_format: Option<ReadFormatArg>,
    /// hyp A と hyp B の形式。省略すると拡張子で決める
    #[arg(long, value_enum)]
    hyp_format: Option<ReadFormatArg>,
    #[command(flatten)]
    metric: MetricOptions,
    /// 差の信頼区間を求めるときに、session を選び直す回数
    #[arg(long, value_name = "N", default_value_t = DEFAULT_RESAMPLES)]
    bootstrap: u32,
    /// 信頼区間の信頼水準。0 より大きく 1 より小さい値。省略すると 0.95
    #[arg(long)]
    confidence: Option<f64>,
    /// bootstrap の乱数の種。同じ種なら同じ区間になる。省略すると 12345
    #[arg(long)]
    seed: Option<u64>,
    /// 出力の形式
    #[arg(long, value_enum, default_value = "table")]
    format: OutputFormat,
}

/// file を読んで 2 つの hyp を比べ、結果を標準出力に出す。
///
/// 警告は、表では標準 error に、JSON では `warnings` に出す。片方の hyp だけの警告には
/// `hyp A:` か `hyp B:` を付ける。
pub fn run(args: &CompareArgs) -> Result<(), Box<dyn std::error::Error>> {
    let bootstrap = Bootstrap::new(
        args.bootstrap,
        args.confidence.unwrap_or(DEFAULT_CONFIDENCE),
        args.seed.unwrap_or(DEFAULT_SEED),
    )
    .unwrap_or_else(|e| {
        Cli::command()
            .error(ErrorKind::ValueValidation, format!("--bootstrap: {e}"))
            .exit()
    });
    let metrics = args.metric.build()?;
    let metrics: Vec<&dyn Metric> = metrics.iter().map(Box::as_ref).collect();
    let (reference, ref_warnings) = load(&args.reference, args.ref_format, "--ref-format")?;
    let (hyp_a, a_warnings) = load(&args.hyp_a, args.hyp_format, "--hyp-format")?;
    let (hyp_b, b_warnings) = load(&args.hyp_b, args.hyp_format, "--hyp-format")?;

    let mut comparison = report::compare(&reference, &hyp_a, &hyp_b, &metrics, &bootstrap)?;
    for (warnings, loaded) in [
        (&mut comparison.a.warnings, a_warnings),
        (&mut comparison.b.warnings, b_warnings),
    ] {
        warnings.splice(0..0, ref_warnings.iter().cloned().chain(loaded));
    }
    let warnings: Vec<String> = comparison
        .labeled_warnings()
        .into_iter()
        .map(|(hyp, w)| match hyp {
            Some(h) => format!("hyp {}: {}", h.to_uppercase(), warning_message(w, false)),
            None => warning_message(w, true),
        })
        .collect();
    let output = match args.format {
        OutputFormat::Table => {
            for w in &warnings {
                eprintln!("tmolus: warning: {w}");
            }
            to_table(&comparison)
        }
        OutputFormat::Json => {
            let value = json!({ "metrics": comparison_json(&comparison), "warnings": warnings });
            let mut out = serde_json::to_string_pretty(&value)?;
            out.push('\n');
            out
        }
    };
    write_stdout(&output)
}

/// 差を百分率の point の文字列にする。差が無いときは `-` にする。
fn format_point(d: Option<f64>) -> String {
    d.map_or_else(|| "-".to_owned(), |d| format!("{:+.2}pt", d * 100.0))
}

/// 指標ごとに A・B の率と差、差の区間を並べた表と、signature、区間の求め方を返す。
fn to_table(c: &Comparison) -> String {
    let header = ["metric", "hyp A", "hyp B", "B - A", "ci (B - A)"];
    let rows: Vec<[String; 5]> = c
        .differences
        .iter()
        .zip(c.a.metrics.iter().zip(&c.b.metrics))
        .map(|(d, (ma, mb))| {
            let ci = d.interval.interval.map_or_else(
                || "-".to_owned(),
                |i| format!("[{:+.2}pt, {:+.2}pt]", i.low * 100.0, i.high * 100.0),
            );
            [
                d.name.clone(),
                format_rate(ma.total.rate()),
                format_rate(mb.total.rate()),
                format_point(d.difference),
                ci,
            ]
        })
        .collect();
    let widths: Vec<usize> = (0..header.len())
        .map(|i| {
            rows.iter()
                .map(|r| r[i].len())
                .chain([header[i].len()])
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |cells: [&str; 5]| -> String {
        let padded: Vec<String> = cells
            .iter()
            .zip(&widths)
            .enumerate()
            .map(|(i, (cell, w))| {
                if i == 0 {
                    format!("{cell:<w$}")
                } else {
                    format!("{cell:>w$}")
                }
            })
            .collect();
        padded.join("  ").trim_end().to_owned() + "\n"
    };
    let mut out = line(header);
    for r in &rows {
        out += &line([&r[0], &r[1], &r[2], &r[3], &r[4]]);
    }
    out += "\n";
    let name_width = c
        .differences
        .iter()
        .map(|d| d.name.len())
        .max()
        .unwrap_or(0);
    for (ma, mb) in c.a.metrics.iter().zip(&c.b.metrics) {
        if ma.signature == mb.signature {
            out += &format!("{:name_width$}  {}\n", ma.name, ma.signature);
        } else {
            out += &format!("{:name_width$}  A: {}\n", ma.name, ma.signature);
            out += &format!("{:name_width$}  B: {}\n", "", mb.signature);
        }
    }
    if let Some(d) = c.differences.first() {
        out += &format!("ci: paired {}\n", d.interval.bootstrap);
    }
    out
}
