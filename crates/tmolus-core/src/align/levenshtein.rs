//! cost が S、D、I とも 1 の Levenshtein。
//!
//! 誤りの総数（編集距離）は、列の差分を bit で持つ方法（Myers 1999、Hyyrö 2003 の block 版）で求める。
//! 内訳と編集操作は、対角線の近くの帯だけを計算する（Ukkonen）。帯は小さく始め、足りなければ倍にする。
//! 総数が先に分かっている組（cp 系で選ばれた話者の組）は、その総数で幅を決めるので 1 回で済む。
//!
//! 内訳の選び方は kaldialign 0.12.0 の `LevenshteinEditDistance` と同じにする。
//! 各マスで、置換（一致）の cost が削除と挿入の両方より小さければ置換、
//! そうでなく削除が挿入より小さければ削除、それ以外は挿入を選ぶ。
//! 同点では置換より挿入と削除を、削除より挿入を選ぶことになる。

use std::collections::HashMap;

use super::Alignment;
use crate::model::{Counts, Op};

/// 帯の外のマスの cost。足しても溢れない大きさにする。
const INF: u32 = u32::MAX / 2;

/// 1 つの block が受け持つ ref の token の数。
const BLOCK: usize = u64::BITS as usize;

/// 誤りの総数（編集距離）だけを求める。内訳は求めない。
///
/// ref を 64 token ずつの block に分け、表の 1 列ぶんの縦の差分（+1 か -1 か 0）を bit で持ち、
/// hyp の 1 token ごとに block の数だけの bit 演算で次の列へ進める。
pub fn distance(reference: &[u32], hypothesis: &[u32]) -> u64 {
    let m = reference.len();
    if m == 0 {
        return hypothesis.len() as u64;
    }
    let blocks = m.div_ceil(BLOCK);
    // ref に出る token ごとに、その token がある block の番号と、block の中の位置の bit を、
    // block の順に並べる。token が無い block は持たないので、全体で ref の長さ以下に収まる
    let mut positions: HashMap<u32, Vec<(usize, u64)>> = HashMap::new();
    for (i, &token) in reference.iter().enumerate() {
        let list = positions.entry(token).or_default();
        let (block, bit) = (i / BLOCK, 1 << (i % BLOCK));
        match list.last_mut() {
            Some((b, mask)) if *b == block => *mask |= bit,
            _ => list.push((block, bit)),
        }
    }
    // 縦の差分。pv が +1、mv が -1 の位置。0 列目は上から 1 ずつ増えるので、すべて +1
    let mut pv = vec![u64::MAX; blocks];
    let mut mv = vec![0; blocks];
    // ref の最後の token の、最後の block の中での位置
    let last = (m - 1) % BLOCK;
    // 最後の行（ref をすべて使った行）の、今の列の値
    let mut score = m as i64;
    for token in hypothesis {
        let mut matches = positions.get(token).map_or(&[][..], Vec::as_slice).iter();
        let mut next = matches.next();
        // 0 行目は左から 1 ずつ増えるので、最初の block に入る横の差分は +1
        let mut hin: i64 = 1;
        for (b, (pv, mv)) in pv.iter_mut().zip(mv.iter_mut()).enumerate() {
            let eq = match next {
                Some(&(block, mask)) if block == b => {
                    next = matches.next();
                    mask
                }
                _ => 0,
            };
            let row = if b + 1 == blocks { last } else { BLOCK - 1 };
            hin = advance_block(pv, mv, eq, hin, row);
        }
        score += hin;
    }
    score.unsigned_abs()
}

/// 1 つの block を 1 列進める。`hin` は block の上の行から入る横の差分。
/// block の中の `row` 番目の行から出る横の差分を返す。
fn advance_block(pv: &mut u64, mv: &mut u64, eq: u64, hin: i64, row: usize) -> i64 {
    let (p, m) = (*pv, *mv);
    let hin_neg = u64::from(hin < 0);
    let xv = eq | m;
    let eq = eq | hin_neg;
    let xh = ((eq & p).wrapping_add(p) ^ p) | eq;
    let ph = m | !(xh | p);
    let mh = p & xh;
    let hout = ((ph >> row) & 1) as i64 - ((mh >> row) & 1) as i64;
    let ph = (ph << 1) | u64::from(hin > 0);
    let mh = (mh << 1) | hin_neg;
    *pv = mh | !(xv | ph);
    *mv = ph & xv;
    hout
}

