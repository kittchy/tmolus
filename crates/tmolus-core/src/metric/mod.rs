//! 指標の共通 interface。新しい指標は [`Metric`] を実装して足す。

mod cp;
mod der;
mod error_rate;
mod jer;
mod orc;
mod tcp;

pub use cp::CpErrorRate;
pub use der::{Der, DerOverlap, DerTimeline};
pub use error_rate::ErrorRate;
pub use jer::Jer;
pub use orc::{MAX_EXACT_CELLS, OrcAlgorithm, OrcErrorRate};
pub use tcp::{TcpErrorRate, check_collar_is_used};

use crate::align::{AlignedOp, AlignedToken, SessionAlignment, TokenAt};
use crate::assign::Assignment;
use crate::io::validate::Warning;
use crate::model::{Counts, Op, Segment, Time};
use crate::text::{Normalizer, Tokenizer, Vocab, tokenize_words};
use crate::{Error, Result};

/// 指標が入力に求める key。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Requirements {
    /// `speaker` が要る
    pub speaker: bool,
    /// `start_time` と `end_time` が要る
    pub time: bool,
    /// `words` が要る
    pub words: bool,
}

impl Requirements {
    /// すべての segment が必要な key を持つか確かめる。
    ///
    /// # Errors
    ///
    /// 足りない key があれば、最初に見つけた key を [`Error::MissingKey`] で返す。
    pub fn check(&self, metric: &str, segments: &[Segment]) -> Result<()> {
        for seg in segments {
            let missing = if self.speaker && seg.speaker.is_none() {
                Some("speaker")
            } else if self.time && seg.start_time.is_none() {
                Some("start_time")
            } else if self.time && seg.end_time.is_none() {
                Some("end_time")
            } else if self.words && seg.words.is_none() {
                Some("words")
            } else {
                None
            };
            if let Some(key) = missing {
                return Err(Error::MissingKey {
                    metric: metric.into(),
                    key: key.into(),
                });
            }
        }
        Ok(())
    }
}

/// 1 session ぶんの入力。
#[derive(Debug, Clone, Copy)]
pub struct SessionContext<'a> {
    /// session の id
    pub session_id: &'a str,
    /// ref の segment
    pub reference: &'a [Segment],
    /// hyp の segment
    pub hypothesis: &'a [Segment],
}

/// text の指標（WER、CER、cp 系、tcp 系）の 1 session の結果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextScore {
    /// 誤りの件数
    pub counts: Counts,
    /// 話者の対応。cp 系と tcp 系だけが持つ
    pub assignment: Option<Assignment>,
    /// ref の segment ごとに割り当てた hyp の話者。segment の番号は session の中での入力の順。
    /// ORC 系だけが持ち、token の無い segment は `None`
    pub segment_assignment: Option<Vec<Option<String>>>,
    /// 採点は続けたが、利用者に知らせる事柄
    pub warnings: Vec<Warning>,
}

/// DER の 1 session の結果。時間は「話者 × 時間」で数える。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DerScore {
    /// 話しているのに検出されなかった時間
    pub miss: Time,
    /// 話していないのに検出された時間
    pub false_alarm: Time,
    /// 別の話者とされた時間
    pub confusion: Time,
    /// ref の発話時間の合計
    pub total: Time,
}

impl std::ops::AddAssign for DerScore {
    fn add_assign(&mut self, other: Self) {
        let add = |a: Time, b: Time| Time::from_micros(a.as_micros().saturating_add(b.as_micros()));
        self.miss = add(self.miss, other.miss);
        self.false_alarm = add(self.false_alarm, other.false_alarm);
        self.confusion = add(self.confusion, other.confusion);
        self.total = add(self.total, other.total);
    }
}

impl DerScore {
    /// 誤りの時間の合計（miss + false alarm + confusion）。
    pub fn errors(&self) -> Time {
        Time::from_micros(
            self.miss
                .as_micros()
                .saturating_add(self.false_alarm.as_micros())
                .saturating_add(self.confusion.as_micros()),
        )
    }

    /// 誤り率。ref の発話時間の合計が 0 のときは `None`。
    pub fn rate(&self) -> Option<f64> {
        (self.total.as_micros() > 0)
            .then(|| self.errors().as_micros() as f64 / self.total.as_micros() as f64)
    }
}

