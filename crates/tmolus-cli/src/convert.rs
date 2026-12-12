//! `tmolus convert`：入力 file の形式を変換する。

use std::path::PathBuf;

use clap::ValueEnum;
use tmolus::io::validate::{self, Side};
use tmolus::io::{self, Format};

use crate::{ReadFormatArg, format_from_path, read_format, warning_message};

#[derive(Debug, clap::Args)]
pub struct ConvertArgs {
    /// 変換元の file
    input: PathBuf,
    /// 変換先の file
    output: PathBuf,
    /// 変換元の形式。省略すると拡張子で決める
    #[arg(long, value_enum)]
    from: Option<ReadFormatArg>,
    /// 変換先の形式。省略すると拡張子で決める
    #[arg(long, value_enum)]
    to: Option<WriteFormatArg>,
}

/// `--to` で指定できる形式。core が書けるものだけを並べる。
#[derive(Debug, Clone, Copy, ValueEnum)]
enum WriteFormatArg {
    Seglst,
    Jsonl,
    Stm,
    Rttm,
}

impl From<WriteFormatArg> for Format {
    fn from(arg: WriteFormatArg) -> Self {
        match arg {
            WriteFormatArg::Seglst => Self::SegLst,
            WriteFormatArg::Jsonl => Self::Jsonl,
            WriteFormatArg::Stm => Self::Stm,
            WriteFormatArg::Rttm => Self::Rttm,
        }
    }
}

/// 形式を決め、読み込み時の検証を通してから変換する。形式は option の指定を拡張子より優先する。
///
/// 検証の error では出力 file を書かない。警告は標準 error に出し、変換は続ける。
pub fn run(args: &ConvertArgs) -> tmolus::Result<()> {
    let from = read_format(&args.input, args.from, "--from");
    let to = args.to.map_or_else(
        || format_from_path::<WriteFormatArg>(&args.output, "--to"),
        Format::from,
    );
    let loaded = io::load(&args.input, Some(from))?;
    let segments = loaded.segments;
    // ref か hyp かは convert では決まらない。Side は警告の文面にしか効かないので Reference を渡す
    let warnings = validate::validate(&segments, Side::Reference)?;
    for w in loaded.warnings.iter().chain(&warnings) {
        eprintln!("tmolus: warning: {}", warning_message(w, false));
    }
    io::write_as(&args.output, &segments, to)
}
