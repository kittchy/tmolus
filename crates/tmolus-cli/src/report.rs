//! `tmolus report`：ref と hyp の alignment を、1 つの file で開ける HTML に書き出す。

use std::path::PathBuf;

use clap::ValueEnum;
use tmolus::report::html::{self, Language, Options};

use crate::align::{AlignInput, load_and_align};
use crate::score::DerOptions;
use crate::warning_message;

#[derive(Debug, clap::Args)]
pub struct ReportArgs {
    #[command(flatten)]
    input: AlignInput,
    /// 書き出す HTML の file
    #[arg(short, long)]
    output: PathBuf,
    /// 画面の見出し。省略すると `tmolus report`
    #[arg(long)]
    title: Option<String>,
    /// 画面の文言の言語
    #[arg(long, value_enum, default_value = "en")]
    language: LanguageArg,
    /// timeline に重ねる DER の設定。話者と時刻がすべての発話にあるときだけ timeline を出す
    #[command(flatten)]
    der: DerOptions,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum LanguageArg {
    /// 英語
    En,
    /// 日本語
    Ja,
}

/// file を読んで alignment を求め、HTML に書き出す。警告は標準 error にも出す。
pub fn run(args: &ReportArgs) -> Result<(), Box<dyn std::error::Error>> {
    let report = load_and_align(&args.input, None)?;
    let language = match args.language {
        LanguageArg::En => Language::En,
        LanguageArg::Ja => Language::Ja,
    };
    let der = args.der.build()?;
    for w in &html::warnings(&report, Some(&der)) {
        eprintln!("tmolus: warning: {}", warning_message(w, true));
    }
    let options = Options {
        title: args.title.as_deref(),
        language,
        der: Some(&der),
    };
    let page = html::render(&report, options)?;
    std::fs::write(&args.output, page)
        .map_err(|e| format!("cannot write {}: {e}", args.output.display()))?;
    Ok(())
}
