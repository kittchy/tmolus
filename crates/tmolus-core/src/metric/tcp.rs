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
use crate::model::{Counts, Segment, Time, Words};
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
                Ok((speaker, sort_by_start(segments, stream, tokens)))
            })
            .collect()
    }

    /// token の時刻を決める。token は発話ごと、単語ごとにまとまって並んでいる。
    ///
    /// 単語ごとの時刻を持つ発話は、tcpCER では単語の区間をその単語の token で分け、
    /// tcpWER では単語の token のそれぞれに単語の区間全体を与える（MeetEval が単語を `split()` するのと同じ）。
    /// それ以外の発話は、発話の区間を token で分ける。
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
        let key = |i: usize| (stream.at[i].segment, stream.words[i]);
        let mut tokens = Vec::with_capacity(stream.ids.len());
        let mut begin = 0;
        while begin < stream.ids.len() {
            // 同じ発話の同じ単語の token は続いて並ぶ。chars・at・words・ids は同じ長さで、
            // begin < end <= その長さなので添字は範囲内
            let (segment, word) = key(begin);
            let end = match (self.tokenizer, word) {
                (Tokenizer::Word, Some(_)) => begin + 1,
                _ => {
                    begin
                        + (begin..stream.ids.len())
                            .take_while(|&i| key(i) == (segment, word))
                            .count()
                }
            };
            let seg = segments
                .get(segment as usize)
                .ok_or_else(|| Error::Config(format!("segment {segment} does not exist")))?;
            let (start_time, end_time) = self.span(session_id, segment, seg, word, side)?;
            let lengths = &chars[begin..end];
            let total: u64 = lengths.iter().sum();
            if total > MAX_CHARS {
                return Err(Error::Format(format!(
                    "{} segment {segment} in session `{session_id}` is too long: {total} characters",
                    side_name(side)
                )));
            }
            let mode = match (side, word) {
                (Side::Reference, _) => Spread::Interval,
                (Side::Hypothesis, None) => Spread::Point(self.collar),
                (Side::Hypothesis, Some(_)) => Spread::Widened(self.collar),
            };
            tokens.extend(estimate(
                start_time,
                end_time,
                lengths,
                &stream.ids[begin..end],
                mode,
            ));
            begin = end;
        }
        Ok(tokens)
    }

    /// token を分ける区間を、範囲を確かめて返す。`word` が `Some` なら単語の区間、`None` なら発話の区間。
    fn span(
        &self,
        session_id: &str,
        index: u32,
        seg: &Segment,
        word: Option<u32>,
        side: Side,
    ) -> Result<(i64, i64)> {
        let missing = |key: &str| Error::MissingKey {
            metric: self.name().into(),
            key: key.into(),
        };
        let (start, end) = match (word, &seg.words) {
            (None, _) => (
                seg.start_time.ok_or_else(|| missing("start_time"))?,
                seg.end_time.ok_or_else(|| missing("end_time"))?,
            ),
            (Some(w), Some(Words::Timed(words))) => {
                let span = words.get(w as usize).map(|w| w.span).ok_or_else(|| {
                    Error::Config(format!("word {w} of segment {index} does not exist"))
                })?;
                (span.start, span.end)
            }
            (Some(_), _) => {
                return Err(Error::Config(format!(
                    "segment {index} does not have word-level times"
                )));
            }
        };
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

/// 区間を token に分けたあと、各 token の時刻をどう作るか。
#[derive(Debug, Clone, Copy)]
enum Spread {
    /// 分けた区間をそのまま使う（ref）
    Interval,
    /// 分けた区間の中心の点を、前後に collar だけ広げる（発話の時刻だけを持つ hyp）
    Point(Time),
    /// 分けた区間を、前後に collar だけ広げる（単語の時刻を持つ hyp）
    Widened(Time),
}

/// 1 つの区間の token の時刻を、区間を文字数に比例して分けて決める。
///
/// 時刻と collar は `MAX_TIME` 以下、文字数の合計は `MAX_CHARS` 以下なので、分子は 2^95 未満、分母は 2^32 以下になる。
fn estimate(start: i64, end: i64, lengths: &[u64], ids: &[u32], spread: Spread) -> Vec<TimedToken> {
    let (start, duration) = (i128::from(start), i128::from(end) - i128::from(start));
    let total: i128 = lengths.iter().map(|&l| i128::from(l)).sum::<i128>().max(1);
    let mut before = 0i128;
    ids.iter()
        .zip(lengths)
        .map(|(&id, &len)| {
            let after = before + i128::from(len);
            let token = match spread {
                Spread::Interval => TimedToken {
                    id,
                    start: Instant::new(start * total + duration * before, total),
                    end: Instant::new(start * total + duration * after, total),
                },
                Spread::Point(collar) => {
                    let den = 2 * total;
                    let center = start * den + duration * (before + after);
                    let width = i128::from(collar.as_micros()) * den;
                    TimedToken {
                        id,
                        start: Instant::new(center - width, den),
                        end: Instant::new(center + width, den),
                    }
                }
                Spread::Widened(collar) => {
                    let width = i128::from(collar.as_micros()) * total;
                    TimedToken {
                        id,
                        start: Instant::new(start * total + duration * before - width, total),
                        end: Instant::new(start * total + duration * after + width, total),
                    }
                }
            };
            before = after;
            token
        })
        .collect()
}

/// 話者の token の列を、時刻の単位（単語の時刻を持つ発話は単語、それ以外は発話）の始まりの順に並べ直す。
///
/// 同じ始まりは発話の入力の順、単語の順に並べる。MeetEval 0.4.3 が単語ごとの segment を
/// `start_time` で並べ直すのと同じ順になる。同じ単位の token は続いて並んだまま動く。
fn sort_by_start(segments: &[Segment], stream: Stream, tokens: Vec<TimedToken>) -> TimedStream {
    let key = |i: usize| (stream.at[i].segment, stream.words[i]);
    // 単位ごとの token の範囲。at・words・ids・tokens は同じ長さなので添字は範囲内
    let mut units: Vec<(usize, usize)> = Vec::new();
    for i in 0..stream.ids.len() {
        match units.last_mut() {
            Some((begin, end)) if key(*begin) == key(i) => *end = i + 1,
            _ => units.push((i, i + 1)),
        }
    }
    let start = |(begin, _): (usize, usize)| {
        let (segment, word) = key(begin);
        let seg = segments.get(segment as usize);
        let time = match (word, seg.and_then(|s| s.words.as_ref())) {
            (Some(w), Some(Words::Timed(words))) => words.get(w as usize).map(|w| w.span.start),
            _ => seg.and_then(|s| s.start_time),
        };
        (time, segment, word)
    };
    units.sort_by_key(|&unit| start(unit));
    let order: Vec<usize> = units.into_iter().flat_map(|(b, e)| b..e).collect();
    TimedStream {
        stream: Stream {
            ids: order.iter().map(|&i| stream.ids[i]).collect(),
            at: order.iter().map(|&i| stream.at[i]).collect(),
            words: order.iter().map(|&i| stream.words[i]).collect(),
        },
        tokens: order.iter().map(|&i| tokens[i]).collect(),
    }
}

/// 単語ごとの時刻を使うかを、`words` を持つ segment について調べ、signature の値にする。
///
/// どれも持たなければ `segment`、すべて持てば `word`、一部だけなら `mixed`。
fn timing<'a>(segments: impl IntoIterator<Item = &'a Segment>) -> &'static str {
    let (mut timed, mut text) = (false, false);
    for words in segments.into_iter().filter_map(|s| s.words.as_ref()) {
        if words.is_timed() {
            timed = true;
        } else {
            text = true;
        }
    }
    match (timed, text) {
        (true, false) => "word",
        (true, true) => "mixed",
        (false, _) => "segment",
    }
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

