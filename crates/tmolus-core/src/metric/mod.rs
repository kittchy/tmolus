//! 指標の共通 interface。新しい指標は [`Metric`] を実装して足す。

mod cp;
mod error_rate;

pub use cp::CpErrorRate;
pub use error_rate::ErrorRate;

use crate::assign::Assignment;
use crate::io::validate::Warning;
use crate::model::{Counts, Segment, Time};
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

/// 1 session の結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionScore {
    /// text の指標の結果
    Text(TextScore),
    /// DER の結果
    Der(DerScore),
}

/// 指標の共通 interface。session をまたいで並列に呼ばれる。
pub trait Metric: Send + Sync {
    /// 指標の名前。`cpcer` のように小文字で返す
    fn name(&self) -> &str;

    /// 入力に求める key
    fn requires(&self) -> Requirements;

    /// 結果に影響する設定を表す 1 行。項目の順は固定し、既定値のままでも出す
    fn signature(&self) -> String;

    /// 1 session を採点する
    ///
    /// # Errors
    ///
    /// 必要な key が無いときは [`Error::MissingKey`] を返す。ほかの error は実装ごとに決める。
    fn score(&self, ctx: &SessionContext<'_>) -> Result<SessionScore>;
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
