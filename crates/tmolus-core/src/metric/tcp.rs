//! tcpWER と tcpCER。cp 系に、時刻が離れた token どうしを対応させない制約を足したもの。
//!
//! 発話の中の token の時刻は、MeetEval 0.4.3 の既定と同じ方法で推定する。
//! ref は発話の区間を token の文字数に比例して分けた区間、hyp は同じ方法で分けた区間の中心の 1 点を、
//! 前後に collar だけ広げた区間にする。

use super::cp::{SpeakerTokens, align_by_speaker, assign, by_speaker};
use super::error_rate::text_signature;
use super::{Metric, Requirements, SessionContext, SessionScore, Stream, TextScore};
use crate::align::SessionAlignment;
use crate::align::time_constrained::{self, Instant, TimedToken};
use crate::io::validate::Side;
use crate::model::{Counts, Segment, Time};
use crate::text::{CerSpace, Normalizer, Tokenizer, Vocab};
use crate::{Error, Result};

/// 時刻と collar の絶対値の上限（マイクロ秒）。約 3.6 万年。
/// 時刻を有理数で比べるときの積を `i128` に収めるための制限。
const MAX_TIME: i64 = 1 << 60;

/// 1 つの発話の token の文字数の合計の上限。理由は [`MAX_TIME`] と同じ。
const MAX_CHARS: u64 = 1 << 31;

/// tcpWER または tcpCER。どちらになるかは tokenizer で決まる。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TcpErrorRate {
    /// text の正規化
    pub normalizer: Normalizer,
    /// token の単位。`Word` なら tcpWER、`Char` なら tcpCER
    pub tokenizer: Tokenizer,
    /// hyp の token の時刻を前後に広げる幅
    pub collar: Time,
}

impl TcpErrorRate {
    /// tcpWER を作る。`collar` は秒。
    ///
    /// # Errors
    ///
    /// `collar` が `None`、負、有限でない、または大きすぎるときは [`Error::Config`] を返す。
    pub fn tcpwer(normalizer: Normalizer, collar: Option<f64>) -> Result<Self> {
        Self::new(normalizer, Tokenizer::Word, collar)
    }

    /// tcpCER を作る。`collar` は秒。
    ///
    /// # Errors
    ///
    /// `collar` が `None`、負、有限でない、または大きすぎるときは [`Error::Config`] を返す。
    pub fn tcpcer(
        normalizer: Normalizer,
        cer_space: CerSpace,
        collar: Option<f64>,
    ) -> Result<Self> {
        Self::new(normalizer, Tokenizer::Char(cer_space), collar)
    }

    fn new(normalizer: Normalizer, tokenizer: Tokenizer, collar: Option<f64>) -> Result<Self> {
        let mut metric = Self {
            normalizer,
            tokenizer,
            collar: Time::default(),
        };
        let Some(secs) = collar else {
            return Err(Error::Config(format!(
                "metric `{}` requires collar",
                metric.name()
            )));
        };
        metric.collar = Time::from_secs_f64(secs).ok_or_else(|| metric.bad_collar(secs))?;
        metric.check_collar().map_err(|_| metric.bad_collar(secs))?;
        Ok(metric)
    }

    fn bad_collar(&self, secs: f64) -> Error {
        Error::Config(format!(
            "collar of metric `{}` must be a non-negative number of seconds, got {secs}",
            self.name()
        ))
    }

    /// collar が 0 以上、上限以下か確かめる。
    fn check_collar(&self) -> Result<()> {
        let micros = self.collar.as_micros();
        if (0..=MAX_TIME).contains(&micros) {
            Ok(())
        } else {
            Err(Error::Config(format!(
                "collar of metric `{}` is out of range: {micros} microseconds",
                self.name()
            )))
        }
    }

    /// 話者ごとに発話をつなぎ、時刻を推定した token の列にする。話者の名前の順に並ぶ。
    fn streams(
        &self,
        ctx: &SessionContext<'_>,
        side: Side,
        vocab: &mut Vocab,
    ) -> Result<Vec<(String, TimedStream)>> {
        let segments = match side {
            Side::Reference => ctx.reference,
            Side::Hypothesis => ctx.hypothesis,
        };
        by_speaker(self.name(), segments)?
            .into_iter()
            .map(|(speaker, indices)| {
                let stream =
                    Stream::new(segments, &indices, self.normalizer, self.tokenizer, vocab)?;
                let tokens = self.timed(ctx.session_id, segments, &stream, side, vocab)?;
                Ok((speaker, TimedStream { stream, tokens }))
            })
            .collect()
    }

