//! `tmolus score`：ref と hyp を採点し、表か JSON で出す。

use std::io::Write;
use std::path::{Path, PathBuf};

use clap::ValueEnum;
use serde_json::{Value, json};
use tmolus::bootstrap::{Bootstrap, ConfidenceInterval};
use tmolus::io::{self, validate::Warning};
use tmolus::metric::OrcAlgorithm::{Exact, Greedy};
use tmolus::metric::{
    CpErrorRate, Der, DerOverlap, DerScore, ErrorRate, Jer, JerScore, Metric, OrcErrorRate,
    SessionScore, TcpErrorRate, check_collar_is_used,
};
use tmolus::model::Counts;
use tmolus::model::Segment;
use tmolus::report::{self, Report, Total, metric_total_json, session_score_json};
use tmolus::text::{CerSpace, Normalizer};
use tmolus::uem::Uem;

use clap::CommandFactory;
use clap::error::ErrorKind;

use crate::{Cli, ReadFormatArg, read_format, warning_message};

#[derive(Debug, clap::Args)]
pub struct ScoreArgs {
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
    #[command(flatten)]
    metric: MetricOptions,
    /// session ごとの結果も出す
    #[arg(long)]
    per_session: bool,
    /// 全体の誤り率の信頼区間を、session を選び直す bootstrap で求める。値は選び直す回数（例: 1000）
    #[arg(long, value_name = "N")]
    bootstrap: Option<u32>,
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

/// 指標とその設定の引数。`score` と `compare` で共有する。
#[derive(Debug, clap::Args)]
pub(crate) struct MetricOptions {
    /// 採点する指標。`,` で区切って複数選べる
    #[arg(long, value_enum, value_delimiter = ',', required = true)]
    pub(crate) metrics: Vec<MetricArg>,
    /// text の正規化。`,` で区切って組み合わせられる。適用の順は nfkc、lower、punct で固定
    #[arg(long, value_enum, value_delimiter = ',', default_value = "none")]
    normalizer: Vec<NormalizerArg>,
    /// CER で空白を数えるか
    #[arg(long, value_enum, default_value = "ignore")]
    cer_space: CerSpaceArg,
    /// tcp 系で hyp の token の時刻を前後に広げる秒数。tcp 系を選んだときは必須。DER には効かない（DER は --der-collar-width）
    #[arg(long)]
    collar: Option<f64>,
    #[command(flatten)]
    der: DerOptions,
}

/// DER と JER の設定の引数。`score`・`compare` と `report` で共有する。
#[derive(Debug, clap::Args)]
pub(crate) struct DerOptions {
    /// DER と JER の collar の全幅（秒）。ref の発話の境界の前後に半分ずつを採点から外す
    #[arg(long, default_value_t = 0.0)]
    der_collar_width: f64,
    /// DER と JER で、ref の発話が重なる時間を採点するか。exclude は同じ話者の発話どうしの重なりも外す
    #[arg(long, value_enum, default_value = "include")]
    der_overlap: DerOverlapArg,
    /// DER と JER の評価区間（UEM）の file。無ければ、session ごとに ref と hyp の発話がある範囲の全体を採点する
    #[arg(long, value_name = "FILE")]
    pub(crate) uem: Option<PathBuf>,
}

impl DerOptions {
    /// DER を作る。collar の幅が不正なら、引数の誤りとして 2 で終了する。UEM の file が読めなければ error を返す。
    pub(crate) fn build(&self) -> Result<Der, Box<dyn std::error::Error>> {
        let overlap = match self.der_overlap {
            DerOverlapArg::Include => DerOverlap::Include,
            DerOverlapArg::Exclude => DerOverlap::Exclude,
        };
        let der = Der::new(self.der_collar_width, overlap).unwrap_or_else(|e| {
            Cli::command()
                .error(
                    ErrorKind::ValueValidation,
                    format!("--der-collar-width: {e}"),
                )
                .exit()
        });
        Ok(match &self.uem {
            Some(path) => der.with_uem(Uem::read(path)?),
            None => der,
        })
    }
}

/// `--metrics` で選べる指標。core に実装があるものだけを並べる。
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum MetricArg {
    Wer,
    Cer,
    Cpwer,
    Cpcer,
    Tcpwer,
    Tcpcer,
    Orcwer,
    Orccer,
    GreedyOrcwer,
    GreedyOrccer,
    Der,
    Jer,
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
pub(crate) enum CerSpaceArg {
    Ignore,
    Count,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum DerOverlapArg {
    Include,
    Exclude,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum OutputFormat {
    Table,
    Json,
}

/// `--normalizer` の値を組み合わせる。組み合わせが不正なら、引数の誤りとして 2 で終了する。
pub(crate) fn parse_normalizer(args: &[NormalizerArg]) -> Normalizer {
    let names = args.iter().map(|arg| match arg {
        NormalizerArg::None => "none",
        NormalizerArg::Nfkc => "nfkc",
        NormalizerArg::Lower => "lower",
        NormalizerArg::Punct => "punct",
    });
    Normalizer::from_names(names).unwrap_or_else(|e| {
        Cli::command()
            .error(ErrorKind::ArgumentConflict, format!("--normalizer: {e}"))
            .exit()
    })
}

/// tcpWER（`words` が真）か tcpCER を作る。collar が無いか不正なら、引数の誤りとして 2 で終了する。
pub(crate) fn tcp_metric(
    words: bool,
    normalizer: Normalizer,
    cer_space: CerSpace,
    collar: Option<f64>,
) -> Box<dyn Metric> {
    let metric = if words {
        TcpErrorRate::tcpwer(normalizer, collar)
    } else {
        TcpErrorRate::tcpcer(normalizer, cer_space, collar)
    };
    let kind = if collar.is_none() {
        ErrorKind::MissingRequiredArgument
    } else {
        ErrorKind::ValueValidation
    };
    match metric {
        Ok(m) => Box::new(m),
        Err(e) => Cli::command().error(kind, format!("--collar: {e}")).exit(),
    }
}

/// `--collar` を渡したのに tcp 系の指標が無ければ、引数の誤りとして 2 で終了する。
pub(crate) fn check_collar(collar: Option<f64>, metrics: &[&dyn Metric]) {
    if let Err(e) = check_collar_is_used(collar, metrics.iter().map(|m| m.name())) {
        Cli::command()
            .error(ErrorKind::ArgumentConflict, format!("--collar: {e}"))
            .exit()
    }
}

/// file を読んで採点し、結果を標準出力に出す。
///
/// 警告は、表では標準 error に、JSON では `warnings` に出す。
pub fn run(args: &ScoreArgs) -> Result<(), Box<dyn std::error::Error>> {
    let bootstrap = Bootstrap::from_options(args.bootstrap, args.confidence, args.seed)
        .unwrap_or_else(|e| {
            Cli::command()
                .error(ErrorKind::ArgumentConflict, e.to_string())
                .exit()
        });
    let metrics = args.metric.build()?;
    let metrics: Vec<&dyn Metric> = metrics.iter().map(Box::as_ref).collect();
    let (reference, ref_warnings) = load(&args.reference, args.ref_format, "--ref-format")?;
    let (hypothesis, hyp_warnings) = load(&args.hypothesis, args.hyp_format, "--hyp-format")?;
    let load_warnings: Vec<_> = ref_warnings.into_iter().chain(hyp_warnings).collect();

    let mut report = report::evaluate(&reference, &hypothesis, &metrics)?;
    if let Some(b) = &bootstrap {
        report.bootstrap(b);
    }
    report.warnings.splice(0..0, load_warnings);
    let output = match args.format {
        OutputFormat::Table => {
            for w in &report.warnings {
                eprintln!("tmolus: warning: {}", warning_message(w, true));
            }
            to_table(&report, args.per_session)
        }
        OutputFormat::Json => to_json(&report, args.per_session)?,
    };
    write_stdout(&output)
}

/// 標準出力に書く。`| head` のように読み手が先に閉じたときは、正常に終える。
pub(crate) fn write_stdout(output: &str) -> Result<(), Box<dyn std::error::Error>> {
    match std::io::stdout().lock().write_all(output.as_bytes()) {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => {
            Err(format!("cannot write to stdout: {e}").into())
        }
        _ => Ok(()),
    }
}

/// file を読み、segment と読み込み時の警告を返す。形式は `format` か拡張子で決める。
pub(crate) fn load(
    path: &Path,
    format: Option<ReadFormatArg>,
    flag: &str,
) -> Result<(Vec<Segment>, Vec<Warning>), Box<dyn std::error::Error>> {
    let loaded = io::load(path, Some(read_format(path, format, flag)))?;
    Ok((loaded.segments, loaded.warnings))
}

impl MetricOptions {
    /// 選んだ指標を作る。引数の誤りは 2 で終了する。UEM の file が読めなければ error を返す。
    pub(crate) fn build(&self) -> Result<Vec<Box<dyn Metric>>, Box<dyn std::error::Error>> {
        let args = self;
        let normalizer = parse_normalizer(&args.normalizer);
        let uses_der = args
            .metrics
            .iter()
            .any(|m| matches!(m, MetricArg::Der | MetricArg::Jer));
        if args.der.uem.is_some() && !uses_der {
            Cli::command()
                .error(
                    ErrorKind::ArgumentConflict,
                    "--uem can be used only with --metrics der or jer",
                )
                .exit()
        }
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
        // DER と JER の引数は、どちらかを選んだときだけ検証する
        let der = if uses_der {
            Some(args.der.build()?)
        } else {
            None
        };
        let metrics: Vec<Box<dyn Metric>> = selected
            .iter()
            .map(|m| -> Box<dyn Metric> {
                match m {
                    MetricArg::Wer => Box::new(ErrorRate::wer(normalizer)),
                    MetricArg::Cer => Box::new(ErrorRate::cer(normalizer, cer_space)),
                    MetricArg::Cpwer => Box::new(CpErrorRate::cpwer(normalizer)),
                    MetricArg::Cpcer => Box::new(CpErrorRate::cpcer(normalizer, cer_space)),
                    MetricArg::Tcpwer => tcp_metric(true, normalizer, cer_space, args.collar),
                    MetricArg::Tcpcer => tcp_metric(false, normalizer, cer_space, args.collar),
                    MetricArg::Orcwer => Box::new(OrcErrorRate::orcwer(normalizer, Exact)),
                    MetricArg::Orccer => {
                        Box::new(OrcErrorRate::orccer(normalizer, cer_space, Exact))
                    }
                    MetricArg::GreedyOrcwer => Box::new(OrcErrorRate::orcwer(normalizer, Greedy)),
                    MetricArg::GreedyOrccer => {
                        Box::new(OrcErrorRate::orccer(normalizer, cer_space, Greedy))
                    }
                    MetricArg::Der => Box::new(der.clone().unwrap_or_default()),
                    MetricArg::Jer => Box::new(Jer::new(der.clone().unwrap_or_default())),
                }
            })
            .collect();
        let refs: Vec<&dyn Metric> = metrics.iter().map(Box::as_ref).collect();
        check_collar(args.collar, &refs);
        Ok(metrics)
    }
}

/// 誤り率を百分率の文字列にする。率が無いときは `-` にする。
pub(crate) fn format_rate(rate: Option<f64>) -> String {
    rate.map_or_else(|| "-".to_owned(), |r| format!("{:.2}%", r * 100.0))
}

/// 信頼区間を `[12.10%, 15.30%]` の形にする。区間が無いときは `-` にする。
fn format_interval(ci: Option<&ConfidenceInterval>) -> String {
    ci.and_then(|ci| ci.interval).map_or_else(
        || "-".to_owned(),
        |i| format!("[{:.2}%, {:.2}%]", i.low * 100.0, i.high * 100.0),
    )
}

/// text の指標の 1 行。
fn text_row(name: &str, c: &Counts) -> Vec<String> {
    vec![
        name.to_owned(),
        format_rate(c.rate()),
        c.errors().to_string(),
        c.n.to_string(),
        c.sub.to_string(),
        c.del.to_string(),
        c.ins.to_string(),
    ]
}

/// DER の 1 行。時間は秒。
fn der_row(name: &str, d: &DerScore) -> Vec<String> {
    let secs = |t: tmolus::model::Time| format!("{:.2}", t.as_secs_f64());
    vec![
        name.to_owned(),
        format_rate(d.rate()),
        secs(d.miss),
        secs(d.false_alarm),
        secs(d.confusion),
        secs(d.total),
    ]
}

/// JER の 1 行。
fn jer_row(name: &str, j: &JerScore) -> Vec<String> {
    vec![
        name.to_owned(),
        format_rate(j.rate()),
        j.speakers.len().to_string(),
    ]
}

/// 指標ごとの表と、各指標の signature を返す。text の指標・DER・JER は列が違うので、表を分ける。
/// 信頼区間を求めたときは、rate の次に区間の列を置く。session ごとの行の区間は `-` にする。
fn to_table(report: &Report, per_session: bool) -> String {
    let with_ci = report.metrics.iter().any(|m| m.interval.is_some());
    let mut text_rows: Vec<Vec<String>> = Vec::new();
    let mut der_rows: Vec<Vec<String>> = Vec::new();
    let mut jer_rows: Vec<Vec<String>> = Vec::new();
    for m in &report.metrics {
        let finish = |mut row: Vec<String>, id: &str, ci: Option<&ConfidenceInterval>| {
            if with_ci {
                row.insert(2, format_interval(ci));
            }
            if per_session {
                row.push(id.to_owned());
            }
            row
        };
        let ci = m.interval.as_ref();
        match &m.total {
            Total::Text(c) => text_rows.push(finish(text_row(&m.name, c), "(all)", ci)),
            Total::Der(d) => der_rows.push(finish(der_row(&m.name, d), "(all)", ci)),
            Total::Jer(j) => jer_rows.push(finish(jer_row(&m.name, j), "(all)", ci)),
        }
        if per_session {
            for (id, score) in &m.sessions {
                match score {
                    SessionScore::Text(t) => {
                        text_rows.push(finish(text_row(&m.name, &t.counts), id, None));
                    }
                    SessionScore::Der(d) => der_rows.push(finish(der_row(&m.name, d), id, None)),
                    SessionScore::Jer(j) => jer_rows.push(finish(jer_row(&m.name, j), id, None)),
                }
            }
        }
    }

    let header = |cols: &[&'static str]| -> Vec<&'static str> {
        let mut cols = cols.to_vec();
        if with_ci {
            cols.insert(2, "ci");
        }
        cols
    };
    let mut tables = Vec::new();
    if !text_rows.is_empty() {
        let header = header(&["metric", "rate", "errors", "n", "sub", "del", "ins"]);
        tables.push(table(&header, &text_rows, per_session));
    }
    if !der_rows.is_empty() {
        let header = header(&["metric", "rate", "miss", "fa", "confusion", "total"]);
        tables.push(table(&header, &der_rows, per_session));
    }
    if !jer_rows.is_empty() {
        let header = header(&["metric", "rate", "speakers"]);
        tables.push(table(&header, &jer_rows, per_session));
    }
    let mut out = tables.join("\n");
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
    if let Some(b) = report.metrics.iter().find_map(|m| m.interval) {
        out += &format!("ci: {}\n", b.bootstrap);
    }
    out
}

/// 列を揃えた表を作る。`per_session` なら、最後の列に session の id を置く。
fn table(header: &[&str], rows: &[Vec<String>], per_session: bool) -> String {
    // session の id は全角文字を含みうるので、桁揃えの要らない最後の列に置く
    let mut header: Vec<&str> = header.to_vec();
    if per_session {
        header.push("session");
    }
    let widths: Vec<usize> = (0..header.len())
        .map(|i| {
            rows.iter()
                .filter_map(|r| r.get(i).map(String::len))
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
    for row in rows {
        let cells: Vec<&str> = row.iter().map(String::as_str).collect();
        out += &line(&cells);
    }
    out
}

/// 結果を JSON にする。session ごとの結果は `per_session` のときだけ入れる。
/// cp 系の session には、話者の対応（ref の話者 → hyp の話者）と、余った話者も入れる。
/// DER は件数の代わりに miss、false_alarm、confusion、total（秒）を入れる。
fn to_json(report: &Report, per_session: bool) -> serde_json::Result<String> {
    let metrics: Vec<Value> = report
        .metrics
        .iter()
        .map(|m| {
            let mut obj = serde_json::Map::new();
            obj.insert("name".into(), m.name.clone().into());
            obj.extend(metric_total_json(m));
            if per_session {
                let sessions: Vec<Value> = m
                    .sessions
                    .iter()
                    .map(|(id, score)| {
                        let mut s = serde_json::Map::new();
                        s.insert("session_id".into(), id.clone().into());
                        s.extend(session_score_json(score));
                        Value::Object(s)
                    })
                    .collect();
                obj.insert("sessions".into(), sessions.into());
            }
            Value::Object(obj)
        })
        .collect();
    let warnings: Vec<String> = report
        .warnings
        .iter()
        .map(|w| warning_message(w, true))
        .collect();
    let value = json!({ "metrics": metrics, "warnings": warnings });
    let mut out = serde_json::to_string_pretty(&value)?;
    out.push('\n');
    Ok(out)
}