/// JER の、ref の話者 1 人の結果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct SpeakerJer {
    /// ref の話者
    pub reference: String,
    /// 対応した hyp の話者。対応が無ければ `None`
    pub hypothesis: Option<String>,
    /// ref の話者と hyp の話者がどちらも話している時間。対応が無ければ 0
    pub intersection: Time,
    /// ref の話者と hyp の話者の少なくとも一方が話している時間。対応が無ければ ref の話者の時間
    pub union: Time,
}

impl SpeakerJer {
    /// 話者の誤り率 (union − intersection) / union。union が 0 のときは 1。
    pub fn rate(&self) -> f64 {
        let union = self.union.as_micros();
        if union <= 0 {
            return 1.0;
        }
        union.saturating_sub(self.intersection.as_micros()) as f64 / union as f64
    }
}

/// JER の結果。全体の結果は、全 session の ref の話者を並べたもの。
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct JerScore {
    /// ref の話者ごとの結果。session の中では話者の名前の順
    pub speakers: Vec<SpeakerJer>,
}

impl std::ops::AddAssign for JerScore {
    fn add_assign(&mut self, other: Self) {
        self.speakers.extend(other.speakers);
    }
}

impl JerScore {
    /// 話者ごとの誤り率の合計。
    pub fn error_sum(&self) -> f64 {
        self.speakers.iter().map(SpeakerJer::rate).sum()
    }

    /// 話者ごとの誤り率の平均。ref の話者がいないときは `None`。
    pub fn rate(&self) -> Option<f64> {
        (!self.speakers.is_empty()).then(|| self.error_sum() / self.speakers.len() as f64)
    }
}

/// 1 session の結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionScore {
    /// text の指標の結果
    Text(TextScore),
    /// DER の結果
    Der(DerScore),
    /// JER の結果
    Jer(JerScore),
}

/// 指標の共通 interface。session をまたいで並列に呼ばれる。
pub trait Metric: Send + Sync {
    /// 指標の名前。`cpcer` のように小文字で返す
    fn name(&self) -> &str;

    /// 入力に求める key
    fn requires(&self) -> Requirements;

    /// 結果に影響する設定を表す 1 行。項目の順は固定し、既定値のままでも出す
    fn signature(&self) -> String;

    /// 入力に応じて変わる項目も含めた signature を返す。既定の実装は [`Metric::signature`] を返す
    fn signature_for(&self, reference: &[Segment], hypothesis: &[Segment]) -> String {
        let _ = (reference, hypothesis);
        self.signature()
    }