/// 話者の組の総当たりで求めた件数を、対応した組の件数としてそのまま使う。
fn keep(_: &TimedStream, _: &TimedStream, counts: Counts) -> Counts {
    counts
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
        text_signature(
            "tcp",
            self.normalizer,
            self.tokenizer,
            Some((self.collar, "ref:segment,hyp:segment")),
        )
    }

    fn signature_for(&self, reference: &[Segment], hypothesis: &[Segment]) -> String {
        text_signature(
            "tcp",
            self.normalizer,
            self.tokenizer,
            Some((
                self.collar,
                &format!("ref:{},hyp:{}", timing(reference), timing(hypothesis)),
            )),
        )
    }

    fn score(&self, ctx: &SessionContext<'_>) -> Result<SessionScore> {
        self.check_collar()?;
        let mut vocab = Vocab::new();
        let reference = self.streams(ctx, Side::Reference, &mut vocab)?;
        let hypothesis = self.streams(ctx, Side::Hypothesis, &mut vocab)?;
        let (counts, assignment, _) = assign(&reference, &hypothesis, tcp_counts, keep)?;
        Ok(SessionScore::Text(TextScore {
            counts,
            assignment: Some(assignment),
            segment_assignment: None,
            warnings: Vec::new(),
        }))
    }

    fn align(&self, ctx: &SessionContext<'_>) -> Result<SessionAlignment> {
        self.check_collar()?;
        let mut vocab = Vocab::new();
        let reference = self.streams(ctx, Side::Reference, &mut vocab)?;
        let hypothesis = self.streams(ctx, Side::Hypothesis, &mut vocab)?;
        align_by_speaker(
            ctx,
            &reference,
            &hypothesis,
            &vocab,
            (tcp_counts, keep),
            |r, h| time_constrained::align(&r.tokens, &h.tokens),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::metric::CpErrorRate;
    use crate::model::{Span, TimedWord};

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

    /// 単語ごとの時刻を持つ発話。`words` は (単語, 始まり, 終わり) の列。
    fn timed(speaker: &str, words: &[(&str, f64, f64)]) -> Segment {
        let words: Vec<TimedWord> = words
            .iter()
            .map(|&(word, start, end)| TimedWord {
                word: word.into(),
                span: Span {
                    start: Time::from_secs_f64(start).unwrap(),
                    end: Time::from_secs_f64(end).unwrap(),
                },
            })
            .collect();
        Segment {
            start_time: words.iter().map(|w| w.span.start).min(),
            end_time: words.iter().map(|w| w.span.end).max(),
            words: Some(Words::Timed(words)),
            ..seg(speaker, 0.0, 0.0, "")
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
    fn ref_word_times_are_used_instead_of_estimates() {
        // 推定なら ref の "b" は 2〜4 秒。実測では 3〜4 秒
        let estimated = [seg("A", 0.0, 4.0, "a b")];
        let measured = [timed("A", &[("a", 0.0, 1.0), ("b", 3.0, 4.0)])];
        // hyp の "b" は 2 秒の点。collar 0.5 秒で 1.5〜2.5 秒
        let hypothesis = [seg("A", 1.0, 3.0, "b")];
        let by_estimate = run(&tcpwer(0.5), &estimated, &hypothesis).counts;
        assert_eq!(by_estimate.errors(), 1);
        let by_word = run(&tcpwer(0.5), &measured, &hypothesis).counts;
        assert_eq!(
            by_word,
            Counts {
                n: 2,
                del: 2,
                ins: 1,
                ..Counts::default()
            }
        );
    }

    #[test]
    fn hyp_word_interval_is_widened_by_collar() {
        let reference = [seg("A", 6.5, 7.0, "a")];
        // 点にすると 5.5 秒 ± 1 秒で 6.5 秒に接するだけ。区間を広げると 4〜7 秒で重なる
        let point = [seg("A", 5.0, 6.0, "a")];
        let interval = [timed("A", &[("a", 5.0, 6.0)])];
        assert_eq!(run(&tcpwer(1.0), &reference, &point).counts.errors(), 2);
        assert_eq!(run(&tcpwer(1.0), &reference, &interval).counts.errors(), 0);
        // collar 0 でも単語の区間そのものが重なれば結べる
        let overlapping = [timed("A", &[("a", 6.0, 6.6)])];
        assert_eq!(
            run(&tcpwer(0.0), &reference, &overlapping).counts.errors(),
            0
        );
    }

    #[test]
    fn characters_split_each_word_interval() {
        // ref の "ab" は 0〜2 秒なので "a" 0〜1 秒、"b" 1〜2 秒。"c" は 10〜11 秒
        let reference = [timed("A", &[("ab", 0.0, 2.0), ("c", 10.0, 11.0)])];
        // hyp の "b" は 1.5 秒の点 ± 0.2 秒、"c" は 10.5 秒の点 ± 0.2 秒
        let hypothesis = [seg("A", 1.0, 2.0, "b"), seg("A", 10.0, 11.0, "c")];
        let score = run(&tcpcer(0.2), &reference, &hypothesis).counts;
        assert_eq!(
            score,
            Counts {
                n: 3,
                del: 1,
                ..Counts::default()
            }
        );
        // 発話の区間 0〜11 秒を 3 文字で分ける推定なら、"b" は 3.67〜7.33 秒で hyp の "b" と結べず、
        // hyp の "b" は "a"（0〜3.67 秒）の置換になる
        let estimated = [seg("A", 0.0, 11.0, "ab c")];
        assert_eq!(
            run(&tcpcer(0.2), &estimated, &hypothesis).counts,
            Counts {
                n: 3,
                sub: 1,
                del: 1,
                ..Counts::default()
            }
        );
    }

    #[test]
    fn cer_space_between_words_belongs_to_previous_word() {
        let metric = TcpErrorRate::tcpcer(Normalizer::NONE, CerSpace::Count, Some(0.0)).unwrap();
        // ref は "a"、" "、"b" の 3 文字。" " は "a" の区間 0〜2 秒の後ろ半分の 1〜2 秒
        let reference = [timed("A", &[("a", 0.0, 2.0), ("b", 5.0, 6.0)])];
        let hypothesis = [timed("A", &[("x", 1.5, 1.6)])];
        let score = run(&metric, &reference, &hypothesis).counts;
        assert_eq!(
            score,
            Counts {
                n: 3,
                sub: 1,
                del: 2,
                ..Counts::default()
            }
        );
    }

    #[test]
    fn words_are_sorted_by_their_start() {
        // hyp の 1 つ目の発話の中に 2 つ目の発話が入り込む。単語の start の順に a b c と並べる
        let reference = [timed(
            "A",
            &[("a", 0.0, 1.0), ("b", 2.0, 3.0), ("c", 4.0, 5.0)],
        )];
        let hypothesis = [
            timed("A", &[("a", 0.0, 1.0), ("c", 4.0, 5.0)]),
            timed("A", &[("b", 2.0, 3.0)]),
        ];
        assert_eq!(
            run(&tcpwer(0.1), &reference, &hypothesis).counts.errors(),
            0
        );
    }

    #[test]
    fn each_part_of_a_word_with_space_gets_the_word_interval() {
        // ref の "a b" は 0〜2 秒。tcpWER では "a" も "b" も 0〜2 秒になる
        let reference = [timed("A", &[("a b", 0.0, 2.0)])];
        let hypothesis = [timed("A", &[("b", 0.0, 0.4)])];
        assert_eq!(
            run(&tcpwer(0.1), &reference, &hypothesis).counts,
            Counts {
                n: 2,
                del: 1,
                ..Counts::default()
            }
        );
    }

    #[test]
    fn signature_shows_word_timing() {
        let text = [seg("A", 0.0, 1.0, "a")];
        let words = [timed("A", &[("a", 0.0, 1.0)])];
        let no_words = [Segment {
            words: None,
            ..seg("A", 0.0, 1.0, "")
        }];
        let metric = tcpwer(5.0);
        let timing = |r: &[Segment], h: &[Segment]| {
            metric
                .signature_for(r, h)
                .split(" | ")
                .find_map(|item| item.strip_prefix("timing="))
                .unwrap()
                .to_string()
        };
        let both = [text[0].clone(), words[0].clone()];
        assert_eq!(timing(&text, &text), "ref:segment,hyp:segment");
        assert_eq!(timing(&words, &words), "ref:word,hyp:word");
        assert_eq!(timing(&text, &words), "ref:segment,hyp:word");
        assert_eq!(timing(&both, &text), "ref:mixed,hyp:segment");
        // words を持たない segment は数えない
        assert_eq!(timing(&words, &no_words), "ref:word,hyp:segment");
        assert_eq!(metric.signature_for(&text, &[]), metric.signature());
    }

    #[test]
    fn signature_shows_collar() {
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(
            tcpcer(5.0).signature(),
            format!(
                "tcpCER | tok=char | norm=none | collar=5.0s | timing=ref:segment,hyp:segment | tmolus {version}"
            )
        );
        assert_eq!(
            TcpErrorRate::tcpwer(Normalizer::NFKC, Some(0.25))
                .unwrap()
                .signature(),
            format!(
                "tcpWER | tok=word | norm=nfkc | collar=0.25s | timing=ref:segment,hyp:segment | tmolus {version}"
            )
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
