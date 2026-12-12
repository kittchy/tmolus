//! 入力 file の読み書き。形式は拡張子か名前で決める。

mod ctm;
mod jsonl;
mod lhotse;
mod rttm;
mod seglst;
mod segment;
mod stm;
pub(crate) mod text;
pub mod validate;

use std::fs;
use std::path::Path;
use std::str::FromStr;

use serde_json::Value;

use self::text::Source;
use self::validate::Warning;
use crate::model::Segment;
use crate::{Error, Result};

/// 対応する file 形式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    /// SegLST（JSON）。拡張子は `.seglst.json`
    SegLst,
    /// 1 行 1 segment の JSON。拡張子は `.jsonl`
    Jsonl,
    /// NIST の STM。拡張子は `.stm`
    Stm,
    /// NIST の RTTM。拡張子は `.rttm`
    Rttm,
    /// NIST の CTM。拡張子は `.ctm`
    Ctm,
    /// Lhotse の SupervisionSet の manifest（読みだけ）。`.jsonl` と同じ拡張子なので、拡張子では決めない
    Lhotse,
}

impl Format {
    /// path の拡張子から形式を決める。`.json` で終わる file は SegLST として扱う。
    ///
    /// # Errors
    ///
    /// 拡張子が無いときと、知らない拡張子のときは [`Error::Format`] を返す。
    pub fn from_path(path: &Path) -> Result<Self> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        match ext.as_deref() {
            Some("json") => Ok(Self::SegLst),
            Some("jsonl") => Ok(Self::Jsonl),
            Some("stm") => Ok(Self::Stm),
            Some("rttm") => Ok(Self::Rttm),
            Some("ctm") => Ok(Self::Ctm),
            _ => Err(Error::Format(format!(
                "cannot tell the format from the extension: {}",
                path.display()
            ))),
        }
    }
}

impl FromStr for Format {
    type Err = Error;

    /// 形式の名前（`seglst`、`jsonl`、`stm`、`rttm`、`ctm`、`lhotse`）から形式を決める。
    fn from_str(name: &str) -> Result<Self> {
        match name {
            "seglst" => Ok(Self::SegLst),
            "jsonl" => Ok(Self::Jsonl),
            "stm" => Ok(Self::Stm),
            "rttm" => Ok(Self::Rttm),
            "ctm" => Ok(Self::Ctm),
            "lhotse" => Ok(Self::Lhotse),
            _ => Err(Error::Config(format!(
                "unknown format `{name}`: expected one of seglst, jsonl, stm, rttm, ctm, lhotse"
            ))),
        }
    }
}

/// file から読んだ segment と、読み込みで出た警告。
#[derive(Debug, Clone, PartialEq)]
pub struct Loaded {
    /// 読んだ segment。file の中の順
    pub segments: Vec<Segment>,
    /// 読み込みで出た警告（RTTM で読み飛ばした行など）
    pub warnings: Vec<Warning>,
}

/// 文字列を指定の形式として読む。
///
/// CTM は話者を file 名から決めるので、ここで読むと `speaker` は `None` になる。
/// RTTM で読み飛ばした行の警告は捨てる。どちらも要るときは [`load`] を使う。
///
/// # Errors
///
/// 形式どおりに読めないときは [`Error::Format`] を返す。
pub fn parse(text: &str, format: Format) -> Result<Vec<Segment>> {
    parse_from(text, format, None).map(|loaded| loaded.segments)
}

/// 文字列を読む。`path` は error の文面と警告に出す file 名と、CTM の話者に使う。
fn parse_from(text: &str, format: Format, path: Option<&Path>) -> Result<Loaded> {
    let name = path.map(|p| p.display().to_string());
    let src = Source(name.as_deref());
    let mut warnings = Vec::new();
    let segments = match format {
        Format::SegLst => seglst::parse(text)?,
        Format::Jsonl => jsonl::parse(text)?,
        Format::Stm => {
            let (segments, labels) = stm::parse(text, src)?;
            if let Some(first_line) = labels.first_line {
                warnings.push(Warning::StmLabelLines {
                    file: name.clone().unwrap_or_else(|| "<input>".into()),
                    count: labels.count,
                    first_line,
                });
            }
            segments
        }
        Format::Rttm => {
            let (segments, skipped) = rttm::parse(text, src)?;
            if skipped > 0 {
                warnings.push(Warning::SkippedRttmLines {
                    file: name.clone().unwrap_or_else(|| "<input>".into()),
                    count: skipped,
                });
            }
            segments
        }
        Format::Ctm => {
            // CTM には話者の列が無いので、1 file を 1 話者とし、file 名から最後の拡張子を除いたものを使う
            let speaker = path
                .and_then(Path::file_stem)
                .map(|stem| stem.to_string_lossy().into_owned());
            ctm::parse(text, src, speaker.as_deref())?
        }
        Format::Lhotse => lhotse::parse(text)?,
    };
    Ok(Loaded { segments, warnings })
}

