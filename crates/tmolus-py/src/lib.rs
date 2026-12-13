//! tmolus の Python binding。`tmolus._tmolus` として読み込まれる。

mod convert;
mod result;

use std::collections::BTreeMap;
use std::path::PathBuf;

use pyo3::create_exception;
use pyo3::exceptions::{PyException, PyTypeError};
use pyo3::prelude::*;
use tmolus::bootstrap::{Bootstrap, DEFAULT_CONFIDENCE, DEFAULT_RESAMPLES, DEFAULT_SEED};
use tmolus::io::validate::{Side, Warning, validate};
use tmolus::io::{self, Format};
use tmolus::metric::{
    CpErrorRate, Der, DerOverlap, ErrorRate, Jer, Metric, OrcAlgorithm, OrcErrorRate, TcpErrorRate,
    check_collar_is_used,
};
use tmolus::model::{Segment, Words};
use tmolus::report::html::{self, EmbedAudio, Language};
use tmolus::report::{self, AlignReport};
use tmolus::text::{CerSpace, Normalizer};

use crate::result::{
    Alignment, Alignments, Comparison, DerScore, Difference, EvalResult, JerScore, Score,
};

create_exception!(tmolus, TmolusError, PyException, "tmolus の例外の親。");
create_exception!(
    tmolus,
    FormatError,
    TmolusError,
    "file が読めない、または形式が正しくない。"
);
create_exception!(
    tmolus,
    MissingKeyError,
    TmolusError,
    "選んだ指標に必要な key が入力に無い。"
);
create_exception!(tmolus, ConfigError, TmolusError, "引数の組み合わせが不正。");

/// core の error を、対応する Python の例外に変える。
pub fn to_py_err(err: tmolus::Error) -> PyErr {
    let msg = err.to_string();
    match err {
        tmolus::Error::Format(_) => FormatError::new_err(msg),
        tmolus::Error::MissingKey { .. } => MissingKeyError::new_err(msg),
        tmolus::Error::Config(_) => ConfigError::new_err(msg),
    }
}

/// 読み込んだ segment の列。`load` が返す。
#[pyclass(module = "tmolus", frozen)]
pub struct Segments {
    inner: Vec<Segment>,
    warnings: Vec<Warning>,
}

#[pymethods]
impl Segments {
    fn __len__(&self) -> usize {
        self.inner.len()
    }

    fn __repr__(&self) -> String {
        let mut sessions: Vec<&str> = self.inner.iter().map(|s| s.session_id.as_str()).collect();
        sessions.sort_unstable();
        sessions.dedup();
        format!(
            "Segments(segments={}, sessions={})",
            self.inner.len(),
            sessions.len()
        )
    }

    /// 読み込みで出た警告（RTTM で読み飛ばした行など）。
    #[getter]
    fn warnings(&self) -> Vec<String> {
        self.warnings.iter().map(ToString::to_string).collect()
    }

    /// SegLST と同じ形の `list[dict]` にする。
    fn to_list<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        convert::json_to_py(py, &io::to_json(&self.inner))
    }
}

/// file を読んで検証する。形式は `format` で指定し、無ければ拡張子で決める。
#[pyfunction]
#[pyo3(signature = (path, *, format = None))]
fn load(py: Python<'_>, path: PathBuf, format: Option<&str>) -> PyResult<Segments> {
    let format: Option<Format> = format.map(str::parse).transpose().map_err(to_py_err)?;
    let loaded = py
        .detach(|| {
            let loaded = io::load(&path, format)?;
            // 検証の警告は ref と hyp を揃えて評価するときに結果へ載せるので、ここでは error だけを見る。
            // Side は警告にしか使われないので、どちらを渡しても同じ
            validate(&loaded.segments, Side::Reference)?;
            Ok(loaded)
        })
        .map_err(to_py_err)?;
    Ok(Segments {
        inner: loaded.segments,
        warnings: loaded.warnings,
    })
}

