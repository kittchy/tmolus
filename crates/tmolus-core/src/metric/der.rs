//! DER（話者分離の誤り率）。miss、false alarm、confusion を「話者 × 時間」で数える。

use super::{DerScore, Metric, Requirements, SessionContext, SessionScore};
use crate::assign::{Assignment, hungarian};
use crate::io::validate::Warning;
use crate::model::{Segment, Span, Time};
use crate::timeline::{self, ClassOverlap, Exclusion, Region};
use crate::uem::Uem;
use crate::{Error, Result};

/// 対応した（ref の話者, hyp の話者, 正しく検出された時間）。
type MatchedPair = (String, String, Time);

/// [`Der::timeline`] の結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerTimeline {
    /// session の DER
    pub score: DerScore,
    /// 話者の対応。重なった時間の合計が最大になる 1 対 1 の対応。重なりの無い組は除き、対応なしに入れる
    pub assignment: Assignment,
    /// miss・false alarm・confusion と、採点から外した時間の区間（[`timeline::error_regions`]）
    pub regions: Vec<Region>,
}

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
///
/// UEM が無いとき、または UEM に無い session は、ref と hyp の発話がある範囲の全体を採点する。
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Der {
    /// collar の全幅。ref の発話の境界を中心に、この幅を採点から外す（前後に半分ずつ）
    pub collar_width: Time,
    /// ref で発話が重なる時間の扱い
    pub overlap: DerOverlap,
    /// 評価区間。`Some` なら、UEM にある session はその区間だけを採点する
    pub uem: Option<Uem>,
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
            uem: None,
        })
    }

    /// 評価区間を付ける。
    #[must_use]
    pub fn with_uem(self, uem: Uem) -> Self {
        Self {
            uem: Some(uem),
            ..self
        }
    }

    /// collar の片側の幅。全幅の半分をマイクロ秒に切り捨てる。
    pub const fn collar_half(&self) -> Time {
        Time::from_micros(self.collar_width.as_micros() / 2)
    }

    /// 1 session の DER と、話者の対応と、誤りが起きた時間の区間を求める。HTML レポートの timeline に使う。
    ///
    /// # Errors
    ///
    /// 話者か時刻の無い segment があれば [`Error::MissingKey`]、終わりが始まりより前の発話があれば
    /// [`Error::Format`] を返す。
    pub fn timeline(&self, ctx: &SessionContext<'_>) -> Result<DerTimeline> {
        let (score, matched) = self.evaluate(ctx)?;
        // 重なりの無い組は対応として見せない
        let pairs: Vec<(String, String)> = matched
            .into_iter()
            .filter(|(_, _, t)| t.as_micros() > 0)
            .map(|(r, h, _)| (r, h))
            .collect();
        let reference = spans(ctx.reference, self.name())?;
        let hypothesis = spans(ctx.hypothesis, self.name())?;
        let pair_names: Vec<(&str, &str)> = pairs
            .iter()
            .map(|(r, h)| (r.as_str(), h.as_str()))
            .collect();
        let regions =
            timeline::error_regions(&reference, &hypothesis, self.exclusion(ctx), &pair_names)?;
        let unmatched = |names: &[(&str, Span)], matched: &dyn Fn(&str) -> bool| {
            let mut list: Vec<String> = names
                .iter()
                .map(|&(n, _)| n)
                .filter(|n| !matched(n))
                .map(str::to_owned)
                .collect();
            list.sort();
            list.dedup();
            list
        };
        let unmatched_ref = unmatched(&reference, &|n| pairs.iter().any(|(r, _)| r == n));
        let unmatched_hyp = unmatched(&hypothesis, &|n| pairs.iter().any(|(_, h)| h == n));
        Ok(DerTimeline {
            score,
            assignment: Assignment {
                pairs,
                unmatched_ref,
                unmatched_hyp,
            },
            regions,
        })
    }

    /// collar・重なり・UEM で外した後の、話者どうしが重なる時間を求める。`metric` は error に出す指標の名前。
    pub(super) fn class_overlap(
        &self,
        ctx: &SessionContext<'_>,
        metric: &str,
    ) -> Result<ClassOverlap> {
        let reference = spans(ctx.reference, metric)?;
        let hypothesis = spans(ctx.hypothesis, metric)?;
        timeline::class_overlap(&reference, &hypothesis, self.exclusion(ctx))
    }

    fn exclusion<'a>(&'a self, ctx: &SessionContext<'_>) -> Exclusion<'a> {
        Exclusion {
            collar_half: self.collar_half(),
            skip_overlap: self.overlap == DerOverlap::Exclude,
            uem: self.uem.as_ref().and_then(|u| u.get(ctx.session_id)),
        }
    }

    /// DER と、話者の対応（ref の話者, hyp の話者, 正しく検出された時間）の組を求める。
    fn evaluate(&self, ctx: &SessionContext<'_>) -> Result<(DerScore, Vec<MatchedPair>)> {
        let o = self.class_overlap(ctx, self.name())?;
        let matching = match_classes(&o)?;
        let mut matched = 0_i64;
        let mut pairs = Vec::with_capacity(matching.len());
        for &(r, h) in &matching {
            let out_of_range = || Error::Config("speaker pair is out of range".into());
            let t = o
                .common
                .get(r)
                .and_then(|row| row.get(h))
                .ok_or_else(out_of_range)?;
            matched = matched.saturating_add(t.as_micros());
            let names = o.reference.get(r).zip(o.hypothesis.get(h));
            let (rn, hn) = names.ok_or_else(out_of_range)?;
            pairs.push((rn.clone(), hn.clone(), *t));
        }
        // 各時点の confusion は min(R, H) − C。C の積分は対応した組の common の合計に等しい
        let confusion = o.paired.as_micros().saturating_sub(matched);
        let score = DerScore {
            miss: o.miss,
            false_alarm: o.false_alarm,
            confusion: Time::from_micros(confusion),
            total: o.reference_time,
        };
        Ok((score, pairs))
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
            "DER | collar={}s(±{}s) | overlap={} | uem={} | tmolus {}",
            seconds(self.collar_width),
            seconds(self.collar_half()),
            self.overlap.name(),
            if self.uem.is_some() {
                "given"
            } else {
                "extent"
            },
            env!("CARGO_PKG_VERSION")
        )
    }

    fn score(&self, ctx: &SessionContext<'_>) -> Result<SessionScore> {
        let (score, _) = self.evaluate(ctx)?;
        Ok(SessionScore::Der(score))
    }

    fn session_warnings(&self, session_ids: &[&str]) -> Vec<Warning> {
        let Some(uem) = &self.uem else {
            return Vec::new();
        };
        let not_in_ref = uem
            .session_ids()
            .filter(|id| !session_ids.contains(id))
            .map(|id| Warning::UemSessionNotInRef {
                session_id: id.to_owned(),
            });
        let missing = session_ids
            .iter()
            .filter(|id| uem.get(id).is_none())
            .map(|id| Warning::MissingUemSession {
                session_id: (*id).to_owned(),
            });
        not_in_ref.chain(missing).collect()
    }
}