/// segment の列を指定の形式の文字列にする。
///
/// # Errors
///
/// 書けない形式（CTM、Lhotse）のときと、STM・RTTM の列に入らない値（空白を含む id、
/// 時刻や話者の無い segment など）があるときは [`Error::Format`] を返す。
pub fn to_string(segments: &[Segment], format: Format) -> Result<String> {
    match format {
        Format::SegLst => Ok(seglst::to_string(segments)),
        Format::Jsonl => Ok(jsonl::to_string(segments)),
        Format::Stm => stm::to_string(segments),
        Format::Rttm => rttm::to_string(segments),
        Format::Ctm => Err(Error::Format("cannot write a CTM file".into())),
        Format::Lhotse => Err(Error::Format("cannot write a Lhotse manifest".into())),
    }
}

/// SegLST と同じ形の JSON の配列を segment の列にする。検証はしない。
///
/// # Errors
///
/// 配列でないときと、segment の key や型が合わないときは [`Error::Format`] を返す。
pub fn from_json(value: Value) -> Result<Vec<Segment>> {
    seglst::from_value(value)
}

/// segment の列を SegLST と同じ形の JSON の配列にする。
pub fn to_json(segments: &[Segment]) -> Value {
    Value::Array(segments.iter().map(segment::to_value).collect())
}

/// file を読み、読み込みで出た警告も返す。形式は `format` で指定し、無ければ拡張子で決める。
///
/// # Errors
///
/// 拡張子から形式が決まらないとき、拡張子が `.gz` のとき、file が読めないとき、
/// 形式どおりに読めないときは [`Error::Format`] を返す。
pub fn load(path: impl AsRef<Path>, format: Option<Format>) -> Result<Loaded> {
    let path = path.as_ref();
    let format = match format {
        Some(f) => f,
        None => Format::from_path(path)?,
    };
    if is_gzip(path) {
        return Err(Error::Format(format!(
            "gzip is not supported; decompress it first: {}",
            path.display()
        )));
    }
    let text = fs::read_to_string(path)
        .map_err(|e| Error::Format(format!("cannot read {}: {e}", path.display())))?;
    // Windows の editor が付ける BOM は serde_json が受け付けないので外す
    parse_from(
        text.strip_prefix('\u{feff}').unwrap_or(&text),
        format,
        Some(path),
    )
}

/// file を読む。形式は拡張子で決める。読み込みの警告は捨てる。警告が要るときは [`load`] を使う。
///
/// # Errors
///
/// 拡張子から形式が決まらないとき、file が読めないとき、形式どおりに読めないときは
/// [`Error::Format`] を返す。
pub fn read(path: impl AsRef<Path>) -> Result<Vec<Segment>> {
    load(path, None).map(|loaded| loaded.segments)
}

/// file を指定の形式として読む。拡張子は見ない。読み込みの警告は捨てる。
///
/// # Errors
///
/// file が読めないとき、拡張子が `.gz` のとき、形式どおりに読めないときは [`Error::Format`] を返す。
pub fn read_as(path: impl AsRef<Path>, format: Format) -> Result<Vec<Segment>> {
    load(path, Some(format)).map(|loaded| loaded.segments)
}

/// file に書く。形式は拡張子で決める。
///
/// # Errors
///
/// 拡張子から形式が決まらないとき、書けない形式のとき、形式の列に入らない値があるとき、
/// file に書けないときは [`Error::Format`] を返す。
pub fn write(path: impl AsRef<Path>, segments: &[Segment]) -> Result<()> {
    let path = path.as_ref();
    write_as(path, segments, Format::from_path(path)?)
}

/// file に指定の形式で書く。
///
/// # Errors
///
/// 書けない形式のとき、形式の列に入らない値があるとき、file に書けないときは
/// [`Error::Format`] を返す。
pub fn write_as(path: impl AsRef<Path>, segments: &[Segment], format: Format) -> Result<()> {
    let path = path.as_ref();
    let text = to_string(segments, format)?;
    fs::write(path, text)
        .map_err(|e| Error::Format(format!("cannot write {}: {e}", path.display())))
}

