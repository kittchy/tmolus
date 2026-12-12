//! 時刻の制約つき Levenshtein。ref と hyp の token の区間が重なる組だけを、一致または置換で結べる。
//!
//! 内訳の選び方は MeetEval 0.4.3 の `time_constrained_levenshtein_distance_with_alignment` と同じにする。
//! 終点から後ろへたどり、各マスで、結べる組の一致または置換の cost が削除と挿入の両方より小さければ
//! 一致または置換、そうでなく削除が挿入より小さければ削除、それ以外は挿入を選ぶ。
//!
//! 表は、結べる組を含む列の範囲（行ごとの帯）だけを持つ。帯の外のマスは次の性質から求める。
//! `W(r, h) = V(r, h) - r - h`（`V` はマスの cost）とおくと、`W` は挿入と削除では変わらず、
//! 一致で 2、置換で 1 減る。だから `W` は行と列の両方について増えない。帯の左端と右端が
//! 行とともに減らない（下の行ほど右にある）とき、帯の右のマスの `W` は同じ行の帯の右端の値に等しく、
//! 帯の左のマスの `W` は、その列が帯の左に外れる直前の行の値のまま変わらない。

use std::cmp::Ordering;

use super::Alignment;
use crate::model::Op;

/// 時刻。マイクロ秒を `den` で割った有理数 `num / den`。発話を文字数で分けた位置を、割らずに持つ。
///
/// `|num| < 2^95`、`0 < den <= 2^32` を作る側で保証する。比べるときの積はどちらも 2^127 未満に収まる。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Instant {
    num: i128,
    den: i128,
}

impl Instant {
    /// `num / den` マイクロ秒の時刻を作る。範囲は呼び出し側が保証する。
    pub(crate) const fn new(num: i128, den: i128) -> Self {
        Self { num, den }
    }
}

impl PartialEq for Instant {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Instant {}

impl PartialOrd for Instant {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Instant {
    fn cmp(&self, other: &Self) -> Ordering {
        // 分母はどちらも正なので、掛け合わせても大小は変わらない
        (self.num * other.den).cmp(&(other.num * self.den))
    }
}

/// 時刻を持つ token。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TimedToken {
    /// 文字列の id
    pub id: u32,
    /// 区間の始まり
    pub start: Instant,
    /// 区間の終わり
    pub end: Instant,
}

/// 2 つの区間が重なれば `true` を返す。端が接するだけなら重ならない。
fn overlaps(a: &TimedToken, b: &TimedToken) -> bool {
    a.start < b.end && b.start < a.end
}

/// 編集操作の列まで求める。
pub(crate) fn align(reference: &[TimedToken], hypothesis: &[TimedToken]) -> Alignment {
    let mut table = Table::new(reference, hypothesis);
    table.fill();
    Alignment {
        ops: table.trace_back(),
    }
}

/// 表。行 `r`（ref の先頭 `r` 個）、列 `h`（hyp の先頭 `h` 個）のマスの `W` を、帯の中だけ持つ。
struct Table<'a> {
    reference: &'a [TimedToken],
    hypothesis: &'a [TimedToken],
    /// 行 `r` の帯の列の範囲 `(左端, 右端)`。`r` は 1 から `m`。番号 0 は使わない。
    /// 左端と右端は行とともに減らない。右端が左端より小さい行は帯が空
    bands: Vec<(usize, usize)>,
    /// 帯の左に外れた列の `W`。外れる前は使わない
    frozen: Vec<i64>,
    /// 帯の中の `W`。行の順に並べる
    cells: Vec<i64>,
    /// 行 `r` の帯の値が `cells` のどこから始まるか
    offsets: Vec<usize>,
}

impl<'a> Table<'a> {
    fn new(reference: &'a [TimedToken], hypothesis: &'a [TimedToken]) -> Self {
        let bands = bands(reference, hypothesis);
        Self {
            reference,
            hypothesis,
            bands,
            frozen: vec![0; hypothesis.len() + 1],
            cells: Vec::new(),
            offsets: vec![0; reference.len() + 1],
        }
    }

    /// 行 `r`、列 `h` のマスの `W` を返す。帯の中なら `fill` で求め終えた行だけを引ける。
    fn get(&self, r: usize, h: usize) -> i64 {
        if r == 0 || h == 0 {
            return 0;
        }
        let (lo, hi) = self.bands.get(r).copied().unwrap_or((1, 0));
        if h < lo {
            return self.frozen.get(h).copied().unwrap_or(0);
        }
        if h > hi {
            return self.get(r, hi);
        }
        self.offsets
            .get(r)
            .and_then(|&o| self.cells.get(o + (h - lo)))
            .copied()
            .unwrap_or(0)
    }

    /// 一致なら 2、置換なら 1。結べない組は `None`。
    fn gain(&self, r: usize, h: usize) -> Option<i64> {
        let (a, b) = (self.reference.get(r - 1)?, self.hypothesis.get(h - 1)?);
        overlaps(a, b).then_some(if a.id == b.id { 2 } else { 1 })
    }

