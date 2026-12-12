//! tmolus の command line。
//!
//! 終了 code は、成功が 0、実行時の error が 1、引数の誤りが 2。
//! 引数の誤り（形式が決まらない、未対応の形式を含む）は、file を読む前に 2 で終了する。

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::error::ErrorKind;
use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use tmolus_core::io::{self, Format};

/// Meeting 音声の書き起こしと話者分離を評価する。
#[derive(Debug, Parser)]
#[command(name = "tmolus", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// 入力 file の形式を変換する。
    Convert(ConvertArgs),
}

#[derive(Debug, clap::Args)]
struct ConvertArgs {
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

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Convert(args) => {
            let from = resolve_format(args.from, &args.input, "--from");
            let to = resolve_format(args.to, &args.output, "--to");
            convert(&args, from, to)
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("tmolus: {e}");
            ExitCode::FAILURE
        }
    }
}

/// 形式を指定されていればそれを、無ければ拡張子から決めた形式を返す。
///
/// 形式が決まらないときと、まだ読み書きできない形式のときは、引数の誤りとして 2 で終了する。
fn resolve_format(arg: Option<FormatArg>, path: &Path, flag: &str) -> Format {
    if let Some(f) = arg {
        return f.into();
    }
    let message = match Format::from_path(path) {
        Ok(f @ (Format::SegLst | Format::Jsonl)) => return f,
        Ok(f) => format!("format {f:?} is not supported yet: {}", path.display()),
        Err(_) => format!(
            "cannot tell the format from the extension: {}",
            path.display()
        ),
    };
    Cli::command()
        .error(
            ErrorKind::InvalidValue,
            format!("{message}\n\nuse {flag} seglst or {flag} jsonl to specify the format"),
        )
        .exit()
}

fn convert(args: &ConvertArgs, from: Format, to: Format) -> tmolus_core::Result<()> {
    let segments = io::read_as(&args.input, from)?;
    io::write_as(&args.output, &segments, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }
}
