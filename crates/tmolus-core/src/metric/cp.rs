//! cpWER と cpCER。話者ごとに発話をつなぎ、誤りの総数が最小になる話者の対応で比べる。

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::error_rate::{order, text_signature};
use super::{Metric, Requirements, SessionContext, SessionScore, Stream, TextScore, resolve};
use crate::align::{self, Alignment, SessionAlignment};
use crate::assign::Assignment;
use crate::assign::hungarian::{self, Matching};
use crate::model::{Counts, Op, Segment};
use crate::text::{CerSpace, Normalizer, Tokenizer, Vocab};
use crate::{Error, Result};

/// cpWER または cpCER。どちらになるかは tokenizer で決まる。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CpErrorRate {
    /// text の正規化
    pub normalizer: Normalizer,
    /// token の単位。`Word` なら cpWER、`Char` なら cpCER
    pub tokenizer: Tokenizer,
}

impl CpErrorRate {
    /// cpWER を作る。
    pub fn cpwer(normalizer: Normalizer) -> Self {
        Self {
            normalizer,
            tokenizer: Tokenizer::Word,
        }
    }

    /// cpCER を作る。
    pub fn cpcer(normalizer: Normalizer, cer_space: CerSpace) -> Self {
        Self {
            normalizer,
            tokenizer: Tokenizer::Char(cer_space),
        }
    }

    /// 話者ごとに発話をつなぎ、token の列にする。話者の名前の順に並ぶ。
    fn streams(&self, segments: &[Segment], vocab: &mut Vocab) -> Result<Vec<(String, Stream)>> {
        by_speaker(self.name(), segments)?
            .into_iter()
            .map(|(speaker, indices)| {
                let stream =
                    Stream::new(segments, &indices, self.normalizer, self.tokenizer, vocab)?;
                Ok((speaker, stream))
            })
            .collect()
    }
}

impl Metric for CpErrorRate {
    fn name(&self) -> &str {
        match self.tokenizer {
            Tokenizer::Word => "cpwer",
            Tokenizer::Char(_) => "cpcer",
        }
    }

    fn requires(&self) -> Requirements {
        Requirements {
            speaker: true,
            words: true,
            ..Requirements::default()
        }
    }

    fn signature(&self) -> String {
        text_signature("cp", self.normalizer, self.tokenizer, None)
    }

    fn score(&self, ctx: &SessionContext<'_>) -> Result<SessionScore> {
        let mut vocab = Vocab::new();
        let reference = self.streams(ctx.reference, &mut vocab)?;
        let hypothesis = self.streams(ctx.hypothesis, &mut vocab)?;
        let (counts, assignment, _) = assign(&reference, &hypothesis, cp_distance, cp_counts)?;
        Ok(SessionScore::Text(TextScore {
            counts,
            assignment: Some(assignment),
            segment_assignment: None,
            warnings: Vec::new(),
        }))
    }

    fn align(&self, ctx: &SessionContext<'_>) -> Result<SessionAlignment> {
        let mut vocab = Vocab::new();
        let reference = self.streams(ctx.reference, &mut vocab)?;
        let hypothesis = self.streams(ctx.hypothesis, &mut vocab)?;
        align_by_speaker(
            ctx,
            &reference,
            &hypothesis,
            &vocab,
            (cp_distance, cp_counts),
            |r, h| align::align(&r.ids, &h.ids),
        )
    }
}

/// cp 系の 1 組の誤りの総数。話者の組の総当たりでは内訳を求めず、これだけを使う。
fn cp_distance(r: &Stream, h: &Stream) -> u64 {
    align::distance(&r.ids, &h.ids)
}

/// cp 系の、総数が `distance` と分かっている 1 組の誤りの件数。
fn cp_counts(r: &Stream, h: &Stream, distance: u64) -> Counts {
    align::counts_with_distance(&r.ids, &h.ids, distance)
}

/// 話者の組の総当たりで求める値。誤りの総数を話者の対応の cost にする。
pub(super) trait PairCost: Copy + Default + Send + Sync {
    /// 誤りの総数
    fn errors(&self) -> u64;
}

impl PairCost for u64 {
    fn errors(&self) -> u64 {
        *self
    }
}

impl PairCost for Counts {
    fn errors(&self) -> u64 {
        Counts::errors(self)
    }
}

/// 1 話者ぶんの token の列。cp 系では [`Stream`] そのもの、tcp 系では時刻も持つ。
pub(super) trait SpeakerTokens: Sync {
    /// token の列
    fn stream(&self) -> &Stream;
}

