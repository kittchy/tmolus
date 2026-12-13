//! 1 つの file で開ける HTML レポート。
//!
//! 結果を JSON（[`data`]）にして、雛形の HTML（CSS と JS を含む）に埋め込む。描画は browser の JS が行い、
//! 外部への通信はしない。

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use serde_json::{Map, Value};

use super::audio::{self, Clip};
use super::{
    AlignReport, alignment_json, assignment_json, counts_json, der_json, interval_json,
    label_warnings,
};
use crate::align::{AlignedOp, Line, SessionAlignment};
use crate::bootstrap::{Bootstrap, ConfidenceInterval};
use crate::io::validate::{Side, Warning};
use crate::metric::{Der, DerScore, DerTimeline, Metric, SessionContext, SessionScore, TextScore};
use crate::model::{Counts, Segment};
use crate::timeline::RegionKind;
use crate::{Error, Result};

/// HTML の雛形。`DATA_PLACEHOLDER` の所に結果の JSON を入れる。
const TEMPLATE: &str = include_str!("report.html");

/// 雛形の中で、結果の JSON に置き換える文字列。
const DATA_PLACEHOLDER: &str = "\"__TMOLUS_DATA__\"";

/// 埋め込む JSON の形の版。key の意味を変えたら上げる。
pub const SCHEMA_VERSION: u32 = 1;

/// 画面の文言の言語。既定は英語。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Language {
    /// 英語
    #[default]
    En,
    /// 日本語
    Ja,
}

impl Language {
    /// 言語の code（`en`、`ja`）を返す。
    pub const fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ja => "ja",
        }
    }
}

impl std::str::FromStr for Language {
    type Err = Error;

    /// 言語の code（`en`、`ja`）から読む。
    ///
    /// # Errors
    ///
    /// 知らない code なら [`Error::Config`] を返す。
    fn from_str(code: &str) -> Result<Self> {
        match code {
            "en" => Ok(Self::En),
            "ja" => Ok(Self::Ja),
            _ => Err(Error::Config(format!(
                "unknown language `{code}`: expected en or ja"
            ))),
        }
    }
}

/// HTML に埋め込む音声の範囲。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EmbedAudio {
    /// 誤りを含む行の発話の区間だけを、WAV から切り出して埋め込む
    Errors,
}

impl std::str::FromStr for EmbedAudio {
    type Err = Error;

    /// 名前（`errors`）から読む。
    ///
    /// # Errors
    ///
    /// 知らない名前なら [`Error::Config`] を返す。
    fn from_str(name: &str) -> Result<Self> {
        match name {
            "errors" => Ok(Self::Errors),
            _ => Err(Error::Config(format!(
                "unknown embed_audio `{name}`: expected errors"
            ))),
        }
    }
}

/// [`render`] と [`data`] の設定。
#[derive(Debug, Clone, Copy, Default)]
pub struct Options<'a> {
    /// 画面の見出しと browser の tab に出す文字列。`None` なら `tmolus report`
    pub title: Option<&'a str>,
    /// 画面の文言の言語
    pub language: Language,
    /// timeline に重ねる DER の設定。`None`、または話者か時刻の無い segment があるときは timeline を出さない
    pub der: Option<&'a Der>,
    /// 埋め込む音声。`None` なら埋め込まず、`audio_path` を HTML からの相対 path として参照する
    pub embed_audio: Option<EmbedAudio>,
    /// 音声を埋め込むとき、`audio_path` の相対 path の基準にする folder。`None` なら今の作業 folder
    pub audio_dir: Option<&'a Path>,
}

/// alignment の結果から、1 つの file で開ける HTML を作る。
///
/// # Errors
///
/// - DER の計算に失敗したとき（終わりが始まりより前の発話など）は、その [`Error`] を返す
/// - 音声を埋め込むとき、音声の file が読めないか WAV（PCM か float）でなければ [`Error::Format`] を返す
pub fn render(report: &AlignReport, options: Options<'_>) -> Result<String> {
    Ok(embed(data(report, options)?))
}

/// 同じ ref に対する 2 つの hyp（A と B）の alignment から、比べる HTML を作る。
///
/// `options` は [`render`] と同じ。ただし timeline（DER）は出さず、`options.der` は使わない。
/// 差の信頼区間は `bootstrap` の設定で求める。
///
/// # Errors
///
/// [`comparison_data`] と同じ。
pub fn render_comparison(
    a: &AlignReport,
    b: &AlignReport,
    bootstrap: &Bootstrap,
    options: Options<'_>,
) -> Result<String> {
    Ok(embed(comparison_data(a, b, bootstrap, options)?))
}

/// JSON を雛形に埋め込む。
fn embed(data: Map<String, Value>) -> String {
    let data = Value::Object(data).to_string();
    // JSON の文字列の中の `<` を escape し、`</script>` で script 要素が閉じないようにする
    let data = data.replace('<', "\\u003c");
    match TEMPLATE.split_once(DATA_PLACEHOLDER) {
        Some((head, tail)) => format!("{head}{data}{tail}"),
        None => unreachable!("report.html is embedded at build time and contains the placeholder"),
    }
}