/// ref と hyp を、選んだ指標で全体と session ごとに採点する。
#[pyfunction]
#[pyo3(signature = (
    reference,
    hypothesis,
    *,
    metrics,
    normalizer = None,
    cer_space = "ignore",
    collar = None,
    der_collar_width = 0.0,
    der_overlap = "include",
    uem = None,
    bootstrap = None,
    confidence = None,
    seed = None,
))]
#[expect(
    clippy::too_many_arguments,
    reason = "Python の keyword 引数をそのまま受ける"
)]
fn evaluate(
    py: Python<'_>,
    reference: &Bound<'_, PyAny>,
    hypothesis: &Bound<'_, PyAny>,
    metrics: Vec<String>,
    normalizer: Option<&Bound<'_, PyAny>>,
    cer_space: &str,
    collar: Option<f64>,
    der_collar_width: f64,
    der_overlap: &str,
    uem: Option<&Bound<'_, PyAny>>,
    bootstrap: Option<u32>,
    confidence: Option<f64>,
    seed: Option<u64>,
) -> PyResult<EvalResult> {
    let bootstrap = Bootstrap::from_options(bootstrap, confidence, seed).map_err(to_py_err)?;
    let (norm, custom) = parse_normalizer(normalizer)?;
    let selected = select_metrics(
        py,
        &metrics,
        &MetricConfig {
            normalizer: norm,
            cer_space,
            collar,
            der_collar_width,
            der_overlap,
            uem,
        },
    )?;
    let (reference, ref_warnings) = load_input(py, reference, custom)?;
    let (hypothesis, hyp_warnings) = load_input(py, hypothesis, custom)?;
    let load_warnings: Vec<Warning> = ref_warnings.into_iter().chain(hyp_warnings).collect();
    let mut report = py
        .detach(|| {
            let metrics: Vec<&dyn Metric> = selected.iter().map(AsRef::as_ref).collect();
            let mut report = report::evaluate(&reference, &hypothesis, &metrics)?;
            if let Some(b) = &bootstrap {
                report.bootstrap(b);
            }
            Ok::<_, tmolus::Error>(report)
        })
        .map_err(to_py_err)?;
    report.warnings.splice(0..0, load_warnings);
    EvalResult::from_report(&report)
}

/// 同じ ref で 2 つの hyp を採点し、指標ごとに誤り率の差（B − A）と、その信頼区間を返す。
#[pyfunction]
#[pyo3(signature = (
    reference,
    hyp_a,
    hyp_b,
    *,
    metrics,
    normalizer = None,
    cer_space = "ignore",
    collar = None,
    der_collar_width = 0.0,
    der_overlap = "include",
    uem = None,
    bootstrap = DEFAULT_RESAMPLES,
    confidence = DEFAULT_CONFIDENCE,
    seed = DEFAULT_SEED,
))]
#[expect(
    clippy::too_many_arguments,
    reason = "Python の keyword 引数をそのまま受ける"
)]
fn compare(
    py: Python<'_>,
    reference: &Bound<'_, PyAny>,
    hyp_a: &Bound<'_, PyAny>,
    hyp_b: &Bound<'_, PyAny>,
    metrics: Vec<String>,
    normalizer: Option<&Bound<'_, PyAny>>,
    cer_space: &str,
    collar: Option<f64>,
    der_collar_width: f64,
    der_overlap: &str,
    uem: Option<&Bound<'_, PyAny>>,
    bootstrap: u32,
    confidence: f64,
    seed: u64,
) -> PyResult<Comparison> {
    let bootstrap = Bootstrap::new(bootstrap, confidence, seed).map_err(to_py_err)?;
    let (norm, custom) = parse_normalizer(normalizer)?;
    let selected = select_metrics(
        py,
        &metrics,
        &MetricConfig {
            normalizer: norm,
            cer_space,
            collar,
            der_collar_width,
            der_overlap,
            uem,
        },
    )?;
    let (reference, ref_warnings) = load_input(py, reference, custom)?;
    let (hyp_a, a_warnings) = load_input(py, hyp_a, custom)?;
    let (hyp_b, b_warnings) = load_input(py, hyp_b, custom)?;
    let mut comparison = py
        .detach(|| {
            let metrics: Vec<&dyn Metric> = selected.iter().map(AsRef::as_ref).collect();
            report::compare(&reference, &hyp_a, &hyp_b, &metrics, &bootstrap)
        })
        .map_err(to_py_err)?;
    for (warnings, loaded) in [
        (&mut comparison.a.warnings, a_warnings),
        (&mut comparison.b.warnings, b_warnings),
    ] {
        warnings.splice(0..0, ref_warnings.iter().cloned().chain(loaded));
    }
    Comparison::from_core(&comparison)
}

