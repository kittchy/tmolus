//! HTML レポートに埋め込む音声。WAV から区間を切り出し、base64 の文字列にする。
//!
//! codec は持たない。WAV（PCM か float）の data を byte のまま切り出し、header を付け直す。

use std::path::Path;

use crate::{Error, Result};

/// WAV の format tag のうち、byte のまま切り出せるもの。PCM、IEEE float、WAVE_FORMAT_EXTENSIBLE
const PCM: u16 = 1;
const IEEE_FLOAT: u16 = 3;
const EXTENSIBLE: u16 = 0xFFFE;

/// 読み込んだ WAV。`fmt ` chunk の中身はそのまま書き戻す。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wav<'a> {
    fmt: &'a [u8],
    sample_rate: u32,
    block_align: usize,
    data: &'a [u8],
}

impl<'a> Wav<'a> {
    /// WAV の byte 列を読む。`name` は error の message に出す file 名。
    ///
    /// data chunk の長さが file の残りより長いとき（録音の途中で止まった file など）は、残りの分だけを使う。
    ///
    /// # Errors
    ///
    /// RIFF/WAVE でない、`fmt ` か `data` の chunk が無い、PCM と float 以外の符号化のときは
    /// [`Error::Format`] を返す。
    pub fn parse(bytes: &'a [u8], name: &str) -> Result<Self> {
        let bad = |what: &str| Error::Format(format!("{name}: {what}"));
        if bytes.get(0..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
            return Err(bad("not a WAV file (RIFF/WAVE header is missing)"));
        }
        let mut fmt = None;
        let mut data = None;
        let mut at = 12;
        while let (Some(id), Some(size)) = (bytes.get(at..at + 4), read_u32(bytes, at + 4)) {
            let body = at + 8;
            let end = body.saturating_add(size as usize);
            match id {
                b"fmt " => fmt = bytes.get(body..end),
                b"data" => {
                    data = bytes.get(body..end.min(bytes.len()));
                    break;
                }
                _ => {}
            }
            // chunk は 2 byte 境界にそろえる
            at = end.saturating_add(size as usize % 2);
        }
        let fmt = fmt.ok_or_else(|| bad("WAV file has no `fmt ` chunk"))?;
        let data = data.ok_or_else(|| bad("WAV file has no `data` chunk"))?;
        let tag = read_u16(fmt, 0).ok_or_else(|| bad("`fmt ` chunk is too short"))?;
        if ![PCM, IEEE_FLOAT, EXTENSIBLE].contains(&tag) {
            return Err(bad(&format!(
                "unsupported WAV encoding (format tag {tag}): only PCM and float WAV can be embedded"
            )));
        }
        let sample_rate = read_u32(fmt, 4).unwrap_or(0);
        let block_align = usize::from(read_u16(fmt, 12).unwrap_or(0));
        if sample_rate == 0 || block_align == 0 {
            return Err(bad("WAV file has zero sample rate or block size"));
        }
        // 半端な frame は使わない
        let frames = data.len() / block_align;
        let data = data.get(..frames * block_align).unwrap_or_default();
        Ok(Self {
            fmt,
            sample_rate,
            block_align,
            data,
        })
    }

    /// 1 秒あたりの frame の数。
    pub const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// 音声の長さ（秒）。
    pub fn duration(&self) -> f64 {
        self.frames() as f64 / f64::from(self.sample_rate)
    }

    fn frames(&self) -> usize {
        self.data.len() / self.block_align
    }