/// HTML に埋め込む JSON。
///
/// - `schema`: 形の版（[`SCHEMA_VERSION`]）。`generator`: 作った tmolus の版
/// - `language`: 画面の文言の言語の code（[`Language::code`]）
/// - `title`、`metric`、`signature`
/// - `separator`: token をつなぐ文字列。単語の指標は空白、文字の指標は空
/// - `total`: 全 session の件数（[`counts_json`] の形）
/// - `sessions`: session ごとの `session_id`、`counts`、`alignment`（DD 8 章の形）、`lines`、`segments`、`der`、
///   `audio`（埋め込んだ音声の区間。`path`・`start`・`end`・base64 の WAV の `data`。埋め込まないときは空）
/// - `confusions`: 置換の組（続く置換はまとめる）と回数。多い順
/// - `der`: DER の `signature` と全 session の `total`（[`der_json`] の形）。timeline を出さないときは `null`
/// - `warnings`: 警告の文言
///
/// # Errors
///
/// [`render`] と同じ。
pub fn data(report: &AlignReport, options: Options<'_>) -> Result<Map<String, Value>> {
    let Options {
        title,
        language,
        der,
        embed_audio,
        audio_dir,
    } = options;
    let separator = report.token_separator();
    let mut total = Counts::default();
    for a in &report.sessions {
        total += a.counts;
    }
    let der = timeline_der(report, der);
    let timelines: Vec<Option<DerTimeline>> = report
        .sessions
        .iter()
        .map(|a| {
            der.map(|d| {
                d.timeline(&SessionContext {
                    session_id: &a.session_id,
                    reference: &a.reference,
                    hypothesis: &a.hypothesis,
                })
            })
            .transpose()
        })
        .collect::<Result<_>>()?;
    let sessions: Vec<Value> = report
        .sessions
        .iter()
        .zip(&timelines)
        .map(|(a, t)| {
            let mut session = session_json(report, a, t.as_ref());
            let clips = match embed_audio {
                Some(EmbedAudio::Errors) => {
                    let regions: Vec<(f64, f64)> = t
                        .iter()
                        .flat_map(|t| &t.regions)
                        .filter(|r| r.kind != RegionKind::Excluded)
                        .map(|r| (r.span.start.as_secs_f64(), r.span.end.as_secs_f64()))
                        .collect();
                    error_clips(a, None, &regions, audio_dir)?
                }
                None => Vec::new(),
            };
            session.insert("audio".into(), clips_json(&clips).into());
            Ok(Value::Object(session))
        })
        .collect::<Result<_>>()?;
    let confusions: Vec<Value> = confusions(&report.sessions, separator)
        .into_iter()
        .map(confusion_json)
        .collect();
    let warnings = warnings(report, der);
    let der_summary = match der {
        Some(d) => {
            let mut total = DerScore::default();
            for t in timelines.iter().flatten() {
                total += t.score;
            }
            let mut map = Map::new();
            map.insert("signature".into(), d.signature().into());
            map.insert("total".into(), der_json(&total).into());
            Value::Object(map)
        }
        None => Value::Null,
    };
    let warnings: Vec<Value> = warnings.iter().map(|w| w.to_string().into()).collect();

    let mut map = Map::new();
    map.insert("schema".into(), SCHEMA_VERSION.into());
    map.insert(
        "generator".into(),
        format!("tmolus {}", env!("CARGO_PKG_VERSION")).into(),
    );
    map.insert("language".into(), language.code().into());
    map.insert("title".into(), title.unwrap_or("tmolus report").into());
    map.insert("metric".into(), report.metric.clone().into());
    map.insert("signature".into(), report.signature.clone().into());
    map.insert("separator".into(), separator.into());
    map.insert("total".into(), counts_json(&total).into());
    map.insert("sessions".into(), sessions.into());
    map.insert("confusions".into(), confusions.into());
    map.insert("der".into(), der_summary);
    map.insert("warnings".into(), warnings.into());
    Ok(map)
}
/// timeline に使う DER。話者と時刻がすべての segment にあるときだけ `der` を返す。
fn timeline_der<'a>(report: &AlignReport, der: Option<&'a Der>) -> Option<&'a Der> {
    der.filter(|_| {
        report.sessions.iter().all(|a| {
            a.reference.iter().chain(&a.hypothesis).all(|seg| {
                seg.speaker.is_some() && seg.start_time.is_some() && seg.end_time.is_some()
            })
        })
    })
}

