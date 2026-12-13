//! 入力の segment と、計算の途中で使う token、編集操作、件数の型。

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::{Add, AddAssign};

use serde_json::{Map, Number, Value};

/// 時刻。浮動小数の誤差で区間の重なりの判定が揺れないよう、マイクロ秒の整数で持つ。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Time(i64);

impl Time {
    /// マイクロ秒から作る。
    pub const fn from_micros(micros: i64) -> Self {
        Self(micros)
    }

    /// マイクロ秒で返す。
    pub const fn as_micros(self) -> i64 {
        self.0
    }

    /// 秒から作る。マイクロ秒に丸める。有限でない値や `i64` に収まらない値は `None` を返す。
    pub fn from_secs_f64(secs: f64) -> Option<Self> {
        let micros = (secs * 1e6).round();
        // `as` は範囲外を飽和させるので、変換の前に範囲を確かめる
        (micros.is_finite() && micros >= i64::MIN as f64 && micros < i64::MAX as f64)
            .then_some(Self(micros as i64))
    }

    /// 秒で返す。
    pub fn as_secs_f64(self) -> f64 {
        self.0 as f64 / 1e6
    }
}

/// 時刻の区間。`start` から `end` まで。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    /// 始まりの時刻
    pub start: Time,
    /// 終わりの時刻
    pub end: Time,
}

/// segment に付く label の値。
#[derive(Debug, Clone, PartialEq)]
pub enum LabelValue {
    /// 文字列
    String(String),
    /// 文字列の list（複数の label）
    List(Vec<String>),
    /// 真偽値
    Bool(bool),
    /// 数値。整数か小数かを書き戻しで変えないよう、JSON の数値のまま持つ
    Number(Number),
}

/// 時刻を持つ 1 単語。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TimedWord {
    /// 単語の文字列
    pub word: String,
    /// 単語の区間
    pub span: Span,
}

/// 発話の text。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Words {
    /// 発話全体の text
    Text(String),
    /// 単語ごとに時刻を持つ単語の列。SegLST の `words`・`start_time`・`end_time` を同じ長さの
    /// list にした形に当たる
    Timed(Vec<TimedWord>),
}

impl Words {
    /// 発話の text を返す。`Timed` は単語を半角空白 1 つでつなぐ。
    pub fn text(&self) -> Cow<'_, str> {
        match self {
            Self::Text(s) => Cow::Borrowed(s),
            Self::Timed(words) => Cow::Owned(
                words
                    .iter()
                    .map(|w| w.word.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
        }
    }

    /// 単語ごとの時刻を持てば `true` を返す。
    pub const fn is_timed(&self) -> bool {
        matches!(self, Self::Timed(_))
    }
}

impl From<String> for Words {
    fn from(s: String) -> Self {
        Self::Text(s)
    }
}

impl From<&str> for Words {
    fn from(s: &str) -> Self {
        Self::Text(s.to_owned())
    }
}

/// 1 つの発話。SegLST の 1 要素に当たる。
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    /// 会議などの単位を表す id
    pub session_id: String,
    /// 話者の名前
    pub speaker: Option<String>,
    /// 発話の始まり。`words` が `Timed` のときは、読み込みで単語の始まりの最小を入れる
    pub start_time: Option<Time>,
    /// 発話の終わり。`words` が `Timed` のときは、読み込みで単語の終わりの最大を入れる
    pub end_time: Option<Time>,
    /// 発話の text。RTTM のように text を持たない入力では `None`
    pub words: Option<Words>,
    /// segment に付いた label。保持するだけで採点には使わない
    pub labels: BTreeMap<String, LabelValue>,
    /// 未知の key。書き戻しで落とさないために持つ
    pub extra: Map<String, Value>,
}

/// 比べる単位（単語または文字）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Token {
    /// 文字列を数値に置き換えた id。比較を整数で行うために使う
    pub id: u32,
    /// 元の segment の番号
    pub segment: u32,
    /// 推定した時刻。tcp 系の指標でだけ持つ
    pub span: Option<Span>,
}

/// alignment の 1 つの編集操作。`r` と `h` は ref と hyp の token の番号。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Op {
    /// 一致
    Match {
        /// ref の token の番号
        r: u32,
        /// hyp の token の番号
        h: u32,
    },
    /// 置換
    Sub {
        /// ref の token の番号
        r: u32,
        /// hyp の token の番号
        h: u32,
    },
    /// 削除（ref にあって hyp に無い）
    Del {
        /// ref の token の番号
        r: u32,
    },
    /// 挿入（hyp にあって ref に無い）
    Ins {
        /// hyp の token の番号
        h: u32,
    },
}

/// 誤りの件数。複数 session の合算は件数を足してから率を求める。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Counts {
    /// ref の token 数
    pub n: u64,
    /// 置換の件数
    pub sub: u64,
    /// 削除の件数
    pub del: u64,
    /// 挿入の件数
    pub ins: u64,
}

impl Counts {
    /// 誤りの総数（置換 + 削除 + 挿入）を返す。
    pub const fn errors(&self) -> u64 {
        self.sub + self.del + self.ins
    }

    /// 誤り率を返す。ref の token 数が 0 のときは `None` を返す。
    pub fn rate(&self) -> Option<f64> {
        (self.n > 0).then(|| self.errors() as f64 / self.n as f64)
    }

    /// 編集操作の列から件数を数える。
    pub fn from_ops<'a>(ops: impl IntoIterator<Item = &'a Op>) -> Self {
        let mut counts = Self::default();
        for op in ops {
            match op {
                Op::Match { .. } => counts.n += 1,
                Op::Sub { .. } => {
                    counts.n += 1;
                    counts.sub += 1;
                }
                Op::Del { .. } => {
                    counts.n += 1;
                    counts.del += 1;
                }
                Op::Ins { .. } => counts.ins += 1,
            }
        }
        counts
    }
}

impl Add for Counts {
    type Output = Self;

    fn add(self, rhs: Self) -> Self {
        Self {
            n: self.n + rhs.n,
            sub: self.sub + rhs.sub,
            del: self.del + rhs.del,
            ins: self.ins + rhs.ins,
        }
    }
}

impl AddAssign for Counts {
    fn add_assign(&mut self, rhs: Self) {
        *self = *self + rhs;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_is_errors_over_n() {
        let counts = Counts {
            n: 4,
            sub: 1,
            del: 1,
            ins: 2,
        };
        assert_eq!(counts.errors(), 4);
        assert_eq!(counts.rate(), Some(1.0));
    }

    #[test]
    fn rate_is_none_when_ref_is_empty() {
        let counts = Counts {
            ins: 3,
            ..Counts::default()
        };
        assert_eq!(counts.rate(), None);
        assert_eq!(counts.errors(), 3);
    }

    #[test]
    fn sessions_are_summed_before_dividing() {
        let a = Counts {
            n: 1,
            sub: 1,
            ..Counts::default()
        };
        let b = Counts {
            n: 9,
            ..Counts::default()
        };
        let mut total = a;
        total += b;
        assert_eq!(total.rate(), Some(0.1));
    }

    #[test]
    fn counts_from_ops() {
        let ops = [
            Op::Match { r: 0, h: 0 },
            Op::Sub { r: 1, h: 1 },
            Op::Del { r: 2 },
            Op::Ins { h: 2 },
        ];
        assert_eq!(
            Counts::from_ops(&ops),
            Counts {
                n: 3,
                sub: 1,
                del: 1,
                ins: 1
            }
        );
    }
}
