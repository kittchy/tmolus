//! 指標の共通 interface。新しい指標は [`Metric`] を実装して足す。

use crate::Result;
use crate::assign::Assignment;
use crate::model::{Counts, Segment, Time};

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

    /// 1 session を採点する
    fn score(&self, ctx: &SessionContext<'_>) -> Result<SessionScore>;
}
