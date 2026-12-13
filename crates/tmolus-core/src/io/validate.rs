//! 読み込んだ segment の検証。DD 3 章「読み込み時の検証」の表に対応する。

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::model::{Segment, Time};
use crate::{Error, Result};

/// 1 session の話者の上限。MeetEval と同じ。
pub const MAX_SPEAKERS: usize = 20;

/// ref と hyp のどちらか。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    /// ref（正解）
    Reference,
    /// hyp（推定）
    Hypothesis,
}

/// 採点は続けるが、利用者に知らせる事柄。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Warning {
    /// ref にある session が hyp に無い。hyp を空として採点する
    MissingHypSession {
        /// session の id
        session_id: String,
    },
    /// 同じ話者の発話どうしが時間で重なる
    SpeakerOverlap {
        /// ref と hyp のどちらか
        side: Side,
        /// session の id
        session_id: String,
        /// 話者の名前
        speaker: String,
        /// 重なった時間。発話の長さの合計から、発話が覆う時間の合計を引いた値
        overlap: Time,
    },
    /// session 内の発話が時間で重なる。1 本につなぐ順に意味がなくなるので、cp 系を勧める
    SegmentOverlap {
        /// ref と hyp のどちらか
        side: Side,
        /// session の id
        session_id: String,
    },
    /// UEM にある session が ref に無い。その session の UEM は使わない
    UemSessionNotInRef {
        /// session の id
        session_id: String,
    },
    /// ref にある session が UEM に無い。ref と hyp の発話がある範囲の全体を採点する
    MissingUemSession {
        /// session の id
        session_id: String,
    },
    /// STM の 6 列目に `<o,f0,male>` の形の label がある行。label も transcript として読んだ
    StmLabelLines {
        /// 読んだ file
        file: String,
        /// 該当した行数
        count: usize,
        /// 最初に該当した行の番号（1 から数える）
        first_line: usize,
    },
    /// RTTM の `SPEAKER` 以外の type の行を読み飛ばした
    SkippedRttmLines {
        /// 読んだ file
        file: String,
        /// 飛ばした行数
        count: usize,
    },
    /// session が 2 つ未満なので、信頼区間を求めなかった
    TooFewSessions {
        /// session の数
        sessions: usize,
    },
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Reference => "ref",
            Self::Hypothesis => "hyp",
        })
    }
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingHypSession { session_id } => {
                write!(
                    f,
                    "session `{session_id}` is missing in hyp; scored as empty"
                )
            }
            Self::SpeakerOverlap {
                side,
                session_id,
                speaker,
                overlap,
            } => write!(
                f,
                "{side} session `{session_id}`: utterances of speaker `{speaker}` overlap by {}s",
                overlap.as_secs_f64()
            ),
            Self::SegmentOverlap { side, session_id } => write!(
                f,
                "{side} session `{session_id}`: utterances overlap in time, so the joined order \
                 is ambiguous; consider cp metrics"
            ),
            Self::UemSessionNotInRef { session_id } => {
                write!(
                    f,
                    "session `{session_id}` is in UEM but not in ref; ignored"
                )
            }
            Self::MissingUemSession { session_id } => write!(
                f,
                "session `{session_id}` is not in UEM; scored over the extent of ref and hyp"
            ),
            Self::StmLabelLines {
                file,
                count,
                first_line,
            } => write!(
                f,
                "{file}: {count} STM line(s) start the transcript with a label like <o,f0,male> \
                 (first at line {first_line}); it is read as a word, so remove labels first"
            ),
            Self::SkippedRttmLines { file, count } => write!(
                f,
                "{file}: skipped {count} RTTM line(s) whose type is not SPEAKER"
            ),
            Self::TooFewSessions { sessions } => write!(
                f,
                "confidence interval needs at least 2 sessions, got {sessions}; not computed"
            ),
        }
    }
}

/// 1 つの file の segment を検証する。
///
/// 同じ話者の発話の重なりは警告として返す。
///
/// # Errors
///
/// `end_time` が `start_time` より前の segment があるときと、話者が [`MAX_SPEAKERS`] を超える
/// session があるときは [`Error::Format`] を返す。
pub fn validate(segments: &[Segment], side: Side) -> Result<Vec<Warning>> {
    for (i, seg) in segments.iter().enumerate() {
        // let chain は rust-version の 1.85 で使えないので match で書く
        match (seg.start_time, seg.end_time) {
            (Some(start), Some(end)) if end < start => {
                return Err(Error::Format(format!(
                    "segment {i} (0-based, session `{}`): end_time {} is before start_time {}",
                    seg.session_id,
                    end.as_secs_f64(),
                    start.as_secs_f64()
                )));
            }
            _ => {}
        }
    }

    let mut speakers: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut spans: BTreeMap<(&str, &str), Vec<(Time, Time)>> = BTreeMap::new();
    for seg in segments {
        let Some(speaker) = seg.speaker.as_deref() else {
            continue;
        };
        let session = seg.session_id.as_str();
        speakers.entry(session).or_default().insert(speaker);
        if let (Some(start), Some(end)) = (seg.start_time, seg.end_time) {
            spans
                .entry((session, speaker))
                .or_default()
                .push((start, end));
        }
    }

    if let Some((session, set)) = speakers.iter().find(|(_, s)| s.len() > MAX_SPEAKERS) {
        return Err(Error::Format(format!(
            "session `{session}` has {} speakers, more than {MAX_SPEAKERS}",
            set.len()
        )));
    }

    Ok(spans
        .into_iter()
        .filter_map(|((session, speaker), spans)| {
            let overlap = overlap(spans);
            (overlap > Time::default()).then(|| Warning::SpeakerOverlap {
                side,
                session_id: session.into(),
                speaker: speaker.into(),
                overlap,
            })
        })
        .collect())
}

