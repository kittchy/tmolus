// `exact`・`levenshtein_row`・`greedy`・`greedy_pass`・`backward_columns`・`forward_column` は、
// MeetEval 0.4.3 の `meeteval/wer/matching/greedy_combination_matching.py` と
// `meeteval/wer/matching/mimo_matching.h` を Rust に書き直したもの。
// MeetEval の著作権表示と許諾文は次のとおり（THIRD-PARTY-NOTICES.md にも載せている）。
//
// MIT License
//
// Copyright (c) 2023 Department of Communications Engineering University of Paderborn
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

//! ORC-WER と ORC-CER。ref の話者を見ず、ref の発話ごとに hyp の話者（stream）を 1 つ選び、
//! 誤りの総数が最小になる割り当てで比べる。
//!
//! 厳密な解（[`OrcAlgorithm::Exact`]）は、hyp の話者ごとの token 数 + 1 の積に比例する表を、
//! ref の発話の数だけ作る。hyp の話者が 3 人以上だと実用的に計算できないので、
//! 表の大きさが [`MAX_EXACT_CELLS`] を超えたら error を返す。
//! 近似（[`OrcAlgorithm::Greedy`]）は cpWER の対応から始め、発話を 1 つずつ別の stream に
//! 移して誤りが減る限り割り当てを直す。どちらも MeetEval 0.4.3 の `orcwer` と `greedy_orcwer` と
//! 同じ手順で、同点のときも同じ割り当てを選ぶ。

use super::cp::assign;
use super::error_rate::{order, text_signature};
use super::{Metric, Requirements, SessionContext, SessionScore, Stream, TextScore};
use crate::align;
use crate::model::{Counts, Segment};
use crate::text::{CerSpace, Normalizer, Tokenizer, Vocab};
use crate::{Error, Result};

/// 厳密な ORC で作る表の、セルの数の上限。1 セルに 5 byte 使うので、約 500 MB になる。
pub const MAX_EXACT_CELLS: u64 = 100_000_000;

/// greedy の割り当ての直しを繰り返す回数の上限。MeetEval 0.4.3 と同じ。
const GREEDY_MAX_ITERATIONS: usize = 49;

/// ORC の割り当ての求め方。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OrcAlgorithm {
    /// 誤りの総数が最小になる割り当て。hyp の話者が多いと計算できない
    Exact,
    /// cpWER の対応から始めて、発話ごとに割り当てを直す近似。誤りの総数は厳密な解以上になる
    Greedy,
}

/// ORC-WER または ORC-CER。どちらになるかは tokenizer で決まる。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OrcErrorRate {
    /// text の正規化
    pub normalizer: Normalizer,
    /// token の単位。`Word` なら ORC-WER、`Char` なら ORC-CER
    pub tokenizer: Tokenizer,
    /// 割り当ての求め方
    pub algorithm: OrcAlgorithm,
}

impl OrcErrorRate {
    /// ORC-WER を作る。
    pub fn orcwer(normalizer: Normalizer, algorithm: OrcAlgorithm) -> Self {
        Self {
            normalizer,
            tokenizer: Tokenizer::Word,
            algorithm,
        }
    }

    /// ORC-CER を作る。
    pub fn orccer(normalizer: Normalizer, cer_space: CerSpace, algorithm: OrcAlgorithm) -> Self {
        Self {
            normalizer,
            tokenizer: Tokenizer::Char(cer_space),
            algorithm,
        }
    }

