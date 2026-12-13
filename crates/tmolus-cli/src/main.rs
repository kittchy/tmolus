//! tmolus の command line。
//!
//! 終了 code は、成功が 0、実行時の error が 1、引数の誤りが 2。
//! 引数の誤り（形式が決まらない、未対応の形式を含む）は、file を読む前に 2 で終了する。

mod align;
mod compare;
mod convert;
mod report;
mod score;

use std::path::Path;
use std::process::ExitCode;

use clap::error::ErrorKind;
use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use tmolus::io::validate::{Side, Warning};
use tmolus::io::{self, Format};

/// Meeting 音声の書き起こしと話者分離を評価する。
#[derive(Debug, Parser)]
#[command(name = "tmolus", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// ref と hyp を採点する。
    Score(score::ScoreArgs),
    /// 同じ ref で 2 つの hyp を採点し、誤り率の差（B − A）とその信頼区間を出す。
    Compare(compare::CompareArgs),
    /// ref と hyp の alignment を、誤りの位置が分かる形で出す。
    Align(align::AlignArgs),
    /// 入力 file の形式を変換する。
    Convert(convert::ConvertArgs),
    /// ref と hyp の alignment を、1 つの file で開ける HTML に書き出す。
    Report(report::ReportArgs),
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Score(args) => score::run(&args),
        Command::Compare(args) => compare::run(&args),
        Command::Align(args) => align::run(&args),
        Command::Convert(args) => convert::run(&args).map_err(Into::into),
        Command::Report(args) => report::run(&args),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("tmolus: {e}");
            ExitCode::FAILURE
        }
    }
}

/// 読む形式を指定する option（`--from`、`--ref-format`、`--hyp-format`）で選べる形式。
/// core が読めるものだけを並べる。
#[derive(Debug, Clone, Copy, ValueEnum)]
enum ReadFormatArg {
    Seglst,
    Jsonl,
    Stm,
    Rttm,
    /// 話者は file 名から拡張子を除いたもの
    Ctm,
    /// Lhotse の SupervisionSet の manifest。拡張子では決まらないので、この指定が要る
    Lhotse,
}

impl From<ReadFormatArg> for Format {
    fn from(arg: ReadFormatArg) -> Self {
        match arg {
            ReadFormatArg::Seglst => Self::SegLst,
            ReadFormatArg::Jsonl => Self::Jsonl,
            ReadFormatArg::Stm => Self::Stm,
            ReadFormatArg::Rttm => Self::Rttm,
            ReadFormatArg::Ctm => Self::Ctm,
            ReadFormatArg::Lhotse => Self::Lhotse,
        }
    }
}

/// 読む file の形式を決める。option の指定があればそれを使い、無ければ拡張子で決める。
fn read_format(path: &Path, arg: Option<ReadFormatArg>, flag: &str) -> Format {
    arg.map_or_else(
        || format_from_path::<ReadFormatArg>(path, flag),
        Format::from,
    )
}

/// 拡張子から形式を決める。`T` は option `flag` で選べる形式の enum で、その向き（読むか書くか）に
/// 使える形式を表す。
///
/// 形式が決まらないときと、`T` に無い形式のときは、引数の誤りとして 2 で終了する。
/// 形式が決まらないときは、option `flag` と、その option に渡せる値（`T` の候補）を案内する。
fn format_from_path<T: ValueEnum + Copy + Into<Format>>(path: &Path, flag: &str) -> Format {
    let message = match Format::from_path(path) {
        Ok(f) if T::value_variants().iter().any(|v| (*v).into() == f) => return f,
        Ok(f) => format!(
            "format {f:?} cannot be used with {flag}: {}",
            path.display()
        ),
        Err(_) => {
            let choices: Vec<String> = T::value_variants()
                .iter()
                .filter_map(ValueEnum::to_possible_value)
                .map(|v| format!("{flag} {}", v.get_name()))
                .collect();
            let hint = if io::is_gzip(path) {
                "decompress it first, then ".to_owned()
            } else {
                String::new()
            };
            format!(
                "cannot tell the format from the extension: {}\n\n{hint}use {} to specify the format",
                path.display(),
                join_choices(&choices)
            )
        }
    };
    Cli::command()
        .error(ErrorKind::InvalidValue, message)
        .exit()
}

/// 候補を `a, b or c` の形につなぐ。
fn join_choices(choices: &[String]) -> String {
    match choices.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        Some((last, _)) => last.clone(),
        None => String::new(),
    }
}

/// 警告を 1 行の文にする。`with_side` が偽なら ref / hyp を書かない（convert は区別しないため）。
fn warning_message(w: &Warning, with_side: bool) -> String {
    let prefix = |side: Side| match (with_side, side) {
        (false, _) => "",
        (true, Side::Reference) => "ref ",
        (true, Side::Hypothesis) => "hyp ",
    };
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
            "{}session `{session_id}`: utterances of speaker `{speaker}` overlap for {}s",
            prefix(*side),
            overlap.as_secs_f64()
        ),
        Warning::SegmentOverlap { side, session_id } => format!(
            "{}session `{session_id}`: utterances overlap in time, so their order is ambiguous; \
             consider cp metrics",
            prefix(*side)
        ),
        // ref と hyp を区別しない警告なので、core の文言をそのまま使う
        Warning::UemSessionNotInRef { .. }
        | Warning::MissingUemSession { .. }
        | Warning::TooFewSessions { .. } => w.to_string(),
        Warning::StmLabelLines {
            file,
            count,
            first_line,
        } => format!(
            "{file}: {count} STM line(s) start the transcript with a label like <o,f0,male> \
             (first at line {first_line}); it is read as a word, so remove labels first"
        ),
        Warning::SkippedRttmLines { file, count } => {
            format!("{file}: skipped {count} RTTM line(s) whose type is not SPEAKER")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn choices_are_joined_with_or() {
        let names = |n: &[&str]| n.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(join_choices(&names(&["a", "b", "c"])), "a, b or c");
        assert_eq!(join_choices(&names(&["a"])), "a");
        assert_eq!(join_choices(&[]), "");
    }
}