    /// token の時刻を推定する。token は発話ごとにまとまって並んでいる。
    fn timed(
        &self,
        session_id: &str,
        segments: &[Segment],
        stream: &Stream,
        side: Side,
        vocab: &Vocab,
    ) -> Result<Vec<TimedToken>> {
        let chars: Vec<u64> = stream
            .ids
            .iter()
            .map(|&id| vocab.get(id).map_or(0, |s| s.chars().count() as u64))
            .collect();
        let mut tokens = Vec::with_capacity(stream.ids.len());
        let mut begin = 0;
        while begin < stream.ids.len() {
            // 同じ発話の token は続いて並ぶ。chars・at・ids は同じ長さで、begin < end <= その長さなので添字は範囲内
            let segment = stream.at[begin].segment;
            let end = begin
                + stream.at[begin..]
                    .iter()
                    .take_while(|at| at.segment == segment)
                    .count();
            let seg = segments
                .get(segment as usize)
                .ok_or_else(|| Error::Config(format!("segment {segment} does not exist")))?;
            let (start_time, end_time) = self.segment_span(session_id, segment, seg, side)?;
            let lengths = &chars[begin..end];
            let total: u64 = lengths.iter().sum();
            if total > MAX_CHARS {
                return Err(Error::Format(format!(
                    "{} segment {segment} in session `{session_id}` is too long: {total} characters",
                    side_name(side)
                )));
            }
            tokens.extend(estimate(
                start_time,
                end_time,
                lengths,
                &stream.ids[begin..end],
                match side {
                    Side::Reference => None,
                    Side::Hypothesis => Some(self.collar),
                },
            ));
            begin = end;
        }
        Ok(tokens)
    }

    /// 発話の始まりと終わりを、範囲を確かめて返す。
    fn segment_span(
        &self,
        session_id: &str,
        index: u32,
        seg: &Segment,
        side: Side,
    ) -> Result<(i64, i64)> {
        let missing = |key: &str| Error::MissingKey {
            metric: self.name().into(),
            key: key.into(),
        };
        let start = seg.start_time.ok_or_else(|| missing("start_time"))?;
        let end = seg.end_time.ok_or_else(|| missing("end_time"))?;
        let range = -MAX_TIME..=MAX_TIME;
        if !range.contains(&start.as_micros()) || !range.contains(&end.as_micros()) {
            return Err(Error::Format(format!(
                "time of {} segment {index} in session `{session_id}` is out of range",
                side_name(side)
            )));
        }
        Ok((start.as_micros(), end.as_micros()))
    }
}

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Reference => "ref",
        Side::Hypothesis => "hyp",
    }
}

/// 1 つの発話の token の時刻を、文字数に比例して推定する。
///
/// `collar` が `None` なら（ref）、分けた区間をそのまま返す。
/// `Some` なら（hyp）、分けた区間の中心の点を前後に collar だけ広げる。
/// 時刻は `MAX_TIME` 以下、文字数の合計は `MAX_CHARS` 以下なので、分子は 2^95 未満、分母は 2^32 以下になる。
fn estimate(
    start: i64,
    end: i64,
    lengths: &[u64],
    ids: &[u32],
    collar: Option<Time>,
) -> Vec<TimedToken> {
    let (start, duration) = (i128::from(start), i128::from(end) - i128::from(start));
    let total: i128 = lengths.iter().map(|&l| i128::from(l)).sum::<i128>().max(1);
    let mut before = 0i128;
    ids.iter()
        .zip(lengths)
        .map(|(&id, &len)| {
            let after = before + i128::from(len);
            let token = match collar {
                None => TimedToken {
                    id,
                    start: Instant::new(start * total + duration * before, total),
                    end: Instant::new(start * total + duration * after, total),
                },
                Some(collar) => {
                    let den = 2 * total;
                    let center = start * den + duration * (before + after);
                    let width = i128::from(collar.as_micros()) * den;
                    TimedToken {
                        id,
                        start: Instant::new(center - width, den),
                        end: Instant::new(center + width, den),
                    }
                }
            };
            before = after;
            token
        })
        .collect()
}