/// 指標を作るための、`evaluate` と `compare` に共通の引数。
struct MetricConfig<'a, 'py> {
    normalizer: Normalizer,
    cer_space: &'a str,
    collar: Option<f64>,
    der_collar_width: f64,
    der_overlap: &'a str,
    uem: Option<&'a Bound<'py, PyAny>>,
}

/// 指標の名前から指標を作る。
fn select_metrics(
    py: Python<'_>,
    metrics: &[String],
    config: &MetricConfig<'_, '_>,
) -> PyResult<Vec<Box<dyn Metric>>> {
    let cer_space = parse_cer_space(config.cer_space)?;
    if config.uem.is_some() && !metrics.iter().any(|m| m == "der" || m == "jer") {
        return Err(ConfigError::new_err(
            "uem can be used only when der or jer is selected",
        ));
    }
    // DER と JER の引数は、どちらかを選んだときだけ検証する
    let der = || build_der(py, config.der_collar_width, config.der_overlap, config.uem);
    let mut selected: Vec<Box<dyn Metric>> = Vec::with_capacity(metrics.len());
    for name in metrics {
        let metric = parse_metric(name, config.normalizer, cer_space, config.collar, der)?;
        if selected.iter().any(|m| m.name() == metric.name()) {
            return Err(ConfigError::new_err(format!(
                "metric `{name}` is selected twice"
            )));
        }
        selected.push(metric);
    }
    check_collar_is_used(config.collar, selected.iter().map(|m| m.name())).map_err(to_py_err)?;
    Ok(selected)
}

/// DER の引数から DER を作る。
fn build_der(
    py: Python<'_>,
    der_collar_width: f64,
    der_overlap: &str,
    uem: Option<&Bound<'_, PyAny>>,
) -> PyResult<Der> {
    let der = DerOverlap::from_name(der_overlap)
        .and_then(|overlap| Der::new(der_collar_width, overlap))
        .map_err(to_py_err)?;
    Ok(match uem {
        Some(u) => der.with_uem(convert::to_uem(py, u)?),
        None => der,
    })
}

/// 入力を segment にし、関数の normalizer があれば当てる。読み込み時の警告も返す。
fn load_input(
    py: Python<'_>,
    obj: &Bound<'_, PyAny>,
    custom: Option<&Bound<'_, PyAny>>,
) -> PyResult<(Vec<Segment>, Vec<Warning>)> {
    let loaded = convert::to_segments(py, obj)?;
    let mut segments = loaded.segments;
    if let Some(func) = custom {
        apply_custom(func, &mut segments)?;
    }
    Ok((segments, loaded.warnings))
}

/// ref と hyp の alignment を、session ごとに元の segment の位置に戻して返す。
#[pyfunction]
#[pyo3(signature = (reference, hypothesis, *, metric, normalizer = None, cer_space = "ignore", collar = None))]
fn align(
    py: Python<'_>,
    reference: &Bound<'_, PyAny>,
    hypothesis: &Bound<'_, PyAny>,
    metric: &str,
    normalizer: Option<&Bound<'_, PyAny>>,
    cer_space: &str,
    collar: Option<f64>,
) -> PyResult<Alignments> {
    let report = align_report(
        py, reference, hypothesis, metric, normalizer, cer_space, collar,
    )?;
    Ok(Alignments::from_report(&report))
}

