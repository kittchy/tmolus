//! ref の話者と hyp の話者の対応づけ。

pub mod hungarian;

/// 誤りの総数が最小になる、ref の話者と hyp の話者の 1 対 1 の対応。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Assignment {
    /// 対応した（ref の話者, hyp の話者）の組
    pub pairs: Vec<(String, String)>,
    /// 対応する hyp の話者がいない ref の話者。発話はすべて削除になる
    pub unmatched_ref: Vec<String>,
    /// 対応する ref の話者がいない hyp の話者。発話はすべて挿入になる
    pub unmatched_hyp: Vec<String>,
}
