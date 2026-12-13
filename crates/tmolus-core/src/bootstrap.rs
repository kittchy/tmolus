//! session を選び直す bootstrap で、誤り率の信頼区間を求める。
//!
//! alignment は採点で 1 回だけ行い、ここでは session ごとの誤りと分母を足し直すだけにする。
//! 乱数は自前の SplitMix64 で作るので、同じ種なら版や環境によらず同じ区間になる。

use std::fmt;

use crate::metric::SessionScore;
use crate::{Error, Result};

/// 乱数の種の既定値。sacreBLEU の bootstrap の既定と同じ値にしている。
pub const DEFAULT_SEED: u64 = 12345;

/// 信頼水準の既定値。
pub const DEFAULT_CONFIDENCE: f64 = 0.95;

/// 2 つの hyp を比べるときの、選び直す回数の既定値。
pub const DEFAULT_RESAMPLES: u32 = 1000;

/// 選び直す回数の上限。区間を貯める領域を確保できる大きさに抑える。
pub const MAX_RESAMPLES: u32 = 1_000_000;

/// bootstrap の設定。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bootstrap {
    resamples: u32,
    confidence: f64,
    seed: u64,
}

impl Bootstrap {
    /// 設定を作る。
    ///
    /// # Errors
    ///
    /// `resamples` が 0 か [`MAX_RESAMPLES`] より大きいとき、`confidence` が 0 より大きく
    /// 1 より小さい値でないときは [`Error::Config`] を返す。
    pub fn new(resamples: u32, confidence: f64, seed: u64) -> Result<Self> {
        if resamples == 0 || resamples > MAX_RESAMPLES {
            return Err(Error::Config(format!(
                "bootstrap resamples must be between 1 and {MAX_RESAMPLES}, got {resamples}"
            )));
        }
        if !(confidence > 0.0 && confidence < 1.0) {
            return Err(Error::Config(format!(
                "confidence must be greater than 0 and less than 1, got {confidence}"
            )));
        }
        Ok(Self {
            resamples,
            confidence,
            seed,
        })
    }

    /// 利用者が渡した省略可能な引数から設定を作る。`resamples` が無ければ `None` を返す。
    /// `confidence` と `seed` を省いたときは [`DEFAULT_CONFIDENCE`] と [`DEFAULT_SEED`] を使う。
    ///
    /// # Errors
    ///
    /// `resamples` が無いのに `confidence` か `seed` があるときは [`Error::Config`] を返す。
    /// ほかは [`Bootstrap::new`] と同じ。
    pub fn from_options(
        resamples: Option<u32>,
        confidence: Option<f64>,
        seed: Option<u64>,
    ) -> Result<Option<Self>> {
        match resamples {
            Some(n) => Self::new(
                n,
                confidence.unwrap_or(DEFAULT_CONFIDENCE),
                seed.unwrap_or(DEFAULT_SEED),
            )
            .map(Some),
            None if confidence.is_some() || seed.is_some() => Err(Error::Config(
                "confidence and seed can be used only with bootstrap".into(),
            )),
            None => Ok(None),
        }
    }

    /// 選び直す回数
    pub const fn resamples(&self) -> u32 {
        self.resamples
    }

    /// 信頼水準（0.95 なら 95%）
    pub const fn confidence(&self) -> f64 {
        self.confidence
    }

    /// 乱数の種
    pub const fn seed(&self) -> u64 {
        self.seed
    }

    /// session ごとの結果から、全体の誤り率の信頼区間を percentile 法で求める。
    ///
    /// session が 2 つ未満のときは `None` を返す。選び直した結果の分母（ref の token 数か
    /// 発話時間）が 0 の回は区間の計算から外し、すべての回が 0 なら `None` を返す。
    pub fn interval(&self, sessions: &[SessionScore]) -> Option<Interval> {
        if sessions.len() < 2 {
            return None;
        }
        let parts: Vec<(f64, f64)> = sessions.iter().map(parts).collect();
        let mut rates = Vec::with_capacity(self.resamples as usize);
        self.for_each_resample(parts.len(), |picks| {
            if let Some(rate) = resampled_rate(&parts, picks) {
                rates.push(rate);
            }
        });
        self.percentile(rates)
    }

