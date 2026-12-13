//! 時間軸の上で、ref と hyp の class（話者や label の値）がどれだけ重なるかを数える。
//!
//! DER の計算の土台。class を話者に限らないので、感情のような時間つきの label の評価にも使える。
//! 時間は frame に区切らず、区間の端を時刻順にたどって厳密に足す。

use std::collections::BTreeMap;

use crate::model::{Span, Time};
use crate::{Error, Result};

/// 採点から外す時間の決め方。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Exclusion<'a> {
    /// ref の区間の始まりと終わりの前後で、採点から外す片側の幅。0 なら外さない
    pub collar_half: Time,
    /// ref の区間が 2 つ以上同時に開いている時間を外すか。class が同じ区間どうしの重なりも外す
    /// （pyannote.metrics の `skip_overlap` と同じ）
    pub skip_overlap: bool,
    /// 採点する区間。`Some` なら、どの区間にも入らない時間を外す。`None` なら時間の範囲を絞らない
    pub uem: Option<&'a [Span]>,
}

/// [`class_overlap`] の結果。時間はどれも「区間 × 時間」で数える。
///
/// 各時点で、ref で開いている区間の数を R、hyp で開いている区間の数を H とする。
/// 同じ class の区間どうしが重なる時間は、区間の数だけ数える（pyannote.metrics と同じ）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClassOverlap {
    /// ref の class の名前。名前の順
    pub reference: Vec<String>,
    /// hyp の class の名前。名前の順
    pub hypothesis: Vec<String>,
    /// `overlap[r][h]`: ref の class `r` の区間と hyp の class `h` の区間の重なりの合計。
    /// 区間の組ごとに足す（pyannote.metrics の co-occurrence と同じ）
    pub overlap: Vec<Vec<Time>>,
    /// `common[r][h]`: 各時点の min(class `r` の ref の区間の数, class `h` の hyp の区間の数) の積分。
    /// `r` と `h` を対応させたときに正しく検出された時間
    pub common: Vec<Vec<Time>>,
    /// R の積分。ref の区間の時間の合計
    pub reference_time: Time,
    /// max(0, R − H) の積分
    pub miss: Time,
    /// max(0, H − R) の積分
    pub false_alarm: Time,
    /// min(R, H) の積分
    pub paired: Time,
    /// `reference_active[r]`: ref の class `r` の区間が 1 つ以上開いている時間。
    /// 同じ class の区間どうしの重なりは 1 回だけ数える
    pub reference_active: Vec<Time>,
    /// `hypothesis_active[h]`: hyp の class `h` の区間が 1 つ以上開いている時間
    pub hypothesis_active: Vec<Time>,
    /// `both_active[r][h]`: ref の class `r` と hyp の class `h` の区間が、どちらも 1 つ以上開いている時間
    pub both_active: Vec<Vec<Time>>,
}

/// 時刻の上の出来事。同じ時刻の出来事をまとめて処理してから、次の時刻までの区間を数える。
#[derive(Debug, Clone, Copy)]
enum Event {
    /// ref の class の区間が始まる（+1）か終わる（−1）
    Reference(usize, i32),
    /// hyp の class の区間が始まるか終わる
    Hypothesis(usize, i32),
    /// collar で外す区間が始まるか終わる
    Collar(i32),
    /// 採点する区間が始まるか終わる
    Uem(i32),
}

/// class ごとに、いま開いている区間の数と、数が 1 以上の class の list と、開いている区間の数の合計を持つ。
#[derive(Debug, Default)]
struct Active {
    count: Vec<i32>,
    list: Vec<usize>,
    total: i32,
}

impl Active {
    fn new(n: usize) -> Self {
        Self {
            count: vec![0; n],
            list: Vec::new(),
            total: 0,
        }
    }

    /// class の、いま開いている区間の数。
    fn count_of(&self, class: usize) -> i32 {
        self.count.get(class).copied().unwrap_or(0)
    }