/// HTML に出す警告。alignment の警告に、timeline の DER の警告（UEM に無い session など）を足す。
/// CLI が標準 error に出す警告と HTML の警告をそろえるために公開する。
pub fn warnings(report: &AlignReport, der: Option<&Der>) -> Vec<Warning> {
    let mut warnings = report.warnings.clone();
    if let Some(d) = timeline_der(report, der) {
        let ids: Vec<&str> = report
            .sessions
            .iter()
            .map(|a| a.session_id.as_str())
            .collect();
        for w in d.session_warnings(&ids) {
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
    }
    warnings
}

/// 1 session の DER の JSON。`score`（[`der_json`] の形）、話者の対応（[`assignment_json`] の形）、
/// `regions`（`kind`・`start`・`end`・`count`。kind は `miss`、`false_alarm`、`confusion`、`excluded`）。
fn der_timeline_json(t: &DerTimeline) -> Map<String, Value> {
    let regions: Vec<Value> = t
        .regions
        .iter()
        .map(|r| {
            let kind = match r.kind {
                RegionKind::Miss => "miss",
                RegionKind::FalseAlarm => "false_alarm",
                RegionKind::Confusion => "confusion",
                RegionKind::Excluded => "excluded",
            };
            let mut map = Map::new();
            map.insert("kind".into(), kind.into());
            map.insert("start".into(), r.span.start.as_secs_f64().into());
            map.insert("end".into(), r.span.end.as_secs_f64().into());
            map.insert("count".into(), r.count.into());
            Value::Object(map)
        })
        .collect();
    let mut map = Map::new();
    map.insert("score".into(), der_json(&t.score).into());
    map.extend(assignment_json(&t.assignment));
    map.insert("regions".into(), regions.into());
    map
}

/// 2 つの hyp を比べる HTML に埋め込む JSON。
///
/// A の結果を [`data`] の形で持ち、次の key を足す。`warnings` は両方の警告で、片方だけの警告には
/// `hyp A: ` か `hyp B: ` を付ける。
/// - `comparison`: B の signature `signature_b`、B の全体の件数 `total_b`、B の置換の組 `confusions_b`、誤り率の差（B − A）
///   `difference`、差の信頼区間 `interval`（対応のある bootstrap、[`interval_json`] の形）
/// - `sessions` の各要素の `b`: B の `counts`、`alignment`、`lines`、hyp の `segments`
/// - `sessions` の各要素の `rows`: A と B の行の組（[`pair_rows`]）
///
/// # Errors
///
/// - A と B で指標か session の並びが違うときは [`Error::Config`] を返す
/// - 音声を埋め込むときは [`render`] と同じ
///
/// 音声を埋め込むときは、A と B のどちらかで誤りを含む行の区間を埋め込む。
pub fn comparison_data(
    a: &AlignReport,
    b: &AlignReport,
    bootstrap: &Bootstrap,
    options: Options<'_>,
) -> Result<Map<String, Value>> {
    if a.metric != b.metric {
        return Err(Error::Config(format!(
            "cannot compare different metrics: {} and {}",
            a.metric, b.metric
        )));
    }
    let same_sessions = a.sessions.len() == b.sessions.len()
        && a.sessions
            .iter()
            .zip(&b.sessions)
            .all(|(x, y)| x.session_id == y.session_id);
    if !same_sessions {
        return Err(Error::Config(
            "cannot compare alignments of different sessions".into(),
        ));
    }
    let mut map = data(
        a,
        Options {
            der: None,
            embed_audio: None,
            ..options
        },
    )?;
    let separator = a.token_separator();

    let scores = |r: &AlignReport| -> Vec<SessionScore> {
        r.sessions
            .iter()
            .map(|s| {
                SessionScore::Text(TextScore {
                    counts: s.counts,
                    ..TextScore::default()
                })
            })
            .collect()
    };
    let interval = ConfidenceInterval {
        bootstrap: *bootstrap,
        interval: bootstrap.difference(&scores(a), &scores(b))?,
    };
    let mut total_a = Counts::default();
    let mut total_b = Counts::default();
    for (x, y) in a.sessions.iter().zip(&b.sessions) {
        total_a += x.counts;
        total_b += y.counts;
    }
    let difference = match (total_a.rate(), total_b.rate()) {
        (Some(ra), Some(rb)) => Some(rb - ra),
        _ => None,
    };
    let mut comparison = Map::new();
    comparison.insert("signature_b".into(), b.signature.clone().into());
    comparison.insert("total_b".into(), counts_json(&total_b).into());
    comparison.insert(
        "confusions_b".into(),
        confusions(&b.sessions, separator)
            .into_iter()
            .map(confusion_json)
            .collect::<Vec<Value>>()
            .into(),
    );
    comparison.insert("difference".into(), difference.into());
    comparison.insert("interval".into(), interval_json(&interval).into());
    map.insert("comparison".into(), comparison.into());

    if let Some(Value::Array(sessions)) = map.get_mut("sessions") {
        for (value, (x, y)) in sessions.iter_mut().zip(a.sessions.iter().zip(&b.sessions)) {
            let Value::Object(session) = value else {
                continue;
            };
            let mut side_b = session_json(b, y, None);
            side_b.remove("session_id");
            side_b.remove("der");
            if let Some(Value::Object(segments)) = side_b.remove("segments") {
                side_b.insert(
                    "segments".into(),
                    segments.get("hyp").cloned().unwrap_or_default(),
                );
            }
            session.insert("b".into(), side_b.into());
            if let Some(EmbedAudio::Errors) = options.embed_audio {
                let clips = error_clips(x, Some(y), &[], options.audio_dir)?;
                session.insert("audio".into(), clips_json(&clips).into());
            }
            session.insert(
                "rows".into(),
                pair_rows(x, y)
                    .iter()
                    .map(Row::to_json)
                    .collect::<Vec<Value>>()
                    .into(),
            );
        }
    }

    let warnings: Vec<Value> = comparison_warnings(a, b)
        .into_iter()
        .map(|(hyp, w)| match hyp {
            Some(h) => format!("hyp {}: {w}", h.to_uppercase()).into(),
            None => w.to_string().into(),
        })
        .collect();
    map.insert("warnings".into(), warnings.into());
    Ok(map)
}

/// 2 つの hyp を比べるときの警告を、どちらの hyp のものか（`"a"` か `"b"`、両方なら `None`）と組にして返す。
///
/// 並びは [`label_warnings`] と同じ。session が 2 つ未満なら、差の信頼区間を求めないので
/// [`Warning::TooFewSessions`] を `None` で最後に足す。
pub fn comparison_warnings<'w>(
    a: &'w AlignReport,
    b: &'w AlignReport,
) -> Vec<(Option<&'static str>, Cow<'w, Warning>)> {
    let mut out: Vec<(Option<&'static str>, Cow<'w, Warning>)> =
        label_warnings(&a.warnings, &b.warnings)
            .into_iter()
            .map(|(hyp, w)| (hyp, Cow::Borrowed(w)))
            .collect();
    if a.sessions.len() < 2 {
        out.push((
            None,
            Cow::Owned(Warning::TooFewSessions {
                sessions: a.sessions.len(),
            }),
        ));
    }
    out
}

/// 比べる表示の 1 行。A と B の行の番号（`lines` の添字）と、片方だけの誤りの操作の番号
/// （`alignment.ops` の添字）を持つ。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    /// A の行の番号。B にしか無い行では `None`
    pub a: Option<usize>,
    /// B の行の番号。A にしか無い行では `None`
    pub b: Option<usize>,
    /// A では誤り、B では正しい箇所の、A の操作の番号
    pub a_only: Vec<usize>,
    /// B では誤り、A では正しい箇所の、B の操作の番号
    pub b_only: Vec<usize>,
}

impl Row {
    fn to_json(&self) -> Value {
        let mut map = Map::new();
        map.insert("a".into(), self.a.into());
        map.insert("b".into(), self.b.into());
        map.insert("a_only".into(), self.a_only.clone().into());
        map.insert("b_only".into(), self.b_only.clone().into());
        Value::Object(map)
    }
}

/// ref の行で、誤りの箇所を表す key。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Spot {
    /// ref の token（segment の中の番号）の置換か削除
    Token(u32),
    /// ref の token の間への挿入。前にある ref の token の数と、その間で何個目の挿入か
    Gap(u32, u32),
}

/// ref の行の誤りの操作を、箇所の key と操作の番号（行の先頭からの添字）の組にする。
fn spots(line: &Line) -> Vec<(Spot, usize)> {
    let mut out = Vec::new();
    let mut before = 0u32;
    let mut inserted = 0u32;
    for (i, op) in line.ops.iter().enumerate() {
        match op.reference() {
            Some(r) => {
                if op.is_error() {
                    out.push((Spot::Token(r.at.token), i));
                }
                before += 1;
                inserted = 0;
            }
            None => {
                out.push((Spot::Gap(before, inserted), i));
                inserted += 1;
            }
        }
    }
    out
}

