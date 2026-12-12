//! text の正規化と tokenize。

use std::borrow::Cow;
use std::collections::HashMap;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::{IsNormalized, is_nfkc_quick};
use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};

use crate::model::{Segment, Token, Words};
use crate::{Error, Result};

/// text の正規化の方法。既定は何もしない。
///
/// 組み込みの処理は、選んだものを `nfkc` → `lower` → `punct` の順に適用する。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Normalizer {
    /// Unicode の NFKC 正規化
    nfkc: bool,
    /// 小文字化（Unicode の小文字の対応）
    lower: bool,
    /// Unicode の General Category が `P` で始まる文字を消す。jiwer 4.0.0 の `RemovePunctuation` と同じ
    punct: bool,
    /// 呼び出し側が core に入る前に自前の関数で正規化した印。signature に `custom` と出すために使い、
    /// ここでは text を変えない。正規化せずに選ぶと、signature と実際の処理が食い違う
    custom: bool,
}

impl Normalizer {
    /// 何もしない。
    pub const NONE: Self = Self {
        nfkc: false,
        lower: false,
        punct: false,
        custom: false,
    };
    /// NFKC 正規化だけをする。
    pub const NFKC: Self = Self {
        nfkc: true,
        ..Self::NONE
    };
    /// 呼び出し側の関数で正規化した。
    pub const CUSTOM: Self = Self {
        custom: true,
        ..Self::NONE
    };

    /// NFKC 正規化を足す。
    pub const fn with_nfkc(self) -> Self {
        Self { nfkc: true, ..self }
    }

    /// 小文字化を足す。
    pub const fn with_lower(self) -> Self {
        Self {
            lower: true,
            ..self
        }
    }

    /// 句読点の除去を足す。
    pub const fn with_punct(self) -> Self {
        Self {
            punct: true,
            ..self
        }
    }

    /// `nfkc`、`lower`、`punct`、`none` の名前から組み立てる。適用の順は名前の順に依らない。
    ///
    /// # Errors
    ///
    /// `none` を他の名前と組み合わせたときと、未知の名前（空文字列を含む）があるときに
    /// [`Error::Config`] を返す。
    pub fn from_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Result<Self> {
        let names: Vec<&str> = names.into_iter().collect();
        if names.len() > 1 && names.contains(&"none") {
            return Err(Error::Config(
                "normalizer `none` cannot be combined with other normalizers".into(),
            ));
        }
        let mut normalizer = Self::NONE;
        for name in names {
            normalizer = match name {
                "none" => normalizer,
                "nfkc" => normalizer.with_nfkc(),
                "lower" => normalizer.with_lower(),
                "punct" => normalizer.with_punct(),
                _ => {
                    return Err(Error::Config(format!(
                        "unknown normalizer `{name}`: expected none, nfkc, lower or punct"
                    )));
                }
            };
        }
        Ok(normalizer)
    }