/// collar が渡されたのに、選んだ指標に tcp 系が無ければ error を返す。
///
/// DER の collar（`der_collar_width`）との取り違えに気づけるようにする。
///
/// # Errors
///
/// `collar` が `Some` で、`metrics` に `tcpwer` も `tcpcer` も無いときは [`Error::Config`] を返す。
pub fn check_collar_is_used<'a>(
    collar: Option<f64>,
    metrics: impl IntoIterator<Item = &'a str>,
) -> Result<()> {
    if collar.is_none() || metrics.into_iter().any(|m| m == "tcpwer" || m == "tcpcer") {
        return Ok(());
    }
    Err(Error::Config(
        "collar is used only by tcpwer and tcpcer; use der_collar_width for der".into(),
    ))
}

/// 1 話者ぶんの、時刻を推定した token の列。
#[derive(Debug, Clone)]
struct TimedStream {
    stream: Stream,
    tokens: Vec<TimedToken>,
}

impl SpeakerTokens for TimedStream {
    fn stream(&self) -> &Stream {
        &self.stream
    }
}

/// tcp 系の 1 組の誤りの件数。内訳は alignment から数える。
fn tcp_counts(r: &TimedStream, h: &TimedStream) -> Counts {
    time_constrained::align(&r.tokens, &h.tokens).counts()
}

impl Metric for TcpErrorRate {
    fn name(&self) -> &str {
        match self.tokenizer {
            Tokenizer::Word => "tcpwer",
            Tokenizer::Char(_) => "tcpcer",
        }
    }

    fn requires(&self) -> Requirements {
        Requirements {
            speaker: true,
            time: true,
            words: true,
        }
    }

    fn signature(&self) -> String {
        text_signature("tcp", self.normalizer, self.tokenizer, Some(self.collar))
    }

    fn score(&self, ctx: &SessionContext<'_>) -> Result<SessionScore> {
        self.check_collar()?;
        let mut vocab = Vocab::new();
        let reference = self.streams(ctx, Side::Reference, &mut vocab)?;
        let hypothesis = self.streams(ctx, Side::Hypothesis, &mut vocab)?;
        let (counts, assignment, _) = assign(&reference, &hypothesis, tcp_counts)?;
        Ok(SessionScore::Text(TextScore {
            counts,
            assignment: Some(assignment),
            warnings: Vec::new(),
        }))
    }

