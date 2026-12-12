//! tmolus の command line。
//!
//! 終了 code は、成功が 0、実行時の error が 1、引数の誤りが 2。
//! 引数の誤り（形式が決まらない、未対応の形式を含む）は、file を読む前に 2 で終了する。

mod align;
mod convert;
mod score;

use std::path::Path;
use std::process::ExitCode;

use clap::error::ErrorKind;
use clap::{CommandFactory, Parser, Subcommand};
use tmolus::io::Format;
use tmolus::io::validate::{Side, Warning};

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
    /// ref と hyp の alignment を、誤りの位置が分かる形で出す。
    Align(align::AlignArgs),
    /// 入力 file の形式を変換する。
    Convert(convert::ConvertArgs),
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Score(args) => score::run(&args),
        Command::Align(args) => align::run(&args),
        Command::Convert(args) => convert::run(&args).map_err(Into::into),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("tmolus: {e}");
            ExitCode::FAILURE
        }
    }
}

/// 形式を何に使うか。読めるが書けない形式（CTM）があるので分ける。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    Read,
    Write,
}

/// 拡張子から、読み書きできる形式を決める。
///
/// 形式が決まらないときと、その向きに使えない形式のときは、引数の誤りとして 2 で終了する。
/// `flag` を渡すと、形式を指定する option を error 文で案内する。
fn format_from_path(path: &Path, flag: Option<&str>, direction: Direction) -> Format {
    let message = match Format::from_path(path) {
        Ok(f) if supports(f, direction) => return f,
        Ok(f) => {
            let verb = match direction {
                Direction::Read => "read",
                Direction::Write => "written",
            };
            format!("format {f:?} cannot be {verb}: {}", path.display())
        }
        Err(tmolus::Error::Format(message)) => message,
        Err(e) => e.to_string(),
    };
    let message = match flag {
        Some(flag) => format!("{message}\n\nuse {flag} to specify the format"),
        None => match direction {
            Direction::Read => {
                format!("{message}\n\nuse .seglst.json, .jsonl, .stm, .rttm or .ctm")
            }
            Direction::Write => format!("{message}\n\nuse .seglst.json, .jsonl, .stm or .rttm"),
        },
    };
    Cli::command()
        .error(ErrorKind::InvalidValue, message)
        .exit()
}

/// CLI がその向きに扱える形式か。Lhotse はまだ読めず、CTM は書かない。
fn supports(format: Format, direction: Direction) -> bool {
    match format {
        Format::SegLst | Format::Jsonl | Format::Stm | Format::Rttm => true,
        Format::Ctm => direction == Direction::Read,
        Format::Lhotse => false,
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
}
