//! text の正規化と tokenize。

/// text の正規化の方法。既定は何もしない。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Normalizer {
    /// 何もしない
    #[default]
    None,
    /// Unicode の NFKC 正規化
    Nfkc,
}

/// CER で空白を数えるかどうか。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum CerSpace {
    /// 空白を除く
    #[default]
    Ignore,
    /// 空白も 1 文字として数える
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