    fn align(&self, ctx: &SessionContext<'_>) -> Result<SessionAlignment> {
        self.check_collar()?;
        let mut vocab = Vocab::new();
        let reference = self.streams(ctx, Side::Reference, &mut vocab)?;
        let hypothesis = self.streams(ctx, Side::Hypothesis, &mut vocab)?;
        align_by_speaker(ctx, &reference, &hypothesis, &vocab, tcp_counts, |r, h| {
            time_constrained::align(&r.tokens, &h.tokens)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::metric::CpErrorRate;

    fn seg(speaker: &str, start: f64, end: f64, words: &str) -> Segment {
        Segment {
            session_id: "s".into(),
            speaker: Some(speaker.into()),
            start_time: Time::from_secs_f64(start),
            end_time: Time::from_secs_f64(end),
            words: Some(words.into()),
            labels: BTreeMap::new(),
            extra: serde_json::Map::new(),
        }
    }

    fn run(metric: &dyn Metric, reference: &[Segment], hypothesis: &[Segment]) -> TextScore {
        let ctx = SessionContext {
            session_id: "s",
            reference,
            hypothesis,
        };
        match metric.score(&ctx).unwrap() {
            SessionScore::Text(score) => score,
            SessionScore::Der(_) => unreachable!(),
        }
    }

    fn tcpcer(collar: f64) -> TcpErrorRate {
        TcpErrorRate::tcpcer(Normalizer::NONE, CerSpace::Ignore, Some(collar)).unwrap()
    }

    fn tcpwer(collar: f64) -> TcpErrorRate {
        TcpErrorRate::tcpwer(Normalizer::NONE, Some(collar)).unwrap()
    }

    /// DD 5.5 の計算例。ref は 0〜4 秒、hyp は 6〜8 秒の「きょうは」。
    #[test]
    fn dd_example() {
        let reference = [seg("A", 0.0, 4.0, "きょうは")];
        let hypothesis = [seg("A", 6.0, 8.0, "きょうは")];
        let cp = run(
            &CpErrorRate::cpcer(Normalizer::NONE, CerSpace::Ignore),
            &reference,
            &hypothesis,
        );
        assert_eq!(cp.counts.errors(), 0);

        let wide = run(&tcpcer(5.0), &reference, &hypothesis).counts;
        assert_eq!(
            wide,
            Counts {
                n: 4,
                del: 1,
                ins: 1,
                ..Counts::default()
            }
        );
        assert_eq!(wide.rate(), Some(0.5));

        let narrow = run(&tcpcer(1.0), &reference, &hypothesis).counts;
        assert_eq!(
            narrow,
            Counts {
                n: 4,
                del: 4,
                ins: 4,
                ..Counts::default()
            }
        );
        assert_eq!(narrow.rate(), Some(2.0));
    }

    #[test]
    fn words_are_split_by_character_count() {
        // ref の "aaa" は 0〜3 秒、"b" は 3〜4 秒。hyp の "b" は 3.5 秒の点
        let reference = [seg("A", 0.0, 4.0, "aaa b")];
        let hypothesis = [seg("A", 3.0, 4.0, "b")];
        let score = run(&tcpwer(0.4), &reference, &hypothesis).counts;
        assert_eq!(score.errors(), 1);
        assert_eq!(score.del, 1);
        // 点 3.5 秒を 0.5 秒広げると 3〜4 秒。"aaa"（0〜3 秒）とは端が接するだけ
        // 置換 1 と削除 1 になる
        let hypothesis = [seg("A", 3.0, 4.0, "aaa")];
        let score = run(&tcpwer(0.5), &reference, &hypothesis).counts;
        assert_eq!((score.sub, score.del, score.ins), (1, 1, 0));
    }

    #[test]
    fn collar_is_required_and_non_negative() {
        let missing = TcpErrorRate::tcpwer(Normalizer::NONE, None);
        assert_eq!(
            missing,
            Err(Error::Config("metric `tcpwer` requires collar".into()))
        );
        assert!(matches!(
            TcpErrorRate::tcpcer(Normalizer::NONE, CerSpace::Ignore, Some(-1.0)),
            Err(Error::Config(_))
        ));
        assert!(matches!(
            TcpErrorRate::tcpwer(Normalizer::NONE, Some(f64::NAN)),
            Err(Error::Config(_))
        ));
        assert!(matches!(
            TcpErrorRate::tcpwer(Normalizer::NONE, Some(1e30)),
            Err(Error::Config(_))
        ));
        assert!(TcpErrorRate::tcpwer(Normalizer::NONE, Some(0.0)).is_ok());
    }

    #[test]
    fn collar_without_tcp_metric_is_an_error() {
        assert!(check_collar_is_used(None, ["der"]).is_ok());
        assert!(check_collar_is_used(Some(5.0), ["cpwer", "tcpwer"]).is_ok());
        assert!(matches!(
            check_collar_is_used(Some(0.25), ["der"]),
            Err(Error::Config(_))
        ));
    }

    #[test]
    fn missing_time_is_an_error() {
        let reference = [Segment {
            start_time: None,
            ..seg("A", 0.0, 1.0, "a")
        }];
        let ctx = SessionContext {
            session_id: "s",
            reference: &reference,
            hypothesis: &[],
        };
        assert_eq!(
            tcpwer(5.0).score(&ctx),
            Err(Error::MissingKey {
                metric: "tcpwer".into(),
                key: "start_time".into()
            })
        );
    }

    #[test]
    fn out_of_range_time_is_an_error() {
        let reference = [Segment {
            end_time: Some(Time::from_micros(i64::MAX)),
            ..seg("A", 0.0, 1.0, "a")
        }];
        let ctx = SessionContext {
            session_id: "s",
            reference: &reference,
            hypothesis: &[],
        };
        assert!(matches!(tcpwer(5.0).score(&ctx), Err(Error::Format(_))));
    }

    #[test]
    fn signature_shows_collar() {
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(
            tcpcer(5.0).signature(),
            format!("tcpCER | tok=char | norm=none | collar=5.0s | tmolus {version}")
        );
        assert_eq!(
            TcpErrorRate::tcpwer(Normalizer::NFKC, Some(0.25))
                .unwrap()
                .signature(),
            format!("tcpWER | tok=word | norm=nfkc | collar=0.25s | tmolus {version}")
        );
        assert_eq!(tcpwer(1.0).name(), "tcpwer");
        assert!(tcpwer(1.0).requires().time);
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

    fn random_segments(rng: &mut Lcg, speakers: &[&str]) -> Vec<Segment> {
        (0..1 + rng.below(8))
            .map(|_| {
                let speaker = speakers[rng.below(speakers.len() as u64) as usize];
                let words: Vec<String> = (0..rng.below(6))
                    .map(|_| ["a", "bb", "c", "ddd"][rng.below(4) as usize].to_owned())
                    .collect();
                let start = rng.below(200) as f64 / 10.0;
                let length = rng.below(50) as f64 / 10.0;
                seg(speaker, start, start + length, &words.join(" "))
            })
            .collect()
    }

    #[test]
    fn wider_collar_never_increases_errors() {
        let mut rng = Lcg(11);
        for _ in 0..300 {
            let reference = random_segments(&mut rng, &["A", "B"]);
            let hypothesis = random_segments(&mut rng, &["x", "y", "z"]);
            let mut last = u64::MAX;
            for collar in [0.0, 0.5, 1.0, 2.0, 5.0, 100.0] {
                let errors = run(&tcpwer(collar), &reference, &hypothesis)
                    .counts
                    .errors();
                assert!(errors <= last, "collar {collar}: {errors} > {last}");
                last = errors;
            }
            // collar が十分に広ければ cpWER と同じになる
            let cp = run(
                &CpErrorRate::cpwer(Normalizer::NONE),
                &reference,
                &hypothesis,
            );
            assert_eq!(last, cp.counts.errors());
        }
    }

    #[test]
    fn renaming_speakers_does_not_change_errors() {
        let mut rng = Lcg(5);
        let rename = |segs: &[Segment], from: &[&str], to: &[&str]| -> Vec<Segment> {
            segs.iter()
                .map(|s| {
                    let i = from.iter().position(|f| Some(*f) == s.speaker.as_deref());
                    Segment {
                        speaker: i.map(|i| to[i].to_owned()),
                        ..s.clone()
                    }
                })
                .collect()
        };
        for _ in 0..300 {
            let reference = random_segments(&mut rng, &["A", "B", "C"]);
            let hypothesis = random_segments(&mut rng, &["x", "y", "z", "w"]);
            let base = run(&tcpwer(1.0), &reference, &hypothesis).counts;
            let reference2 = rename(&reference, &["A", "B", "C"], &["9", "1", "5"]);
            let hypothesis2 = rename(&hypothesis, &["x", "y", "z", "w"], &["q", "b", "m", "a"]);
            let renamed = run(&tcpwer(1.0), &reference2, &hypothesis2).counts;
            assert_eq!((renamed.n, renamed.errors()), (base.n, base.errors()));
        }
    }

    #[test]
    fn alignment_counts_match_score() {
        let mut rng = Lcg(9);
        for _ in 0..100 {
            let reference = random_segments(&mut rng, &["A", "B"]);
            let hypothesis = random_segments(&mut rng, &["x", "y"]);
            let ctx = SessionContext {
                session_id: "s",
                reference: &reference,
                hypothesis: &hypothesis,
            };
            let metric = tcpwer(1.0);
            let alignment = metric.align(&ctx).unwrap();
            let score = run(&metric, &reference, &hypothesis);
            assert_eq!(alignment.counts, score.counts);
            assert_eq!(alignment.assignment, score.assignment);
        }
    }
}