    /// 同じ session の組で選び直し、`b` の誤り率から `a` の誤り率を引いた差の信頼区間を求める
    /// （対応のある bootstrap）。`a` と `b` は同じ順の同じ session の結果であること。
    ///
    /// session が 2 つ未満のときは `None` を返す。選び直した結果で、どちらかの分母が 0 の回は
    /// 区間の計算から外し、すべての回が外れたら `None` を返す。
    ///
    /// # Errors
    ///
    /// `a` と `b` の session の数が違うときは [`Error::Config`] を返す。
    pub fn difference(&self, a: &[SessionScore], b: &[SessionScore]) -> Result<Option<Interval>> {
        if a.len() != b.len() {
            return Err(Error::Config(format!(
                "paired bootstrap needs the same sessions, got {} and {}",
                a.len(),
                b.len()
            )));
        }
        if a.len() < 2 {
            return Ok(None);
        }
        let parts_a: Vec<(f64, f64)> = a.iter().map(parts).collect();
        let parts_b: Vec<(f64, f64)> = b.iter().map(parts).collect();
        let mut diffs = Vec::with_capacity(self.resamples as usize);
        self.for_each_resample(a.len(), |picks| {
            if let (Some(ra), Some(rb)) = (
                resampled_rate(&parts_a, picks),
                resampled_rate(&parts_b, picks),
            ) {
                diffs.push(rb - ra);
            }
        });
        Ok(self.percentile(diffs))
    }

    /// 選び直した値を並べ、信頼水準に合う両端の分位点を返す。値が無ければ `None`。
    fn percentile(&self, mut values: Vec<f64>) -> Option<Interval> {
        if values.is_empty() {
            return None;
        }
        values.sort_by(f64::total_cmp);
        let alpha = (1.0 - self.confidence) / 2.0;
        Some(Interval {
            low: quantile(&values, alpha),
            high: quantile(&values, 1.0 - alpha),
        })
    }

    /// session を重複ありで `sessions` 個選び直すことを `resamples` 回行い、
    /// 各回で選んだ session の番号の列を `f` に渡す。
    pub(crate) fn for_each_resample(&self, sessions: usize, mut f: impl FnMut(&[usize])) {
        let mut rng = SplitMix64::new(self.seed);
        let mut picks = vec![0usize; sessions];
        for _ in 0..self.resamples {
            for p in &mut picks {
                *p = rng.below(sessions as u64) as usize;
            }
            f(&picks);
        }
    }
}

/// 求め方を表す 1 行。表の下に添える。
impl fmt::Display for Bootstrap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "percentile bootstrap over sessions, confidence={}, resamples={}, seed={}",
            self.confidence, self.resamples, self.seed
        )
    }
}

/// 信頼区間の両端。誤り率と同じく 0.12 が 12% を表す。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interval {
    /// 下端
    pub low: f64,
    /// 上端
    pub high: f64,
}

/// 信頼区間と、それを求めた設定。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConfidenceInterval {
    /// 求めた設定
    pub bootstrap: Bootstrap,
    /// 区間。session が 2 つ未満のときなど、求められなかったときは `None`
    pub interval: Option<Interval>,
}

/// 選んだ session の誤りと分母を足して誤り率を返す。分母が 0 なら `None`。
fn resampled_rate(parts: &[(f64, f64)], picks: &[usize]) -> Option<f64> {
    let (mut errors, mut total) = (0.0, 0.0);
    for &i in picks {
        // picks は for_each_resample が 0..parts.len() から選んだ番号だけを持つ
        let (e, t) = parts[i];
        errors += e;
        total += t;
    }
    (total > 0.0).then(|| errors / total)
}

