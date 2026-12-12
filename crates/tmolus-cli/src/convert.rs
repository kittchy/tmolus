//! `tmolus convert`：入力 file の形式を変換する。

use std::path::PathBuf;

use clap::error::ErrorKind;
use clap::{CommandFactory, ValueEnum};
use tmolus::io::validate::{self, Side};
use tmolus::io::{self, Format};

use crate::{Cli, Direction, format_from_path, warning_message};

#[derive(Debug, clap::Args)]
pub struct ConvertArgs {
    /// 変換元の file
    input: PathBuf,
    /// 変換先の file
    output: PathBuf,
    /// 変換元の形式。省略すると拡張子で決める
    #[arg(long, value_enum)]
    from: Option<FormatArg>,
    /// 変換先の形式。省略すると拡張子で決める
    #[arg(long, value_enum)]
    to: Option<FormatArg>,
}

/// `--from` と `--to` で指定できる形式。CTM は `--from` だけで使える。
#[derive(Debug, Clone, Copy, ValueEnum)]
enum FormatArg {
    Seglst,
    Jsonl,
    Stm,
    Rttm,
    Ctm,
}

impl From<FormatArg> for Format {
    fn from(arg: FormatArg) -> Self {
        match arg {
            FormatArg::Seglst => Self::SegLst,
            FormatArg::Jsonl => Self::Jsonl,
            FormatArg::Stm => Self::Stm,
            FormatArg::Rttm => Self::Rttm,
            FormatArg::Ctm => Self::Ctm,
        }
    }
}

/// 形式を決め、読み込み時の検証を通してから変換する。形式は option の指定を拡張子より優先する。
///
/// 検証の error では出力 file を書かない。警告は標準 error に出し、変換は続ける。
pub fn run(args: &ConvertArgs) -> tmolus::Result<()> {
    let from = args.from.map_or_else(
        || format_from_path(&args.input, Some("--from"), Direction::Read),
        Format::from,
    );
    let to = match args.to {
        Some(FormatArg::Ctm) => Cli::command()
            .error(
                ErrorKind::InvalidValue,
                "--to: format ctm cannot be written",
            )
            .exit(),
        Some(arg) => Format::from(arg),
        None => format_from_path(&args.output, Some("--to"), Direction::Write),
    };
    let loaded = io::load(&args.input, Some(from))?;
    let segments = loaded.segments;
    // ref か hyp かは convert では決まらない。Side は警告の文面にしか効かないので Reference を渡す
    let warnings = validate::validate(&segments, Side::Reference)?;
    for w in loaded.warnings.iter().chain(&warnings) {
        eprintln!("tmolus: warning: {}", warning_message(w, false));
    }
    io::write_as(&args.output, &segments, to)
}
