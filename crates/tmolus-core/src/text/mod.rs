//! text の正規化と tokenize。

use std::borrow::Cow;
use std::collections::HashMap;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::{IsNormalized, is_nfkc_quick};

use crate::model::{Segment, Token};
use crate::{Error, Result};

/// text の正規化の方法。既定は何もしない。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Normalizer {
    /// 何もしない
    #[default]
    None,
    /// Unicode の NFKC 正規化
    Nfkc,
    /// 呼び出し側が core に入る前に自前の関数で正規化した印。signature に `norm=custom` と出すために使い、
    /// ここでは text を変えない。正規化せずに選ぶと、signature と実際の処理が食い違う
    Custom,
}

impl Normalizer {
    /// text を正規化する。変わらないときは借りたまま返す。
    pub fn apply<'a>(&self, text: &'a str) -> Cow<'a, str> {
        match self {
            Self::None | Self::Custom => Cow::Borrowed(text),
            Self::Nfkc if is_nfkc_quick(text.chars()) == IsNormalized::Yes => Cow::Borrowed(text),
            Self::Nfkc => Cow::Owned(text.nfkc().collect()),
        }
    }
}

/// CER で空白を数えるかどうか。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum CerSpace {
    /// 空白を除く
    #[default]
    Ignore,
    /// 空白も 1 文字として数える。前後の空白は除く（jiwer と同じ）
    Count,
}

/// token の単位。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tokenizer {
    /// 空白で区切った単語
    Word,
    /// Unicode の code point
    Char(CerSpace),
}

impl Tokenizer {
    /// text を token の文字列に分ける。
    pub fn split<'a>(&self, text: &'a str) -> Vec<&'a str> {
        match self {
            Self::Word => text.split(is_space).filter(|s| !s.is_empty()).collect(),
            Self::Char(CerSpace::Ignore) => code_points(text)
                .filter(|c| !c.chars().all(is_space))
                .collect(),
            Self::Char(CerSpace::Count) => code_points(text.trim_matches(is_space)).collect(),
        }
    }
}

/// Python の `str.isspace` と同じ空白の判定。MeetEval と jiwer に数を合わせるため、
/// Rust の空白に U+001C〜U+001F を足す。
fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// text を 1 code point ずつの部分文字列に分ける。
fn code_points(text: &str) -> impl Iterator<Item = &str> {
    text.char_indices()
        .map(move |(i, c)| &text[i..i + c.len_utf8()])
}

/// token の文字列と id の対応表。ref と hyp で同じ表を使い、同じ文字列に同じ id を振る。
#[derive(Debug, Clone, Default)]
pub struct Vocab {
    ids: HashMap<String, u32>,
    strings: Vec<String>,
}

impl Vocab {
    /// 空の表を作る。
    pub fn new() -> Self {
        Self::default()
    }

    /// 文字列の id を返す。初めての文字列には新しい id を振る。
    ///
    /// # Errors
    ///
    /// 異なる文字列が `u32` で数えきれないほど多いときは [`Error::Format`] を返す。
    pub fn intern(&mut self, s: &str) -> Result<u32> {
        if let Some(&id) = self.ids.get(s) {
            return Ok(id);
        }
        let id = u32::try_from(self.strings.len())
            .map_err(|_| Error::Format("too many distinct tokens".into()))?;
        self.ids.insert(s.to_owned(), id);
        self.strings.push(s.to_owned());
        Ok(id)
    }

    /// id の文字列を返す。
    pub fn get(&self, id: u32) -> Option<&str> {
        self.strings.get(id as usize).map(String::as_str)
    }

    /// 振った id の数を返す。
    pub fn len(&self) -> usize {
        self.strings.len()
    }

    /// まだ 1 つも id を振っていなければ `true` を返す。
    pub fn is_empty(&self) -> bool {
        self.strings.is_empty()
    }
}