    /// 前の行から順に帯の中を埋める。
    fn fill(&mut self) {
        let m = self.reference.len();
        let mut prev_lo = 1;
        // bands と offsets は長さ m + 1、frozen は長さ n + 1。r <= m、h < lo.min(n + 1) なので添字は範囲内
        for r in 1..=m {
            let (lo, hi) = self.bands[r];
            // 今の行で帯の左に外れる列の値を、前の行から写す
            for h in prev_lo..lo.min(self.hypothesis.len() + 1) {
                self.frozen[h] = self.get(r - 1, h);
            }
            prev_lo = prev_lo.max(lo);

            let width = (hi + 1).saturating_sub(lo);
            self.offsets[r] = self.cells.len();
            for h in lo..lo + width {
                let up = self.get(r - 1, h);
                let left = self.get(r, h - 1);
                let mut w = up.min(left);
                if let Some(gain) = self.gain(r, h) {
                    w = w.min(self.get(r - 1, h - 1) - gain);
                }
                self.cells.push(w);
            }
        }
    }

    /// 終点から MeetEval と同じ規則でたどり、先頭からの編集操作の列にする。
    fn trace_back(&self) -> Vec<Op> {
        let (mut r, mut h) = (self.reference.len(), self.hypothesis.len());
        let mut ops = Vec::with_capacity(r.max(h));
        while r > 0 || h > 0 {
            if r == 0 {
                h -= 1;
                ops.push(Op::Ins { h: h as u32 });
                continue;
            }
            if h == 0 {
                r -= 1;
                ops.push(Op::Del { r: r as u32 });
                continue;
            }
            let ins = self.get(r, h - 1);
            let del = self.get(r - 1, h);
            if let Some(gain) = self.gain(r, h) {
                let diag = self.get(r - 1, h - 1) - gain;
                if diag < del && diag < ins {
                    r -= 1;
                    h -= 1;
                    let (ri, hi) = (r as u32, h as u32);
                    ops.push(if gain == 2 {
                        Op::Match { r: ri, h: hi }
                    } else {
                        Op::Sub { r: ri, h: hi }
                    });
                    continue;
                }
            }
            if del < ins {
                r -= 1;
                ops.push(Op::Del { r: r as u32 });
            } else {
                h -= 1;
                ops.push(Op::Ins { h: h as u32 });
            }
        }
        ops.reverse();
        ops
    }
}

