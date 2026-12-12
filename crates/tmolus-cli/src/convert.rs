//! `tmolus convert`：入力 file の形式を変換する。

use std::path::PathBuf;

use clap::ValueEnum;
use tmolus_core::io::{self, Format};

use crate::format_from_path;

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

/// `--from` と `--to` で指定できる形式。core が読み書きできるものだけを並べる。
#[derive(Debug, Clone, Copy, ValueEnum)]
enum FormatArg {
    Seglst,
    Jsonl,
}

impl From<FormatArg> for Format {
    fn from(arg: FormatArg) -> Self {
        match arg {
            FormatArg::Seglst => Self::SegLst,
            FormatArg::Jsonl => Self::Jsonl,
        }
    }
}

/// 形式を決めてから変換する。形式は option の指定を拡張子より優先する。
pub fn run(args: &ConvertArgs) -> tmolus_core::Result<()> {
    let from = args.from.map_or_else(
        || format_from_path(&args.input, Some("--from")),
        Format::from,
    );
    let to = args.to.map_or_else(
        || format_from_path(&args.output, Some("--to")),
        Format::from,
    );
    let segments = io::read_as(&args.input, from)?;
    io::write_as(&args.output, &segments, to)
}
