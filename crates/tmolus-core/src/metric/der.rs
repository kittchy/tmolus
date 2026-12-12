//! DER（話者分離の誤り率）。miss、false alarm、confusion を「話者 × 時間」で数える。

use super::{DerScore, Metric, Requirements, SessionContext, SessionScore};
use crate::assign::hungarian;
use crate::model::{Segment, Span, Time};
use crate::timeline::{self, Exclusion};
use crate::{Error, Result};

/// ref で発話が重なる時間の扱い。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum DerOverlap {
    /// 採点する
    #[default]
    Include,
    /// 採点から外す。ref の発話が 2 つ以上同時にある時間を外し、同じ話者の発話どうしの重なりも
    /// 外す（pyannote.metrics の `skip_overlap=True` と同じ）
    Exclude,
}

impl DerOverlap {
    /// 名前（`include` か `exclude`）から作る。
    ///
    /// # Errors
    ///
    /// 未知の名前なら [`Error::Config`] を返す。
    pub fn from_name(name: &str) -> Result<Self> {
        match name {
            "include" => Ok(Self::Include),
            "exclude" => Ok(Self::Exclude),
            _ => Err(Error::Config(format!(
                "unknown der_overlap `{name}`: expected include or exclude"
            ))),
        }
    }

    /// signature に出す名前。
    pub const fn name(self) -> &'static str {
        match self {
            Self::Include => "include",
            Self::Exclude => "exclude",
        }
    }
}

/// DER。話者の対応は、重なった時間の合計が最大になる 1 対 1 の対応（pyannote.metrics と同じ）。
/// 同じ話者の発話どうしの重なりは、発話の数だけ数える（pyannote.metrics と同じ）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Der {
    /// collar の全幅。ref の発話の境界を中心に、この幅を採点から外す（前後に半分ずつ）
    pub collar_width: Time,
    /// ref で発話が重なる時間の扱い
    pub overlap: DerOverlap,
}

impl Der {
    /// collar の全幅（秒）と重なりの扱いから作る。全幅はマイクロ秒に丸める。
    ///
    /// # Errors
    ///
    /// 全幅が負、または有限でないときは [`Error::Config`] を返す。
    pub fn new(collar_width_secs: f64, overlap: DerOverlap) -> Result<Self> {
        let collar_width = Time::from_secs_f64(collar_width_secs)
            .filter(|t| t.as_micros() >= 0)
            .ok_or_else(|| {
                Error::Config(format!(
                    "der_collar_width must be a non-negative number of seconds, got {collar_width_secs}"
                ))
            })?;
        Ok(Self {
            collar_width,
            overlap,
        })
    }

    /// collar の片側の幅。全幅の半分をマイクロ秒に切り捨てる。
    pub const fn collar_half(&self) -> Time {
        Time::from_micros(self.collar_width.as_micros() / 2)
    }
}

impl Metric for Der {
    fn name(&self) -> &str {
        "der"
    }

    fn requires(&self) -> Requirements {
        Requirements {
            speaker: true,
            time: true,
            words: false,
        }
    }

    fn signature(&self) -> String {
        format!(
            "DER | collar={}s(±{}s) | overlap={} | tmolus {}",
            seconds(self.collar_width),
            seconds(self.collar_half()),
            self.overlap.name(),
            env!("CARGO_PKG_VERSION")
        )
    }

    fn score(&self, ctx: &SessionContext<'_>) -> Result<SessionScore> {
        let reference = spans(ctx.reference, self.name())?;
        let hypothesis = spans(ctx.hypothesis, self.name())?;
        let exclusion = Exclusion {
            collar_half: self.collar_half(),
            skip_overlap: self.overlap == DerOverlap::Exclude,
        };
        let o = timeline::class_overlap(&reference, &hypothesis, exclusion)?;

        // 重なった時間の合計を最大にしたいので、符号を変えて最小化する
        let cost: Vec<Vec<f64>> = o
            .overlap
            .iter()
            .map(|row| row.iter().map(|t| -(t.as_micros() as f64)).collect())
            .collect();
        let matching = hungarian::solve(
            &cost,
            &vec![0.0; o.reference.len()],
            &vec![0.0; o.hypothesis.len()],
        )?;
        let mut matched = 0_i64;
        for &(r, h) in &matching.pairs {
            let t = o
                .common
                .get(r)
                .and_then(|row| row.get(h))
                .ok_or_else(|| Error::Config("speaker pair is out of range".into()))?;
            matched = matched.saturating_add(t.as_micros());
        }
        // 各時点の confusion は min(R, H) − C。C の積分は対応した組の common の合計に等しい
        let confusion = o.paired.as_micros().saturating_sub(matched);
        Ok(SessionScore::Der(DerScore {
            miss: o.miss,
            false_alarm: o.false_alarm,
            confusion: Time::from_micros(confusion),
            total: o.reference_time,
        }))
    }
}