/// 行ごとの帯の列の範囲を求める。番号 0 は使わない。
///
/// 行 `r` の ref の token と重なりうる hyp の token は、終わりが ref の始まりより後のものの最初から、
/// 始まりが ref の終わりより前のものの最後までに収まる。これを、左端は後ろの行から、
/// 右端は前の行から累積して、行とともに減らないようにする。
fn bands(reference: &[TimedToken], hypothesis: &[TimedToken]) -> Vec<(usize, usize)> {
    let (m, n) = (reference.len(), hypothesis.len());
    // 先頭からの終わりの最大と、末尾からの始まりの最小。どちらも番号とともに減らない
    let mut max_end: Vec<Instant> = Vec::with_capacity(n);
    for t in hypothesis {
        let end = max_end.last().map_or(t.end, |&e| e.max(t.end));
        max_end.push(end);
    }
    let mut min_start: Vec<Instant> = Vec::with_capacity(n);
    for t in hypothesis.iter().rev() {
        let start = min_start.last().map_or(t.start, |&s| s.min(t.start));
        min_start.push(start);
    }
    min_start.reverse();

    let mut bands = vec![(n + 1, 0); m + 1];
    for (r, t) in reference.iter().enumerate() {
        // 列の番号は hyp の token の番号 + 1
        let first = max_end.partition_point(|&e| e <= t.start) + 1;
        let last = min_start.partition_point(|&s| s < t.end);
        bands[r + 1] = (first, last);
    }
    let mut hi = 0;
    for band in bands.iter_mut().skip(1) {
        hi = hi.max(band.1);
        band.1 = hi;
    }
    let mut lo = n + 1;
    for band in bands.iter_mut().skip(1).rev() {
        lo = lo.min(band.0);
        band.0 = lo;
    }
    bands
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(id: u32, start: i128, end: i128) -> TimedToken {
        TimedToken {
            id,
            start: Instant::new(start, 1),
            end: Instant::new(end, 1),
        }
    }

    /// 帯を使わず全部のマスを埋め、同じ規則で後ろからたどる素直な実装。MeetEval の `prune=False` と同じ。
    fn naive(reference: &[TimedToken], hypothesis: &[TimedToken]) -> Vec<Op> {
        let (m, n) = (reference.len(), hypothesis.len());
        let mut v = vec![vec![0i64; n + 1]; m + 1];
        for (h, cell) in v[0].iter_mut().enumerate() {
            *cell = h as i64;
        }
        for r in 1..=m {
            v[r][0] = r as i64;
            for h in 1..=n {
                let mut best = (v[r][h - 1] + 1).min(v[r - 1][h] + 1);
                if overlaps(&reference[r - 1], &hypothesis[h - 1]) {
                    let c = i64::from(reference[r - 1].id != hypothesis[h - 1].id);
                    best = best.min(v[r - 1][h - 1] + c);
                }
                v[r][h] = best;
            }
        }
        let (mut r, mut h) = (m, n);
        let mut ops = Vec::new();
        while r > 0 || h > 0 {
            if r == 0 {
                h -= 1;
                ops.push(Op::Ins { h: h as u32 });
                continue;
            }
            if h == 0 {
                r -= 1;
                ops.push(Op::Del { r: r as u32 });
                continue;
            }
            let ins = v[r][h - 1] + 1;
            let del = v[r - 1][h] + 1;
            if overlaps(&reference[r - 1], &hypothesis[h - 1]) {
                let same = reference[r - 1].id == hypothesis[h - 1].id;
                let diag = v[r - 1][h - 1] + i64::from(!same);
                if diag < del.min(ins) {
                    r -= 1;
                    h -= 1;
                    let (ri, hi) = (r as u32, h as u32);
                    ops.push(if same {
                        Op::Match { r: ri, h: hi }
                    } else {
                        Op::Sub { r: ri, h: hi }
                    });
                    continue;
                }
            }
            if del < ins {
                r -= 1;
                ops.push(Op::Del { r: r as u32 });
            } else {
                h -= 1;
                ops.push(Op::Ins { h: h as u32 });
            }
        }
        ops.reverse();
        ops
    }

    #[test]
    fn far_apart_tokens_are_not_matched() {
        let reference = [token(0, 0, 10)];
        let hypothesis = [token(0, 20, 30)];
        let alignment = align(&reference, &hypothesis);
        assert_eq!(alignment.ops, vec![Op::Del { r: 0 }, Op::Ins { h: 0 }]);
    }

    #[test]
    fn touching_ends_do_not_overlap() {
        let reference = [token(0, 0, 10)];
        assert_eq!(align(&reference, &[token(0, 10, 20)]).counts().errors(), 2);
        assert_eq!(align(&reference, &[token(0, 9, 20)]).counts().errors(), 0);
    }

    #[test]
    fn fractions_are_compared_exactly() {
        // 1/3 と 2/6 は等しいので接するだけ。1/3 と 1/3 + 1/600000 は重なる
        let a = TimedToken {
            id: 0,
            start: Instant::new(0, 1),
            end: Instant::new(1, 3),
        };
        let b = TimedToken {
            id: 0,
            start: Instant::new(2, 6),
            end: Instant::new(1, 1),
        };
        assert!(!overlaps(&a, &b));
        let c = TimedToken {
            start: Instant::new(199_999, 600_000),
            ..b
        };
        assert!(overlaps(&a, &c));
    }

    #[test]
    fn empty_sides() {
        let reference = [token(0, 0, 1), token(1, 1, 2)];
        assert_eq!(
            align(&reference, &[]).ops,
            vec![Op::Del { r: 0 }, Op::Del { r: 1 }]
        );
        assert_eq!(align(&[], &reference).counts().ins, 2);
        assert!(align(&[], &[]).ops.is_empty());
    }

    /// 再現できる乱数（線形合同法）。
    struct Lcg(u64);

    impl Lcg {
        fn below(&mut self, bound: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 33) % bound
        }
    }

    /// 始まりの順に並んだ ref の区間と、hyp の点を collar で広げた区間を作る。
    /// `shuffle` なら、時刻の順と並びの順が食い違う入力（話者が自分と重なる発話）にする。
    fn random_tokens(rng: &mut Lcg, collar: i128, shuffle: bool) -> Vec<TimedToken> {
        let mut t = 0i128;
        (0..rng.below(30))
            .map(|_| {
                t += i128::from(rng.below(4) as u8);
                let start = if shuffle {
                    t - i128::from(rng.below(6) as u8)
                } else {
                    t
                };
                let len = i128::from(rng.below(4) as u8);
                let id = rng.below(3) as u32;
                if collar < 0 {
                    token(id, start, start + len)
                } else {
                    token(id, start - collar, start + collar)
                }
            })
            .collect()
    }

    #[test]
    fn banded_table_matches_naive_table() {
        let mut rng = Lcg(7);
        for case in 0..3000 {
            let shuffle = case % 3 == 0;
            let collar = i128::from(rng.below(6) as u8);
            let reference = random_tokens(&mut rng, -1, shuffle);
            let hypothesis = random_tokens(&mut rng, collar, shuffle);
            let expected = naive(&reference, &hypothesis);
            let alignment = align(&reference, &hypothesis);
            assert_eq!(alignment.ops, expected, "case {case}");
        }
    }
}