impl SpeakerTokens for Stream {
    fn stream(&self) -> &Stream {
        self
    }
}

/// 発話を話者ごとに分け、元の番号の列にする。話者の名前の順に並ぶ。
///
/// 発話の順は session 全体で 1 度だけ決める。1 つでも `start_time` が無ければ、
/// どの話者も入力の順のまま、そうでなければ `start_time` の順につなぐ。
pub(super) fn by_speaker(metric: &str, segments: &[Segment]) -> Result<Vec<(String, Vec<usize>)>> {
    let (ordered, _) = order(segments);
    let mut by_speaker: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for &i in &ordered {
        let speaker = segments
            .get(i)
            .and_then(|seg| seg.speaker.as_deref())
            .ok_or_else(|| Error::MissingKey {
                metric: metric.into(),
                key: "speaker".into(),
            })?;
        by_speaker.entry(speaker).or_default().push(i);
    }
    Ok(by_speaker
        .into_iter()
        .map(|(speaker, indices)| (speaker.to_owned(), indices))
        .collect())
}

/// 誤りの総数が最小になる話者の対応を選び、件数、対応表、組の番号を返す。
/// `cost` はすべての組について求め、`counts` は対応した組だけについて、その組の `cost` を
/// 受け取って誤りの件数を求める。
pub(super) fn assign<S: SpeakerTokens, C: PairCost>(
    reference: &[(String, S)],
    hypothesis: &[(String, S)],
    cost: impl Fn(&S, &S) -> C + Sync,
    counts: impl Fn(&S, &S, C) -> Counts + Sync,
) -> Result<(Counts, Assignment, Matching)> {
    let parallel = token_count(reference, hypothesis) >= PARALLEL_MIN_TOKENS;
    let pairs = pair_costs(reference, hypothesis, cost, parallel);
    let cost: Vec<Vec<f64>> = pairs
        .iter()
        .map(|row| row.iter().map(|c| c.errors() as f64).collect())
        .collect();
    let len = |(_, s): &(String, S)| s.stream().ids.len();
    let ref_alone: Vec<f64> = reference.iter().map(|s| len(s) as f64).collect();
    let hyp_alone: Vec<f64> = hypothesis.iter().map(|s| len(s) as f64).collect();
    let matching = hungarian::solve(&cost, &ref_alone, &hyp_alone)?;

    let matched: Vec<(usize, usize, C)> = matching
        .pairs
        .iter()
        .map(|&(r, h)| {
            let c = pairs
                .get(r)
                .and_then(|row| row.get(h))
                .ok_or_else(|| Error::Config("speaker pair is out of range".into()))?;
            Ok((r, h, *c))
        })
        .collect::<Result<_>>()?;
    // matched の r と h は pairs の範囲内と確かめたので、reference と hypothesis の範囲内
    let matched_counts = parallel_map(matched.len(), parallel, |k| {
        let (r, h, c) = matched[k];
        counts(&reference[r].1, &hypothesis[h].1, c)
    });

    let mut total = Counts::default();
    let mut assignment = Assignment::default();
    for (&(r, h, _), c) in matched.iter().zip(matched_counts) {
        total += c;
        assignment
            .pairs
            .push((reference[r].0.clone(), hypothesis[h].0.clone()));
    }
    for &r in &matching.unmatched_rows {
        let n = len(&reference[r]) as u64;
        total += Counts {
            n,
            del: n,
            ..Counts::default()
        };
        assignment.unmatched_ref.push(reference[r].0.clone());
    }
    for &h in &matching.unmatched_cols {
        total.ins += len(&hypothesis[h]) as u64;
        assignment.unmatched_hyp.push(hypothesis[h].0.clone());
    }
    Ok((total, assignment, matching))
}

