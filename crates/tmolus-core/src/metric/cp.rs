//! cpWER と cpCER。話者ごとに発話をつなぎ、誤りの総数が最小になる話者の対応で比べる。

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::error_rate::{order, text_signature};
use super::{Metric, Requirements, SessionContext, SessionScore, TextScore};
use crate::Result;
use crate::align;
use crate::assign::{Assignment, hungarian};
use crate::model::{Counts, Segment};
use crate::text::{CerSpace, Normalizer, Tokenizer, Vocab, tokenize};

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

    /// 話者ごとに発話を `start_time` の順につなぎ、token の id の列にする。話者の名前の順に並ぶ。
    fn streams(&self, segments: &[Segment], vocab: &mut Vocab) -> Result<Vec<(String, Vec<u32>)>> {
        let mut by_speaker: BTreeMap<&str, Vec<Segment>> = BTreeMap::new();
        for seg in segments {
            // speaker は Requirements で確かめ済み
            let speaker = seg.speaker.as_deref().unwrap_or_default();
            by_speaker.entry(speaker).or_default().push(seg.clone());
        }
        by_speaker
            .into_iter()
            .map(|(speaker, segs)| {
                let (ordered, _) = order(&segs);
                let tokens = tokenize(&ordered, self.normalizer, self.tokenizer, vocab)?;
                Ok((
                    speaker.to_owned(),
                    tokens.into_iter().map(|t| t.id).collect(),
                ))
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
        text_signature("cp", self.normalizer, self.tokenizer)
    }

    fn score(&self, ctx: &SessionContext<'_>) -> Result<SessionScore> {
        let mut vocab = Vocab::new();
        let reference = self.streams(ctx.reference, &mut vocab)?;
        let hypothesis = self.streams(ctx.hypothesis, &mut vocab)?;

        let pairs = pair_counts(&reference, &hypothesis);
        let cost: Vec<Vec<f64>> = pairs
            .iter()
            .map(|row| row.iter().map(|c| c.errors() as f64).collect())
            .collect();
        let ref_alone: Vec<f64> = reference.iter().map(|(_, t)| t.len() as f64).collect();
        let hyp_alone: Vec<f64> = hypothesis.iter().map(|(_, t)| t.len() as f64).collect();
        let matching = hungarian::solve(&cost, &ref_alone, &hyp_alone)?;

        let mut counts = Counts::default();
        let mut assignment = Assignment::default();
        for &(r, h) in &matching.pairs {
            counts += pairs[r][h];
            assignment
                .pairs
                .push((reference[r].0.clone(), hypothesis[h].0.clone()));
        }
        for &r in &matching.unmatched_rows {
            let n = reference[r].1.len() as u64;
            counts += Counts {
                n,
                del: n,
                ..Counts::default()
            };
            assignment.unmatched_ref.push(reference[r].0.clone());
        }
        for &h in &matching.unmatched_cols {
            counts.ins += hypothesis[h].1.len() as u64;
            assignment.unmatched_hyp.push(hypothesis[h].0.clone());
        }
        Ok(SessionScore::Text(TextScore {
            counts,
            assignment: Some(assignment),
            warnings: Vec::new(),
        }))
    }
}

/// ref の話者 × hyp の話者のすべての組について、誤りの件数を求める。組を thread に振り分けて並列に計算する。
fn pair_counts(
    reference: &[(String, Vec<u32>)],
    hypothesis: &[(String, Vec<u32>)],
) -> Vec<Vec<Counts>> {
    let cols = hypothesis.len();
    if cols == 0 {
        return vec![Vec::new(); reference.len()];
    }
    let total = reference.len() * cols;
    let mut flat = vec![Counts::default(); total];
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(total);
    if threads <= 1 {
        for (k, c) in flat.iter_mut().enumerate() {
            *c = align::counts(&reference[k / cols].1, &hypothesis[k % cols].1);
        }
    } else {
        let next = AtomicUsize::new(0);
        let results: Vec<Vec<(usize, Counts)>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..threads)
                .map(|_| {
                    scope.spawn(|| {
                        let mut done = Vec::new();
                        loop {
                            let k = next.fetch_add(1, Ordering::Relaxed);
                            if k >= total {
                                break done;
                            }
                            let c = align::counts(&reference[k / cols].1, &hypothesis[k % cols].1);
                            done.push((k, c));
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
        for (k, c) in results.into_iter().flatten() {
            flat[k] = c;
        }
    }
    flat.chunks(cols).map(<[Counts]>::to_vec).collect()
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
        CpErrorRate::cpcer(Normalizer::None, CerSpace::Ignore)
    }

    fn cpwer() -> CpErrorRate {
        CpErrorRate::cpwer(Normalizer::None)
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
            &ErrorRate::cer(Normalizer::None, CerSpace::Ignore),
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
        let wer = run(&ErrorRate::wer(Normalizer::None), &reference, &hypothesis);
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
            CpErrorRate::cpcer(Normalizer::Nfkc, CerSpace::Count).signature(),
            format!("cpCER | tok=char+space | norm=nfkc | tmolus {version}")
        );
        assert_eq!(cpcer().name(), "cpcer");
        assert!(cpcer().requires().speaker);
    }
}