/// segment を（話者, 区間）の列にする。
fn spans<'a>(segments: &'a [Segment], metric: &str) -> Result<Vec<(&'a str, Span)>> {
    segments
        .iter()
        .map(|seg| {
            let missing = |key: &str| Error::MissingKey {
                metric: metric.into(),
                key: key.into(),
            };
            let speaker = seg.speaker.as_deref().ok_or_else(|| missing("speaker"))?;
            let start = seg.start_time.ok_or_else(|| missing("start_time"))?;
            let end = seg.end_time.ok_or_else(|| missing("end_time"))?;
            Ok((speaker, Span { start, end }))
        })
        .collect()
}

/// 秒を、小数 2 桁以上・必要なら 6 桁までで書く。末尾の余分な 0 は消す。
fn seconds(t: Time) -> String {
    let mut s = format!("{:.6}", t.as_secs_f64());
    while s.ends_with('0') && s.len() > s.find('.').map_or(0, |p| p + 3) {
        s.pop();
    }
    s
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn seg(speaker: &str, start: f64, end: f64) -> Segment {
        Segment {
            session_id: "s".into(),
            speaker: Some(speaker.into()),
            start_time: Time::from_secs_f64(start),
            end_time: Time::from_secs_f64(end),
            words: None,
            labels: BTreeMap::new(),
            extra: serde_json::Map::new(),
        }
    }

    fn score(der: Der, reference: &[Segment], hypothesis: &[Segment]) -> DerScore {
        let ctx = SessionContext {
            session_id: "s",
            reference,
            hypothesis,
        };
        match der.score(&ctx).unwrap() {
            SessionScore::Der(d) => d,
            SessionScore::Text(_) => unreachable!("DER returns a DER score"),
        }
    }

    fn secs(t: Time) -> f64 {
        t.as_secs_f64()
    }

    /// DD 5.6 の計算例。ref は A が 0〜10 秒、B が 10〜20 秒。hyp は X が 0〜12 秒、Y が 12〜18 秒
    fn dd_example() -> (Vec<Segment>, Vec<Segment>) {
        (
            vec![seg("A", 0.0, 10.0), seg("B", 10.0, 20.0)],
            vec![seg("X", 0.0, 12.0), seg("Y", 12.0, 18.0)],
        )
    }

    #[test]
    fn dd_example_without_collar() {
        let (r, h) = dd_example();
        let d = score(Der::new(0.0, DerOverlap::Include).unwrap(), &r, &h);
        assert_eq!(secs(d.total), 20.0);
        assert_eq!(secs(d.confusion), 2.0);
        assert_eq!(secs(d.miss), 2.0);
        assert_eq!(secs(d.false_alarm), 0.0);
        assert_eq!(d.rate(), Some(0.2));
    }

    #[test]
    fn dd_example_with_collar() {
        let (r, h) = dd_example();
        let d = score(Der::new(0.5, DerOverlap::Include).unwrap(), &r, &h);
        assert_eq!(secs(d.total), 19.0);
        assert_eq!(secs(d.confusion), 1.75);
        assert_eq!(secs(d.miss), 1.75);
        assert_eq!(secs(d.false_alarm), 0.0);
        assert_eq!(format!("{:.1}", d.rate().unwrap() * 100.0), "18.4");
    }

    #[test]
    fn empty_hypothesis_is_all_miss() {
        let (r, _) = dd_example();
        let d = score(Der::default(), &r, &[]);
        assert_eq!(secs(d.miss), 20.0);
        assert_eq!(d.rate(), Some(1.0));
    }

    #[test]
    fn empty_reference_has_no_rate() {
        let d = score(Der::default(), &[], &[seg("X", 0.0, 3.0)]);
        assert_eq!(secs(d.false_alarm), 3.0);
        assert_eq!(d.rate(), None);
    }

    #[test]
    fn single_speaker_with_other_name_is_matched() {
        let d = score(
            Der::default(),
            &[seg("A", 0.0, 10.0)],
            &[seg("spk0", 1.0, 11.0)],
        );
        assert_eq!(secs(d.miss), 1.0);
        assert_eq!(secs(d.false_alarm), 1.0);
        assert_eq!(secs(d.confusion), 0.0);
    }

    #[test]
    fn different_number_of_speakers() {
        // hyp は 3 人いるが、ref は 2 人。余った Z は confusion になる
        let reference = [seg("A", 0.0, 10.0), seg("B", 10.0, 20.0)];
        let hypothesis = [
            seg("X", 0.0, 8.0),
            seg("Z", 8.0, 10.0),
            seg("Y", 10.0, 20.0),
        ];
        let d = score(Der::default(), &reference, &hypothesis);
        assert_eq!(secs(d.confusion), 2.0);
        assert_eq!(secs(d.miss) + secs(d.false_alarm), 0.0);
        // ref が 3 人、hyp が 1 人
        let reference = [
            seg("A", 0.0, 5.0),
            seg("B", 5.0, 10.0),
            seg("C", 10.0, 20.0),
        ];
        let d = score(Der::default(), &reference, &[seg("X", 0.0, 20.0)]);
        assert_eq!(secs(d.confusion), 10.0);
    }

    #[test]
    fn overlap_counts_each_speaker() {
        // 0〜4 秒は 2 人が同時に話す。hyp は 1 人しか出さない
        let reference = [seg("A", 0.0, 4.0), seg("B", 0.0, 4.0)];
        let include = score(Der::default(), &reference, &[seg("X", 0.0, 4.0)]);
        assert_eq!(secs(include.total), 8.0);
        assert_eq!(secs(include.miss), 4.0);
        let der = Der::new(0.0, DerOverlap::Exclude).unwrap();
        let exclude = score(der, &reference, &[seg("X", 0.0, 4.0)]);
        assert_eq!(secs(exclude.total), 0.0);
        assert_eq!(exclude.rate(), None);
    }

    #[test]
    fn same_speaker_overlap_matches_pyannote() {
        // pyannote.metrics 4.3.0 の値: include は total 10 秒・miss 2 秒、exclude は total 6 秒・誤り 0
        let reference = [seg("A", 0.0, 4.0), seg("A", 2.0, 6.0), seg("B", 8.0, 10.0)];
        let hypothesis = [seg("X", 0.0, 6.0), seg("Y", 8.0, 10.0)];
        let include = score(Der::default(), &reference, &hypothesis);
        assert_eq!(secs(include.total), 10.0);
        assert_eq!(secs(include.miss), 2.0);
        assert_eq!(secs(include.false_alarm) + secs(include.confusion), 0.0);
        let der = Der::new(0.0, DerOverlap::Exclude).unwrap();
        let exclude = score(der, &reference, &hypothesis);
        assert_eq!(secs(exclude.total), 6.0);
        assert_eq!(exclude.rate(), Some(0.0));
    }

    #[test]
    fn hypothesis_overlap_is_false_alarm() {
        // hyp で 2 人が同時に話す 5〜10 秒は、min(R, H) が R 側で決まる
        let d = score(
            Der::default(),
            &[seg("A", 0.0, 10.0)],
            &[seg("X", 0.0, 10.0), seg("Y", 5.0, 10.0)],
        );
        assert_eq!(secs(d.false_alarm), 5.0);
        assert_eq!(secs(d.confusion), 0.0);
        assert_eq!(secs(d.miss), 0.0);
    }

    #[test]
    fn signature_shows_full_and_half_width() {
        let der = Der::new(0.5, DerOverlap::Include).unwrap();
        assert!(
            der.signature()
                .starts_with("DER | collar=0.50s(±0.25s) | overlap=include | tmolus ")
        );
        let der = Der::new(0.125, DerOverlap::Exclude).unwrap();
        assert!(
            der.signature()
                .starts_with("DER | collar=0.125s(±0.0625s) | overlap=exclude")
        );
        assert!(Der::default().signature().contains("collar=0.00s(±0.00s)"));
    }

    #[test]
    fn invalid_options_are_config_errors() {
        assert!(matches!(
            Der::new(-0.1, DerOverlap::Include),
            Err(Error::Config(_))
        ));
        assert!(matches!(
            Der::new(f64::NAN, DerOverlap::Include),
            Err(Error::Config(_))
        ));
        assert!(matches!(
            DerOverlap::from_name("skip"),
            Err(Error::Config(_))
        ));
        assert_eq!(DerOverlap::from_name("exclude"), Ok(DerOverlap::Exclude));
    }
}