/// ref と hyp の session の過不足を確かめる。
///
/// ref にしか無い session は警告として返す。
///
/// # Errors
///
/// hyp にしか無い session があるときは [`Error::Format`] を返す。
pub fn check_sessions(reference: &[Segment], hypothesis: &[Segment]) -> Result<Vec<Warning>> {
    let ref_ids: BTreeSet<&str> = reference.iter().map(|s| s.session_id.as_str()).collect();
    let hyp_ids: BTreeSet<&str> = hypothesis.iter().map(|s| s.session_id.as_str()).collect();
    let extra: Vec<&str> = hyp_ids.difference(&ref_ids).copied().collect();
    if !extra.is_empty() {
        return Err(Error::Format(format!(
            "sessions only in hyp: {}",
            extra.join(", ")
        )));
    }
    Ok(ref_ids
        .difference(&hyp_ids)
        .map(|id| Warning::MissingHypSession {
            session_id: (*id).into(),
        })
        .collect())
}

/// 区間の長さの合計から、区間が覆う時間の合計を引く。重なりが無ければ 0。
fn overlap(mut spans: Vec<(Time, Time)>) -> Time {
    spans.sort();
    // 長い区間の和が i64 を超えないよう i128 で数える
    let mut total = 0i128;
    let mut covered = 0i128;
    let mut cur: Option<(i128, i128)> = None;
    for (start, end) in spans {
        let (start, end) = (i128::from(start.as_micros()), i128::from(end.as_micros()));
        total += end - start;
        cur = match cur {
            Some((s, e)) if start <= e => Some((s, e.max(end))),
            Some((s, e)) => {
                covered += e - s;
                Some((start, end))
            }
            None => Some((start, end)),
        };
    }
    if let Some((s, e)) = cur {
        covered += e - s;
    }
    Time::from_micros(i64::try_from(total - covered).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(session: &str, speaker: Option<&str>, time: Option<(f64, f64)>) -> Segment {
        Segment {
            session_id: session.into(),
            speaker: speaker.map(Into::into),
            start_time: time.and_then(|t| Time::from_secs_f64(t.0)),
            end_time: time.and_then(|t| Time::from_secs_f64(t.1)),
            words: Some("a".into()),
            labels: BTreeMap::new(),
            extra: serde_json::Map::new(),
        }
    }

    #[test]
    fn warnings_are_displayed() {
        let missing = Warning::MissingHypSession {
            session_id: "s".into(),
        };
        assert_eq!(
            missing.to_string(),
            "session `s` is missing in hyp; scored as empty"
        );
        let overlap = Warning::SpeakerOverlap {
            side: Side::Reference,
            session_id: "s".into(),
            speaker: "A".into(),
            overlap: Time::from_micros(1_500_000),
        };
        assert_eq!(
            overlap.to_string(),
            "ref session `s`: utterances of speaker `A` overlap by 1.5s"
        );
    }

    #[test]
    fn end_before_start_is_error() {
        let segments = [seg("s", Some("A"), Some((2.0, 1.0)))];
        assert!(
            matches!(validate(&segments, Side::Reference), Err(Error::Format(m)) if m.contains("before"))
        );
        let zero = [seg("s", Some("A"), Some((1.0, 1.0)))];
        assert_eq!(validate(&zero, Side::Reference), Ok(vec![]));
    }

    #[test]
    fn missing_hyp_session_is_warning() {
        let reference = [seg("a", None, None), seg("b", None, None)];
        let hypothesis = [seg("a", None, None)];
        assert_eq!(
            check_sessions(&reference, &hypothesis),
            Ok(vec![Warning::MissingHypSession {
                session_id: "b".into()
            }])
        );
    }

    #[test]
    fn hyp_only_session_is_error() {
        let reference = [seg("a", None, None)];
        let hypothesis = [seg("a", None, None), seg("c", None, None)];
        assert!(
            matches!(check_sessions(&reference, &hypothesis), Err(Error::Format(m)) if m.contains("c"))
        );
    }

    #[test]
    fn same_speaker_overlap_is_warning_with_duration() {
        let segments = [
            seg("s", Some("A"), Some((0.0, 2.0))),
            seg("s", Some("A"), Some((1.5, 3.0))),
            seg("s", Some("A"), Some((5.0, 6.0))),
            // 別の話者との重なりは数えない
            seg("s", Some("B"), Some((0.0, 6.0))),
            // 端が接するだけなら重ならない
            seg("t", Some("A"), Some((0.0, 1.0))),
            seg("t", Some("A"), Some((1.0, 2.0))),
        ];
        assert_eq!(
            validate(&segments, Side::Reference),
            Ok(vec![Warning::SpeakerOverlap {
                side: Side::Reference,
                session_id: "s".into(),
                speaker: "A".into(),
                overlap: Time::from_micros(500_000),
            }])
        );
    }

    #[test]
    fn more_than_twenty_speakers_is_error() {
        let names: Vec<String> = (0..=MAX_SPEAKERS).map(|i| format!("spk{i}")).collect();
        let mut segments: Vec<Segment> = names.iter().map(|n| seg("s", Some(n), None)).collect();
        assert!(
            matches!(validate(&segments, Side::Reference), Err(Error::Format(m)) if m.contains("21 speakers"))
        );
        segments.pop();
        assert_eq!(validate(&segments, Side::Reference), Ok(vec![]));
    }
}
