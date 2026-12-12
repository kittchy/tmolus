//! Levenshtein と、時刻の制約つき Levenshtein の alignment。

mod levenshtein;

pub use levenshtein::{align, counts};

use crate::model::{Counts, Op};

/// 1 組の token 列の alignment。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Alignment {
    /// 先頭から順に並べた編集操作
    pub ops: Vec<Op>,
}

impl Alignment {
    /// 編集操作から誤りの件数を数える。
    pub fn counts(&self) -> Counts {
        Counts::from_ops(&self.ops)
    }
}