/// segment の列を token の列にする。
///
/// token は segment の順に並び、元の segment の番号を持つ。`words` が無い segment は
/// token を作らない。
///
/// # Errors
///
/// segment や異なる token が `u32` で数えきれないほど多いときは [`Error::Format`] を返す。
pub fn tokenize(
    segments: &[Segment],
    normalizer: Normalizer,
    tokenizer: Tokenizer,
    vocab: &mut Vocab,
) -> Result<Vec<Token>> {
    let mut tokens = Vec::new();
    for (i, seg) in segments.iter().enumerate() {
        let Some(words) = seg.words.as_deref() else {
            continue;
        };
        let segment = u32::try_from(i).map_err(|_| Error::Format("too many segments".into()))?;
        let text = normalizer.apply(words);
        for s in tokenizer.split(&text) {
            tokens.push(Token {
                id: vocab.intern(s)?,
                segment,
                span: None,
            });
        }
    }
    Ok(tokens)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    const CHAR: Tokenizer = Tokenizer::Char(CerSpace::Ignore);
    const CHAR_SPACE: Tokenizer = Tokenizer::Char(CerSpace::Count);

    #[test]
    fn none_keeps_text() {
        assert!(matches!(
            Normalizer::None.apply("ＡＢｶﾞ"),
            Cow::Borrowed("ＡＢｶﾞ")
        ));
    }

    #[test]
    fn nfkc_folds_width_and_composes() {
        let nfkc = Normalizer::Nfkc;
        // 全角英数は半角に
        assert_eq!(nfkc.apply("ＡＢＣ１２３"), "ABC123");
        // 半角カナは全角に。濁点も 1 文字に合わさる
        assert_eq!(nfkc.apply("ｶﾞｷﾞ"), "ガギ");
        // 結合文字の濁点も合わさる
        assert_eq!(nfkc.apply("か\u{3099}"), "が");
        // 全角空白は半角空白に
        assert_eq!(nfkc.apply("a\u{3000}b"), "a b");
        // 既に NFKC なら借りたまま返す
        assert!(matches!(nfkc.apply("今日は晴れ"), Cow::Borrowed(_)));
    }

    #[test]
    fn word_splits_on_whitespace() {
        assert_eq!(
            Tokenizer::Word.split("  今日 は\t晴れ\n"),
            ["今日", "は", "晴れ"]
        );
        // 全角空白も Unicode の空白なので区切りになる
        assert_eq!(Tokenizer::Word.split("今日\u{3000}は"), ["今日", "は"]);
        // Python の str.split と同じく U+001E も区切りになる
        assert_eq!(Tokenizer::Word.split("a\u{1e}b"), ["a", "b"]);
    }

    #[test]
    fn char_splits_into_code_points() {
        assert_eq!(CHAR.split("今日は"), ["今", "日", "は"]);
        assert_eq!(CHAR.split("ＡＢ"), ["Ａ", "Ｂ"]);
        // 半角カナの濁点は別の code point
        assert_eq!(CHAR.split("ｶﾞ"), ["ｶ", "ﾞ"]);
        // 結合文字も別の code point（U5）
        assert_eq!(CHAR.split("か\u{3099}"), ["か", "\u{3099}"]);
    }

    #[test]
    fn char_ignores_or_counts_spaces() {
        assert_eq!(CHAR.split(" a b\u{3000}c "), ["a", "b", "c"]);
        // 前後の空白は除き、間の空白は 1 つずつ数える
        assert_eq!(CHAR_SPACE.split(" a  b "), ["a", " ", " ", "b"]);
        assert_eq!(CHAR_SPACE.split("a\u{1f}"), ["a"]);
        assert_eq!(CHAR.split("a\u{1f}b"), ["a", "b"]);
    }

    #[test]
    fn whitespace_only_gives_no_tokens() {
        for tokenizer in [Tokenizer::Word, CHAR, CHAR_SPACE] {
            assert!(tokenizer.split(" \t\u{3000}\n").is_empty(), "{tokenizer:?}");
            assert!(tokenizer.split("").is_empty(), "{tokenizer:?}");
        }
    }

    fn seg(words: Option<&str>) -> Segment {
        Segment {
            session_id: "s".into(),
            speaker: None,
            start_time: None,
            end_time: None,
            words: words.map(Into::into),
            labels: BTreeMap::new(),
            extra: serde_json::Map::new(),
        }
    }

    #[test]
    fn tokens_keep_segment_index_and_share_ids() {
        let mut vocab = Vocab::new();
        let reference = [seg(Some("ａｂ")), seg(None), seg(Some("b c"))];
        let tokens = tokenize(&reference, Normalizer::Nfkc, CHAR, &mut vocab).unwrap();
        let pairs: Vec<(&str, u32)> = tokens
            .iter()
            .map(|t| (vocab.get(t.id).unwrap(), t.segment))
            .collect();
        assert_eq!(pairs, [("a", 0), ("b", 0), ("b", 2), ("c", 2)]);
        assert_eq!(tokens[1].id, tokens[2].id);
        assert!(tokens.iter().all(|t| t.span.is_none()));

        // hyp も同じ表を使うので、同じ文字列は同じ id になる
        let hyp = tokenize(&[seg(Some("c a"))], Normalizer::None, CHAR, &mut vocab).unwrap();
        assert_eq!(hyp[0].id, tokens[3].id);
        assert_eq!(hyp[1].id, tokens[0].id);
        assert_eq!(vocab.len(), 3);
    }
}