/// 1 session の誤りと分母。text の指標は token 数、DER はマイクロ秒、JER は話者の誤り率の合計と話者の数。
/// text と DER の値は整数で、2^53 未満なら f64 で足しても丸めは起きない。
fn parts(score: &SessionScore) -> (f64, f64) {
    match score {
        SessionScore::Text(t) => (t.counts.errors() as f64, t.counts.n as f64),
        SessionScore::Der(d) => (d.errors().as_micros() as f64, d.total.as_micros() as f64),
        SessionScore::Jer(j) => (j.error_sum(), j.speakers.len() as f64),
    }
}

/// 並べ替えた値の `q` 分位点を、隣の値との線形補間で求める（numpy の既定と同じ）。
/// `sorted` は空でないこと。
fn quantile(sorted: &[f64], q: f64) -> f64 {
    let h = (sorted.len() - 1) as f64 * q;
    let lo = h.floor() as usize;
    let hi = (lo + 1).min(sorted.len() - 1);
    // lo と hi は 0..sorted.len() に収まる
    let (a, b) = (sorted[lo], sorted[hi]);
    if a == b {
        a
    } else {
        a + (h - lo as f64) * (b - a)
    }
}

/// SplitMix64。<https://prng.di.unimi.it/splitmix64.c> と同じ値の列を返す。
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// `0..n` の一様な整数を返す。偏りを避けるため Lemire の方法で棄却する。`n` は 1 以上
    fn below(&mut self, n: u64) -> u64 {
        let threshold = n.wrapping_neg() % n;
        loop {
            let m = u128::from(self.next_u64()) * u128::from(n);
            if (m as u64) >= threshold {
                return (m >> 64) as u64;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metric::{DerScore, TextScore};
    use crate::model::{Counts, Time};

    fn text(errors: u64, n: u64) -> SessionScore {
        SessionScore::Text(TextScore {
            counts: Counts {
                n,
                sub: errors,
                del: 0,
                ins: 0,
            },
            ..TextScore::default()
        })
    }

    fn bootstrap(seed: u64) -> Bootstrap {
        Bootstrap::new(1000, 0.95, seed).unwrap()
    }

    #[test]
    fn splitmix64_matches_reference() {
        // 参照実装（splitmix64.c）で種 0 から出した最初の 3 つ
        let mut rng = SplitMix64::new(0);
        assert_eq!(rng.next_u64(), 0xe220_a839_7b1d_cdaf);
        assert_eq!(rng.next_u64(), 0x6e78_9e6a_a1b9_65f4);
        assert_eq!(rng.next_u64(), 0x06c4_5d18_8009_454f);
    }

    #[test]
    fn same_seed_gives_same_interval() {
        let sessions = [text(1, 10), text(5, 10), text(2, 8), text(0, 4), text(7, 9)];
        let a = bootstrap(7).interval(&sessions).unwrap();
        let b = bootstrap(7).interval(&sessions).unwrap();
        assert_eq!(a, b);
        assert!(a.low < a.high);
        let c = bootstrap(8).interval(&sessions).unwrap();
        assert_ne!(a, c);
    }

    #[test]
    fn interval_holds_point_estimate() {
        let sessions = [text(1, 10), text(5, 10), text(2, 8), text(0, 4), text(7, 9)];
        let i = bootstrap(DEFAULT_SEED).interval(&sessions).unwrap();
        let rate = 15.0 / 41.0;
        assert!(i.low < rate && rate < i.high, "{i:?}");
    }

    #[test]
    fn single_session_has_no_interval() {
        assert_eq!(bootstrap(1).interval(&[text(1, 10)]), None);
    }

    #[test]
    fn equal_rates_give_zero_width() {
        let sessions = [text(1, 2), text(2, 4), text(3, 6)];
        let i = bootstrap(1).interval(&sessions).unwrap();
        assert_eq!(
            i,
            Interval {
                low: 0.5,
                high: 0.5
            }
        );
    }

    #[test]
    fn empty_resamples_are_skipped() {
        // ref の token が 0 の session だけを選んだ回は外す
        let sessions = [text(0, 0), text(3, 0), text(1, 4)];
        let i = bootstrap(1).interval(&sessions).unwrap();
        assert!(i.low >= 0.25, "{i:?}");
        assert_eq!(bootstrap(1).interval(&[text(0, 0), text(1, 0)]), None);
    }

    #[test]
    fn der_uses_time() {
        let der = |errors: i64, total: i64| {
            SessionScore::Der(DerScore {
                miss: Time::from_micros(errors),
                total: Time::from_micros(total),
                ..DerScore::default()
            })
        };
        let i = bootstrap(1)
            .interval(&[der(1_000_000, 4_000_000), der(2_000_000, 8_000_000)])
            .unwrap();
        assert_eq!(
            i,
            Interval {
                low: 0.25,
                high: 0.25
            }
        );
    }

    #[test]
    fn same_hypotheses_differ_by_zero() {
        let sessions = [text(1, 10), text(5, 10), text(2, 8)];
        let i = bootstrap(1).difference(&sessions, &sessions).unwrap();
        assert_eq!(
            i,
            Some(Interval {
                low: 0.0,
                high: 0.0
            })
        );
    }

    #[test]
    fn difference_is_b_minus_a_and_reproducible() {
        let a = [text(3, 10), text(5, 10), text(4, 8), text(2, 6)];
        let b = [text(1, 10), text(4, 10), text(2, 8), text(1, 6)];
        let i = bootstrap(7).difference(&a, &b).unwrap().unwrap();
        assert_eq!(Some(i), bootstrap(7).difference(&a, &b).unwrap());
        // b はどの session でも a より誤りが少ないので、差はどの回も負
        assert!(i.high < 0.0, "{i:?}");
        let point = 8.0 / 34.0 - 14.0 / 34.0;
        assert!(i.low <= point && point <= i.high, "{i:?}");
    }

    #[test]
    fn difference_needs_same_sessions() {
        let a = [text(1, 10), text(5, 10)];
        assert!(bootstrap(1).difference(&a, &a[..1]).is_err());
        assert_eq!(bootstrap(1).difference(&a[..1], &a[..1]), Ok(None));
    }

    #[test]
    fn quantile_interpolates_linearly() {
        let v = [0.0, 1.0, 2.0, 3.0];
        assert_eq!(quantile(&v, 0.0), 0.0);
        assert_eq!(quantile(&v, 0.5), 1.5);
        assert_eq!(quantile(&v, 1.0), 3.0);
    }

    #[test]
    fn below_stays_in_range() {
        let mut rng = SplitMix64::new(3);
        let mut seen = [false; 3];
        for _ in 0..100 {
            let x = rng.below(3) as usize;
            seen[x] = true;
        }
        assert_eq!(seen, [true; 3]);
    }

    #[test]
    fn options_fill_defaults_and_need_resamples() {
        assert_eq!(Bootstrap::from_options(None, None, None), Ok(None));
        assert_eq!(
            Bootstrap::from_options(Some(10), None, None),
            Ok(Some(
                Bootstrap::new(10, DEFAULT_CONFIDENCE, DEFAULT_SEED).unwrap()
            ))
        );
        assert!(Bootstrap::from_options(None, Some(0.9), None).is_err());
        assert!(Bootstrap::from_options(None, None, Some(1)).is_err());
    }

    #[test]
    fn rejects_bad_config() {
        assert!(Bootstrap::new(0, 0.95, 1).is_err());
        assert!(Bootstrap::new(MAX_RESAMPLES + 1, 0.95, 1).is_err());
        assert!(Bootstrap::new(MAX_RESAMPLES, 0.95, 1).is_ok());
        assert!(Bootstrap::new(10, 1.0, 1).is_err());
        assert!(Bootstrap::new(10, 0.0, 1).is_err());
        assert!(Bootstrap::new(10, f64::NAN, 1).is_err());
    }
}
