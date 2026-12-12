//! 費用の合計が最小になる 1 対 1 の対応を求める Hungarian 法。
//!
//! 行と列の数が違うときは、足りない側に「空の相手」を補って正方行列にしてから解く。
//! 空の相手と組んだときの費用は、呼び出し側が行ごと・列ごとに渡す。
//! 計算量は O(n³)（n は行と列の多い方の数）。

use crate::{Error, Result};

/// 対応を求めた結果。添字は呼び出し側が渡した行列の行と列の番号。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Matching {
    /// 対応した（行, 列）の組。行の番号の昇順に並ぶ
    pub pairs: Vec<(usize, usize)>,
    /// 空の相手と組んだ行。昇順に並ぶ
    pub unmatched_rows: Vec<usize>,
    /// 空の相手と組んだ列。昇順に並ぶ
    pub unmatched_cols: Vec<usize>,
    /// 空の相手と組んだ分も含めた、費用の合計
    pub total: f64,
}

/// 費用の合計が最小になる、行と列の 1 対 1 の対応を求める。
///
/// - `cost[i][j]`: 行 `i` と列 `j` を組ませたときの費用。どの行も長さは `col_alone.len()`
/// - `row_alone[i]`: 行 `i` が空の相手と組んだときの費用
/// - `col_alone[j]`: 列 `j` が空の相手と組んだときの費用
///
/// 空の相手は、行と列のうち数が少ない側にだけ、差の数だけ補う。
/// そのため、行と列の両方が空の相手と組むことはない。
///
/// 合計が同じ対応が複数あるときに、どれを選ぶかは決めていない。
///
/// # Errors
///
/// 行列の形が合わないときと、有限でない費用があるときは [`Error::Config`] を返す。
pub fn solve(cost: &[Vec<f64>], row_alone: &[f64], col_alone: &[f64]) -> Result<Matching> {
    let rows = row_alone.len();
    let cols = col_alone.len();
    // 形が合わないと結果が黙って誤り、有限でない費用があると増加路の探索が終わらないので、
    // 解く前に確かめる。どちらも O(行 × 列) で、解く手間より小さい
    if cost.len() != rows || cost.iter().any(|row| row.len() != cols) {
        return Err(Error::Config(format!(
            "cost matrix must be {rows} x {cols} to match row_alone and col_alone"
        )));
    }
    if !cost
        .iter()
        .flatten()
        .chain(row_alone)
        .chain(col_alone)
        .all(|c| c.is_finite())
    {
        return Err(Error::Config("assignment costs must be finite".into()));
    }

    let n = rows.max(cols);
    // 補った行列の (i, j) の費用。i >= rows は空の行、j >= cols は空の列
    let padded = |i: usize, j: usize| -> f64 {
        match (i < rows, j < cols) {
            (true, true) => cost[i][j],
            (true, false) => row_alone[i],
            (false, true) => col_alone[j],
            (false, false) => 0.0,
        }
    };
    let row_of_col = assign_square(n, padded);

    let mut col_of_row = vec![usize::MAX; n];
    for (j, &i) in row_of_col.iter().enumerate() {
        col_of_row[i] = j;
    }

    let mut matching = Matching::default();
    for (i, &j) in col_of_row.iter().enumerate() {
        matching.total += padded(i, j);
        match (i < rows, j < cols) {
            (true, true) => matching.pairs.push((i, j)),
            (true, false) => matching.unmatched_rows.push(i),
            (false, true) => matching.unmatched_cols.push(j),
            (false, false) => {}
        }
    }
    matching.unmatched_cols.sort_unstable();
    Ok(matching)
}

/// n × n の行列で、費用の合計が最小になる対応を求める。列 `j` と組んだ行の番号を返す。
///
/// 行を 1 つずつ足し、そのたびに最短の増加路を Dijkstra 法の要領で探す。
/// 行と列に持たせた potential `u`、`v` で、どのマスも `cost - u - v >= 0` に保つ。
fn assign_square(n: usize, cost: impl Fn(usize, usize) -> f64) -> Vec<usize> {
    // 列の番号 n は、まだ足していない行を仮に置く番兵の列
    let sentinel = n;
    let mut u = vec![0.0; n];
    let mut v = vec![0.0; n + 1];
    // 列と組んでいる行。usize::MAX は空き
    let mut row_of_col = vec![usize::MAX; n + 1];
    // 最短路で、その列の 1 つ手前の列
    let mut prev_col = vec![sentinel; n + 1];

    for i in 0..n {
        row_of_col[sentinel] = i;
        let mut col = sentinel;
        let mut dist = vec![f64::INFINITY; n + 1];
        let mut done = vec![false; n + 1];
        loop {
            done[col] = true;
            let row = row_of_col[col];
            let mut delta = f64::INFINITY;
            let mut next = sentinel;
            for j in 0..n {
                if done[j] {
                    continue;
                }
                let reduced = cost(row, j) - u[row] - v[j];
                if reduced < dist[j] {
                    dist[j] = reduced;
                    prev_col[j] = col;
                }
                if dist[j] < delta {
                    delta = dist[j];
                    next = j;
                }
            }
            for j in 0..=n {
                if done[j] {
                    u[row_of_col[j]] += delta;
                    v[j] -= delta;
                } else {
                    dist[j] -= delta;
                }
            }
            col = next;
            if row_of_col[col] == usize::MAX {
                break;
            }
        }
        // 見つけた増加路に沿って、組み合わせを 1 つずつ付け替える
        while col != sentinel {
            let before = prev_col[col];
            row_of_col[col] = row_of_col[before];
            col = before;
        }
    }
    row_of_col.truncate(n);
    row_of_col
}

