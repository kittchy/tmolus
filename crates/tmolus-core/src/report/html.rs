//! 1 つの file で開ける HTML レポート。
//!
//! 結果を JSON（[`data`]）にして、雛形の HTML（CSS と JS を含む）に埋め込む。描画は browser の JS が行い、
//! 外部への通信はしない。

use serde_json::{Map, Value};

use super::{AlignReport, alignment_json, assignment_json, counts_json, der_json};
use crate::align::{AlignedOp, SessionAlignment};
use crate::io::validate::{Side, Warning};
use crate::metric::{Der, DerScore, DerTimeline, Metric, SessionContext};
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

/// [`render`] と [`data`] の設定。
#[derive(Debug, Clone, Copy, Default)]
pub struct Options<'a> {
    /// 画面の見出しと browser の tab に出す文字列。`None` なら `tmolus report`
    pub title: Option<&'a str>,
    /// 画面の文言の言語
    pub language: Language,
    /// timeline に重ねる DER の設定。`None`、または話者か時刻の無い segment があるときは timeline を出さない
    pub der: Option<&'a Der>,
}

/// alignment の結果から、1 つの file で開ける HTML を作る。
///
/// # Errors
///
/// DER の計算に失敗したとき（終わりが始まりより前の発話など）は、その [`Error`] を返す。
pub fn render(report: &AlignReport, options: Options<'_>) -> Result<String> {
    let data = Value::Object(data(report, options)?).to_string();
    // JSON の文字列の中の `<` を escape し、`</script>` で script 要素が閉じないようにする
    let data = data.replace('<', "\\u003c");
    match TEMPLATE.split_once(DATA_PLACEHOLDER) {
        Some((head, tail)) => Ok(format!("{head}{data}{tail}")),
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
/// - `sessions`: session ごとの `session_id`、`counts`、`alignment`（DD 8 章の形）、`lines`、`segments`、`der`
/// - `confusions`: 置換の組（続く置換はまとめる）と回数。多い順
/// - `der`: DER の `signature` と全 session の `total`（[`der_json`] の形）。timeline を出さないときは `null`
/// - `warnings`: 警告の文言
///
/// # Errors
///
/// DER の計算に失敗したときは、その [`Error`] を返す。
pub fn data(report: &AlignReport, options: Options<'_>) -> Result<Map<String, Value>> {
    let Options {
        title,
        language,
        der,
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
        .map(|(a, t)| Value::Object(session_json(report, a, t.as_ref())))
        .collect();
    let confusions: Vec<Value> = confusions(&report.sessions, separator)
        .into_iter()
        .map(|(reference, hypothesis, count)| {
            let mut map = Map::new();
            map.insert("ref".into(), reference.into());
            map.insert("hyp".into(), hypothesis.into());
            map.insert("count".into(), count.into());
            Value::Object(map)
        })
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
    use crate::metric::{CpErrorRate, ErrorRate};
    use crate::model::Time;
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
            der: None,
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