    /// `start` から `end` 秒までを切り出した WAV と、切り出した区間の実際の始まりと終わり（秒）を返す。
    ///
    /// 区間は frame の境界まで外側に広げ、音声の長さに収める。区間が空になれば `None` を返す。
    pub fn clip(&self, start: f64, end: f64) -> Option<(Vec<u8>, f64, f64)> {
        let rate = f64::from(self.sample_rate);
        let frames = self.frames();
        let to_frame = |t: f64| (t * rate).clamp(0.0, frames as f64);
        let first = to_frame(start).floor() as usize;
        let last = to_frame(end).ceil() as usize;
        if first >= last {
            return None;
        }
        // first < last <= frames なので範囲内
        let data = self
            .data
            .get(first * self.block_align..last * self.block_align)?;
        let fmt_pad = self.fmt.len() % 2;
        let riff_size = 4 + 8 + self.fmt.len() + fmt_pad + 8 + data.len();
        let mut out = Vec::with_capacity(8 + riff_size);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&u32::try_from(riff_size).ok()?.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&u32::try_from(self.fmt.len()).ok()?.to_le_bytes());
        out.extend_from_slice(self.fmt);
        out.resize(out.len() + fmt_pad, 0);
        out.extend_from_slice(b"data");
        out.extend_from_slice(&u32::try_from(data.len()).ok()?.to_le_bytes());
        out.extend_from_slice(data);
        Some((out, first as f64 / rate, last as f64 / rate))
    }
}

fn read_u16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// 埋め込んだ音声の 1 区間。
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// 元の segment の `audio_path`（入力に書かれたまま）
    pub path: String,
    /// 元の音声での始まり（秒）
    pub start: f64,
    /// 元の音声での終わり（秒）
    pub end: f64,
    /// 切り出した WAV
    pub wav: Vec<u8>,
}

/// 同じ音声の区間（始まり、終わり）を、重なるか接するものどうしまとめ、始まりの順に返す。
pub fn merge_spans(mut spans: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    spans.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (start, end) in spans {
        match out.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => out.push((start, end)),
        }
    }
    out
}

/// `audio_path` を、`dir` を基準にした file の path にする。`\` は `/` として扱う。
pub fn resolve(dir: &Path, audio_path: &str) -> std::path::PathBuf {
    dir.join(audio_path.replace('\\', "/"))
}

/// `audio_path` が埋め込みに使える path か。URL（scheme つきや `//` で始まるもの）は使わない。
///
/// HTML の JS が相対 path として参照するときと同じ条件にする。
pub fn usable_path(path: &str) -> bool {
    if path.is_empty() || path.starts_with("//") {
        return false;
    }
    // `[a-z][a-z0-9+.-]+:` で始まれば URL とみなす
    let mut chars = path.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return true;
    }
    let scheme: String = chars
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
        .collect();
    // scheme の文字は ASCII なので、1 + scheme.len() は文字の境界
    !(!scheme.is_empty() && path[1 + scheme.len()..].starts_with(':'))
}

/// `path` の WAV を読み、`spans`（秒の区間）を切り出す。区間はまとめてから切り出す。
///
/// # Errors
///
/// file が読めないとき、WAV として読めないときは [`Error::Format`] を返す。
pub fn clips(dir: &Path, audio_path: &str, spans: Vec<(f64, f64)>) -> Result<Vec<Clip>> {
    let file = resolve(dir, audio_path);
    let bytes = std::fs::read(&file)
        .map_err(|e| Error::Format(format!("cannot read audio {}: {e}", file.display())))?;
    let wav = Wav::parse(&bytes, &file.display().to_string())?;
    Ok(merge_spans(spans)
        .into_iter()
        .filter_map(|(start, end)| wav.clip(start, end))
        .map(|(wav, start, end)| Clip {
            path: audio_path.to_owned(),
            start,
            end,
            wav,
        })
        .collect())
}

/// byte 列を base64（RFC 4648、padding あり）にする。
pub fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk.first().copied().unwrap_or(0),
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        // 6 bit ずつ取り出すので添字は 64 未満
        let sextets = [n >> 18, n >> 12, n >> 6, n].map(|v| char::from(TABLE[(v & 63) as usize]));
        let keep = chunk.len() + 1;
        for (i, c) in sextets.into_iter().enumerate() {
            out.push(if i < keep { c } else { '=' });
        }
    }
    out
}