#[cfg(test)]
mod tests {
    use super::*;

    /// すべての対応を試して、合計の最小値を求める。
    fn brute_force(cost: &[Vec<f64>], row_alone: &[f64], col_alone: &[f64]) -> f64 {
        let n = row_alone.len().max(col_alone.len());
        let padded = |i: usize, j: usize| match (i < row_alone.len(), j < col_alone.len()) {
            (true, true) => cost[i][j],
            (true, false) => row_alone[i],
            (false, true) => col_alone[j],
            (false, false) => 0.0,
        };
        let mut perm: Vec<usize> = (0..n).collect();
        let mut best = f64::INFINITY;
        permute(&mut perm, 0, &mut |p| {
            let total = p.iter().enumerate().map(|(i, &j)| padded(i, j)).sum();
            best = f64::min(best, total);
        });
        best
    }

    fn permute(p: &mut [usize], k: usize, visit: &mut impl FnMut(&[usize])) {
        if k == p.len() {
            visit(p);
            return;
        }
        for i in k..p.len() {
            p.swap(k, i);
            permute(p, k + 1, visit);
            p.swap(k, i);
        }
    }

    /// test の入力を作る、再現できる乱数（線形合同法）。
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

    /// 結果が 1 対 1 で、合計が選んだ組の費用の和と一致することを確かめる。
    fn check_consistent(m: &Matching, cost: &[Vec<f64>], row_alone: &[f64], col_alone: &[f64]) {
        let mut rows: Vec<usize> = m.pairs.iter().map(|&(i, _)| i).collect();
        rows.extend(&m.unmatched_rows);
        rows.sort_unstable();
        assert_eq!(rows, (0..row_alone.len()).collect::<Vec<_>>());
        let mut cols: Vec<usize> = m.pairs.iter().map(|&(_, j)| j).collect();
        cols.extend(&m.unmatched_cols);
        cols.sort_unstable();
        assert_eq!(cols, (0..col_alone.len()).collect::<Vec<_>>());

        let total: f64 = m.pairs.iter().map(|&(i, j)| cost[i][j]).sum::<f64>()
            + m.unmatched_rows.iter().map(|&i| row_alone[i]).sum::<f64>()
            + m.unmatched_cols.iter().map(|&j| col_alone[j]).sum::<f64>();
        assert_eq!(m.total, total);
    }

    #[test]
    fn picks_the_cheaper_crossing() {
        let cost = vec![vec![4.0, 1.0], vec![2.0, 5.0]];
        let m = solve(&cost, &[10.0, 10.0], &[10.0, 10.0]).unwrap();
        assert_eq!(m.pairs, vec![(0, 1), (1, 0)]);
        assert!(m.unmatched_rows.is_empty());
        assert!(m.unmatched_cols.is_empty());
        assert_eq!(m.total, 3.0);
    }

    #[test]
    fn single_pair() {
        let m = solve(&[vec![7.0]], &[3.0], &[4.0]).unwrap();
        assert_eq!(m.pairs, vec![(0, 0)]);
        assert_eq!(m.total, 7.0);
    }

    #[test]
    fn more_rows_than_cols_leaves_the_cheapest_row_alone() {
        // 行 1 を空の相手と組ませると、合計は 1 + 2 + 1 = 4 で最小になる
        let cost = vec![vec![1.0, 9.0], vec![1.0, 9.0], vec![9.0, 1.0]];
        let m = solve(&cost, &[5.0, 2.0, 5.0], &[5.0, 5.0]).unwrap();
        assert_eq!(m.pairs, vec![(0, 0), (2, 1)]);
        assert_eq!(m.unmatched_rows, vec![1]);
        assert!(m.unmatched_cols.is_empty());
        assert_eq!(m.total, 4.0);
    }