/// A と B の行を組にする。
///
/// ref の行は、同じ ref の segment で先頭の ref の token も同じ行どうしを組にする（tcp 系では 1 つの
/// segment が時刻の順で複数の行に割れることがあるが、ref の並びは A と B で同じなので割れ方もそろう）。
/// 組にした行では、ref の同じ token（token の間への挿入は同じ間の何個目か）
/// を比べて片方だけの誤りを求める。どちらの ref の segment にも入らない挿入の行（hyp の行）は
/// 相手と組にせず、その誤りをすべて片方だけの誤りとする。
/// 並びは A の行の順を基に、B にしか無い行を B の中で直前にある行の後ろに入れる。
pub fn pair_rows(a: &SessionAlignment, b: &SessionAlignment) -> Vec<Row> {
    let offsets = |s: &SessionAlignment| -> Vec<usize> {
        let mut acc = 0;
        s.lines
            .iter()
            .map(|l| {
                let start = acc;
                acc += l.ops.len();
                start
            })
            .collect()
    };
    let (offset_a, offset_b) = (offsets(a), offsets(b));
    // ref の行の key。segment の番号と、行の先頭の ref の token の番号
    let ref_line = |l: &Line| {
        (l.side == Side::Reference)
            .then(|| l.ops.iter().find_map(AlignedOp::reference))
            .flatten()
            .map(|r| (l.segment, r.at.token))
    };
    let b_by_key: HashMap<(u32, u32), usize> = b
        .lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| ref_line(l).map(|key| (key, i)))
        .collect();

    let mut rows: Vec<Row> = Vec::new();
    let mut used_b = vec![false; b.lines.len()];
    let mut next_b = 0;
    // B の行を `until` の手前まで、まだ使っていなければ B だけの行として出す
    let mut flush_b = |rows: &mut Vec<Row>, used_b: &mut [bool], until: usize| {
        while next_b < until {
            if !used_b[next_b] {
                used_b[next_b] = true;
                rows.push(Row {
                    b: Some(next_b),
                    b_only: errors(&b.lines[next_b], offset_b[next_b]),
                    ..Row::default()
                });
            }
            next_b += 1;
        }
    };
    for (i, line) in a.lines.iter().enumerate() {
        let partner = ref_line(line)
            .and_then(|key| b_by_key.get(&key).copied())
            .filter(|&j| !used_b[j]);
        let Some(j) = partner else {
            rows.push(Row {
                a: Some(i),
                a_only: errors(line, offset_a[i]),
                ..Row::default()
            });
            continue;
        };
        flush_b(&mut rows, &mut used_b, j);
        used_b[j] = true;
        let (spots_a, spots_b) = (spots(line), spots(&b.lines[j]));
        let keys_a: HashSet<Spot> = spots_a.iter().map(|(k, _)| *k).collect();
        let keys_b: HashSet<Spot> = spots_b.iter().map(|(k, _)| *k).collect();
        rows.push(Row {
            a: Some(i),
            b: Some(j),
            a_only: spots_a
                .iter()
                .filter(|(k, _)| !keys_b.contains(k))
                .map(|(_, op)| offset_a[i] + op)
                .collect(),
            b_only: spots_b
                .iter()
                .filter(|(k, _)| !keys_a.contains(k))
                .map(|(_, op)| offset_b[j] + op)
                .collect(),
        });
    }
    flush_b(&mut rows, &mut used_b, b.lines.len());
    rows
}

/// 行の誤りの操作の番号（`alignment.ops` の添字）。`offset` は行の先頭の操作の番号。
fn errors(line: &Line, offset: usize) -> Vec<usize> {
    line.ops
        .iter()
        .enumerate()
        .filter(|(_, op)| op.is_error())
        .map(|(i, _)| offset + i)
        .collect()
}

fn confusion_json((reference, hypothesis, count): (String, String, u64)) -> Value {
    let mut map = Map::new();
    map.insert("ref".into(), reference.into());
    map.insert("hyp".into(), hypothesis.into());
    map.insert("count".into(), count.into());
    Value::Object(map)
}

/// 誤りを含む行の発話の区間と、`regions`（timeline の DER の誤りの区間）を、音声から切り出す。
/// `b` を渡すと B の誤りの行も含める。
///
/// 行の音声は、持ち主の segment の `audio_path`、無ければ session の中で最初に見つかる `audio_path`
/// （HTML の JS と同じ探し方）。`regions` は session の中で最初に見つかる `audio_path` を使う。
/// 時刻の無い行と、使える `audio_path` が無い行は切り出さない。
/// 同じ音声の重なるか接する区間は 1 つにまとめる。
fn error_clips(
    a: &SessionAlignment,
    b: Option<&SessionAlignment>,
    regions: &[(f64, f64)],
    dir: Option<&Path>,
) -> Result<Vec<Clip>> {
    fn path_of(seg: &Segment) -> Option<&str> {
        seg.extra
            .get("audio_path")
            .and_then(Value::as_str)
            .filter(|p| audio::usable_path(p))
    }
    let fallback = a.reference.iter().chain(&a.hypothesis).find_map(path_of);
    let mut spans: BTreeMap<&str, Vec<(f64, f64)>> = BTreeMap::new();
    for x in std::iter::once(a).chain(b) {
        for line in x.lines.iter().filter(|l| l.has_error()) {
            let segments = match line.side {
                Side::Reference => &x.reference,
                Side::Hypothesis => &x.hypothesis,
            };
            let Some(owner) = segments.get(line.segment as usize) else {
                continue;
            };
            let (Some(start), Some(end)) = (owner.start_time, owner.end_time) else {
                continue;
            };
            let Some(path) = path_of(owner).or(fallback) else {
                continue;
            };
            spans
                .entry(path)
                .or_default()
                .push((start.as_secs_f64(), end.as_secs_f64()));
        }
    }
    if let Some(path) = fallback {
        spans.entry(path).or_default().extend_from_slice(regions);
    }
    let dir = dir.unwrap_or_else(|| Path::new(""));
    let mut out = Vec::new();
    for (path, spans) in spans {
        out.extend(audio::clips(dir, path, spans)?);
    }
    Ok(out)
}