    /// ref の発話と hyp の stream を token の列にする。
    fn prepare(&self, ctx: &SessionContext<'_>) -> Result<Prepared> {
        let mut vocab = Vocab::new();

        let (ordered, _) = order(ctx.reference);
        let stream = Stream::new(
            ctx.reference,
            &ordered,
            self.normalizer,
            self.tokenizer,
            &mut vocab,
        )?;
        // token の無い発話は割り当てに関わらないので除く
        let mut utterances: Vec<Utterance> = Vec::new();
        for (&id, at) in stream.ids.iter().zip(&stream.at) {
            let index = at.segment as usize;
            match utterances.last_mut() {
                Some(u) if u.index == index => u.ids.push(id),
                _ => {
                    let speaker = speaker(self.name(), ctx.reference, index)?;
                    utterances.push(Utterance {
                        index,
                        speaker,
                        ids: vec![id],
                    });
                }
            }
        }

        // hyp の stream は、時刻の順で最初に現れた順に並べる（MeetEval と同じ）
        let (ordered, _) = order(ctx.hypothesis);
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        for i in ordered {
            let name = speaker(self.name(), ctx.hypothesis, i)?;
            match groups.iter_mut().find(|(s, _)| *s == name) {
                Some((_, indices)) => indices.push(i),
                None => groups.push((name, vec![i])),
            }
        }
        let streams = groups
            .into_iter()
            .map(|(name, indices)| {
                let s = Stream::new(
                    ctx.hypothesis,
                    &indices,
                    self.normalizer,
                    self.tokenizer,
                    &mut vocab,
                )?;
                Ok((name, s.ids))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Prepared {
            utterances,
            streams,
        })
    }
}

impl Metric for OrcErrorRate {
    fn name(&self) -> &str {
        match (self.algorithm, self.tokenizer) {
            (OrcAlgorithm::Exact, Tokenizer::Word) => "orcwer",
            (OrcAlgorithm::Exact, Tokenizer::Char(_)) => "orccer",
            (OrcAlgorithm::Greedy, Tokenizer::Word) => "greedy-orcwer",
            (OrcAlgorithm::Greedy, Tokenizer::Char(_)) => "greedy-orccer",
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
        let prefix = match self.algorithm {
            OrcAlgorithm::Exact => "orc",
            OrcAlgorithm::Greedy => "greedy-orc",
        };
        text_signature(prefix, self.normalizer, self.tokenizer, None)
    }

    fn score(&self, ctx: &SessionContext<'_>) -> Result<SessionScore> {
        let p = self.prepare(ctx)?;
        let chosen = if p.streams.is_empty() {
            Vec::new()
        } else {
            let utterances: Vec<&[u32]> = p.utterances.iter().map(|u| u.ids.as_slice()).collect();
            let streams: Vec<&[u32]> = p.streams.iter().map(|(_, s)| s.as_slice()).collect();
            match self.algorithm {
                OrcAlgorithm::Exact => exact(&utterances, &streams)?,
                OrcAlgorithm::Greedy => {
                    let initial = cp_initial(&p)?;
                    greedy(&utterances, &streams, initial)?
                }
            }
        };

        let mut segment_assignment = vec![None; ctx.reference.len()];
        let mut counts = Counts::default();
        if p.streams.is_empty() {
            let n = p.utterances.iter().map(|u| u.ids.len() as u64).sum();
            counts.n = n;
            counts.del = n;
        } else {
            let mut by_stream: Vec<Vec<u32>> = vec![Vec::new(); p.streams.len()];
            for (u, &k) in p.utterances.iter().zip(&chosen) {
                let (target, (name, _)) = by_stream
                    .get_mut(k)
                    .zip(p.streams.get(k))
                    .ok_or_else(|| Error::Config(format!("stream {k} does not exist")))?;
                target.extend_from_slice(&u.ids);
                if let Some(slot) = segment_assignment.get_mut(u.index) {
                    *slot = Some(name.clone());
                }
            }
            for (r, (_, h)) in by_stream.iter().zip(&p.streams) {
                counts += align::counts(r, h);
            }
        }
        Ok(SessionScore::Text(TextScore {
            counts,
            assignment: None,
            segment_assignment: Some(segment_assignment),
            warnings: Vec::new(),
        }))
    }
}

/// token のある ref の発話 1 つ。
#[derive(Debug)]
struct Utterance {
    /// session の中での segment の番号（入力の順）
    index: usize,
    /// ref の話者
    speaker: String,
    /// token の id
    ids: Vec<u32>,
}

/// 採点の入力。発話は時刻の順、stream は hyp の話者が最初に現れた順に並ぶ。
#[derive(Debug)]
struct Prepared {
    utterances: Vec<Utterance>,
    streams: Vec<(String, Vec<u32>)>,
}

fn speaker(metric: &str, segments: &[Segment], i: usize) -> Result<String> {
    segments
        .get(i)
        .and_then(|s| s.speaker.clone())
        .ok_or_else(|| Error::MissingKey {
            metric: metric.into(),
            key: "speaker".into(),
        })
}

/// greedy の初めの割り当て。ref の話者ごとに発話をつなぎ、cpWER と同じく hyp の stream と対応づける。
/// 対応する stream の無い話者の発話は、単独で比べて誤りが最も少ない stream に割り当てる。
fn cp_initial(p: &Prepared) -> Result<Vec<usize>> {
    let mut speakers: Vec<(String, Stream)> = Vec::new();
    for u in &p.utterances {
        match speakers.iter_mut().find(|(s, _)| *s == u.speaker) {
            Some((_, s)) => s.ids.extend_from_slice(&u.ids),
            None => speakers.push((
                u.speaker.clone(),
                Stream {
                    ids: u.ids.clone(),
                    ..Stream::default()
                },
            )),
        }
    }
    let streams: Vec<(String, Stream)> = p
        .streams
        .iter()
        .map(|(name, ids)| {
            (
                name.clone(),
                Stream {
                    ids: ids.clone(),
                    ..Stream::default()
                },
            )
        })
        .collect();
    let (_, _, matching) = assign(
        &speakers,
        &streams,
        |r, h| align::distance(&r.ids, &h.ids),
        |r, h, _| align::counts(&r.ids, &h.ids),
    )?;
    let mut target = vec![0; speakers.len()];
    for &(r, h) in &matching.pairs {
        if let Some(t) = target.get_mut(r) {
            *t = h;
        }
    }
    for &r in &matching.unmatched_rows {
        if let (Some(t), Some((_, s))) = (target.get_mut(r), speakers.get(r)) {
            *t = argmin(streams.iter().map(|(_, h)| align::distance(&s.ids, &h.ids)));
        }
    }
    p.utterances
        .iter()
        .map(|u| {
            speakers
                .iter()
                .position(|(s, _)| *s == u.speaker)
                .and_then(|i| target.get(i).copied())
                .ok_or_else(|| Error::Config(format!("speaker `{}` is not grouped", u.speaker)))
        })
        .collect()
}

/// 最小の値を持つ最初の番号。空なら 0。
fn argmin<T: Ord>(values: impl Iterator<Item = T>) -> usize {
    let mut best: Option<(usize, T)> = None;
    for (i, v) in values.enumerate() {
        if best.as_ref().is_none_or(|(_, b)| v < *b) {
            best = Some((i, v));
        }
    }
    best.map_or(0, |(i, _)| i)
}

/// 厳密な ORC の割り当てを、発話ごとの stream の番号で返す。`streams` は空でないこと。
///
/// 表は hyp の各 stream の位置の組をセルとし、発話を 1 つずつ足しながら、
/// どの stream に割り当てるかの最小の誤りを求める。同点なら番号の小さい stream を選ぶ。
fn exact(utterances: &[&[u32]], streams: &[&[u32]]) -> Result<Vec<usize>> {
    // dims と strides は stream ごとに 1 つ作るので [k] は範囲内。セルの番号 i は size 未満で、
    // cost・next・stream_of・link は size の長さで作るので [i] も範囲内
    let mut dims = Vec::with_capacity(streams.len());
    let mut strides = Vec::with_capacity(streams.len());
    let mut size: usize = 1;
    for s in streams {
        let d = s.len() + 1;
        strides.push(size);
        dims.push(d);
        size = size.checked_mul(d).ok_or_else(|| too_large(u64::MAX))?;
    }
    let cells = (size as u64).saturating_mul(utterances.len() as u64);
    if cells > MAX_EXACT_CELLS || u32::try_from(size).is_err() {
        return Err(too_large(cells));
    }

    // 発話の無い状態: hyp の token はすべて挿入
    let mut cost: Vec<u32> = (0..size)
        .map(|i| {
            dims.iter()
                .zip(&strides)
                .map(|(&d, &st)| (i / st % d) as u32)
                .sum()
        })
        .collect();
    // 発話ごとの、各セルに来た stream の番号と、1 つ前の発話のセル
    let mut from_stream: Vec<Vec<u8>> = Vec::with_capacity(utterances.len());
    let mut from_cell: Vec<Vec<u32>> = Vec::with_capacity(utterances.len());
    let mut row: Vec<(u32, u32)> = Vec::new();

    for utterance in utterances {
        let mut next = vec![u32::MAX; size];
        let mut stream_of = vec![0u8; size];
        let mut link = vec![0u32; size];
        for (k, hyp) in streams.iter().enumerate() {
            let (d, st) = (dims[k], strides[k]);
            // k の軸に沿った行の先頭は、k の座標が 0 のセル
            for start in (0..size).filter(|&i| i / st % d == 0) {
                row.clear();
                // セルの番号は size 未満で、size は u32 に収まると確かめた
                row.extend((0..d).map(|j| {
                    let i = start + j * st;
                    (cost[i], i as u32)
                }));
                levenshtein_row(&mut row, utterance, hyp);
                for (j, &(c, origin)) in row.iter().enumerate() {
                    let i = start + j * st;
                    if k == 0 || next[i] > c {
                        next[i] = c;
                        stream_of[i] = k as u8;
                        link[i] = origin;
                    }
                }
            }
        }
        cost = next;
        from_stream.push(stream_of);
        from_cell.push(link);
    }

    let mut assignment = vec![0; utterances.len()];
    let mut cell = size - 1;
    for u in (0..utterances.len()).rev() {
        let (Some(k), Some(prev)) = (
            from_stream.get(u).and_then(|v| v.get(cell)),
            from_cell.get(u).and_then(|v| v.get(cell)),
        ) else {
            return Err(Error::Config("ORC backtrace is out of range".into()));
        };
        if let Some(a) = assignment.get_mut(u) {
            *a = usize::from(*k);
        }
        cell = *prev as usize;
    }
    Ok(assignment)
}

fn too_large(cells: u64) -> Error {
    Error::Config(format!(
        "exact ORC needs {cells} cells, more than the limit of {MAX_EXACT_CELLS}: \
         use greedy-orcwer or greedy-orccer for this input"
    ))
}

/// Levenshtein の表の 1 行に、ref の token を 1 つずつ足して進める。各セルは誤りの数と、
/// その値がどのセルから来たかを持つ。同点なら挿入、削除、置換・一致の順に選ぶ（MeetEval と同じ）。
fn levenshtein_row(row: &mut [(u32, u32)], reference: &[u32], hypothesis: &[u32]) {
    if row.is_empty() {
        return;
    }
    for &r in reference {
        let mut diagonal = row[0];
        row[0].0 += 1;
        let mut left = row[0];
        for (j, &h) in hypothesis.iter().enumerate() {
            // row の長さは hypothesis の長さ + 1
            let up = row[j + 1];
            if r == h {
                left = diagonal;
            } else {
                if up.0 < left.0 {
                    left = up;
                }
                if diagonal.0 < left.0 {
                    left = diagonal;
                }
                left.0 += 1;
            }
            row[j + 1] = left;
            diagonal = up;
        }
    }
}

/// greedy の ORC の割り当てを、発話ごとの stream の番号で返す。`streams` は空でないこと。
///
/// 置換の費用を 2 にして収まるまで直し、続けて 1 にして収まるまで直す。
///
/// # Errors
///
/// 初めの割り当ての長さが発話の数と違うか、stream の番号が範囲外なら [`Error::Config`] を返す。
fn greedy(
    utterances: &[&[u32]],
    streams: &[&[u32]],
    mut assignment: Vec<usize>,
) -> Result<Vec<usize>> {
    if assignment.len() != utterances.len() || assignment.iter().any(|&a| a >= streams.len()) {
        return Err(Error::Config(
            "initial ORC assignment does not match the streams".into(),
        ));
    }
    for substitution in [2, 1] {
        assignment = greedy_pass(utterances, streams, assignment, substitution);
    }
    Ok(assignment)
}

/// 置換の費用を `substitution` にして、割り当てが変わらなくなるまで発話を 1 つずつ動かす。
fn greedy_pass(
    utterances: &[&[u32]],
    streams: &[&[u32]],
    mut assignment: Vec<usize>,
    substitution: u64,
) -> Vec<usize> {
    // backward、stream_costs、backward_index、forward、with、without、difference、updated は
    // どれも stream の数 k の長さで作る。assignment の値は greedy で k 未満と確かめ、
    // 新しい値も argmin で選んだ k 未満の番号なので、[s]・[current]・[best] は範囲内
    let k = streams.len();
    for _ in 0..GREEDY_MAX_ITERATIONS {
        // stream ごとに、割り当てた発話の後ろから求めた列。b[s][n] は n 番目の発話より後ろの分
        let backward: Vec<Vec<Vec<u64>>> = (0..k)
            .map(|s| {
                let assigned: Vec<&[u32]> = utterances
                    .iter()
                    .zip(&assignment)
                    .filter(|&(_, &a)| a == s)
                    .map(|(u, _)| *u)
                    .collect();
                backward_columns(&assigned, streams[s], substitution)
            })
            .collect();
        let mut stream_costs: Vec<u64> = backward
            .iter()
            .map(|b| b.first().and_then(|c| c.first()).copied().unwrap_or(0))
            .collect();
        let mut backward_index = vec![0usize; k];
        let mut forward: Vec<Vec<u64>> = streams.iter().map(|h| range_column(h.len())).collect();

        let mut with = vec![0u64; k];
        let mut without = vec![0u64; k];
        let mut difference = vec![0i64; k];
        let mut updated: Vec<Vec<u64>> = vec![Vec::new(); k];
        let mut next = Vec::with_capacity(assignment.len());
        for (utterance, &current) in utterances.iter().zip(&assignment) {
            for s in 0..k {
                let column = forward_column(&forward[s], streams[s], utterance, substitution);
                let b = &backward[s];
                if s == current {
                    with[s] = stream_costs[s];
                    without[s] = min_sum(&forward[s], b.get(backward_index[s] + 1));
                } else {
                    without[s] = stream_costs[s];
                    with[s] = min_sum(&column, b.get(backward_index[s]));
                }
                difference[s] = with[s] as i64 - without[s] as i64;
                updated[s] = column;
            }
            let mut best = argmin(difference.iter());
            if difference[best] == difference[current] {
                best = current;
            }
            forward[best] = std::mem::take(&mut updated[best]);
            backward_index[current] += 1;
            next.push(best);
            if best != current {
                stream_costs[best] = with[best];
                stream_costs[current] = without[current];
            }
        }
        if next == assignment {
            break;
        }
        assignment = next;
    }
    assignment
}

/// `0, 1, …, len` の列。
fn range_column(len: usize) -> Vec<u64> {
    (0..=len as u64).collect()
}

/// 2 つの列を足した値の最小。`other` が無ければ 0（発話の割り当てが無い stream の後ろ）。
fn min_sum(column: &[u64], other: Option<&Vec<u64>>) -> u64 {
    other.map_or(0, |o| {
        column.iter().zip(o).map(|(a, b)| a + b).min().unwrap_or(0)
    })
}

/// stream に割り当てた発話を後ろから足していった列を、前から順に返す。
/// 戻り値の n 番目は、n 番目以降の発話と、stream の各位置より後ろの token との誤りの数。
fn backward_columns(assigned: &[&[u32]], stream: &[u32], substitution: u64) -> Vec<Vec<u64>> {
    let reversed: Vec<u32> = stream.iter().rev().copied().collect();
    let mut column = range_column(stream.len());
    let mut columns = vec![column.iter().rev().copied().collect::<Vec<_>>()];
    for u in assigned.iter().rev() {
        let u: Vec<u32> = u.iter().rev().copied().collect();
        column = forward_column(&column, &reversed, &u, substitution);
        columns.push(column.iter().rev().copied().collect());
    }
    columns.reverse();
    columns
}

/// Levenshtein の表の列（stream の位置ごとの誤りの数）に、発話の token を 1 つずつ足して進める。
fn forward_column(
    column: &[u64],
    stream: &[u32],
    utterance: &[u32],
    substitution: u64,
) -> Vec<u64> {
    let mut prev = column.to_vec();
    let mut current = vec![0u64; column.len()];
    for &r in utterance {
        current[0] = prev[0] + 1;
        // column の長さは stream の長さ + 1
        for (i, &h) in stream.iter().enumerate() {
            current[i + 1] = if h == r {
                prev[i]
            } else {
                (prev[i] + substitution)
                    .min(current[i] + 1)
                    .min(prev[i + 1] + 1)
            };
        }
        std::mem::swap(&mut prev, &mut current);
    }
    prev
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::metric::TextScore;

    fn seg(speaker: &str, words: &str) -> Segment {
        Segment {
            session_id: "s".into(),
            speaker: Some(speaker.into()),
            start_time: None,
            end_time: None,
            words: Some(words.into()),
            labels: BTreeMap::new(),
            extra: serde_json::Map::new(),
        }
    }

    fn segs(items: &[(&str, &str)]) -> Vec<Segment> {
        items.iter().map(|&(s, w)| seg(s, w)).collect()
    }

    fn run(algorithm: OrcAlgorithm, reference: &[Segment], hypothesis: &[Segment]) -> TextScore {
        let metric = OrcErrorRate::orcwer(Normalizer::NONE, algorithm);
        let ctx = SessionContext {
            session_id: "s",
            reference,
            hypothesis,
        };
        match metric.score(&ctx).unwrap() {
            SessionScore::Text(t) => t,
            _ => unreachable!("ORC は text の指標"),
        }
    }

    fn assigned(t: &TextScore) -> Vec<Option<&str>> {
        t.segment_assignment
            .as_ref()
            .unwrap()
            .iter()
            .map(Option::as_deref)
            .collect()
    }

    const BOTH: [OrcAlgorithm; 2] = [OrcAlgorithm::Exact, OrcAlgorithm::Greedy];

    /// MeetEval 0.4.3 の orcwer の docstring の例
    #[test]
    fn meeteval_examples() {
        for algorithm in BOTH {
            let reference = segs(&[("A", "a b"), ("A", "c d"), ("A", "e f")]);
            let one = run(algorithm, &reference, &segs(&[("0", "a b c d e f")]));
            assert_eq!(one.counts.errors(), 0);
            assert_eq!(assigned(&one), [Some("0"); 3]);

            let two = run(
                algorithm,
                &reference,
                &segs(&[("0", "a b"), ("1", "c d e f")]),
            );
            assert_eq!(two.counts.errors(), 0);
            assert_eq!(assigned(&two), [Some("0"), Some("1"), Some("1")]);
        }
        let reference = segs(&[("A", "a"), ("A", "c d"), ("A", "e")]);
        let split = run(
            OrcAlgorithm::Exact,
            &reference,
            &segs(&[("A", "a c"), ("B", "d e")]),
        );
        assert_eq!(
            (split.counts.n, split.counts.ins, split.counts.del),
            (4, 1, 1)
        );
        assert_eq!(assigned(&split), [Some("A"), Some("A"), Some("B")]);
        assert_eq!(split.assignment, None);
    }

    #[test]
    fn empty_segments_and_streams() {
        for algorithm in BOTH {
            let reference = segs(&[("A", "a b"), ("A", " ")]);
            let no_hyp = run(algorithm, &reference, &[]);
            assert_eq!((no_hyp.counts.n, no_hyp.counts.del), (2, 2));
            assert_eq!(assigned(&no_hyp), [None, None]);

            let no_ref = run(algorithm, &segs(&[("A", "")]), &segs(&[("x", "a b")]));
            assert_eq!((no_ref.counts.n, no_ref.counts.ins), (0, 2));
            assert_eq!(assigned(&no_ref), [None]);
        }
    }

    /// cpWER の対応で、対応する stream の無い ref の話者の発話は、最も近い stream から直し始める
    #[test]
    fn greedy_moves_unmatched_speaker() {
        let reference = segs(&[("A", "a b c"), ("B", "d e f"), ("C", "g h")]);
        let hypothesis = segs(&[("x", "a b c g h"), ("y", "d e f")]);
        let t = run(OrcAlgorithm::Greedy, &reference, &hypothesis);
        assert_eq!(t.counts.errors(), 0);
        assert_eq!(assigned(&t), [Some("x"), Some("y"), Some("x")]);
    }

    #[test]
    fn exact_refuses_large_tables() {
        let words = vec!["a"; 400].join(" ");
        let hypothesis: Vec<Segment> = ["w", "x", "y", "z"]
            .iter()
            .map(|s| seg(s, &words))
            .collect();
        let metric = OrcErrorRate::orcwer(Normalizer::NONE, OrcAlgorithm::Exact);
        let reference = segs(&[("A", "a")]);
        let ctx = SessionContext {
            session_id: "s",
            reference: &reference,
            hypothesis: &hypothesis,
        };
        let err = metric.score(&ctx).unwrap_err();
        assert!(matches!(err, Error::Config(m) if m.contains("greedy-orcwer")));
    }

    #[test]
    fn names_and_signatures() {
        let cer = OrcErrorRate::orccer(Normalizer::NONE, CerSpace::Ignore, OrcAlgorithm::Greedy);
        assert_eq!(cer.name(), "greedy-orccer");
        assert!(cer.signature().starts_with("greedy-orcCER | tok=char | "));
        let wer = OrcErrorRate::orcwer(Normalizer::NONE, OrcAlgorithm::Exact);
        assert_eq!(wer.name(), "orcwer");
    }
}