/// 拡張子が `.gz`（大文字小文字は問わない）なら真を返す。
pub fn is_gzip(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("gz"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_is_decided_by_extension() {
        let cases = [
            ("a.seglst.json", Format::SegLst),
            ("a.json", Format::SegLst),
            ("a.JSONL", Format::Jsonl),
            ("a.stm", Format::Stm),
            ("a.rttm", Format::Rttm),
            ("a.ctm", Format::Ctm),
        ];
        for (path, expected) in cases {
            assert_eq!(Format::from_path(Path::new(path)), Ok(expected), "{path}");
        }
        assert!(Format::from_path(Path::new("a.txt")).is_err());
        assert!(Format::from_path(Path::new("a")).is_err());
    }

    #[test]
    fn format_is_decided_by_name() {
        assert_eq!("seglst".parse(), Ok(Format::SegLst));
        assert_eq!("jsonl".parse(), Ok(Format::Jsonl));
        assert_eq!("lhotse".parse(), Ok(Format::Lhotse));
        assert!(matches!("JSON".parse::<Format>(), Err(Error::Config(_))));
    }

    #[test]
    fn read_as_ignores_extension() {
        let dir = std::env::temp_dir().join(format!("tmolus-read-as-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.txt");
        fs::write(&path, "{\"session_id\": \"s\"}\n").unwrap();
        assert_eq!(read_as(&path, Format::Jsonl).unwrap()[0].session_id, "s");
        assert!(read(&path).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn to_json_matches_seglst() {
        let src = r#"[{"session_id": "s", "speaker": "A", "words": "a b", "x": 1}]"#;
        let segments = seglst::parse(src).unwrap();
        let expected: Value = serde_json::from_str(src).unwrap();
        assert_eq!(to_json(&segments), expected);
        assert_eq!(from_json(expected).unwrap(), segments);
        assert!(from_json(Value::Null).is_err());
    }

    #[test]
    fn lhotse_is_read_only_by_name() {
        let text = r#"{"recording_id": "r", "start": 0, "duration": 1, "text": "a"}"#;
        assert_eq!(parse(text, Format::Lhotse).unwrap()[0].session_id, "r");
        assert!(matches!(
            parse(text, Format::Jsonl),
            Err(Error::Format(m)) if m.contains("lhotse")
        ));
        assert!(matches!(
            parse(&format!("[{text}]"), Format::SegLst),
            Err(Error::Format(m)) if m.contains("lhotse")
        ));
        assert!(matches!(
            to_string(&[], Format::Lhotse),
            Err(Error::Format(_))
        ));
    }

    #[test]
    fn ctm_cannot_be_written() {
        assert!(matches!(to_string(&[], Format::Ctm), Err(Error::Format(_))));
    }

    #[test]
    fn ctm_speaker_is_file_stem() {
        let dir = std::env::temp_dir().join(format!("tmolus-ctm-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("spk1.ctm");
        fs::write(&path, "s 1 0 0.5 a\n").unwrap();
        assert_eq!(read(&path).unwrap()[0].speaker.as_deref(), Some("spk1"));
        // 文字列から読むときは file 名が無いので話者も無い
        assert_eq!(
            parse("s 1 0 0.5 a\n", Format::Ctm).unwrap()[0].speaker,
            None
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn skipped_rttm_lines_are_warned() {
        let dir = std::env::temp_dir().join(format!("tmolus-rttm-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.rttm");
        fs::write(
            &path,
            "SPKR-INFO s 1 <NA> <NA> <NA> unknown A <NA> <NA>\n\
             SPEAKER s 1 0 1 <NA> <NA> A <NA> <NA>\n",
        )
        .unwrap();
        let loaded = load(&path, None).unwrap();
        assert_eq!(loaded.segments.len(), 1);
        assert_eq!(
            loaded.warnings,
            [Warning::SkippedRttmLines {
                file: path.display().to_string(),
                count: 1
            }]
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stm_label_lines_are_warned() {
        let dir = std::env::temp_dir().join(format!("tmolus-stm-label-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.stm");
        fs::write(&path, "s 1 A 0 1 a\ns 1 A 1 2 <o,f0,male> b\n").unwrap();
        assert_eq!(
            load(&path, None).unwrap().warnings,
            [Warning::StmLabelLines {
                file: path.display().to_string(),
                count: 1,
                first_line: 2
            }]
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn text_format_errors_name_the_file() {
        let dir = std::env::temp_dir().join(format!("tmolus-stm-err-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.stm");
        fs::write(&path, "s 1 A 0\n").unwrap();
        let expected = format!("{} line 1:", path.display());
        assert!(matches!(read(&path), Err(Error::Format(m)) if m.starts_with(&expected)));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn read_and_write_file() {
        let dir = std::env::temp_dir().join(format!("tmolus-io-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let src = r#"[{"session_id": "s", "speaker": "A", "start_time": 0.5, "end_time": 1.25, "words": "a b",
                       "channel": "1"}]"#;
        for name in ["a.seglst.json", "a.jsonl", "a.stm"] {
            let segments = seglst::parse(src).unwrap();
            let path = dir.join(name);
            write(&path, &segments).unwrap();
            assert_eq!(read(&path).unwrap(), segments, "{name}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn gzip_is_rejected_before_reading() {
        let path = Path::new("no-such-dir/supervisions.jsonl.GZ");
        assert!(is_gzip(path));
        assert!(!is_gzip(Path::new("a.jsonl")));
        assert!(matches!(
            read_as(path, Format::Lhotse),
            Err(Error::Format(m)) if m.starts_with("gzip is not supported")
        ));
    }

    #[test]
    fn bom_is_ignored() {
        let dir = std::env::temp_dir().join(format!("tmolus-bom-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.jsonl");
        fs::write(&path, "\u{feff}{\"session_id\": \"s\"}\n").unwrap();
        assert_eq!(read(&path).unwrap()[0].session_id, "s");
        fs::remove_dir_all(&dir).unwrap();
    }
}