    #[test]
    fn more_cols_than_rows_leaves_cols_alone() {
        let cost = vec![vec![3.0, 0.0, 3.0]];
        let m = solve(&cost, &[1.0], &[1.0, 1.0, 2.0]).unwrap();
        assert_eq!(m.pairs, vec![(0, 1)]);
        assert!(m.unmatched_rows.is_empty());
        assert_eq!(m.unmatched_cols, vec![0, 2]);
        assert_eq!(m.total, 3.0);
    }

    #[test]
    fn no_rows_leaves_every_col_alone() {
        let m = solve(&[], &[], &[2.0, 3.0]).unwrap();
        assert!(m.pairs.is_empty());
        assert!(m.unmatched_rows.is_empty());
        assert_eq!(m.unmatched_cols, vec![0, 1]);
        assert_eq!(m.total, 5.0);
    }

    #[test]
    fn no_cols_leaves_every_row_alone() {
        let m = solve(&[vec![], vec![]], &[2.0, 3.0], &[]).unwrap();
        assert!(m.pairs.is_empty());
        assert_eq!(m.unmatched_rows, vec![0, 1]);
        assert!(m.unmatched_cols.is_empty());
        assert_eq!(m.total, 5.0);
    }

    #[test]
    fn empty_input() {
        assert_eq!(solve(&[], &[], &[]).unwrap(), Matching::default());
    }

    #[test]
    fn negative_costs_are_allowed() {
        // DER では「重なった時間」を負の費用にして、合計の最大を最小として求める
        let cost = vec![vec![-1.0, -5.0], vec![-4.0, -2.0]];
        let m = solve(&cost, &[0.0, 0.0], &[0.0, 0.0]).unwrap();
        assert_eq!(m.pairs, vec![(0, 1), (1, 0)]);
        assert_eq!(m.total, -9.0);
    }

    #[test]
    fn rejects_non_finite_cost() {
        assert!(matches!(
            solve(&[vec![f64::NAN]], &[0.0], &[0.0]),
            Err(Error::Config(_))
        ));
        assert!(matches!(
            solve(&[vec![1.0]], &[f64::INFINITY], &[0.0]),
            Err(Error::Config(_))
        ));
    }

    #[test]
    fn rejects_mismatched_shape() {
        assert!(matches!(
            solve(&[vec![1.0], vec![2.0]], &[0.0], &[0.0]),
            Err(Error::Config(_))
        ));
        assert!(matches!(
            solve(&[vec![1.0]], &[0.0], &[0.0, 0.0]),
            Err(Error::Config(_))
        ));
    }

    #[test]
    fn matches_brute_force_on_random_input() {
        let mut rng = Lcg(42);
        for _ in 0..500 {
            let rows = rng.below(6) as usize;
            let cols = rng.below(6) as usize;
            let cost: Vec<Vec<f64>> = (0..rows)
                .map(|_| (0..cols).map(|_| rng.below(20) as f64).collect())
                .collect();
            let row_alone: Vec<f64> = (0..rows).map(|_| rng.below(20) as f64).collect();
            let col_alone: Vec<f64> = (0..cols).map(|_| rng.below(20) as f64).collect();

            let m = solve(&cost, &row_alone, &col_alone).unwrap();
            check_consistent(&m, &cost, &row_alone, &col_alone);
            assert_eq!(m.total, brute_force(&cost, &row_alone, &col_alone));
        }
    }

    #[test]
    fn total_does_not_depend_on_the_order_of_rows_and_cols() {
        // 話者の名前を入れ替えることは、行と列の並べ替えに当たる
        let mut rng = Lcg(7);
        for _ in 0..200 {
            let rows = 1 + rng.below(6) as usize;
            let cols = 1 + rng.below(6) as usize;
            let cost: Vec<Vec<f64>> = (0..rows)
                .map(|_| (0..cols).map(|_| rng.below(50) as f64).collect())
                .collect();
            let row_alone: Vec<f64> = (0..rows).map(|_| rng.below(50) as f64).collect();
            let col_alone: Vec<f64> = (0..cols).map(|_| rng.below(50) as f64).collect();
            let base = solve(&cost, &row_alone, &col_alone).unwrap().total;

            let row_order = shuffled(rows, &mut rng);
            let col_order = shuffled(cols, &mut rng);
            let cost2: Vec<Vec<f64>> = row_order
                .iter()
                .map(|&i| col_order.iter().map(|&j| cost[i][j]).collect())
                .collect();
            let row_alone2: Vec<f64> = row_order.iter().map(|&i| row_alone[i]).collect();
            let col_alone2: Vec<f64> = col_order.iter().map(|&j| col_alone[j]).collect();
            assert_eq!(solve(&cost2, &row_alone2, &col_alone2).unwrap().total, base);
        }
    }

    fn shuffled(n: usize, rng: &mut Lcg) -> Vec<usize> {
        let mut order: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            order.swap(i, rng.below(i as u64 + 1) as usize);
        }
        order
    }
}