/// 帯を小さく始めるときの、総数の想定。誤りの少ない組はこの幅の帯で済む。
const SMALL_BAND: u64 = 8;

/// 誤りの件数を求める。表は帯の 2 行ぶんだけ持つ。
pub fn counts(reference: &[u32], hypothesis: &[u32]) -> Counts {
    counts_with_distance(reference, hypothesis, SMALL_BAND)
}

/// 総数が `distance`（[`distance`] で求めたもの）と分かっている組の、誤りの件数を求める。
/// `distance` が総数より小さいと、帯を倍に広げてやり直すので遅くなるが、結果は変わらない。
pub(crate) fn counts_with_distance(reference: &[u32], hypothesis: &[u32], distance: u64) -> Counts {
    let cell = with_growing_band(reference, hypothesis, distance, |band| {
        forward_counts(reference, hypothesis, band)
    });
    Counts {
        n: reference.len() as u64,
        sub: u64::from(cell.sub),
        del: u64::from(cell.del),
        ins: u64::from(cell.ins),
    }
}

/// 編集操作の列まで求める。帯の中だけ、各マスでどこから来たかを記録する。
pub fn align(reference: &[u32], hypothesis: &[u32]) -> Alignment {
    let (band, dirs) = with_growing_band(reference, hypothesis, SMALL_BAND, |band| {
        let (cost, dirs) = forward_dirs(reference, hypothesis, band);
        (cost, (band, dirs))
    });
    Alignment {
        ops: trace_back(reference, hypothesis, band, &dirs),
    }
}

/// 帯。行 `r` では列 `h` が `r + lo ..= r + hi` の範囲だけを計算する。
#[derive(Debug, Clone, Copy)]
struct Band {
    lo: i64,
    hi: i64,
}

impl Band {
    /// 誤りの総数が `t` 以下の経路をすべて含む帯を作る。
    ///
    /// 対角線から `d = h - r` だけ離れたマスを通る経路の cost は、少なくとも
    /// `|d| + |delta - d|` になる（`delta` は長さの差）。これが `t` 以下の `d` を含める。
    /// 表の外に出る分は `m`（ref の長さ）と `n`（hyp の長さ）で切り詰める。
    fn new(t: u64, delta: i64, m: usize, n: usize) -> Self {
        let extra = (t.saturating_sub(delta.unsigned_abs()) / 2) as i64;
        Self {
            lo: (delta.min(0) - extra).max(-(m as i64)),
            hi: (delta.max(0) + extra).min(n as i64),
        }
    }

    fn width(self) -> usize {
        (self.hi - self.lo + 1) as usize
    }

    /// 行 `r` で計算する列の範囲。
    fn columns(self, r: usize, n: usize) -> std::ops::Range<usize> {
        let start = (r as i64 + self.lo).max(0);
        let end = (r as i64 + self.hi + 1).min(n as i64 + 1).max(start);
        start as usize..end as usize
    }

    /// 行 `r`、列 `h` のマスの、行の中での番号。
    fn index(self, r: usize, h: usize) -> usize {
        (h as i64 - r as i64 - self.lo) as usize
    }

    /// 行 `r`、列 `h` のマスが帯の中にあれば `true` を返す。
    fn contains(self, r: usize, h: usize) -> bool {
        let d = h as i64 - r as i64;
        self.lo <= d && d <= self.hi
    }
}

/// 総数が `start` 以下の経路を含む帯から計算し、総数が帯の想定に収まった結果を返す。
/// 収まらなければ帯を倍に広げてやり直す。`start` が編集距離なら 1 回で済む。
///
/// 帯の外を `INF` とみなして求めた総数が `t` 以下なら、最適な経路はすべて帯の中にあり、
/// 帯の中の最適な経路上のマスの値も正しい。だから内訳も帯なしの計算と一致する。
fn with_growing_band<T>(
    reference: &[u32],
    hypothesis: &[u32],
    start: u64,
    mut run: impl FnMut(Band) -> (u32, T),
) -> T {
    let delta = hypothesis.len() as i64 - reference.len() as i64;
    let max = (reference.len() + hypothesis.len()) as u64;
    let mut t = start.max(delta.unsigned_abs()).max(1);
    loop {
        let (cost, result) = run(Band::new(t, delta, reference.len(), hypothesis.len()));
        if u64::from(cost) <= t || t >= max {
            return result;
        }
        t = (t * 2).min(max);
    }
}

