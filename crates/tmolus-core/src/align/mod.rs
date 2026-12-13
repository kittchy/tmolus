//! Levenshtein と、時刻の制約つき Levenshtein の alignment。
//! alignment を元の segment の位置に戻した形（[`SessionAlignment`]）もここで表す。

mod levenshtein;
pub(crate) mod time_constrained;

pub(crate) use levenshtein::counts_with_distance;
pub use levenshtein::{align, counts, distance};

use crate::assign::Assignment;
use crate::io::validate::{Side, Warning};
use crate::model::{Counts, Op, Segment, Time};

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

/// token の位置。session の中での segment の番号（入力の順）と、その segment の中での token の番号。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TokenAt {
    /// segment の番号。session の segment を入力の順に数える
    pub segment: u32,
    /// segment の中での token の番号
    pub token: u32,
}

/// 位置と文字列を持つ token。文字列は正規化した後のもの。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AlignedToken {
    /// 位置
    pub at: TokenAt,
    /// 文字列
    pub text: String,
}

/// 元の segment の位置に戻した編集操作。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AlignedOp {
    /// 一致
    Match {
        /// ref の token
        r: AlignedToken,
        /// hyp の token
        h: AlignedToken,
    },
    /// 置換
    Sub {
        /// ref の token
        r: AlignedToken,
        /// hyp の token
        h: AlignedToken,
    },
    /// 削除（ref にあって hyp に無い）
    Del {
        /// ref の token
        r: AlignedToken,
    },
    /// 挿入（hyp にあって ref に無い）
    Ins {
        /// hyp の token
        h: AlignedToken,
    },
}

impl AlignedOp {
    /// ref の token。挿入では `None`
    pub fn reference(&self) -> Option<&AlignedToken> {
        match self {
            Self::Match { r, .. } | Self::Sub { r, .. } | Self::Del { r } => Some(r),
            Self::Ins { .. } => None,
        }
    }

    /// hyp の token。削除では `None`
    pub fn hypothesis(&self) -> Option<&AlignedToken> {
        match self {
            Self::Match { h, .. } | Self::Sub { h, .. } | Self::Ins { h } => Some(h),
            Self::Del { .. } => None,
        }
    }

    /// 一致でなければ `true` を返す。
    pub fn is_error(&self) -> bool {
        !matches!(self, Self::Match { .. })
    }
}

/// 表示の 1 行に当たる編集操作のまとまり。1 つの segment が行の持ち主になる。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// 持ち主の segment が ref と hyp のどちらにあるか
    pub side: Side,
    /// 持ち主の segment の番号
    pub segment: u32,
    /// 先頭から順に並べた編集操作
    pub ops: Vec<AlignedOp>,
}

impl Line {
    /// 誤りを含めば `true` を返す。
    pub fn has_error(&self) -> bool {
        self.ops.iter().any(AlignedOp::is_error)
    }
}

/// 1 session の alignment。どの発話のどの token が誤ったかを引ける。
#[derive(Debug, Clone, PartialEq)]
pub struct SessionAlignment {
    /// session の id
    pub session_id: String,
    /// 誤りの件数
    pub counts: Counts,
    /// 話者の対応。cp 系と tcp 系だけが持つ
    pub assignment: Option<Assignment>,
    /// 表示の行。cp 系は持ち主の segment の `start_time` の順に並べる
    pub lines: Vec<Line>,
    /// session の ref の segment。入力の順で、[`TokenAt::segment`] はこの番号
    pub reference: Vec<Segment>,
    /// session の hyp の segment。入力の順
    pub hypothesis: Vec<Segment>,
    /// 採点は続けたが、利用者に知らせる事柄
    pub warnings: Vec<Warning>,
}

impl SessionAlignment {
    /// 全行の編集操作を、行の順に並べて返す。
    pub fn ops(&self) -> impl Iterator<Item = &AlignedOp> {
        self.lines.iter().flat_map(|l| &l.ops)
    }

    /// 行の持ち主の segment を返す。
    pub fn owner(&self, line: &Line) -> Option<&Segment> {
        let segments = match line.side {
            Side::Reference => &self.reference,
            Side::Hypothesis => &self.hypothesis,
        };
        segments.get(line.segment as usize)
    }
}