/// 話者の対応を選び、対応した組ごとの alignment を、元の segment の位置に戻した行にする。
/// 余った話者の token は、すべて削除か挿入になる。
pub(super) fn align_by_speaker<S: SpeakerTokens, C: PairCost>(
    ctx: &SessionContext<'_>,
    reference: &[(String, S)],
    hypothesis: &[(String, S)],
    vocab: &Vocab,
    (cost, counts): (
        impl Fn(&S, &S) -> C + Sync,
        impl Fn(&S, &S, C) -> Counts + Sync,
    ),
    pair_align: impl Fn(&S, &S) -> Alignment,
) -> Result<SessionAlignment> {
    let (counts, assignment, matching) = assign(reference, hypothesis, cost, counts)?;
    let empty = Stream::default();
    let mut lines = Vec::new();
    let mut push = |r: &Stream, h: &Stream, ops: &[Op]| -> Result<()> {
        lines.extend(align::lines(resolve(ops, r, h, vocab)?));
        Ok(())
    };
    for &(r, h) in &matching.pairs {
        let (r, h) = (&reference[r].1, &hypothesis[h].1);
        push(r.stream(), h.stream(), &pair_align(r, h).ops)?;
    }
    for &r in &matching.unmatched_rows {
        let r = reference[r].1.stream();
        push(r, &empty, &align::align(&r.ids, &[]).ops)?;
    }
    for &h in &matching.unmatched_cols {
        let h = hypothesis[h].1.stream();
        push(&empty, h, &align::align(&[], &h.ids).ops)?;
    }
    align::sort_lines(&mut lines, ctx.reference, ctx.hypothesis);
    Ok(SessionAlignment {
        session_id: ctx.session_id.into(),
        counts,
        assignment: Some(assignment),
        lines,
        reference: ctx.reference.to_vec(),
        hypothesis: ctx.hypothesis.to_vec(),
        warnings: Vec::new(),
    })
}

/// 組ごとの計算を並列にする、ref と hyp の token 数の合計の下限。
///
/// session も並列に採点するので、小さい session で組まで並列にすると thread がコア数を超えて増え、
/// 起動の手間が計算より大きくなる。1 時間の会議の CER（2〜3 万文字）くらいから並列にする。
const PARALLEL_MIN_TOKENS: usize = 20_000;

/// ref と hyp の token 数の合計。
fn token_count<S: SpeakerTokens>(reference: &[(String, S)], hypothesis: &[(String, S)]) -> usize {
    reference
        .iter()
        .chain(hypothesis)
        .map(|(_, s)| s.stream().ids.len())
        .sum()
}

/// ref の話者 × hyp の話者のすべての組について、`cost` を求める。
fn pair_costs<S: SpeakerTokens, C: PairCost>(
    reference: &[(String, S)],
    hypothesis: &[(String, S)],
    cost: impl Fn(&S, &S) -> C + Sync,
    parallel: bool,
) -> Vec<Vec<C>> {
    let cols = hypothesis.len();
    if cols == 0 {
        return vec![Vec::new(); reference.len()];
    }
    // k 番目の組は (k / cols, k % cols)。k < reference.len() * cols なので範囲内
    let flat = parallel_map(reference.len() * cols, parallel, |k| {
        cost(&reference[k / cols].1, &hypothesis[k % cols].1)
    });
    flat.chunks(cols).map(<[C]>::to_vec).collect()
}

