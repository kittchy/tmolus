//! 入力 file の読み書き。形式は拡張子か名前で決める。

mod jsonl;
mod lhotse;
mod seglst;
mod segment;
pub mod validate;

use std::fs;
use std::path::Path;
use std::str::FromStr;

use serde_json::Value;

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

/// 文字列を指定の形式として読む。
///
/// # Errors
///
/// 形式どおりに読めないときと、まだ読めない形式のときは [`Error::Format`] を返す。
pub fn parse(text: &str, format: Format) -> Result<Vec<Segment>> {
    match format {
        Format::SegLst => seglst::parse(text),
        Format::Jsonl => jsonl::parse(text),
        Format::Lhotse => lhotse::parse(text),
        other => Err(unsupported(other)),
    }
}

/// segment の列を指定の形式の文字列にする。
///
/// # Errors
///
/// 書けない形式（Lhotse）のときと、まだ書けない形式のときは [`Error::Format`] を返す。
pub fn to_string(segments: &[Segment], format: Format) -> Result<String> {
    match format {
        Format::SegLst => Ok(seglst::to_string(segments)),
        Format::Jsonl => Ok(jsonl::to_string(segments)),
        Format::Lhotse => Err(Error::Format("cannot write a Lhotse manifest".into())),
        other => Err(unsupported(other)),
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

/// file を読む。形式は拡張子で決める。
///
/// # Errors
///
/// 拡張子から形式が決まらないとき、file が読めないとき、形式どおりに読めないときは
/// [`Error::Format`] を返す。
pub fn read(path: impl AsRef<Path>) -> Result<Vec<Segment>> {
    let path = path.as_ref();
    read_as(path, Format::from_path(path)?)
}

/// file を指定の形式として読む。拡張子は見ない。
///
/// # Errors
///
/// file が読めないとき、拡張子が `.gz` のとき、形式どおりに読めないときは [`Error::Format`] を返す。
pub fn read_as(path: impl AsRef<Path>, format: Format) -> Result<Vec<Segment>> {
    let path = path.as_ref();
    if is_gzip(path) {
        return Err(Error::Format(format!(
            "gzip is not supported; decompress it first: {}",
            path.display()
        )));
    }
    let text = fs::read_to_string(path)
        .map_err(|e| Error::Format(format!("cannot read {}: {e}", path.display())))?;
    // Windows の editor が付ける BOM は serde_json が受け付けないので外す
    parse(text.strip_prefix('\u{feff}').unwrap_or(&text), format)
}

/// file に書く。形式は拡張子で決める。
///
/// # Errors
///
/// 拡張子から形式が決まらないとき、まだ書けない形式のとき、file に書けないときは
/// [`Error::Format`] を返す。
pub fn write(path: impl AsRef<Path>, segments: &[Segment]) -> Result<()> {
    let path = path.as_ref();
    write_as(path, segments, Format::from_path(path)?)
}

/// file に指定の形式で書く。
///
/// # Errors
///
/// まだ書けない形式のときと、file に書けないときは [`Error::Format`] を返す。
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

fn unsupported(format: Format) -> Error {
    Error::Format(format!("format {format:?} is not supported yet"))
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
    fn unsupported_format_is_error() {
        assert!(matches!(parse("", Format::Stm), Err(Error::Format(_))));
        assert!(matches!(
            to_string(&[], Format::Rttm),
            Err(Error::Format(_))
        ));
    }

    #[test]
    fn read_and_write_file() {
        let dir = std::env::temp_dir().join(format!("tmolus-io-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let src = r#"[{"session_id": "s", "words": "a b", "audio_path": "x.wav"}]"#;
        for name in ["a.seglst.json", "a.jsonl"] {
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