/// 1 本の編集操作の列を、表示の行に分ける。
///
/// ref の token を持つ操作は、その ref の segment の行に入る。挿入は、次の 2 つのどちらかなら今の行に続け、
/// どちらでもなければその hyp の segment の行を新しく始める。
/// - 直前に hyp の token を持った操作と同じ hyp の segment にある
/// - 今の行が ref の行で、挿入の後に ref の token を持つ操作が同じ ref の segment で続く（発話の途中の挿入）
pub fn lines(ops: Vec<AlignedOp>) -> Vec<Line> {
    // 各操作より後ろで、最初に ref の token を持つ操作の ref の segment
    let mut next_ref: Vec<Option<u32>> = vec![None; ops.len()];
    let mut seen = None;
    for (i, op) in ops.iter().enumerate().rev() {
        next_ref[i] = seen;
        if let Some(r) = op.reference() {
            seen = Some(r.at.segment);
        }
    }
    let mut lines: Vec<Line> = Vec::new();
    let mut last_hyp: Option<u32> = None;
    for (op, next_ref) in ops.into_iter().zip(next_ref) {
        let owner = match (op.reference(), op.hypothesis()) {
            (Some(r), _) => (Side::Reference, r.at.segment),
            (None, Some(h)) => (Side::Hypothesis, h.at.segment),
            (None, None) => continue,
        };
        let continues = lines.last().is_some_and(|line| {
            (line.side, line.segment) == owner
                || (owner.0 == Side::Hypothesis
                    && (last_hyp == Some(owner.1)
                        || (line.side == Side::Reference && next_ref == Some(line.segment))))
        });
        if let Some(h) = op.hypothesis() {
            last_hyp = Some(h.at.segment);
        }
        match lines.last_mut() {
            Some(line) if continues => line.ops.push(op),
            _ => lines.push(Line {
                side: owner.0,
                segment: owner.1,
                ops: vec![op],
            }),
        }
    }
    lines
}

/// 行を持ち主の segment の `start_time` の順に並べる。同時刻は ref を先に、次に segment の番号の順。
/// `start_time` の無い持ち主が 1 つでもあれば、並べ替えない。
pub fn sort_lines(lines: &mut [Line], reference: &[Segment], hypothesis: &[Segment]) {
    let start = |line: &Line| -> Option<Time> {
        let segments = match line.side {
            Side::Reference => reference,
            Side::Hypothesis => hypothesis,
        };
        segments.get(line.segment as usize)?.start_time
    };
    if lines.iter().any(|l| start(l).is_none()) {
        return;
    }
    lines.sort_by_key(|l| (start(l), l.side == Side::Hypothesis, l.segment));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tok(segment: u32, token: u32, text: &str) -> AlignedToken {
        AlignedToken {
            at: TokenAt { segment, token },
            text: text.into(),
        }
    }

    fn owners(lines: &[Line]) -> Vec<(Side, u32, usize)> {
        lines
            .iter()
            .map(|l| (l.side, l.segment, l.ops.len()))
            .collect()
    }

    #[test]
    fn insertion_in_same_hyp_segment_stays_on_line() {
        let ops = vec![
            AlignedOp::Match {
                r: tok(0, 0, "a"),
                h: tok(0, 0, "a"),
            },
            AlignedOp::Ins { h: tok(0, 1, "x") },
            AlignedOp::Match {
                r: tok(0, 1, "b"),
                h: tok(0, 2, "b"),
            },
        ];
        assert_eq!(owners(&lines(ops)), [(Side::Reference, 0, 3)]);
    }

    #[test]
    fn new_segments_start_new_lines() {
        let ops = vec![
            AlignedOp::Match {
                r: tok(0, 0, "a"),
                h: tok(0, 0, "a"),
            },
            // ref の segment が変わる
            AlignedOp::Del { r: tok(1, 0, "b") },
            // hyp の segment が変わる挿入
            AlignedOp::Ins { h: tok(1, 0, "c") },
            AlignedOp::Ins { h: tok(1, 1, "d") },
        ];
        assert_eq!(
            owners(&lines(ops)),
            [
                (Side::Reference, 0, 1),
                (Side::Reference, 1, 1),
                (Side::Hypothesis, 1, 2)
            ]
        );
    }

    #[test]
    fn ref_segment_boundary_inside_hyp_segment() {
        // ref は "ab" と "cd"、hyp は "abc" と "d"。行は ref の segment で切る
        let ops = vec![
            AlignedOp::Match {
                r: tok(0, 0, "a"),
                h: tok(0, 0, "a"),
            },
            AlignedOp::Match {
                r: tok(0, 1, "b"),
                h: tok(0, 1, "b"),
            },
            AlignedOp::Match {
                r: tok(1, 0, "c"),
                h: tok(0, 2, "c"),
            },
            AlignedOp::Match {
                r: tok(1, 1, "d"),
                h: tok(1, 0, "d"),
            },
        ];
        assert_eq!(
            owners(&lines(ops)),
            [(Side::Reference, 0, 2), (Side::Reference, 1, 2)]
        );
    }

    #[test]
    fn insertion_inside_ref_segment_stays_on_line() {
        // ref は 1 発話 "a b c"、hyp は "a" と "x b c" の 2 発話。x は ref の発話の途中の挿入
        let ops = vec![
            AlignedOp::Match {
                r: tok(0, 0, "a"),
                h: tok(0, 0, "a"),
            },
            AlignedOp::Ins { h: tok(1, 0, "x") },
            AlignedOp::Match {
                r: tok(0, 1, "b"),
                h: tok(1, 1, "b"),
            },
            AlignedOp::Match {
                r: tok(0, 2, "c"),
                h: tok(1, 2, "c"),
            },
        ];
        assert_eq!(owners(&lines(ops)), [(Side::Reference, 0, 4)]);
    }
}