    fn apply(&mut self, class: usize, delta: i32) {
        let Some(count) = self.count.get_mut(class) else {
            return;
        };
        let before = *count;
        *count += delta;
        self.total += delta;
        if before == 0 && *count > 0 {
            self.list.push(class);
        } else if before > 0 && *count == 0 {
            self.list.retain(|&c| c != class);
        }
    }
}

/// ref と hyp の class の区間から、class どうしが重なる時間と、miss・false alarm の時間を求める。
///
/// `exclusion` で外した時間は、どの量にも数えない。
///
/// # Errors
///
/// 終わりが始まりより前の区間があるときは [`Error::Format`] を返す。
pub fn class_overlap(
    reference: &[(&str, Span)],
    hypothesis: &[(&str, Span)],
    exclusion: Exclusion<'_>,
) -> Result<ClassOverlap> {
    let (ref_names, ref_ids) = classes(reference)?;
    let (hyp_names, hyp_ids) = classes(hypothesis)?;
    let mut result = ClassOverlap {
        overlap: vec![vec![Time::default(); hyp_names.len()]; ref_names.len()],
        common: vec![vec![Time::default(); hyp_names.len()]; ref_names.len()],
        reference_active: vec![Time::default(); ref_names.len()],
        hypothesis_active: vec![Time::default(); hyp_names.len()],
        both_active: vec![vec![Time::default(); hyp_names.len()]; ref_names.len()],
        reference: ref_names,
        hypothesis: hyp_names,
        ..ClassOverlap::default()
    };
    let sides = Sides {
        reference: (reference, &ref_ids, result.reference.len()),
        hypothesis: (hypothesis, &hyp_ids, result.hypothesis.len()),
    };
    sweep(&sides, exclusion, |now, next, step| {
        let r = i64::from(step.reference.total);
        let h = i64::from(step.hypothesis.total);
        if step.excluded || (r == 0 && h == 0) {
            return;
        }
        let dt = next.as_micros().saturating_sub(now.as_micros());
        add(&mut result.reference_time, r, dt);
        add(&mut result.miss, (r - h).max(0), dt);
        add(&mut result.false_alarm, (h - r).max(0), dt);
        add(&mut result.paired, r.min(h), dt);
        for &hc in &step.hypothesis.list {
            if let Some(cell) = result.hypothesis_active.get_mut(hc) {
                add(cell, 1, dt);
            }
        }
        for &rc in &step.reference.list {
            if let Some(cell) = result.reference_active.get_mut(rc) {
                add(cell, 1, dt);
            }
            let nr = i64::from(step.reference.count_of(rc));
            for &hc in &step.hypothesis.list {
                let nh = i64::from(step.hypothesis.count_of(hc));
                if let Some(cell) = result.overlap.get_mut(rc).and_then(|row| row.get_mut(hc)) {
                    add(cell, nr * nh, dt);
                }
                if let Some(cell) = result.common.get_mut(rc).and_then(|row| row.get_mut(hc)) {
                    add(cell, nr.min(nh), dt);
                }
                if let Some(cell) = result
                    .both_active
                    .get_mut(rc)
                    .and_then(|row| row.get_mut(hc))
                {
                    add(cell, 1, dt);
                }
            }
        }
    });
    Ok(result)
}

/// [`error_regions`] の区間の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RegionKind {
    /// ref の区間のほうが多い（R − H > 0）
    Miss,
    /// hyp の区間のほうが多い（H − R > 0）
    FalseAlarm,
    /// 対応した class どうしで重ならない分（min(R, H) − C > 0）
    Confusion,
    /// 区間が開いているが、`exclusion` で採点から外した
    Excluded,
}

/// 誤りの種類ごとの時間の区間。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Region {
    /// 種類
    pub kind: RegionKind,
    /// 時間の区間
    pub span: Span,
    /// その区間で同時に数える区間の数。[`RegionKind::Excluded`] は 1
    pub count: u32,
}

