//! JER（Jaccard error rate）。ref の話者ごとに 1 − (重なり / 和集合) を求め、話者の数で平均する。

use super::der::match_classes;
use super::{Der, JerScore, Metric, Requirements, SessionContext, SessionScore, SpeakerJer};
use crate::io::validate::Warning;
use crate::model::Time;
use crate::{Error, Result};

/// JER。collar・重なりの扱い・UEM で採点から外す時間と、話者の対応は DER と同じ
/// （pyannote.metrics 4.3.0 の `JaccardErrorRate` と同じ）。
///
/// 採点から外した後に時間が残る ref の話者だけを数える。同じ話者の発話どうしの重なりは 1 回だけ数える。
/// 重なりの無い組は対応させず、対応の無い ref の話者の誤り率は 1 にする。対応の無い hyp の話者は数えない。
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Jer {
    /// collar・重なりの扱い・UEM の設定。DER と同じものを使う
    pub der: Der,
}

impl Jer {
    /// DER の設定から作る。
    pub const fn new(der: Der) -> Self {
        Self { der }
    }

    /// 1 session の JER を求める。
    fn evaluate(&self, ctx: &SessionContext<'_>) -> Result<JerScore> {
        let o = self.der.class_overlap(ctx, self.name())?;
        let mut partner: Vec<Option<usize>> = vec![None; o.reference.len()];
        for (r, h) in match_classes(&o)? {
            let overlaps = o.overlap.get(r).and_then(|row| row.get(h));
            if let (Some(slot), Some(t)) = (partner.get_mut(r), overlaps) {
                if t.as_micros() > 0 {
                    *slot = Some(h);
                }
            }
        }
        let out_of_range = || Error::Config("speaker is out of range".into());
        let mut speakers = Vec::new();
        for (r, name) in o.reference.iter().enumerate() {
            let active = *o.reference_active.get(r).ok_or_else(out_of_range)?;
            // collar などですべての時間を外した話者は数えない
            if active.as_micros() <= 0 {
                continue;
            }
            let speaker = match partner.get(r).copied().flatten() {
                Some(h) => {
                    let hyp = *o.hypothesis_active.get(h).ok_or_else(out_of_range)?;
                    let both = *o
                        .both_active
                        .get(r)
                        .and_then(|row| row.get(h))
                        .ok_or_else(out_of_range)?;
                    let union = active
                        .as_micros()
                        .saturating_add(hyp.as_micros())
                        .saturating_sub(both.as_micros());
                    SpeakerJer {
                        reference: name.clone(),
                        hypothesis: Some(o.hypothesis.get(h).ok_or_else(out_of_range)?.clone()),
                        intersection: both,
                        union: Time::from_micros(union),
                    }
                }
                None => SpeakerJer {
                    reference: name.clone(),
                    hypothesis: None,
                    intersection: Time::default(),
                    union: active,
                },
            };
            speakers.push(speaker);
        }
        Ok(JerScore { speakers })
    }
}

impl Metric for Jer {
    fn name(&self) -> &str {
        "jer"
    }

    fn requires(&self) -> Requirements {
        self.der.requires()
    }

    fn signature(&self) -> String {
        self.der.signature().replacen("DER", "JER", 1)
    }

    fn score(&self, ctx: &SessionContext<'_>) -> Result<SessionScore> {
        Ok(SessionScore::Jer(self.evaluate(ctx)?))
    }