/// `0..len` の各番号について `f` を求め、番号の順に並べる。
/// `parallel` なら、番号を thread に振り分けて並列に計算する。
fn parallel_map<T: Copy + Default + Send>(
    len: usize,
    parallel: bool,
    f: impl Fn(usize) -> T + Sync,
) -> Vec<T> {
    let threads = if parallel {
        std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(len)
    } else {
        1
    };
    if threads <= 1 {
        return (0..len).map(f).collect();
    }
    let next = AtomicUsize::new(0);
    let results: Vec<Vec<(usize, T)>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let k = next.fetch_add(1, Ordering::Relaxed);
                        if k >= len {
                            break done;
                        }
                        done.push((k, f(k)));
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            // thread の panic は呼び出し元へそのまま伝える
            .map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    });
    let mut out = vec![T::default(); len];
    // k は fetch_add で 1 度ずつ配った len 未満の番号なので範囲内
    for (k, value) in results.into_iter().flatten() {
        out[k] = value;
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::metric::ErrorRate;
    use crate::model::Time;

    fn seg(speaker: &str, start: f64, words: &str) -> Segment {
        Segment {
            session_id: "s".into(),
            speaker: Some(speaker.into()),
            start_time: Time::from_secs_f64(start),
            end_time: Time::from_secs_f64(start + 2.0),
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

    fn cpcer() -> CpErrorRate {
        CpErrorRate::cpcer(Normalizer::NONE, CerSpace::Ignore)
    }

    fn cpwer() -> CpErrorRate {
        CpErrorRate::cpwer(Normalizer::NONE)
    }

    fn names(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|&(r, h)| (r.to_owned(), h.to_owned()))
            .collect()
    }

    /// PRD 9 章の例。文字は全部合っているのに、最後の発話で話者を取り違えている。
    fn prd_example() -> (Vec<Segment>, Vec<Segment>) {
        let reference = vec![
            seg("A", 12.3, "来週の定例は木曜に変更します"),
            seg("B", 15.1, "資料は明日までに共有しますね"),
            seg("A", 17.9, "はいお願いします"),
        ];
        let hypothesis = vec![
            seg("A", 12.3, "来週の定例は木曜日に変更します"),
            seg("B", 15.1, "資料は明日までに強要しますね"),
            seg("B", 17.9, "はいお願いします"),
        ];
        (reference, hypothesis)
    }

    #[test]
    fn prd_example_cer_and_cpcer() {
        let (reference, hypothesis) = prd_example();
        let cer = run(
            &ErrorRate::cer(Normalizer::NONE, CerSpace::Ignore),
            &reference,
            &hypothesis,
        );
        assert_eq!(cer.counts.n, 36);
        assert_eq!(cer.counts.errors(), 3);

        let cp = run(&cpcer(), &reference, &hypothesis);
        assert_eq!(
            cp.counts,
            Counts {
                n: 36,
                sub: 2,
                del: 8,
                ins: 9
            }
        );
        let assignment = cp.assignment.unwrap();
        assert_eq!(assignment.pairs, names(&[("A", "A"), ("B", "B")]));
        assert!(assignment.unmatched_ref.is_empty());
        assert!(assignment.unmatched_hyp.is_empty());
    }

    #[test]
    fn swapped_speaker_names_are_matched() {
        let reference = [seg("A", 0.0, "a b c"), seg("B", 3.0, "d e")];
        let hypothesis = [seg("x", 0.0, "a b c"), seg("y", 3.0, "d e")];
        let score = run(&cpwer(), &reference, &hypothesis);
        assert_eq!(score.counts.errors(), 0);
        assert_eq!(score.counts.n, 5);
        assert_eq!(
            score.assignment.unwrap().pairs,
            names(&[("A", "x"), ("B", "y")])
        );
    }

    #[test]
    fn single_speaker_matches_wer() {
        let reference = [seg("A", 3.0, "c d"), seg("A", 0.0, "a b")];
        let hypothesis = [seg("z", 0.0, "a x c d e")];
        let cp = run(&cpwer(), &reference, &hypothesis);
        let wer = run(&ErrorRate::wer(Normalizer::NONE), &reference, &hypothesis);
        assert_eq!(cp.counts, wer.counts);
        assert_eq!(cp.assignment.unwrap().pairs, names(&[("A", "z")]));
    }

    #[test]
    fn extra_ref_speaker_is_all_deletions() {
        let reference = [seg("A", 0.0, "a b"), seg("B", 3.0, "c d e")];
        let hypothesis = [seg("x", 0.0, "a b")];
        let score = run(&cpwer(), &reference, &hypothesis);
        assert_eq!(
            score.counts,
            Counts {
                n: 5,
                del: 3,
                ..Counts::default()
            }
        );
        let assignment = score.assignment.unwrap();
        assert_eq!(assignment.pairs, names(&[("A", "x")]));
        assert_eq!(assignment.unmatched_ref, ["B"]);
        assert!(assignment.unmatched_hyp.is_empty());
    }

    #[test]
    fn extra_hyp_speaker_is_all_insertions() {
        let reference = [seg("A", 0.0, "a b")];
        let hypothesis = [seg("x", 0.0, "p"), seg("y", 3.0, "a b")];
        let score = run(&cpwer(), &reference, &hypothesis);
        assert_eq!(
            score.counts,
            Counts {
                n: 2,
                ins: 1,
                ..Counts::default()
            }
        );
        let assignment = score.assignment.unwrap();
        assert_eq!(assignment.pairs, names(&[("A", "y")]));
        assert_eq!(assignment.unmatched_hyp, ["x"]);
    }

    #[test]
    fn empty_hypothesis_deletes_everything() {
        let reference = [seg("A", 0.0, "a b"), seg("B", 3.0, "c")];
        let score = run(&cpwer(), &reference, &[]);
        assert_eq!(
            score.counts,
            Counts {
                n: 3,
                del: 3,
                ..Counts::default()
            }
        );
        let assignment = score.assignment.unwrap();
        assert!(assignment.pairs.is_empty());
        assert_eq!(assignment.unmatched_ref, ["A", "B"]);
    }

    #[test]
    fn empty_reference_text_inserts_everything() {
        let reference = [seg("A", 0.0, "")];
        let hypothesis = [seg("x", 0.0, "a b"), seg("y", 3.0, "c")];
        let score = run(&cpwer(), &reference, &hypothesis);
        assert_eq!(
            score.counts,
            Counts {
                ins: 3,
                ..Counts::default()
            }
        );
        assert_eq!(score.counts.rate(), None);
    }

    #[test]
    fn missing_speaker_is_an_error() {
        let mut no_speaker = seg("A", 0.0, "a");
        no_speaker.speaker = None;
        let ctx = SessionContext {
            session_id: "s",
            reference: &[seg("A", 0.0, "a")],
            hypothesis: &[no_speaker],
        };
        assert_eq!(
            cpwer().score(&ctx),
            Err(Error::MissingKey {
                metric: "cpwer".into(),
                key: "speaker".into()
            })
        );
    }

    #[test]
    fn missing_start_time_keeps_input_order_for_every_speaker() {
        // B の 1 つに start_time が無いので、A も時刻で並べ替えない
        let mut untimed = seg("B", 9.0, "z");
        untimed.start_time = None;
        let reference = [seg("A", 3.0, "b"), seg("A", 0.0, "a"), untimed];
        let hypothesis = [seg("A", 0.0, "b a"), seg("B", 0.0, "z")];
        let score = run(&cpwer(), &reference, &hypothesis);
        assert_eq!(score.counts.errors(), 0);
    }

    #[test]
    fn large_session_is_scored_in_parallel() {
        // A と y、B と x が同じ語彙を使うので、その組が選ばれる
        let text = |n: usize, words: [&str; 3]| -> String {
            (0..n).map(|i| words[i % 3]).collect::<Vec<_>>().join(" ")
        };
        let abc = ["a", "b", "c"];
        let xyz = ["p", "q", "r"];
        let reference = [
            seg("A", 0.0, &text(6_000, abc)),
            seg("B", 3.0, &text(6_000, xyz)),
        ];
        let hypothesis = [
            seg("x", 0.0, &text(5_997, xyz)),
            seg("y", 3.0, &text(6_003, abc)),
        ];
        let score = run(&cpwer(), &reference, &hypothesis);
        assert_eq!(
            score.assignment.unwrap().pairs,
            names(&[("A", "y"), ("B", "x")])
        );
        assert_eq!(
            score.counts,
            Counts {
                n: 12_000,
                del: 3,
                ins: 3,
                ..Counts::default()
            }
        );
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

    fn random_segments(rng: &mut Lcg, speakers: &[&str]) -> Vec<Segment> {
        (0..1 + rng.below(8))
            .map(|i| {
                let speaker = speakers[rng.below(speakers.len() as u64) as usize];
                let words: Vec<String> = (0..rng.below(6))
                    .map(|_| ["a", "b", "c", "d"][rng.below(4) as usize].to_owned())
                    .collect();
                seg(speaker, i as f64 * 3.0, &words.join(" "))
            })
            .collect()
    }

    /// 誤りの総数が同じ対応が複数あると、置換・削除・挿入の内訳は名前の順で変わりうる。
    /// MeetEval も同じなので、誤りの総数と ref の token 数が変わらないことを確かめる。
    #[test]
    fn renaming_speakers_does_not_change_errors() {
        let mut rng = Lcg(3);
        for _ in 0..200 {
            let reference = random_segments(&mut rng, &["A", "B", "C"]);
            let hypothesis = random_segments(&mut rng, &["x", "y", "z", "w"]);
            let base = run(&cpwer(), &reference, &hypothesis).counts;
            let base = (base.n, base.errors());

            // 名前の順が入れ替わるように付け替える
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
            let reference2 = rename(&reference, &["A", "B", "C"], &["9", "1", "5"]);
            let hypothesis2 = rename(&hypothesis, &["x", "y", "z", "w"], &["q", "b", "m", "a"]);
            let renamed = run(&cpwer(), &reference2, &hypothesis2).counts;
            assert_eq!((renamed.n, renamed.errors()), base);
        }
    }

    #[test]
    fn signature_lists_settings_in_fixed_order() {
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(
            cpwer().signature(),
            format!("cpWER | tok=word | norm=none | tmolus {version}")
        );
        assert_eq!(
            CpErrorRate::cpcer(Normalizer::NFKC, CerSpace::Count).signature(),
            format!("cpCER | tok=char+space | norm=nfkc | tmolus {version}")
        );
        assert_eq!(cpcer().name(), "cpcer");
        assert!(cpcer().requires().speaker);
    }
}