/// ref と hyp の alignment を、1 つの file で開ける HTML の文字列にして返す。
///
/// `hyp_b` を渡すと、`hypothesis` を A として 2 つの hyp を比べる HTML にする。差の信頼区間は
/// `compare` の既定と同じ設定（1000 回、95%、種 12345）で求める。
#[pyfunction]
#[pyo3(signature = (reference, hypothesis, *, metric, hyp_b = None, normalizer = None, cer_space = "ignore", collar = None, title = None, language = "en", der_collar_width = 0.0, der_overlap = "include", uem = None, embed_audio = None, audio_dir = None))]
#[pyo3(name = "report")]
#[allow(
    clippy::too_many_arguments,
    reason = "Python の keyword 引数をそのまま受ける"
)]
fn report_html(
    py: Python<'_>,
    reference: &Bound<'_, PyAny>,
    hypothesis: &Bound<'_, PyAny>,
    metric: &str,
    hyp_b: Option<&Bound<'_, PyAny>>,
    normalizer: Option<&Bound<'_, PyAny>>,
    cer_space: &str,
    collar: Option<f64>,
    title: Option<&str>,
    language: &str,
    der_collar_width: f64,
    der_overlap: &str,
    uem: Option<&Bound<'_, PyAny>>,
    embed_audio: Option<&str>,
    audio_dir: Option<PathBuf>,
) -> PyResult<String> {
    let language: Language = language.parse().map_err(to_py_err)?;
    let embed_audio: Option<EmbedAudio> =
        embed_audio.map(str::parse).transpose().map_err(to_py_err)?;
    let audio_dir = audio_dir.as_deref();
    let a = align_report(
        py, reference, hypothesis, metric, normalizer, cer_space, collar,
    )?;
    let Some(hyp_b) = hyp_b else {
        let der = build_der(py, der_collar_width, der_overlap, uem)?;
        let options = html::Options {
            title,
            language,
            der: Some(&der),
            embed_audio,
            audio_dir,
        };
        return py.detach(|| html::render(&a, options)).map_err(to_py_err);
    };
    let b = align_report(py, reference, hyp_b, metric, normalizer, cer_space, collar)?;
    let bootstrap =
        Bootstrap::new(DEFAULT_RESAMPLES, DEFAULT_CONFIDENCE, DEFAULT_SEED).map_err(to_py_err)?;
    let options = html::Options {
        title,
        language,
        der: None,
        embed_audio,
        audio_dir,
    };
    py.detach(|| html::render_comparison(&a, &b, &bootstrap, options))
        .map_err(to_py_err)
}

/// `align` と `report` の共通部分。入力を読み、alignment を求める。読み込みの警告は先頭に入れる。
fn align_report(
    py: Python<'_>,
    reference: &Bound<'_, PyAny>,
    hypothesis: &Bound<'_, PyAny>,
    metric: &str,
    normalizer: Option<&Bound<'_, PyAny>>,
    cer_space: &str,
    collar: Option<f64>,
) -> PyResult<AlignReport> {
    let (norm, custom) = parse_normalizer(normalizer)?;
    let metric = parse_metric(metric, norm, parse_cer_space(cer_space)?, collar, || {
        Ok(Der::default())
    })?;
    check_collar_is_used(collar, [metric.name()]).map_err(to_py_err)?;
    let reference = convert::to_segments(py, reference)?;
    let hypothesis = convert::to_segments(py, hypothesis)?;
    let load_warnings: Vec<Warning> = reference
        .warnings
        .into_iter()
        .chain(hypothesis.warnings)
        .collect();
    let (mut reference, mut hypothesis) = (reference.segments, hypothesis.segments);
    if let Some(func) = custom {
        apply_custom(func, &mut reference)?;
        apply_custom(func, &mut hypothesis)?;
    }
    let mut report = py
        .detach(|| report::align(&reference, &hypothesis, metric.as_ref(), None))
        .map_err(to_py_err)?;
    report.warnings.splice(0..0, load_warnings);
    Ok(report)
}