    /// signature に出す名前を返す。選んだ処理を適用の順に `+` でつなぐ。何も選ばなければ `none`。
    /// 呼び出し側の関数は core に入る前に掛かるので、`custom` は先頭に出す。
    pub fn name(&self) -> String {
        let steps: Vec<&str> = [
            (self.custom, "custom"),
            (self.nfkc, "nfkc"),
            (self.lower, "lower"),
            (self.punct, "punct"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect();
        if steps.is_empty() {
            "none".into()
        } else {
            steps.join("+")
        }
    }

    /// text を正規化する。変わらないときは借りたまま返す。
    pub fn apply<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let mut text = Cow::Borrowed(text);
        if self.nfkc && is_nfkc_quick(text.chars()) != IsNormalized::Yes {
            text = Cow::Owned(text.nfkc().collect());
        }
        if self.lower && text.chars().any(|c| c.to_lowercase().ne([c])) {
            text = Cow::Owned(text.to_lowercase());
        }
        if self.punct && text.chars().any(is_punct) {
            text = Cow::Owned(text.chars().filter(|&c| !is_punct(c)).collect());
        }
        text
    }
}

/// Unicode の General Category が `P` で始まる文字（句読点）なら `true` を返す。
fn is_punct(c: char) -> bool {
    c.general_category_group() == GeneralCategoryGroup::Punctuation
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
    Ok(tokenize_words(segments, normalizer, tokenizer, vocab)?
        .into_iter()
        .map(|(token, _)| token)
        .collect())
}

/// [`tokenize`] と同じ token の列を、token が属する単語の番号とともに返す。
///
/// 単語の番号は、`words` が [`Words::Timed`] の segment の token だけが持つ。
pub(crate) fn tokenize_words(
    segments: &[Segment],
    normalizer: Normalizer,
    tokenizer: Tokenizer,
    vocab: &mut Vocab,
) -> Result<Vec<(Token, Option<u32>)>> {
    let mut tokens = Vec::new();
    for (i, seg) in segments.iter().enumerate() {
        let Some(words) = &seg.words else {
            continue;
        };
        let segment = u32::try_from(i).map_err(|_| Error::Format("too many segments".into()))?;
        let (text, starts) = normalize_words(words, normalizer);
        for s in tokenizer.split(&text) {
            let token = Token {
                id: vocab.intern(s)?,
                segment,
                span: None,
            };
            let word = match &starts {
                None => None,
                Some(starts) => {
                    // split は text の部分文字列を返すので、差が text の中の byte の位置になる
                    let offset = (s.as_ptr() as usize)
                        .checked_sub(text.as_ptr() as usize)
                        .filter(|&offset| offset <= text.len())
                        .ok_or_else(|| {
                            Error::Config("token is not a part of the normalized text".into())
                        })?;
                    let index = starts
                        .partition_point(|&start| start <= offset)
                        .saturating_sub(1);
                    Some(u32::try_from(index).map_err(|_| Error::Format("too many words".into()))?)
                }
            };
            tokens.push((token, word));
        }
    }
    Ok(tokens)
}

/// 発話の text を正規化する。`Timed` は単語ごとに正規化して半角空白 1 つでつなぎ、
/// 各単語が始まる byte の位置も返す。単語の間の空白は前の単語に属する。
fn normalize_words(words: &Words, normalizer: Normalizer) -> (Cow<'_, str>, Option<Vec<usize>>) {
    match words {
        Words::Text(text) => (normalizer.apply(text), None),
        Words::Timed(words) => {
            let mut text = String::new();
            let mut starts = Vec::with_capacity(words.len());
            for (i, w) in words.iter().enumerate() {
                if i > 0 {
                    text.push(' ');
                }
                starts.push(text.len());
                text.push_str(&normalizer.apply(&w.word));
            }
            (Cow::Owned(text), Some(starts))
        }
    }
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
            Normalizer::NONE.apply("ＡＢｶﾞ"),
            Cow::Borrowed("ＡＢｶﾞ")
        ));
    }

    #[test]
    fn nfkc_folds_width_and_composes() {
        let nfkc = Normalizer::NFKC;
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
    fn lower_folds_case() {
        let lower = Normalizer::NONE.with_lower();
        assert_eq!(lower.apply("Hello ÄÖ"), "hello äö");
        // 大文字が無ければ借りたまま返す
        assert!(matches!(lower.apply("今日は hi"), Cow::Borrowed(_)));
    }

    #[test]
    fn punct_removes_punctuation_only() {
        let punct = Normalizer::NONE.with_punct();
        // 句読点（P*）は消し、空白は残す。jiwer と同じく単語の中の `'` も消える
        assert_eq!(punct.apply("Hello, world! don't"), "Hello world dont");
        assert_eq!(punct.apply("今日は、晴れ。「です」"), "今日は晴れです");
        // 記号（S*）は句読点ではないので残す
        assert_eq!(punct.apply("1+1=2 $5"), "1+1=2 $5");
        assert!(matches!(punct.apply("no marks"), Cow::Borrowed(_)));
    }

    #[test]
    fn steps_apply_in_fixed_order() {
        let all = Normalizer::NFKC.with_lower().with_punct();
        // 全角の Ａ と ！ は NFKC で半角になってから小文字化と句読点除去を受ける
        assert_eq!(all.apply("ＡＢ！ Cd."), "ab cd");
    }

    #[test]
    fn from_names_combines_and_rejects() {
        let n = Normalizer::from_names(["punct", "lower", "nfkc"]).unwrap();
        assert_eq!(n, Normalizer::NFKC.with_lower().with_punct());
        assert_eq!(Normalizer::from_names(["none"]).unwrap(), Normalizer::NONE);
        for bad in [&["none", "lower"][..], &["upper"], &[""]] {
            assert!(
                matches!(
                    Normalizer::from_names(bad.iter().copied()),
                    Err(Error::Config(_))
                ),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn name_joins_steps() {
        assert_eq!(Normalizer::NONE.name(), "none");
        assert_eq!(Normalizer::NFKC.name(), "nfkc");
        assert_eq!(Normalizer::CUSTOM.name(), "custom");
        // 組み合わせの順に依らず、適用の順に出す
        let n = Normalizer::NONE.with_punct().with_lower().with_nfkc();
        assert_eq!(n.name(), "nfkc+lower+punct");
        // 呼び出し側の関数は core の処理より先に掛かる
        assert_eq!(Normalizer::CUSTOM.with_nfkc().name(), "custom+nfkc");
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
        let tokens = tokenize(&reference, Normalizer::NFKC, CHAR, &mut vocab).unwrap();
        let pairs: Vec<(&str, u32)> = tokens
            .iter()
            .map(|t| (vocab.get(t.id).unwrap(), t.segment))
            .collect();
        assert_eq!(pairs, [("a", 0), ("b", 0), ("b", 2), ("c", 2)]);
        assert_eq!(tokens[1].id, tokens[2].id);
        assert!(tokens.iter().all(|t| t.span.is_none()));

        // hyp も同じ表を使うので、同じ文字列は同じ id になる
        let hyp = tokenize(&[seg(Some("c a"))], Normalizer::NONE, CHAR, &mut vocab).unwrap();
        assert_eq!(hyp[0].id, tokens[3].id);
        assert_eq!(hyp[1].id, tokens[0].id);
        assert_eq!(vocab.len(), 3);
    }
}