    fn session_warnings(&self, session_ids: &[&str]) -> Vec<Warning> {
        self.der.session_warnings(session_ids)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::metric::DerOverlap;
    use crate::model::Segment;
    use crate::uem::Uem;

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

    fn score(jer: &Jer, reference: &[Segment], hypothesis: &[Segment]) -> JerScore {
        let ctx = SessionContext {
            session_id: "s",
            reference,
            hypothesis,
        };
        match jer.score(&ctx).unwrap() {
            SessionScore::Jer(j) => j,
            _ => unreachable!("JER returns a JER score"),
        }
    }

    fn rates(j: &JerScore) -> Vec<f64> {
        j.speakers.iter().map(SpeakerJer::rate).collect()
    }

    #[test]
    fn dd_example() {
        // ref は A が 0〜10 秒、B が 10〜20 秒。hyp は X が 0〜12 秒、Y が 12〜18 秒。
        // A と X は 重なり 10 / 和 12、B と Y は 重なり 6 / 和 10
        let r = [seg("A", 0.0, 10.0), seg("B", 10.0, 20.0)];
        let h = [seg("X", 0.0, 12.0), seg("Y", 12.0, 18.0)];
        let j = score(&Jer::default(), &r, &h);
        assert_eq!(rates(&j), [2.0 / 12.0, 4.0 / 10.0]);
        assert_eq!(j.speakers[0].hypothesis.as_deref(), Some("X"));
        let mean = (2.0 / 12.0 + 4.0 / 10.0) / 2.0;
        assert!((j.rate().unwrap() - mean).abs() < 1e-12);
    }

    #[test]
    fn unmatched_reference_speaker_counts_as_one() {
        // C は hyp のどの話者とも重ならないので誤り率 1。余った hyp の Z は数えない
        let r = [seg("A", 0.0, 10.0), seg("C", 20.0, 21.0)];
        let h = [seg("X", 0.0, 10.0), seg("Z", 30.0, 40.0)];
        let j = score(&Jer::default(), &r, &h);
        assert_eq!(rates(&j), [0.0, 1.0]);
        assert_eq!(j.speakers[1].hypothesis, None);
        assert_eq!(j.rate(), Some(0.5));
    }

    #[test]
    fn same_speaker_overlap_is_counted_once() {
        let r = [seg("A", 0.0, 4.0), seg("A", 2.0, 6.0)];
        let h = [seg("X", 0.0, 6.0)];
        assert_eq!(score(&Jer::default(), &r, &h).rate(), Some(0.0));
    }

    #[test]
    fn collar_and_overlap_are_excluded_like_der() {
        // 0〜4 秒は A と B が重なる。exclude ではその時間を外すので、B は時間が残らず数えない
        let r = [seg("A", 0.0, 8.0), seg("B", 0.0, 4.0)];
        let h = [seg("X", 0.0, 8.0)];
        let include = score(&Jer::default(), &r, &h);
        assert_eq!(rates(&include), [0.0, 1.0]);
        let exclude = Jer::new(Der::new(0.0, DerOverlap::Exclude).unwrap());
        let j = score(&exclude, &r, &h);
        assert_eq!(rates(&j), [0.0]);
        // collar 1 秒（全幅）は ref の境界 0・4・8 秒の前後 0.5 秒を外す
        let collar = Jer::new(Der::new(1.0, DerOverlap::Include).unwrap());
        let j = score(&collar, &[seg("A", 0.0, 8.0)], &[seg("X", 0.0, 9.0)]);
        assert_eq!(j.speakers[0].union.as_secs_f64(), 7.5);
        assert_eq!(j.speakers[0].intersection.as_secs_f64(), 7.0);
    }

    #[test]
    fn uem_limits_the_time() {
        let jer = Jer::new(Der::default().with_uem(Uem::parse("s 1 0 10").unwrap()));
        let j = score(&jer, &[seg("A", 0.0, 10.0), seg("B", 12.0, 20.0)], &[]);
        assert_eq!(j.speakers.len(), 1);
        assert_eq!(j.rate(), Some(1.0));
    }

    #[test]
    fn empty_reference_has_no_rate() {
        let j = score(&Jer::default(), &[], &[seg("X", 0.0, 1.0)]);
        assert!(j.speakers.is_empty());
        assert_eq!(j.rate(), None);
    }

    #[test]
    fn signature_names_jer() {
        let jer = Jer::new(Der::new(0.5, DerOverlap::Exclude).unwrap());
        assert!(
            jer.signature()
                .starts_with("JER | collar=0.50s(±0.25s) | overlap=exclude | uem=extent | tmolus ")
        );
    }
}