/// ref と hyp の class の区間と、class の対応から、miss・false alarm・confusion が起きた時間の区間を求める。
///
/// 時刻の各点で、ref で開いている区間の数を R、hyp を H、対応した組 (r, h) ごとの
/// min(r の区間の数, h の区間の数) の合計を C とし、miss は R − H、false alarm は H − R、
/// confusion は min(R, H) − C を、正のときだけ区間にする。種類と数が同じで隣り合う区間はつなぐ。
/// 種類の順、始まりの順に並べて返す。`pairs` に無い名前は無視する。
///
/// # Errors
///
/// 終わりが始まりより前の区間があるときは [`Error::Format`] を返す。
pub fn error_regions(
    reference: &[(&str, Span)],
    hypothesis: &[(&str, Span)],
    exclusion: Exclusion<'_>,
    pairs: &[(&str, &str)],
) -> Result<Vec<Region>> {
    let (ref_names, ref_ids) = classes(reference)?;
    let (hyp_names, hyp_ids) = classes(hypothesis)?;
    // ref の class の番号 → 対応した hyp の class の番号
    let mut partner: Vec<Option<usize>> = vec![None; ref_names.len()];
    for &(r, h) in pairs {
        let r = ref_names.binary_search_by(|n| n.as_str().cmp(r));
        let h = hyp_names.binary_search_by(|n| n.as_str().cmp(h));
        if let (Ok(r), Ok(h)) = (r, h) {
            if let Some(slot) = partner.get_mut(r) {
                *slot = Some(h);
            }
        }
    }
    let sides = Sides {
        reference: (reference, &ref_ids, ref_names.len()),
        hypothesis: (hypothesis, &hyp_ids, hyp_names.len()),
    };
    let kinds = [
        RegionKind::Miss,
        RegionKind::FalseAlarm,
        RegionKind::Confusion,
        RegionKind::Excluded,
    ];
    let mut by_kind: [Vec<Region>; 4] = Default::default();
    sweep(&sides, exclusion, |now, next, step| {
        let r = i64::from(step.reference.total);
        let h = i64::from(step.hypothesis.total);
        if r == 0 && h == 0 {
            return;
        }
        let counts = if step.excluded {
            [0, 0, 0, 1]
        } else {
            let correct: i64 = step
                .reference
                .list
                .iter()
                .filter_map(|&rc| {
                    let hc = partner.get(rc).copied().flatten()?;
                    Some(
                        i64::from(step.reference.count_of(rc))
                            .min(i64::from(step.hypothesis.count_of(hc))),
                    )
                })
                .sum();
            [
                (r - h).max(0),
                (h - r).max(0),
                (r.min(h) - correct).max(0),
                0,
            ]
        };
        for ((list, &kind), count) in by_kind.iter_mut().zip(&kinds).zip(counts) {
            let Ok(count) = u32::try_from(count) else {
                continue;
            };
            if count == 0 {
                continue;
            }
            match list.last_mut() {
                Some(last) if last.span.end == now && last.count == count => last.span.end = next,
                _ => list.push(Region {
                    kind,
                    span: Span {
                        start: now,
                        end: next,
                    },
                    count,
                }),
            }
        }
    });
    Ok(by_kind.into_iter().flatten().collect())
}

/// [`sweep`] に渡す ref と hyp の区間。それぞれ（区間, 各区間の class の番号, class の数）。
struct Sides<'a, 'b> {
    reference: (&'a [(&'b str, Span)], &'a [usize], usize),
    hypothesis: (&'a [(&'b str, Span)], &'a [usize], usize),
}

/// [`sweep`] が区間ごとに渡す状態。
struct Step<'a> {
    reference: &'a Active,
    hypothesis: &'a Active,
    /// `exclusion` で採点から外す時間か
    excluded: bool,
}

