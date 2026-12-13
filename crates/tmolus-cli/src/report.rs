//! `tmolus report`：ref と hyp の alignment を、1 つの file で開ける HTML に書き出す。
//! hyp を 2 つ渡すと、2 つを比べる HTML にする。

use std::path::PathBuf;

use clap::ValueEnum;
use tmolus::bootstrap::{Bootstrap, DEFAULT_CONFIDENCE, DEFAULT_RESAMPLES, DEFAULT_SEED};
use tmolus::report::html::{self, Language, Options};

use crate::align::{AlignInput, load_and_align};
use crate::score::DerOptions;
use crate::warning_message;

#[derive(Debug, clap::Args)]
pub struct ReportArgs {
    #[command(flatten)]
    input: AlignInput,
    /// 比べる先の推定（hyp B）の file。渡すと、hyp を A として 2 つを比べる HTML にする
    hyp_b: Option<PathBuf>,
    /// 書き出す HTML の file
    #[arg(short, long)]
    output: PathBuf,
    /// 画面の見出し。省略すると `tmolus report`
    #[arg(long)]
    title: Option<String>,
    /// 画面の文言の言語
    #[arg(long, value_enum, default_value = "en")]
    language: LanguageArg,
    /// timeline に重ねる DER の設定。話者と時刻がすべての発話にあるときだけ timeline を出す。
    /// hyp B を渡したときは timeline を出さない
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
///
/// hyp B を渡したときは、片方の hyp だけの警告に `hyp A:` か `hyp B:` を付ける。
/// 差の信頼区間は `compare` の既定と同じ設定（1000 回、95%、種 12345）で求める。
pub fn run(args: &ReportArgs) -> Result<(), Box<dyn std::error::Error>> {
    let language = match args.language {
        LanguageArg::En => Language::En,
        LanguageArg::Ja => Language::Ja,
    };
    let title = args.title.as_deref();
    let a = load_and_align(&args.input, None)?;
    let page = match &args.hyp_b {
        None => {
            let der = args.der.build()?;
            for w in &html::warnings(&a, Some(&der)) {
                eprintln!("tmolus: warning: {}", warning_message(w, true));
            }
            let options = Options {
                title,
                language,
                der: Some(&der),
            };
            html::render(&a, options)?
        }
        Some(hyp_b) => {
            let mut input = args.input.clone();
            input.hypothesis.clone_from(hyp_b);
            let b = load_and_align(&input, None)?;
            for (hyp, w) in html::comparison_warnings(&a, &b) {
                match hyp {
                    Some(h) => eprintln!(
                        "tmolus: warning: hyp {}: {}",
                        h.to_uppercase(),
                        warning_message(&w, false)
                    ),
                    None => eprintln!("tmolus: warning: {}", warning_message(&w, true)),
                }
            }
            let bootstrap = Bootstrap::new(DEFAULT_RESAMPLES, DEFAULT_CONFIDENCE, DEFAULT_SEED)?;
            html::render_comparison(&a, &b, &bootstrap, title, language)?
        }
    };
    std::fs::write(&args.output, page)
        .map_err(|e| format!("cannot write {}: {e}", args.output.display()))?;
    Ok(())
}