fn clips_json(clips: &[Clip]) -> Vec<Value> {
    clips
        .iter()
        .map(|c| {
            let mut map = Map::new();
            map.insert("path".into(), c.path.clone().into());
            map.insert("start".into(), c.start.into());
            map.insert("end".into(), c.end.into());
            map.insert("data".into(), audio::base64(&c.wav).into());
            Value::Object(map)
        })
        .collect()
}

/// 1 session の JSON。`lines` の `start`・`end` は `alignment.ops` の添字の範囲（end は含まない）。
/// `der` は timeline の DER（出さないときは `None`）。
fn session_json(
    report: &AlignReport,
    a: &SessionAlignment,
    der: Option<&DerTimeline>,
) -> Map<String, Value> {
    let mut start = 0;
    let lines: Vec<Value> = a
        .lines
        .iter()
        .map(|line| {
            let end = start + line.ops.len();
            let mut map = Map::new();
            map.insert("side".into(), side_name(line.side).into());
            map.insert("segment".into(), line.segment.into());
            map.insert("start".into(), start.into());
            map.insert("end".into(), end.into());
            start = end;
            Value::Object(map)
        })
        .collect();
    let mut segments = Map::new();
    segments.insert("ref".into(), segments_json(&a.reference).into());
    segments.insert("hyp".into(), segments_json(&a.hypothesis).into());

    let mut map = Map::new();
    map.insert("session_id".into(), a.session_id.clone().into());
    map.insert("counts".into(), counts_json(&a.counts).into());
    map.insert(
        "alignment".into(),
        alignment_json(&report.metric, &report.signature, a, false).into(),
    );
    map.insert("lines".into(), lines.into());
    map.insert("segments".into(), segments.into());
    map.insert(
        "der".into(),
        der.map_or(Value::Null, |t| der_timeline_json(t).into()),
    );
    map
}

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Reference => "ref",
        Side::Hypothesis => "hyp",
    }
}

/// segment の表示に使う key。`extra` は入力の未知の key（`audio_path` など）をそのまま持つ。
fn segments_json(segments: &[Segment]) -> Vec<Value> {
    segments
        .iter()
        .map(|seg| {
            let mut map = Map::new();
            map.insert("speaker".into(), seg.speaker.clone().into());
            map.insert(
                "start_time".into(),
                seg.start_time.map(|t| t.as_secs_f64()).into(),
            );
            map.insert(
                "end_time".into(),
                seg.end_time.map(|t| t.as_secs_f64()).into(),
            );
            map.insert(
                "words".into(),
                seg.words.as_ref().map(|w| w.text().into_owned()).into(),
            );
            map.insert("extra".into(), seg.extra.clone().into());
            Value::Object(map)
        })
        .collect()
}