/// 指標の名前から core の指標を作る。`collar` は tcp 系だけが使い、`der` は DER か JER を選んだときだけ呼ぶ。
fn parse_metric(
    name: &str,
    norm: Normalizer,
    cer_space: CerSpace,
    collar: Option<f64>,
    der: impl FnOnce() -> PyResult<Der>,
) -> PyResult<Box<dyn Metric>> {
    Ok(match name {
        "wer" => Box::new(ErrorRate::wer(norm)),
        "cer" => Box::new(ErrorRate::cer(norm, cer_space)),
        "cpwer" => Box::new(CpErrorRate::cpwer(norm)),
        "cpcer" => Box::new(CpErrorRate::cpcer(norm, cer_space)),
        "tcpwer" => Box::new(TcpErrorRate::tcpwer(norm, collar).map_err(to_py_err)?),
        "tcpcer" => Box::new(TcpErrorRate::tcpcer(norm, cer_space, collar).map_err(to_py_err)?),
        "orcwer" => Box::new(OrcErrorRate::orcwer(norm, OrcAlgorithm::Exact)),
        "orccer" => Box::new(OrcErrorRate::orccer(norm, cer_space, OrcAlgorithm::Exact)),
        "greedy-orcwer" => Box::new(OrcErrorRate::orcwer(norm, OrcAlgorithm::Greedy)),
        "greedy-orccer" => Box::new(OrcErrorRate::orccer(norm, cer_space, OrcAlgorithm::Greedy)),
        "der" => Box::new(der()?),
        "jer" => Box::new(Jer::new(der()?)),
        _ => {
            return Err(ConfigError::new_err(format!(
                "unknown metric `{name}`: expected wer, cer, cpwer, cpcer, tcpwer, tcpcer, \
                 orcwer, orccer, greedy-orcwer, greedy-orccer, der or jer"
            )));
        }
    })
}

/// 文字列か文字列の list どうしの WER を求める。
#[pyfunction]
#[pyo3(signature = (reference, hypothesis, *, normalizer = None))]
fn wer(
    py: Python<'_>,
    reference: &Bound<'_, PyAny>,
    hypothesis: &Bound<'_, PyAny>,
    normalizer: Option<&Bound<'_, PyAny>>,
) -> PyResult<Score> {
    let (norm, custom) = parse_normalizer(normalizer)?;
    score_texts(py, reference, hypothesis, custom, ErrorRate::wer(norm))
}

/// 文字列か文字列の list どうしの CER を求める。
#[pyfunction]
#[pyo3(signature = (reference, hypothesis, *, normalizer = None, cer_space = "ignore"))]
fn cer(
    py: Python<'_>,
    reference: &Bound<'_, PyAny>,
    hypothesis: &Bound<'_, PyAny>,
    normalizer: Option<&Bound<'_, PyAny>>,
    cer_space: &str,
) -> PyResult<Score> {
    let (norm, custom) = parse_normalizer(normalizer)?;
    let metric = ErrorRate::cer(norm, parse_cer_space(cer_space)?);
    score_texts(py, reference, hypothesis, custom, metric)
}

/// 文字列どうし、または同じ長さの文字列の list どうしを採点する。list の 1 要素を 1 session とする。
fn score_texts(
    py: Python<'_>,
    reference: &Bound<'_, PyAny>,
    hypothesis: &Bound<'_, PyAny>,
    custom: Option<&Bound<'_, PyAny>>,
    metric: ErrorRate,
) -> PyResult<Score> {
    let (reference, hypothesis) = match (texts(reference)?, texts(hypothesis)?) {
        ((r, true), (h, true)) | ((r, false), (h, false)) => (r, h),
        _ => {
            return Err(ConfigError::new_err(
                "reference and hypothesis must both be str or both be lists of str",
            ));
        }
    };
    if reference.len() != hypothesis.len() {
        return Err(ConfigError::new_err(format!(
            "reference has {} texts but hypothesis has {}",
            reference.len(),
            hypothesis.len()
        )));
    }
    let mut reference = text_segments(reference);
    let mut hypothesis = text_segments(hypothesis);
    if let Some(func) = custom {
        apply_custom(func, &mut reference)?;
        apply_custom(func, &mut hypothesis)?;
    }
    let report = py
        .detach(|| report::evaluate(&reference, &hypothesis, &[&metric]))
        .map_err(to_py_err)?;
    Score::from_metric(&report.metrics[0])
}