/// 区間の端を時刻順にたどり、隣り合う端の間（`now` から `next`）ごとに `visit` を呼ぶ。
/// 同じ時刻の出来事はまとめて処理してから呼ぶ。
fn sweep(
    sides: &Sides<'_, '_>,
    exclusion: Exclusion<'_>,
    mut visit: impl FnMut(Time, Time, Step<'_>),
) {
    let (reference, ref_ids, n_ref) = sides.reference;
    let (hypothesis, hyp_ids, n_hyp) = sides.hypothesis;
    let mut events: Vec<(Time, Event)> = Vec::with_capacity(
        2 * (reference.len() + hypothesis.len())
            + if exclusion.collar_half > Time::default() {
                4 * reference.len()
            } else {
                0
            },
    );
    for (&(_, span), &id) in reference.iter().zip(ref_ids) {
        events.push((span.start, Event::Reference(id, 1)));
        events.push((span.end, Event::Reference(id, -1)));
    }
    for (&(_, span), &id) in hypothesis.iter().zip(hyp_ids) {
        events.push((span.start, Event::Hypothesis(id, 1)));
        events.push((span.end, Event::Hypothesis(id, -1)));
    }
    let half = exclusion.collar_half.as_micros();
    if half > 0 {
        for &(_, span) in reference {
            for edge in [span.start, span.end] {
                let at = edge.as_micros();
                events.push((Time::from_micros(at.saturating_sub(half)), Event::Collar(1)));
                events.push((
                    Time::from_micros(at.saturating_add(half)),
                    Event::Collar(-1),
                ));
            }
        }
    }
    for span in exclusion.uem.unwrap_or_default() {
        events.push((span.start, Event::Uem(1)));
        events.push((span.end, Event::Uem(-1)));
    }
    events.sort_by_key(|&(t, _)| t);

    let mut active_ref = Active::new(n_ref);
    let mut active_hyp = Active::new(n_hyp);
    let mut collars = 0_i32;
    // いま開いている採点区間の数
    let mut uem_open = 0_i32;

    let mut i = 0;
    while let Some(&(now, _)) = events.get(i) {
        while let Some(&(t, event)) = events.get(i) {
            if t != now {
                break;
            }
            match event {
                Event::Reference(c, d) => active_ref.apply(c, d),
                Event::Hypothesis(c, d) => active_hyp.apply(c, d),
                Event::Collar(d) => collars += d,
                Event::Uem(d) => uem_open += d,
            }
            i += 1;
        }
        let Some(&(next, _)) = events.get(i) else {
            break;
        };
        let outside_uem = exclusion.uem.is_some() && uem_open <= 0;
        let excluded =
            outside_uem || collars > 0 || (exclusion.skip_overlap && active_ref.total >= 2);
        visit(
            now,
            next,
            Step {
                reference: &active_ref,
                hypothesis: &active_hyp,
                excluded,
            },
        );
    }
}

/// `acc` に `n × dt` を足す。
fn add(acc: &mut Time, n: i64, dt: i64) {
    *acc = Time::from_micros(acc.as_micros().saturating_add(n.saturating_mul(dt)));
}

/// class の名前を名前の順に並べ、各区間の class の番号を返す。区間の向きも確かめる。
fn classes(items: &[(&str, Span)]) -> Result<(Vec<String>, Vec<usize>)> {
    let mut index: BTreeMap<&str, usize> = BTreeMap::new();
    for &(name, span) in items {
        if span.end < span.start {
            return Err(Error::Format(format!(
                "span of `{name}` ends at {}s before it starts at {}s",
                span.end.as_secs_f64(),
                span.start.as_secs_f64()
            )));
        }
        index.insert(name, 0);
    }
    for (i, id) in index.values_mut().enumerate() {
        *id = i;
    }
    let ids = items
        .iter()
        .map(|(name, _)| index.get(name).copied().unwrap_or(0))
        .collect();
    let names = index.keys().map(|&n| n.to_owned()).collect();
    Ok((names, ids))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start: f64, end: f64) -> Span {
        Span {
            start: Time::from_secs_f64(start).unwrap(),
            end: Time::from_secs_f64(end).unwrap(),
        }
    }

    fn secs(t: Time) -> f64 {
        t.as_secs_f64()
    }

    #[test]
    fn counts_overlap_per_class_pair() {
        // 感情の label を class として扱う例
        let reference = [("happy", span(0.0, 4.0)), ("sad", span(4.0, 10.0))];
        let hypothesis = [("happy", span(0.0, 5.0)), ("sad", span(6.0, 12.0))];
        let o = class_overlap(&reference, &hypothesis, Exclusion::default()).unwrap();
        assert_eq!(o.reference, ["happy", "sad"]);
        assert_eq!(o.hypothesis, ["happy", "sad"]);
        assert_eq!(secs(o.overlap[0][0]), 4.0);
        assert_eq!(secs(o.overlap[1][0]), 1.0);
        assert_eq!(secs(o.overlap[1][1]), 4.0);
        assert_eq!(secs(o.reference_time), 10.0);
        assert_eq!(secs(o.miss), 1.0);
        assert_eq!(secs(o.false_alarm), 2.0);
        assert_eq!(secs(o.paired), 9.0);
    }

    #[test]
    fn same_class_overlap_is_counted_per_span() {
        // 2〜4 秒は A の区間が 2 つ開いているので 2 回数える（pyannote.metrics と同じ）
        let reference = [("A", span(0.0, 4.0)), ("A", span(2.0, 6.0))];
        let hypothesis = [("X", span(0.0, 6.0))];
        let o = class_overlap(&reference, &hypothesis, Exclusion::default()).unwrap();
        assert_eq!(secs(o.reference_time), 8.0);
        assert_eq!(secs(o.miss), 2.0);
        assert_eq!(secs(o.overlap[0][0]), 8.0);
        assert_eq!(secs(o.common[0][0]), 6.0);
        // 区間が開いているかだけを見る量は、重なりを 1 回だけ数える
        assert_eq!(secs(o.reference_active[0]), 6.0);
        assert_eq!(secs(o.hypothesis_active[0]), 6.0);
        assert_eq!(secs(o.both_active[0][0]), 6.0);
    }

    #[test]
    fn collar_removes_time_around_reference_edges() {
        let reference = [("A", span(1.0, 3.0))];
        let hypothesis = [("B", span(0.0, 4.0))];
        let exclusion = Exclusion {
            collar_half: Time::from_micros(500_000),
            skip_overlap: false,
            uem: None,
        };
        let o = class_overlap(&reference, &hypothesis, exclusion).unwrap();
        // 0.5〜1.5 秒と 2.5〜3.5 秒を外す
        assert_eq!(secs(o.reference_time), 1.0);
        assert_eq!(secs(o.false_alarm), 1.0);
        assert_eq!(secs(o.overlap[0][0]), 1.0);
    }

    #[test]
    fn skip_overlap_removes_reference_overlap() {
        let reference = [("A", span(0.0, 4.0)), ("B", span(2.0, 6.0))];
        let hypothesis = [("X", span(0.0, 6.0))];
        let exclusion = Exclusion {
            skip_overlap: true,
            ..Exclusion::default()
        };
        let o = class_overlap(&reference, &hypothesis, exclusion).unwrap();
        assert_eq!(secs(o.reference_time), 4.0);
        assert_eq!(secs(o.miss), 0.0);
        assert_eq!(secs(o.paired), 4.0);
    }

    #[test]
    fn skip_overlap_also_removes_same_class_overlap() {
        let reference = [("A", span(0.0, 4.0)), ("A", span(2.0, 6.0))];
        let hypothesis = [("X", span(0.0, 6.0))];
        let exclusion = Exclusion {
            skip_overlap: true,
            ..Exclusion::default()
        };
        let o = class_overlap(&reference, &hypothesis, exclusion).unwrap();
        // 2〜4 秒は同じ A の区間が重なるので外す
        assert_eq!(secs(o.reference_time), 4.0);
        assert_eq!(secs(o.overlap[0][0]), 4.0);
    }

    #[test]
    fn uem_keeps_only_time_inside_intervals() {
        // ref の A（0〜10 秒）と hyp の X（5〜15 秒）は UEM の端で切れる
        let reference = [("A", span(0.0, 10.0))];
        let hypothesis = [("X", span(5.0, 15.0))];
        let uem = [span(2.0, 4.0), span(8.0, 12.0)];
        let exclusion = Exclusion {
            uem: Some(&uem),
            ..Exclusion::default()
        };
        let o = class_overlap(&reference, &hypothesis, exclusion).unwrap();
        // ref は 2〜4 秒と 8〜10 秒、hyp は 8〜12 秒だけが残る
        assert_eq!(secs(o.reference_time), 4.0);
        assert_eq!(secs(o.overlap[0][0]), 2.0);
        assert_eq!(secs(o.miss), 2.0);
        assert_eq!(secs(o.false_alarm), 2.0);
        // 区間の無い UEM は何も採点しない
        let none = Exclusion {
            uem: Some(&[]),
            ..Exclusion::default()
        };
        let o = class_overlap(&reference, &hypothesis, none).unwrap();
        assert_eq!(secs(o.reference_time) + secs(o.false_alarm), 0.0);
    }

    fn regions(list: &[Region]) -> Vec<(RegionKind, f64, f64, u32)> {
        list.iter()
            .map(|r| (r.kind, secs(r.span.start), secs(r.span.end), r.count))
            .collect()
    }

    #[test]
    fn error_regions_follow_the_assignment() {
        // DD 5.6 の例。A→X、B→Y と対応させると、10〜12 秒が confusion、18〜20 秒が miss
        let reference = [("A", span(0.0, 10.0)), ("B", span(10.0, 20.0))];
        let hypothesis = [("X", span(0.0, 12.0)), ("Y", span(12.0, 18.0))];
        let list = error_regions(
            &reference,
            &hypothesis,
            Exclusion::default(),
            &[("A", "X"), ("B", "Y")],
        )
        .unwrap();
        assert_eq!(
            regions(&list),
            [
                (RegionKind::Miss, 18.0, 20.0, 1),
                (RegionKind::Confusion, 10.0, 12.0, 1),
            ]
        );
    }

    #[test]
    fn error_regions_join_neighbors_and_mark_exclusions() {
        // hyp は 2 つの区間が 0〜4 秒、4〜6 秒と続き、ref が無いので false alarm が 1 つにつながる
        let reference = [("A", span(6.0, 8.0))];
        let hypothesis = [
            ("X", span(0.0, 4.0)),
            ("X", span(4.0, 6.0)),
            ("Y", span(1.0, 2.0)),
        ];
        let exclusion = Exclusion {
            collar_half: Time::from_micros(500_000),
            ..Exclusion::default()
        };
        let list = error_regions(&reference, &hypothesis, exclusion, &[("A", "X")]).unwrap();
        assert_eq!(
            regions(&list),
            [
                (RegionKind::Miss, 6.5, 7.5, 1),
                (RegionKind::FalseAlarm, 0.0, 1.0, 1),
                (RegionKind::FalseAlarm, 1.0, 2.0, 2),
                (RegionKind::FalseAlarm, 2.0, 5.5, 1),
                (RegionKind::Excluded, 5.5, 6.5, 1),
                (RegionKind::Excluded, 7.5, 8.0, 1),
            ]
        );
    }

    #[test]
    fn reversed_span_is_format_error() {
        let reference = [("A", span(2.0, 1.0))];
        assert!(matches!(
            class_overlap(&reference, &[], Exclusion::default()),
            Err(Error::Format(_))
        ));
    }
}