/// 重なった時間（[`ClassOverlap::overlap`]）の合計が最大になる 1 対 1 の対応を、
/// （ref の class の番号, hyp の class の番号）の列で返す。重なりの無い組も含む。
pub(super) fn match_classes(o: &ClassOverlap) -> Result<Vec<(usize, usize)>> {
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
    Ok(matching.pairs)
}

/// segment を（話者, 区間）の列にする。長さ 0 の発話は、collar も評価区間の範囲も作らないよう
/// 列に入れない（pyannote.metrics と同じ）。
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
        .filter(|r| !matches!(r, Ok((_, span)) if span.end <= span.start))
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
            _ => unreachable!("DER returns a DER score"),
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
    fn timeline_matches_score_and_assignment() {
        let (r, h) = dd_example();
        let der = Der::new(0.0, DerOverlap::Include).unwrap();
        let ctx = SessionContext {
            session_id: "s",
            reference: &r,
            hypothesis: &h,
        };
        let t = der.timeline(&ctx).unwrap();
        assert_eq!(t.score, score(der.clone(), &r, &h));
        assert_eq!(
            t.assignment.pairs,
            [
                ("A".to_owned(), "X".to_owned()),
                ("B".to_owned(), "Y".to_owned())
            ]
        );
        assert!(t.assignment.unmatched_ref.is_empty());
        // 区間の時間の合計は、miss・confusion の時間に等しい
        let sum = |kind| {
            t.regions
                .iter()
                .filter(|x| x.kind == kind)
                .map(|x| (x.span.end.as_micros() - x.span.start.as_micros()) * i64::from(x.count))
                .sum::<i64>()
        };
        assert_eq!(sum(timeline::RegionKind::Miss), t.score.miss.as_micros());
        assert_eq!(
            sum(timeline::RegionKind::Confusion),
            t.score.confusion.as_micros()
        );
    }

    #[test]
    fn timeline_hides_pairs_without_overlap() {
        let r = vec![seg("A", 0.0, 1.0), seg("B", 5.0, 6.0)];
        let h = vec![seg("X", 0.0, 1.0), seg("Y", 2.0, 3.0)];
        let ctx = SessionContext {
            session_id: "s",
            reference: &r,
            hypothesis: &h,
        };
        let t = Der::default().timeline(&ctx).unwrap();
        assert_eq!(t.assignment.pairs, [("A".to_owned(), "X".to_owned())]);
        assert_eq!(t.assignment.unmatched_ref, ["B"]);
        assert_eq!(t.assignment.unmatched_hyp, ["Y"]);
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
    fn zero_length_reference_makes_no_collar() {
        // 7 秒の長さ 0 の発話が collar を作ると、X の 6.75〜7 秒が false alarm から外れる
        let r = [seg("A", 0.0, 5.0), seg("A", 7.0, 7.0), seg("B", 8.0, 12.0)];
        let h = [seg("X", 0.0, 7.2), seg("Y", 8.0, 12.0)];
        let d = score(Der::new(0.5, DerOverlap::Include).unwrap(), &r, &h);
        assert_eq!(secs(d.false_alarm), 1.95);
        assert_eq!(secs(d.total), 8.0);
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

    fn uem(text: &str) -> Uem {
        Uem::parse(text).unwrap()
    }

    #[test]
    fn uem_cuts_utterances_at_its_edges() {
        // DD 5.6 の例を 5〜15 秒だけ採点する。A は 5〜10 秒、B は 10〜15 秒、X は 5〜12 秒、Y は 12〜15 秒が残る
        let (r, h) = dd_example();
        let der = Der::default().with_uem(uem("s 1 5 15"));
        let d = score(der, &r, &h);
        assert_eq!(secs(d.total), 10.0);
        assert_eq!(secs(d.confusion), 2.0);
        assert_eq!(secs(d.miss), 0.0);
        assert_eq!(secs(d.false_alarm), 0.0);
        // 18〜20 秒の miss は UEM の外なので数えない。hyp の外れも UEM の外は false alarm にしない
        let d = score(
            Der::default().with_uem(uem("s 1 9 11")),
            &r,
            &[seg("X", 0.0, 30.0)],
        );
        assert_eq!(secs(d.total), 2.0);
        assert_eq!(secs(d.confusion), 1.0);
        assert_eq!(secs(d.false_alarm), 0.0);
    }

    #[test]
    fn uem_with_several_intervals_and_collar() {
        let (r, h) = dd_example();
        // collar は UEM の中でも外す。0〜2 秒は 0〜0.25 秒が collar、19〜20 秒は 19.75〜20 秒が collar
        let der = Der::new(0.5, DerOverlap::Include)
            .unwrap()
            .with_uem(uem("s 1 19 20
s 1 0 2"));
        let d = score(der, &r, &h);
        assert_eq!(secs(d.total), 2.5);
        assert_eq!(secs(d.miss), 0.75);
        assert_eq!(secs(d.confusion), 0.0);
    }

    #[test]
    fn session_not_in_uem_is_scored_over_extent() {
        let (r, h) = dd_example();
        let der = Der::default().with_uem(uem("other 1 0 5"));
        let d = score(der.clone(), &r, &h);
        assert_eq!(d, score(Der::default(), &r, &h));
        assert_eq!(
            der.session_warnings(&["s"]),
            [
                Warning::UemSessionNotInRef {
                    session_id: "other".into()
                },
                Warning::MissingUemSession {
                    session_id: "s".into()
                },
            ]
        );
        assert!(Der::default().session_warnings(&["s"]).is_empty());
    }

    #[test]
    fn signature_shows_full_and_half_width() {
        let der = Der::new(0.5, DerOverlap::Include).unwrap();
        assert!(
            der.signature()
                .starts_with("DER | collar=0.50s(±0.25s) | overlap=include | uem=extent | tmolus ")
        );
        assert!(
            Der::default()
                .with_uem(uem("s 1 0 1"))
                .signature()
                .contains("| uem=given |")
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