/// 文字列なら 1 要素の列と `true`、文字列の list なら列と `false` を返す。
fn texts(obj: &Bound<'_, PyAny>) -> PyResult<(Vec<String>, bool)> {
    if let Ok(s) = obj.extract::<String>() {
        return Ok((vec![s], true));
    }
    obj.extract::<Vec<String>>()
        .map(|v| (v, false))
        .map_err(|_| PyTypeError::new_err("expected str or list[str]"))
}

/// 文字列の列を、番号を session の id とする segment の列にする。
fn text_segments(texts: Vec<String>) -> Vec<Segment> {
    texts
        .into_iter()
        .enumerate()
        .map(|(i, words)| Segment {
            session_id: i.to_string(),
            speaker: None,
            start_time: None,
            end_time: None,
            words: Some(words.into()),
            labels: BTreeMap::new(),
            extra: serde_json::Map::new(),
        })
        .collect()
}

/// `normalizer` の引数を読む。関数なら `Normalizer::CUSTOM` と関数を返す。
fn parse_normalizer<'a, 'py>(
    normalizer: Option<&'a Bound<'py, PyAny>>,
) -> PyResult<(Normalizer, Option<&'a Bound<'py, PyAny>>)> {
    let Some(obj) = normalizer else {
        return Ok((Normalizer::NONE, None));
    };
    if let Ok(names) = obj.extract::<String>() {
        return Ok((
            Normalizer::from_names(names.split(',')).map_err(to_py_err)?,
            None,
        ));
    }
    if obj.is_callable() {
        return Ok((Normalizer::CUSTOM, Some(obj)));
    }
    Err(ConfigError::new_err(
        "normalizer must be a str such as \"nfkc,lower,punct\" or a function",
    ))
}

fn parse_cer_space(name: &str) -> PyResult<CerSpace> {
    match name {
        "ignore" => Ok(CerSpace::Ignore),
        "count" => Ok(CerSpace::Count),
        _ => Err(ConfigError::new_err(format!(
            "unknown cer_space `{name}`: expected ignore or count"
        ))),
    }
}

/// 利用者の正規化の関数を、`words` を持つ全 segment に適用する。単語ごとの時刻を持つ segment は単語ごとに適用する。
fn apply_custom(func: &Bound<'_, PyAny>, segments: &mut [Segment]) -> PyResult<()> {
    let call = |text: &str| -> PyResult<String> {
        let out = func.call1((text,))?;
        out.extract::<String>().map_err(|_| {
            PyTypeError::new_err(format!(
                "normalizer must return str, got {}",
                out.get_type()
                    .name()
                    .map_or_else(|_| "?".into(), |n| n.to_string())
            ))
        })
    };
    for seg in segments {
        match &mut seg.words {
            None => {}
            Some(Words::Text(text)) => *text = call(text)?,
            Some(Words::Timed(words)) => {
                for w in words {
                    w.word = call(&w.word)?;
                }
            }
        }
    }
    Ok(())
}

#[pymodule]
mod _tmolus {
    #[pymodule_export]
    use super::{
        Alignment, Alignments, Comparison, ConfigError, DerScore, Difference, EvalResult,
        FormatError, JerScore, MissingKeyError, Score, Segments, TmolusError, align, cer, compare,
        evaluate, load, report_html, wer,
    };

    use pyo3::prelude::*;

    #[pymodule_init]
    fn init(m: &Bound<'_, PyModule>) -> PyResult<()> {
        m.add("__version__", env!("CARGO_PKG_VERSION"))
    }
}