/// 1 マスの cost と、そこまでの内訳。
#[derive(Debug, Clone, Copy)]
struct Cell {
    cost: u32,
    sub: u32,
    del: u32,
    ins: u32,
}

const INF_CELL: Cell = Cell {
    cost: INF,
    sub: 0,
    del: 0,
    ins: 0,
};

/// どのマスから来たか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dir {
    /// 左上（一致または置換）
    Diag,
    /// 上（削除）
    Up,
    /// 左（挿入）
    Left,
}

/// kaldialign と同じ規則で、3 つの候補から 1 つを選ぶ。
fn choose(diag: u32, up: u32, left: u32) -> Dir {
    if diag < up && diag < left {
        Dir::Diag
    } else if up < left {
        Dir::Up
    } else {
        Dir::Left
    }
}

/// 帯の 2 行ぶんで前から計算し、終点の cost と内訳を返す。
fn forward_counts(reference: &[u32], hypothesis: &[u32], band: Band) -> (u32, Cell) {
    let (m, n) = (reference.len(), hypothesis.len());
    let w = band.width();
    let mut prev = vec![INF_CELL; w];
    let mut cur = vec![INF_CELL; w];
    for r in 0..=m {
        cur.fill(INF_CELL);
        for h in band.columns(r, n) {
            let j = band.index(r, h);
            cur[j] = if r == 0 {
                Cell {
                    cost: h as u32,
                    ins: h as u32,
                    ..INF_CELL
                }
            } else if h == 0 {
                Cell {
                    cost: r as u32,
                    del: r as u32,
                    ..INF_CELL
                }
            } else {
                // 左上は前の行の同じ番号、上は前の行の次の番号、左は同じ行の前の番号
                let diag = prev[j];
                let up = if j + 1 < w { prev[j + 1] } else { INF_CELL };
                let left = if j > 0 { cur[j - 1] } else { INF_CELL };
                let mismatch = reference[r - 1] != hypothesis[h - 1];
                let diag_cost = diag.cost + u32::from(mismatch);
                match choose(diag_cost, up.cost + 1, left.cost + 1) {
                    Dir::Diag => Cell {
                        cost: diag_cost,
                        sub: diag.sub + u32::from(mismatch),
                        ..diag
                    },
                    Dir::Up => Cell {
                        cost: up.cost + 1,
                        del: up.del + 1,
                        ..up
                    },
                    Dir::Left => Cell {
                        cost: left.cost + 1,
                        ins: left.ins + 1,
                        ..left
                    },
                }
            };
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    let cell = if band.contains(m, n) {
        prev[band.index(m, n)]
    } else {
        INF_CELL
    };
    (cell.cost, cell)
}

/// 帯の中で前から計算し、終点の cost と各マスの向きを返す。向きは行ごとに `width` 個並ぶ。
fn forward_dirs(reference: &[u32], hypothesis: &[u32], band: Band) -> (u32, Vec<Dir>) {
    let (m, n) = (reference.len(), hypothesis.len());
    let w = band.width();
    let mut dirs = vec![Dir::Diag; (m + 1) * w];
    let mut prev = vec![INF; w];
    let mut cur = vec![INF; w];
    for r in 0..=m {
        cur.fill(INF);
        for h in band.columns(r, n) {
            let j = band.index(r, h);
            let (cost, dir) = if r == 0 {
                (h as u32, Dir::Left)
            } else if h == 0 {
                (r as u32, Dir::Up)
            } else {
                let diag = prev[j] + u32::from(reference[r - 1] != hypothesis[h - 1]);
                let up = if j + 1 < w { prev[j + 1] } else { INF } + 1;
                let left = if j > 0 { cur[j - 1] } else { INF } + 1;
                let dir = choose(diag, up, left);
                let cost = match dir {
                    Dir::Diag => diag,
                    Dir::Up => up,
                    Dir::Left => left,
                };
                (cost, dir)
            };
            cur[j] = cost;
            dirs[r * w + j] = dir;
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    let cost = if band.contains(m, n) {
        prev[band.index(m, n)]
    } else {
        INF
    };
    (cost, dirs)
}

/// 終点から向きをたどり、先頭からの編集操作の列にする。
fn trace_back(reference: &[u32], hypothesis: &[u32], band: Band, dirs: &[Dir]) -> Vec<Op> {
    let w = band.width();
    let (mut r, mut h) = (reference.len(), hypothesis.len());
    let mut ops = Vec::with_capacity(r.max(h));
    while r > 0 || h > 0 {
        let dir = if r == 0 {
            Dir::Left
        } else if h == 0 {
            Dir::Up
        } else {
            dirs[r * w + band.index(r, h)]
        };
        match dir {
            Dir::Diag => {
                r -= 1;
                h -= 1;
                let (ri, hi) = (r as u32, h as u32);
                ops.push(if reference[r] == hypothesis[h] {
                    Op::Match { r: ri, h: hi }
                } else {
                    Op::Sub { r: ri, h: hi }
                });
            }
            Dir::Up => {
                r -= 1;
                ops.push(Op::Del { r: r as u32 });
            }
            Dir::Left => {
                h -= 1;
                ops.push(Op::Ins { h: h as u32 });
            }
        }
    }
    ops.reverse();
    ops
}

#[cfg(test)]
mod tests {
    use super::*;

    /// kaldialign の `LevenshteinEditDistance` をそのまま移した、帯なしの計算。
    fn naive_counts(reference: &[u32], hypothesis: &[u32]) -> Counts {
        let m = reference.len();
        let mut e: Vec<Cell> = (0..=m)
            .map(|r| Cell {
                cost: r as u32,
                sub: 0,
                del: r as u32,
                ins: 0,
            })
            .collect();
        for &hyp in hypothesis {
            let mut cur = e.clone();
            cur[0].ins += 1;
            cur[0].cost += 1;
            for r in 1..=m {
                let ins = e[r].cost + 1;
                let del = cur[r - 1].cost + 1;
                let mismatch = u32::from(hyp != reference[r - 1]);
                let sub = e[r - 1].cost + mismatch;
                cur[r] = if sub < ins && sub < del {
                    Cell {
                        cost: sub,
                        sub: e[r - 1].sub + mismatch,
                        ..e[r - 1]
                    }
                } else if del < ins {
                    Cell {
                        cost: del,
                        del: cur[r - 1].del + 1,
                        ..cur[r - 1]
                    }
                } else {
                    Cell {
                        cost: ins,
                        ins: e[r].ins + 1,
                        ..e[r]
                    }
                };
            }
            e = cur;
        }
        Counts {
            n: m as u64,
            sub: u64::from(e[m].sub),
            del: u64::from(e[m].del),
            ins: u64::from(e[m].ins),
        }
    }

    /// 再現できる疑似乱数（xorshift）。
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }

        /// 長さと語彙の大きさを乱数で決めた token 列。
        fn tokens(&mut self, max_len: u64, vocab: u64) -> Vec<u32> {
            let len = self.below(max_len + 1);
            (0..len).map(|_| self.below(vocab) as u32).collect()
        }

        /// `base` を少しだけ変えた token 列。誤りの少ない、帯が狭く済む入力を作る。
        fn mutate(&mut self, base: &[u32], vocab: u64, rate: u64) -> Vec<u32> {
            let mut out = Vec::new();
            for &t in base {
                match self.below(100) {
                    x if x < rate => {}
                    x if x < 2 * rate => out.push(self.below(vocab) as u32),
                    x if x < 3 * rate => {
                        out.push(t);
                        out.push(self.below(vocab) as u32);
                    }
                    _ => out.push(t),
                }
            }
            out
        }
    }

    fn check(reference: &[u32], hypothesis: &[u32]) {
        let expected = naive_counts(reference, hypothesis);
        assert_eq!(
            distance(reference, hypothesis),
            expected.errors(),
            "{reference:?} {hypothesis:?}"
        );
        assert_eq!(
            counts(reference, hypothesis),
            expected,
            "{reference:?} {hypothesis:?}"
        );
        let alignment = align(reference, hypothesis);
        assert_eq!(alignment.counts(), expected, "{reference:?} {hypothesis:?}");
        assert_valid(&alignment.ops, reference, hypothesis);
    }

    /// 編集操作の列が ref と hyp の token を 1 回ずつ順に使い、一致と置換が正しいことを確かめる。
    fn assert_valid(ops: &[Op], reference: &[u32], hypothesis: &[u32]) {
        let (mut r, mut h) = (0u32, 0u32);
        for op in ops {
            match *op {
                Op::Match { r: a, h: b } => {
                    assert_eq!((a, b), (r, h));
                    assert_eq!(reference[a as usize], hypothesis[b as usize]);
                    (r, h) = (r + 1, h + 1);
                }
                Op::Sub { r: a, h: b } => {
                    assert_eq!((a, b), (r, h));
                    assert_ne!(reference[a as usize], hypothesis[b as usize]);
                    (r, h) = (r + 1, h + 1);
                }
                Op::Del { r: a } => {
                    assert_eq!(a, r);
                    r += 1;
                }
                Op::Ins { h: b } => {
                    assert_eq!(b, h);
                    h += 1;
                }
            }
        }
        assert_eq!(
            (r as usize, h as usize),
            (reference.len(), hypothesis.len())
        );
    }

    #[test]
    fn empty_inputs() {
        check(&[], &[]);
        assert_eq!(align(&[], &[]).ops, []);
        assert_eq!(counts(&[], &[]), Counts::default());
    }

    #[test]
    fn one_side_empty() {
        assert_eq!(
            align(&[1, 2], &[]).ops,
            [Op::Del { r: 0 }, Op::Del { r: 1 }]
        );
        assert_eq!(
            align(&[], &[1, 2]).ops,
            [Op::Ins { h: 0 }, Op::Ins { h: 1 }]
        );
        check(&[1, 2, 3], &[]);
        check(&[], &[1, 2, 3]);
    }

    #[test]
    fn identical() {
        let tokens: Vec<u32> = (0..100).collect();
        let ops = align(&tokens, &tokens).ops;
        assert!(ops.iter().all(|op| matches!(op, Op::Match { .. })));
        assert_eq!(counts(&tokens, &tokens).errors(), 0);
    }

    #[test]
    fn breakdown_follows_kaldialign() {
        // ref「あい」と hyp「いあ」。総数 2 で、kaldialign は置換より挿入と削除を選ぶ
        let c = counts(&[0, 1], &[1, 0]);
        assert_eq!(c.errors(), 2);
        assert_eq!(c, naive_counts(&[0, 1], &[1, 0]));
        check(&[0, 1], &[1, 0]);
    }

    #[test]
    fn random_short_inputs_match_naive() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for _ in 0..3000 {
            let vocab = 1 + rng.below(4);
            let reference = rng.tokens(12, vocab);
            let hypothesis = rng.tokens(12, vocab);
            check(&reference, &hypothesis);
        }
    }

    #[test]
    fn random_inputs_across_block_boundaries_match_naive() {
        // ref の長さが 64 の倍数の前後になる入力。誤りの多い、話者を取り違えた組にあたる
        let mut rng = Rng(0x5851_f42d_4c95_7f2d);
        for len in [1, 63, 64, 65, 127, 128, 129, 200] {
            for _ in 0..10 {
                let vocab = 1 + rng.below(20);
                let reference: Vec<u32> = (0..len).map(|_| rng.below(vocab) as u32).collect();
                let hypothesis = rng.tokens(260, vocab);
                check(&reference, &hypothesis);
            }
        }
    }

    #[test]
    fn random_long_inputs_with_few_errors_match_naive() {
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        for i in 0..40 {
            let vocab = 2 + rng.below(30);
            let reference = rng.tokens(400, vocab);
            let rate = 1 + (i % 10);
            let hypothesis = rng.mutate(&reference, vocab, rate);
            check(&reference, &hypothesis);
        }
    }
}