/// test 用に、16 bit mono の WAV を作る。sample の値は frame の番号
#[cfg(test)]
pub(crate) fn wav_bytes(rate: u32, frames: u16) -> Vec<u8> {
    let mut fmt = Vec::new();
    fmt.extend_from_slice(&PCM.to_le_bytes());
    fmt.extend_from_slice(&1u16.to_le_bytes());
    fmt.extend_from_slice(&rate.to_le_bytes());
    fmt.extend_from_slice(&(rate * 2).to_le_bytes());
    fmt.extend_from_slice(&2u16.to_le_bytes());
    fmt.extend_from_slice(&16u16.to_le_bytes());
    let data: Vec<u8> = (0..frames).flat_map(u16::to_le_bytes).collect();
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(4 + 8 + 16 + 8 + 4 + 8 + data.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    // 知らない chunk は読み飛ばす
    out.extend_from_slice(b"LIST");
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(b"abc\0");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&fmt);
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&data);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_cuts_frames_and_rewrites_header() {
        let bytes = wav_bytes(10, 100);
        let wav = Wav::parse(&bytes, "a.wav").unwrap();
        assert_eq!(wav.duration(), 10.0);
        let (out, start, end) = wav.clip(1.25, 2.01).unwrap();
        assert_eq!((start, end), (1.2, 2.1));
        let cut = Wav::parse(&out, "cut.wav").unwrap();
        assert_eq!(cut.sample_rate(), 10);
        let samples: Vec<u16> = cut
            .data
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(samples, (12..21).collect::<Vec<u16>>());
        assert_eq!(read_u32(&out, 4).unwrap() as usize, out.len() - 8);
    }

    #[test]
    fn clip_is_clamped_to_the_audio() {
        let bytes = wav_bytes(10, 20);
        let wav = Wav::parse(&bytes, "a.wav").unwrap();
        let (_, start, end) = wav.clip(-1.0, 5.0).unwrap();
        assert_eq!((start, end), (0.0, 2.0));
        assert!(wav.clip(3.0, 4.0).is_none());
        assert!(wav.clip(1.0, 1.0).is_none());
    }

    #[test]
    fn truncated_data_chunk_uses_what_is_there() {
        let mut bytes = wav_bytes(10, 20);
        bytes.truncate(bytes.len() - 3);
        let wav = Wav::parse(&bytes, "a.wav").unwrap();
        assert_eq!(wav.frames(), 18);
    }

    #[test]
    fn rejects_non_wav_and_compressed_wav() {
        let err = Wav::parse(b"fLaC\0\0\0\0", "a.flac").unwrap_err();
        assert!(matches!(err, Error::Format(m) if m.contains("a.flac") && m.contains("not a WAV")));
        let mut bytes = wav_bytes(10, 20);
        // ADPCM の format tag にする
        let tag = bytes.windows(4).position(|w| w == b"fmt ").unwrap() + 8;
        bytes[tag] = 2;
        let err = Wav::parse(&bytes, "a.wav").unwrap_err();
        assert!(matches!(err, Error::Format(m) if m.contains("format tag 2")));
    }

    #[test]
    fn merge_spans_joins_overlapping_and_touching() {
        let spans = vec![(5.0, 6.0), (0.0, 1.0), (0.5, 2.0), (2.0, 3.0), (7.0, 8.0)];
        assert_eq!(merge_spans(spans), vec![(0.0, 3.0), (5.0, 6.0), (7.0, 8.0)]);
    }

    #[test]
    fn base64_matches_rfc4648() {
        for (input, expected) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(input.as_bytes()), expected);
        }
    }

    #[test]
    fn usable_path_rejects_urls() {
        assert!(usable_path("audio/a.wav"));
        assert!(usable_path("../a.wav"));
        assert!(usable_path("/data/a.wav"));
        assert!(usable_path("a.wav"));
        assert!(!usable_path("https://example.com/a.wav"));
        assert!(!usable_path("//example.com/a.wav"));
        assert!(!usable_path("data:audio/wav;base64,AAAA"));
        assert!(!usable_path(""));
    }
}