    /// 1 session を採点する
    ///
    /// # Errors
    ///
    /// 必要な key が無いときは [`Error::MissingKey`] を返す。ほかの error は実装ごとに決める。
    fn score(&self, ctx: &SessionContext<'_>) -> Result<SessionScore>;

    /// 採点する session の id（ref にある session）を見て、指標の設定についての警告を返す。
    /// 既定の実装は何も返さない
    fn session_warnings(&self, session_ids: &[&str]) -> Vec<Warning> {
        let _ = session_ids;
        Vec::new()
    }

    /// 1 session の alignment を、元の segment の位置に戻して返す。
    ///
    /// # Errors
    ///
    /// alignment を持たない指標（既定の実装）は [`Error::Config`] を返す。
    /// 必要な key が無いときは [`Error::MissingKey`] を返す。
    fn align(&self, ctx: &SessionContext<'_>) -> Result<SessionAlignment> {
        let _ = ctx;
        Err(Error::Config(format!(
            "metric `{}` does not produce an alignment",
            self.name()
        )))
    }
}

/// 発話をつないだ 1 本の token の列。各 token の元の位置も持つ。
#[derive(Debug, Clone, Default)]
pub(crate) struct Stream {
    /// token の id
    pub ids: Vec<u32>,
    /// token の元の位置。`ids` と同じ長さ
    pub at: Vec<TokenAt>,
    /// token が属する、segment の中の単語の番号。単語ごとの時刻を持つ segment の token だけが持つ。
    /// `ids` と同じ長さ
    pub words: Vec<Option<u32>>,
}

impl Stream {
    /// `segments` を `order` の番号の順につなぐ。位置の segment の番号は `segments` の中での番号にする。
    pub fn new(
        segments: &[Segment],
        order: &[usize],
        normalizer: Normalizer,
        tokenizer: Tokenizer,
        vocab: &mut Vocab,
    ) -> Result<Self> {
        let ordered: Vec<Segment> = order
            .iter()
            .map(|&i| segments.get(i).cloned().ok_or_else(|| out_of_range(i)))
            .collect::<Result<_>>()?;
        let tokens = tokenize_words(&ordered, normalizer, tokenizer, vocab)?;
        let mut stream = Self {
            ids: Vec::with_capacity(tokens.len()),
            at: Vec::with_capacity(tokens.len()),
            words: Vec::with_capacity(tokens.len()),
        };
        let mut last: Option<(u32, u32)> = None;
        for (t, word) in tokens {
            let token = match last {
                Some((seg, n)) if seg == t.segment => n + 1,
                _ => 0,
            };
            last = Some((t.segment, token));
            let index = t.segment as usize;
            let original = order
                .get(index)
                .copied()
                .ok_or_else(|| out_of_range(index))?;
            let segment =
                u32::try_from(original).map_err(|_| Error::Format("too many segments".into()))?;
            stream.ids.push(t.id);
            stream.at.push(TokenAt { segment, token });
            stream.words.push(word);
        }
        Ok(stream)
    }
}

fn out_of_range(i: usize) -> Error {
    Error::Config(format!("segment {i} does not exist"))
}

/// token 列の番号で表した編集操作を、元の位置と文字列を持つ操作にする。
pub(crate) fn resolve(
    ops: &[Op],
    reference: &Stream,
    hypothesis: &Stream,
    vocab: &Vocab,
) -> Result<Vec<AlignedOp>> {
    let token = |stream: &Stream, i: u32| -> Result<AlignedToken> {
        let i = i as usize;
        match (
            stream.at.get(i),
            stream.ids.get(i).and_then(|&id| vocab.get(id)),
        ) {
            (Some(&at), Some(text)) => Ok(AlignedToken {
                at,
                text: text.to_owned(),
            }),
            _ => Err(Error::Config(format!(
                "alignment refers to token {i}, which does not exist"
            ))),
        }
    };
    ops.iter()
        .map(|op| {
            Ok(match *op {
                Op::Match { r, h } => AlignedOp::Match {
                    r: token(reference, r)?,
                    h: token(hypothesis, h)?,
                },
                Op::Sub { r, h } => AlignedOp::Sub {
                    r: token(reference, r)?,
                    h: token(hypothesis, h)?,
                },
                Op::Del { r } => AlignedOp::Del {
                    r: token(reference, r)?,
                },
                Op::Ins { h } => AlignedOp::Ins {
                    h: token(hypothesis, h)?,
                },
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn seg(speaker: bool, time: bool, words: bool) -> Segment {
        Segment {
            session_id: "s".into(),
            speaker: speaker.then(|| "A".into()),
            start_time: time.then(Time::default),
            end_time: time.then(Time::default),
            words: words.then(|| "a".into()),
            labels: BTreeMap::new(),
            extra: serde_json::Map::new(),
        }
    }

    #[test]
    fn missing_key_names_metric_and_key() {
        let der = Requirements {
            speaker: true,
            time: true,
            words: false,
        };
        assert_eq!(der.check("der", &[seg(true, true, false)]), Ok(()));
        assert_eq!(
            der.check("der", &[seg(true, true, false), seg(true, false, false)]),
            Err(Error::MissingKey {
                metric: "der".into(),
                key: "start_time".into()
            })
        );
        let cpwer = Requirements {
            speaker: true,
            words: true,
            ..Requirements::default()
        };
        assert_eq!(
            cpwer.check("cpwer", &[seg(true, false, false)]),
            Err(Error::MissingKey {
                metric: "cpwer".into(),
                key: "words".into()
            })
        );
        assert_eq!(
            cpwer.check("cpwer", &[seg(false, false, true)]),
            Err(Error::MissingKey {
                metric: "cpwer".into(),
                key: "speaker".into()
            })
        );
    }
}