/// 置換の組を数え、回数の多い順（同数なら ref、hyp の文字列の順）に返す。
///
/// 同じ行で続く置換は 1 つの組にまとめる（例: 文字の指標の `共→強`、`有→要` は `共有→強要`）。
fn confusions(sessions: &[SessionAlignment], separator: &str) -> Vec<(String, String, u64)> {
    let mut counts: std::collections::HashMap<(String, String), u64> =
        std::collections::HashMap::new();
    for a in sessions {
        for line in &a.lines {
            let mut run: Vec<(&str, &str)> = Vec::new();
            // 末尾で run を閉じるため、行の後ろに番兵の None を足す
            for op in line.ops.iter().map(Some).chain([None]) {
                if let Some(AlignedOp::Sub { r, h }) = op {
                    run.push((&r.text, &h.text));
                    continue;
                }
                if !run.is_empty() {
                    let reference: Vec<&str> = run.iter().map(|(r, _)| *r).collect();
                    let hypothesis: Vec<&str> = run.iter().map(|(_, h)| *h).collect();
                    *counts
                        .entry((reference.join(separator), hypothesis.join(separator)))
                        .or_default() += 1;
                    run.clear();
                }
            }
        }
    }
    let mut list: Vec<(String, String, u64)> =
        counts.into_iter().map(|((r, h), n)| (r, h, n)).collect();
    list.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| (&a.0, &a.1).cmp(&(&b.0, &b.1))));
    list
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::metric::{CpErrorRate, ErrorRate, TcpErrorRate};
    use crate::model::{Span, Time, TimedWord, Words};
    use crate::report::align;
    use crate::text::{CerSpace, Normalizer};

    fn seg(session: &str, speaker: &str, start: f64, words: &str) -> Segment {
        Segment {
            session_id: session.into(),
            speaker: Some(speaker.into()),
            start_time: Time::from_secs_f64(start),
            end_time: Time::from_secs_f64(start + 1.0),
            words: Some(words.into()),
            labels: BTreeMap::new(),
            extra: Map::new(),
        }
    }

    fn cpcer_report(reference: &[Segment], hypothesis: &[Segment]) -> AlignReport {
        let metric = CpErrorRate::cpcer(Normalizer::NONE, CerSpace::Ignore);
        align(reference, hypothesis, &metric, None).unwrap()
    }

    #[test]
    fn data_has_sessions_lines_and_totals() {
        let reference = [
            seg("m1", "A", 0.0, "資料を共有します"),
            seg("m2", "A", 0.0, "はい"),
        ];
        let hypothesis = [
            seg("m1", "x", 0.0, "資料を強要します"),
            seg("m2", "x", 0.0, "はい"),
        ];
        let options = Options {
            title: Some("t"),
            language: Language::Ja,
            ..Options::default()
        };
        let data = data(&cpcer_report(&reference, &hypothesis), options).unwrap();
        assert_eq!(data["schema"], 1);
        assert_eq!(data["language"], "ja");
        assert_eq!(data["title"], "t");
        assert_eq!(data["metric"], "cpcer");
        assert_eq!(data["separator"], "");
        assert_eq!(data["total"]["substitutions"], 2);
        assert_eq!(data["total"]["n"], 10);
        let sessions = data["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), 2);
        let m1 = &sessions[0];
        assert_eq!(m1["session_id"], "m1");
        assert_eq!(m1["alignment"]["assignment"]["A"], "x");
        assert_eq!(m1["lines"][0]["side"], "ref");
        assert_eq!(m1["lines"][0]["start"], 0);
        assert_eq!(m1["lines"][0]["end"], 8);
        assert_eq!(m1["segments"]["ref"][0]["speaker"], "A");
        assert_eq!(m1["segments"]["hyp"][0]["words"], "資料を強要します");
        assert!(data["der"].is_null());
        assert!(m1["der"].is_null());
    }

    #[test]
    fn der_timeline_is_added_when_times_and_speakers_exist() {
        // ref は A が 0〜1 秒、B が 2〜3 秒。hyp は x が両方を話したことにする
        let reference = [seg("m1", "A", 0.0, "はい"), seg("m1", "B", 2.0, "いいえ")];
        let hypothesis = [seg("m1", "x", 0.0, "はい"), seg("m1", "x", 2.0, "いいえ")];
        let der = Der::default();
        let options = Options {
            der: Some(&der),
            ..Options::default()
        };
        let data = data(&cpcer_report(&reference, &hypothesis), options).unwrap();
        assert!(
            data["der"]["signature"]
                .as_str()
                .unwrap()
                .starts_with("DER")
        );
        assert_eq!(data["der"]["total"]["confusion"], 1.0);
        let m1 = &data["sessions"][0]["der"];
        assert_eq!(m1["assignment"]["A"], "x");
        assert_eq!(m1["unmatched_ref"][0], "B");
        assert_eq!(m1["regions"][0]["kind"], "confusion");
        assert_eq!(m1["regions"][0]["start"], 2.0);
        assert_eq!(m1["regions"][0]["end"], 3.0);
    }

    /// test ごとに別の folder に、10 Hz・10 秒の WAV を `a.wav` として書く
    fn audio_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("tmolus-audio-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.wav"), crate::report::audio::wav_bytes(10, 100)).unwrap();
        dir
    }

    fn with_audio(mut s: Segment) -> Segment {
        s.extra.insert("audio_path".into(), "a.wav".into());
        s
    }

    #[test]
    fn embed_audio_clips_only_lines_with_errors() {
        let dir = audio_dir("errors");
        let reference = [
            with_audio(seg("m1", "A", 0.0, "はい")),
            seg("m1", "A", 2.0, "共有"),
            seg("m1", "A", 2.5, "今日"),
            seg("m1", "A", 6.0, "明日"),
        ];
        let hypothesis = [
            seg("m1", "x", 0.0, "はい"),
            seg("m1", "x", 2.0, "強要"),
            seg("m1", "x", 2.5, "今日"),
            seg("m1", "x", 6.0, "あした"),
        ];
        let options = Options {
            embed_audio: Some(EmbedAudio::Errors),
            audio_dir: Some(&dir),
            ..Options::default()
        };
        let data = data(&cpcer_report(&reference, &hypothesis), options).unwrap();
        let clips = data["sessions"][0]["audio"].as_array().unwrap();
        // 2〜3 秒の誤りの行と、正しい 2.5〜3.5 秒の行は別。誤りの行だけを切り出す
        let spans: Vec<(f64, f64)> = clips
            .iter()
            .map(|c| (c["start"].as_f64().unwrap(), c["end"].as_f64().unwrap()))
            .collect();
        assert_eq!(spans, vec![(2.0, 3.0), (6.0, 7.0)]);
        assert_eq!(clips[0]["path"], "a.wav");
        assert!(clips[0]["data"].as_str().unwrap().starts_with("UklGR"));

        let data = super::data(&cpcer_report(&reference, &hypothesis), Options::default()).unwrap();
        assert!(data["sessions"][0]["audio"].as_array().unwrap().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn embed_audio_clips_der_errors_too() {
        let dir = audio_dir("der");
        // 書き起こしは正しいが、2〜3 秒の B を x の発話にしている
        let reference = [
            with_audio(seg("m1", "A", 0.0, "はい")),
            seg("m1", "B", 2.0, "いいえ"),
        ];
        let hypothesis = [seg("m1", "x", 0.0, "はい"), seg("m1", "x", 2.0, "いいえ")];
        let der = Der::default();
        let options = Options {
            der: Some(&der),
            embed_audio: Some(EmbedAudio::Errors),
            audio_dir: Some(&dir),
            ..Options::default()
        };
        let report = align(
            &reference,
            &hypothesis,
            &ErrorRate::cer(Normalizer::NONE, CerSpace::Ignore),
            None,
        )
        .unwrap();
        let data = data(&report, options).unwrap();
        let clips = data["sessions"][0]["audio"].as_array().unwrap();
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0]["start"], 2.0);
        assert_eq!(clips[0]["end"], 3.0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn embed_audio_reports_missing_file() {
        let dir = audio_dir("missing");
        let mut reference = seg("m1", "A", 0.0, "はい");
        reference
            .extra
            .insert("audio_path".into(), "nothing.wav".into());
        let hypothesis = [seg("m1", "x", 0.0, "いいえ")];
        let options = Options {
            embed_audio: Some(EmbedAudio::Errors),
            audio_dir: Some(&dir),
            ..Options::default()
        };
        let err = data(&cpcer_report(&[reference], &hypothesis), options).unwrap_err();
        assert!(matches!(err, Error::Format(m) if m.contains("nothing.wav")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn comparison_embeds_errors_of_both_hyps() {
        let dir = audio_dir("comparison");
        let reference = [
            with_audio(seg("m1", "A", 0.0, "はい")),
            seg("m1", "A", 4.0, "共有"),
        ];
        let hyp_a = [seg("m1", "x", 0.0, "はい"), seg("m1", "x", 4.0, "強要")];
        let hyp_b = [seg("m1", "y", 0.0, "はえ"), seg("m1", "y", 4.0, "共有")];
        let a = cpcer_report(&reference, &hyp_a);
        let b = cpcer_report(&reference, &hyp_b);
        let options = Options {
            embed_audio: Some(EmbedAudio::Errors),
            audio_dir: Some(&dir),
            ..Options::default()
        };
        let data = comparison_data(&a, &b, &bootstrap(), options).unwrap();
        let starts: Vec<f64> = data["sessions"][0]["audio"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["start"].as_f64().unwrap())
            .collect();
        assert_eq!(starts, vec![0.0, 4.0]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn der_timeline_is_skipped_without_times() {
        let mut reference = seg("m1", "A", 0.0, "はい");
        reference.start_time = None;
        let hypothesis = [seg("m1", "x", 0.0, "はい")];
        let metric = ErrorRate::cer(Normalizer::NONE, CerSpace::Ignore);
        let report = align(&[reference], &hypothesis, &metric, None).unwrap();
        let der = Der::default();
        let options = Options {
            der: Some(&der),
            ..Options::default()
        };
        let data = data(&report, options).unwrap();
        assert!(data["der"].is_null());
        assert!(data["sessions"][0]["der"].is_null());
    }

    #[test]
    fn consecutive_substitutions_become_one_confusion() {
        let reference = [
            seg("m1", "A", 0.0, "共有します"),
            seg("m1", "A", 2.0, "共有"),
            seg("m1", "A", 4.0, "今日"),
        ];
        let hypothesis = [
            seg("m1", "A", 0.0, "強要します"),
            seg("m1", "A", 2.0, "強要"),
            seg("m1", "A", 4.0, "明日"),
        ];
        let data = data(&cpcer_report(&reference, &hypothesis), Options::default()).unwrap();
        let confusions = data["confusions"].as_array().unwrap();
        assert_eq!(confusions.len(), 2);
        assert_eq!(confusions[0]["ref"], "共有");
        assert_eq!(confusions[0]["hyp"], "強要");
        assert_eq!(confusions[0]["count"], 2);
        assert_eq!(confusions[1]["ref"], "今");
        assert_eq!(confusions[1]["hyp"], "明");
    }

    #[test]
    fn word_metrics_join_tokens_with_space() {
        let reference = [seg("m1", "A", 0.0, "send the file now")];
        let hypothesis = [seg("m1", "A", 0.0, "sent a file now")];
        let metric = ErrorRate::wer(Normalizer::NONE);
        let report = align(&reference, &hypothesis, &metric, None).unwrap();
        let data = data(&report, Options::default()).unwrap();
        assert_eq!(data["language"], "en");
        assert_eq!(data["separator"], " ");
        assert_eq!(data["confusions"][0]["ref"], "send the");
        assert_eq!(data["confusions"][0]["hyp"], "sent a");
    }

    #[test]
    fn render_embeds_data_without_closing_the_script() {
        let reference = [seg("m1", "A", 0.0, "</script><b>")];
        let hypothesis = [seg("m1", "A", 0.0, "</script>")];
        let html = render(&cpcer_report(&reference, &hypothesis), Options::default()).unwrap();
        assert!(!html.contains(DATA_PLACEHOLDER));
        assert_eq!(html.matches("</script>").count(), 2);
        assert!(html.contains("\\u003c/script>"));
    }

    fn bootstrap() -> Bootstrap {
        Bootstrap::new(200, 0.95, 1).unwrap()
    }

    #[test]
    fn pair_rows_finds_errors_of_only_one_side() {
        // 1 つ目の発話は A だけが「共」を誤り、B だけが末尾に挿入する。2 つ目は両方が同じ箇所を誤る
        let reference = [
            seg("m1", "A", 0.0, "共有します"),
            seg("m1", "C", 2.0, "はい"),
        ];
        let hyp_a = [
            seg("m1", "x", 0.0, "強有します"),
            seg("m1", "z", 2.0, "かい"),
        ];
        let hyp_b = [
            seg("m1", "x", 0.0, "共有しますね"),
            seg("m1", "z", 2.0, "たい"),
        ];
        let a = cpcer_report(&reference, &hyp_a);
        let b = cpcer_report(&reference, &hyp_b);
        let rows = pair_rows(&a.sessions[0], &b.sessions[0]);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].a, rows[0].b), (Some(0), Some(0)));
        assert_eq!(rows[0].a_only, vec![0]);
        assert_eq!(rows[0].b_only, vec![5]);
        assert_eq!((rows[1].a, rows[1].b), (Some(1), Some(1)));
        assert!(rows[1].a_only.is_empty());
        assert!(rows[1].b_only.is_empty());
    }

    #[test]
    fn pair_rows_pairs_each_part_of_a_split_ref_segment() {
        // 同じ話者の発話が時間で重なり、単語の時刻の順に並べるので、1 つ目の ref の segment が 2 行に割れる
        let timed = |speaker: &str, words: &[(&str, f64)]| {
            let words: Vec<TimedWord> = words
                .iter()
                .map(|&(word, start)| TimedWord {
                    word: word.into(),
                    span: Span {
                        start: Time::from_secs_f64(start).unwrap(),
                        end: Time::from_secs_f64(start + 0.5).unwrap(),
                    },
                })
                .collect();
            Segment {
                start_time: words.iter().map(|w| w.span.start).min(),
                end_time: words.iter().map(|w| w.span.end).max(),
                words: Some(Words::Timed(words)),
                ..seg("m1", speaker, 0.0, "")
            }
        };
        let reference = [
            timed("A", &[("a", 0.0), ("b", 1.0), ("c", 3.0), ("d", 4.0)]),
            timed("A", &[("x", 2.0)]),
        ];
        // A も B も最後の単語を同じように誤る
        let hyp = [timed(
            "A",
            &[("a", 0.0), ("b", 1.0), ("x", 2.0), ("c", 3.0), ("z", 4.0)],
        )];
        let metric = TcpErrorRate::tcpwer(Normalizer::NONE, Some(0.0)).unwrap();
        let a = align(&reference, &hyp, &metric, None).unwrap();
        let b = align(&reference, &hyp, &metric, None).unwrap();
        let session = &a.sessions[0];
        let ref0_lines = session
            .lines
            .iter()
            .filter(|l| l.side == Side::Reference && l.segment == 0)
            .count();
        assert_eq!(ref0_lines, 2, "{:?}", session.lines);
        for row in pair_rows(session, &b.sessions[0]) {
            assert_eq!(row.a, row.b);
            assert!(row.a_only.is_empty(), "{row:?}");
            assert!(row.b_only.is_empty(), "{row:?}");
        }
    }

    #[test]
    fn pair_rows_keeps_insertion_only_lines_unpaired() {
        let reference = [seg("m1", "A", 0.0, "はい"), seg("m1", "A", 4.0, "です")];
        let hyp_a = [seg("m1", "A", 0.0, "はい"), seg("m1", "A", 4.0, "です")];
        let hyp_b = [
            seg("m1", "A", 0.0, "はい"),
            seg("m1", "B", 2.0, "えっと"),
            seg("m1", "A", 4.0, "です"),
        ];
        let metric = ErrorRate::cer(Normalizer::NONE, CerSpace::Ignore);
        let a = align(&reference, &hyp_a, &metric, None).unwrap();
        let b = align(&reference, &hyp_b, &metric, None).unwrap();
        let rows = pair_rows(&a.sessions[0], &b.sessions[0]);
        let shape: Vec<(Option<usize>, Option<usize>)> = rows.iter().map(|r| (r.a, r.b)).collect();
        assert_eq!(
            shape,
            vec![(Some(0), Some(0)), (None, Some(1)), (Some(1), Some(2))]
        );
        assert_eq!(rows[1].b_only, vec![2, 3, 4]);
        assert!(rows[1].a_only.is_empty());
    }

    #[test]
    fn comparison_data_adds_b_and_difference() {
        let reference = [
            seg("m1", "A", 0.0, "共有します"),
            seg("m2", "A", 0.0, "はい"),
        ];
        let hyp_a = [
            seg("m1", "x", 0.0, "強有します"),
            seg("m2", "x", 0.0, "はい"),
        ];
        let hyp_b = [
            seg("m1", "y", 0.0, "共有します"),
            seg("m2", "y", 0.0, "はい"),
        ];
        let a = cpcer_report(&reference, &hyp_a);
        let b = cpcer_report(&reference, &hyp_b);
        let data = comparison_data(&a, &b, &bootstrap(), Options::default()).unwrap();
        assert_eq!(data["total"]["substitutions"], 1);
        let c = &data["comparison"];
        assert_eq!(c["signature_b"], data["signature"]);
        assert_eq!(c["total_b"]["errors"], 0);
        assert!(c["confusions_b"].as_array().unwrap().is_empty());
        assert!(c["difference"].as_f64().unwrap() < 0.0);
        assert_eq!(c["interval"]["resamples"], 200);
        let m1 = &data["sessions"][0];
        assert_eq!(m1["b"]["counts"]["errors"], 0);
        assert_eq!(m1["b"]["segments"][0]["speaker"], "y");
        assert_eq!(m1["b"]["alignment"]["assignment"]["A"], "y");
        assert_eq!(m1["rows"][0]["a_only"][0], 0);
        assert!(data["warnings"].as_array().unwrap().is_empty());
    }

    #[test]
    fn comparison_data_labels_one_sided_warnings() {
        let reference = [seg("m1", "A", 0.0, "はい")];
        let hyp_a = [seg("m1", "x", 0.0, "はい")];
        let hyp_b: [Segment; 0] = [];
        let a = cpcer_report(&reference, &hyp_a);
        let b = cpcer_report(&reference, &hyp_b);
        let data = comparison_data(&a, &b, &bootstrap(), Options::default()).unwrap();
        let warnings: Vec<&str> = data["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w.as_str().unwrap())
            .collect();
        assert!(warnings[0].starts_with("hyp B: "), "{warnings:?}");
        assert!(warnings.last().unwrap().contains("at least 2 sessions"));
        assert!(data["comparison"]["interval"]["low"].is_null());
    }

    #[test]
    fn comparison_warnings_label_hyps_and_add_too_few_sessions() {
        let reference = [seg("m1", "A", 0.0, "はい")];
        let hyp_a = [seg("m1", "x", 0.0, "はい")];
        let hyp_b: [Segment; 0] = [];
        let a = cpcer_report(&reference, &hyp_a);
        let b = cpcer_report(&reference, &hyp_b);
        let warnings = comparison_warnings(&a, &b);
        assert!(matches!(
            warnings[0],
            (Some("b"), ref w) if matches!(**w, Warning::MissingHypSession { .. })
        ));
        assert!(matches!(
            warnings.last(),
            Some((None, w)) if matches!(**w, Warning::TooFewSessions { sessions: 1 })
        ));
    }

    #[test]
    fn comparison_data_rejects_different_metrics() {
        let reference = [seg("m1", "A", 0.0, "はい")];
        let a = cpcer_report(&reference, &reference);
        let metric = CpErrorRate::cpwer(Normalizer::NONE);
        let b = align(&reference, &reference, &metric, None).unwrap();
        assert!(matches!(
            comparison_data(&a, &b, &bootstrap(), Options::default()),
            Err(Error::Config(_))
        ));
    }

    #[test]
    fn language_reads_known_codes() {
        assert_eq!("ja".parse::<Language>().unwrap(), Language::Ja);
        assert_eq!("en".parse::<Language>().unwrap().code(), "en");
        assert!(matches!("fr".parse::<Language>(), Err(Error::Config(_))));
    }

    #[test]
    fn template_does_not_load_external_resources() {
        for needle in ["http://", "https://", "src=\"//", "@import", "fetch("] {
            assert!(!TEMPLATE.contains(needle), "{needle} in report.html");
        }
        assert!(TEMPLATE.contains("default-src 'none'"));
        assert!(TEMPLATE.contains("media-src 'self' blob:"));
        assert!(!TEMPLATE.contains("media-src *"));
    }
}
