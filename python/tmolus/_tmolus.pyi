import os
from collections.abc import Callable, Iterable, Iterator, Sequence
from typing import Any, Literal, final

__version__: str

_Format = Literal["seglst", "jsonl", "stm", "rttm", "ctm", "lhotse"]
_Metric = Literal[
    "wer",
    "cer",
    "cpwer",
    "cpcer",
    "tcpwer",
    "tcpcer",
    "orcwer",
    "orccer",
    "greedy-orcwer",
    "greedy-orccer",
    "der",
    "jer",
]
_AlignMetric = Literal["wer", "cer", "cpwer", "cpcer", "tcpwer", "tcpcer"]
# "none" か、"nfkc" "lower" "punct" を "," でつないだ文字列。例は "nfkc,lower,punct"
# 組み合わせを Literal では書き切れないので str にしている
_Normalizer = str | Callable[[str], str]
_CerSpace = Literal["ignore", "count"]
_DerOverlap = Literal["include", "exclude"]
# UEM の file の path か、session の id から (begin, end) の組の列への dict
# 組は長さ 2 の tuple か list で、時刻は秒の数値か数値の文字列
_Uem = str | os.PathLike[str] | dict[str, Iterable[Sequence[float | str]]]

@final
class Segments:
    """読み込んだ segment の列。`load` が返す。"""

    def __len__(self) -> int: ...
    @property
    def warnings(self) -> list[str]:
        """読み込みで出た警告。STM の label の行や、RTTM で読み飛ばした行を知らせる。"""

    def to_list(self) -> list[dict[str, Any]]:
        """SegLST と同じ形の `list[dict]` にする。"""

def load(path: str | os.PathLike[str], *, format: _Format | None = None) -> Segments:
    """file を読んで検証する。形式は `format` で指定し、無ければ拡張子で決める。

    CTM の話者は file 名から最後の拡張子を除いたものにする。`spk1.ctm` なら `spk1`。
    Lhotse の manifest は拡張子が `.jsonl` なので、`format="lhotse"` の指定が要る。

    Raises:
        FormatError: file が読めない、形式が正しくない、または検証に通らない。
        ConfigError: `format` が未知の名前。
    """

_Segment = dict[str, Any]
_Input = str | os.PathLike[str] | Segments | list[_Segment] | tuple[_Segment, ...] | dict[str, str]

@final
class Score:
    """1 つの指標の全体の結果。件数は全 session の合計で、率は合計から求める。"""

    @property
    def rate(self) -> float | None:
        """誤り率。ref の token 数が 0 のときは `None`。"""
    @property
    def errors(self) -> int:
        """置換・削除・挿入の件数の合計。"""
    @property
    def n(self) -> int:
        """ref の token 数。"""
    @property
    def substitutions(self) -> int: ...
    @property
    def deletions(self) -> int: ...
    @property
    def insertions(self) -> int: ...
    @property
    def interval(self) -> tuple[float, float] | None:
        """誤り率の信頼区間 `(low, high)`。

        `bootstrap` を渡さなかったとき、session が 1 つのときは `None`。
        """
    @property
    def signature(self) -> str:
        """結果に影響する設定を表す 1 行。"""

@final
class DerScore:
    """DER の全体の結果。時間は秒で、全 session の合計。率は合計から求める。"""

    @property
    def rate(self) -> float | None:
        """(miss + false_alarm + confusion) / total。ref の発話時間が 0 のときは `None`。"""
    @property
    def miss(self) -> float:
        """話しているのに検出されなかった時間。秒で、同時に話す人数ぶんを足す。"""
    @property
    def false_alarm(self) -> float:
        """話していないのに検出された時間。秒で、同時に話す人数ぶんを足す。"""
    @property
    def confusion(self) -> float:
        """検出はされたが、別の話者とされた時間。秒で、同時に話す人数ぶんを足す。"""
    @property
    def total(self) -> float:
        """ref の発話時間の合計。秒で、同時に話す人数ぶんを足す。"""
    @property
    def interval(self) -> tuple[float, float] | None:
        """誤り率の信頼区間 `(low, high)`。

        `bootstrap` を渡さなかったとき、session が 1 つのときは `None`。
        """
    @property
    def signature(self) -> str:
        """結果に影響する設定を表す 1 行。"""

@final
class JerScore:
    """JER の全体の結果。率は、全 session の ref の話者ごとの誤り率の平均。"""

    @property
    def rate(self) -> float | None:
        """ref の話者ごとの (union - intersection) / union の平均。

        ref の話者がいないときは `None`。
        """
    @property
    def speaker_count(self) -> int:
        """平均を取った ref の話者の数。全 session の合計。"""
    @property
    def interval(self) -> tuple[float, float] | None:
        """誤り率の信頼区間 `(low, high)`。

        `bootstrap` を渡さなかったとき、session が 1 つのときは `None`。
        """
    @property
    def signature(self) -> str:
        """結果に影響する設定を表す 1 行。"""

@final
class Result:
    """`evaluate` の結果。`result["cer"]` で指標ごとの全体の値を引く。"""

    def __getitem__(self, name: str) -> Score | DerScore | JerScore:
        """指標の全体の値。DER は `DerScore`、JER は `JerScore`、それ以外は `Score`。"""
    def __contains__(self, name: object) -> bool: ...
    @property
    def sessions(self) -> list[dict[str, Any]]:
        """session ごとの内訳。1 session 1 要素で、session の id の順。

        cp 系の指標の内訳は、ref の話者から hyp の話者への対応 `assignment` と、
        対応する相手のいない `unmatched_ref`、`unmatched_hyp` も持つ。
        ORC 系の指標の内訳は、ref の segment ごとに割り当てた hyp の話者の list
        `segment_assignment` を持つ。順は session の中での入力の順で、
        token の無い segment は `None`。
        DER の内訳は `rate`、`miss`、`false_alarm`、`confusion`、`total` を秒で持つ。
        JER の内訳は `rate`、`speaker_count` と、ref の話者ごとの `speakers` を持つ。
        `speakers` の要素は `reference`、対応した `hypothesis` (無ければ `None`)、`rate`、
        `intersection`・`union` の秒。
        """
    @property
    def warnings(self) -> list[str]:
        """採点は続けたが、利用者に知らせる事柄。"""
    def to_dict(self) -> dict[str, Any]:
        """`metrics`、`sessions`、`warnings` を持つ `dict` にする。"""
    def to_json(self) -> str:
        """`to_dict` と同じ中身の JSON の文字列にする。"""

def evaluate(
    reference: _Input,
    hypothesis: _Input,
    *,
    metrics: Sequence[_Metric],
    normalizer: _Normalizer | None = None,
    cer_space: _CerSpace = "ignore",
    collar: float | None = None,
    der_collar_width: float = 0.0,
    der_overlap: _DerOverlap = "include",
    uem: _Uem | None = None,
    bootstrap: int | None = None,
    confidence: float | None = None,
    seed: int | None = None,
) -> Result:
    """ref と hyp を、選んだ指標で全体と session ごとに採点する。

    ref と hyp には file の path、`Segments`、`list[dict]`、session の id と文字列の
    `dict` を渡せる。計算中は GIL を手放す。

    `collar` は tcp 系で hyp の token の時刻を前後に広げる秒数。tcp 系を選んだときは必須。
    DER には効かず、tcp 系を選ばずに渡すと `ConfigError` になる。
    segment の `words`・`start_time`・`end_time` を同じ長さの list にすると、tcp 系は
    推定の代わりにその単語の時刻を使う。関数の `normalizer` は単語ごとに呼ぶ。

    `der_collar_width` は DER の collar の全幅の秒数。ref の発話の境界の前後に半分ずつを
    採点から外す。pyannote.metrics の `collar` と同じ意味で、md-eval の `-c 0.25` は 0.5 に当たる。
    `der_overlap="exclude"` で、ref の発話が重なる時間を採点から外す。同じ話者の発話どうしの
    重なりも外す。pyannote.metrics の `skip_overlap=True` と同じ。
    `uem` に評価区間を渡すと、DER はその区間だけを採点する。UEM の file の path か、
    `{"ES2004a": [(0.0, 600.0), (620.0, 1049.72)]}` のような dict を渡せる。UEM が無いとき、
    または UEM に無い session は、ref と hyp の発話がある範囲の全体を採点する。
    `uem` は DER か JER を選んだときだけ渡せる。

    JER は `der_collar_width`、`der_overlap`、`uem` を DER と同じく使い、話者の対応も DER と同じ。

    `orcwer`・`orccer` は、hyp の話者ごとの token 数 + 1 の積と ref の segment 数の積が
    1 億を超えると `ConfigError` になる。そのときは近似の `greedy-orcwer`・`greedy-orccer` を使う。

    `bootstrap` に回数 (例: 1000) を渡すと、session を重複ありで選び直して全体の誤り率の
    信頼区間を percentile 法で求め、`Score.interval` と `to_dict()` の `metrics` の
    `interval` に入れる。`confidence` は信頼水準 (既定 0.95)、`seed` は乱数の種 (既定 12345) で、
    同じ種なら同じ区間になる。どちらも `bootstrap` を渡したときだけ指定できる。
    session が 1 つのときは区間を求めず、`warnings` に知らせる。

    Raises:
        FormatError: 入力が読めない、形式が正しくない、または検証に通らない。
        MissingKeyError: 選んだ指標に必要な key が入力に無い。
        ConfigError: 引数の値や組み合わせが不正。
    """

@final
class Difference:
    """1 つの指標の、2 つの hyp の差。`compare` の結果から `comparison["wer"]` で引く。"""

    @property
    def name(self) -> str: ...
    @property
    def difference(self) -> float | None:
        """hyp B の誤り率から hyp A の誤り率を引いた値。B が良ければ負になる。"""
    @property
    def interval(self) -> tuple[float, float] | None:
        """差の信頼区間 `(low, high)`。session が 1 つのときは `None`。"""
    @property
    def a(self) -> Score | DerScore | JerScore:
        """hyp A の全体の結果。`interval` に A の誤り率の信頼区間を持つ。"""
    @property
    def b(self) -> Score | DerScore | JerScore:
        """hyp B の全体の結果。`interval` に B の誤り率の信頼区間を持つ。"""

@final
class Comparison:
    """`compare` の結果。`comparison["wer"]` で指標ごとの差を引く。"""

    def __getitem__(self, name: str) -> Difference: ...
    def __contains__(self, name: object) -> bool: ...
    @property
    def warnings(self) -> list[str]:
        """採点は続けたが、利用者に知らせる事柄。

        片方の hyp だけの警告は `hyp A: ` か `hyp B: ` で始まる。
        """
    def to_dict(self) -> dict[str, Any]:
        """`metrics` と `warnings` を持つ `dict` にする。

        `metrics` は指標の名前から `difference`・`interval`・`a`・`b` への `dict`。
        """
    def to_json(self) -> str:
        """`to_dict` と同じ中身の JSON の文字列にする。"""

def compare(
    reference: _Input,
    hyp_a: _Input,
    hyp_b: _Input,
    *,
    metrics: Sequence[_Metric],
    normalizer: _Normalizer | None = None,
    cer_space: _CerSpace = "ignore",
    collar: float | None = None,
    der_collar_width: float = 0.0,
    der_overlap: _DerOverlap = "include",
    uem: _Uem | None = None,
    bootstrap: int = 1000,
    confidence: float = 0.95,
    seed: int = 12345,
) -> Comparison:
    """同じ ref で 2 つの hyp を採点し、指標ごとに誤り率の差 (B - A) とその信頼区間を返す。

    差の区間は、同じ session の組を両方の hyp に使う対応のある bootstrap で求める。
    区間が 0 をまたがなければ、差は選び直しの揺れでは説明しにくい。
    ref にあって片方の hyp に無い session は、その hyp を空として採点し、`warnings` に知らせる。
    指標の引数は `evaluate` と同じ。`bootstrap` は選び直す回数、`confidence` は信頼水準、
    `seed` は乱数の種。

    Raises:
        FormatError: 入力が読めない、形式が正しくない、または検証に通らない。
        MissingKeyError: 選んだ指標に必要な key が入力に無い。
        ConfigError: 引数の値や組み合わせが不正。
    """

@final
class Alignment:
    """1 session の alignment。

    `ops` の 1 要素は `{"op": "sub", "ref": [segment, token], "hyp": [segment, token],
    "ref_token": "…", "hyp_token": "…"}` の形で、`op` は match、sub、del、ins のどれか。
    segment は session の中での segment の番号で、入力の順に数える。
    token はその segment の中での番号。
    削除は hyp を、挿入は ref を持たない。
    """

    @property
    def session_id(self) -> str: ...
    @property
    def metric(self) -> str: ...
    @property
    def signature(self) -> str:
        """結果に影響する設定を表す 1 行。"""
    @property
    def assignment(self) -> dict[str, str] | None:
        """ref の話者から hyp の話者への対応。cp 系以外は `None`。"""
    @property
    def ops(self) -> list[dict[str, Any]]:
        """編集操作の list。表示の行の順に並ぶ。"""
    def to_dict(self) -> dict[str, Any]:
        """CLI の `--format json` の 1 session と同じ形の `dict` にする。"""
    def to_json(self) -> str:
        """`to_dict` と同じ中身の JSON の文字列にする。"""

@final
class Alignments:
    """`align` の結果。session ごとの `Alignment` の列で、session の id の順に並ぶ。"""

    def __len__(self) -> int: ...
    def __getitem__(self, index: int) -> Alignment: ...
    def __iter__(self) -> Iterator[Alignment]: ...
    @property
    def warnings(self) -> list[str]:
        """採点は続けたが、利用者に知らせる事柄。"""
    def to_dict(self) -> dict[str, Any]:
        """CLI の `--format json` と同じ、`alignments` と `warnings` を持つ `dict` にする。"""
    def to_json(self) -> str:
        """`to_dict` と同じ中身の JSON の文字列にする。"""

def align(
    reference: _Input,
    hypothesis: _Input,
    *,
    metric: _AlignMetric,
    normalizer: _Normalizer | None = None,
    cer_space: _CerSpace = "ignore",
    collar: float | None = None,
) -> Alignments:
    """ref と hyp の alignment を、session ごとに元の segment の位置に戻して返す。

    入力と検証は `evaluate` と同じ。計算中は GIL を手放す。

    Raises:
        FormatError: 入力が読めない、形式が正しくない、または検証に通らない。
        MissingKeyError: 選んだ指標に必要な key が入力に無い。
        ConfigError: 引数の値や組み合わせが不正。
    """

def report(
    reference: _Input,
    hypothesis: _Input,
    *,
    metric: _AlignMetric,
    hyp_b: _Input | None = None,
    normalizer: _Normalizer | None = None,
    cer_space: _CerSpace = "ignore",
    collar: float | None = None,
    title: str | None = None,
    language: Literal["en", "ja"] = "en",
    der_collar_width: float = 0.0,
    der_overlap: _DerOverlap = "include",
    uem: _Uem | None = None,
    embed_audio: Literal["errors"] | None = None,
    audio_dir: str | os.PathLike[str] | None = None,
) -> str:
    """ref と hyp の alignment を、1 つの file で開ける HTML の文字列にして返す。

    入力と検証は `align` と同じ。session 一覧、alignment、よく間違える組み合わせを出す。
    音声は segment の `audio_path` を HTML の場所からの相対 path として参照する。
    警告は HTML の中に出す。`title` を省略すると見出しは "tmolus report"。
    画面の文言は `language` で選ぶ。既定は英語。
    話者と時刻がすべての発話にあれば、話者ごとの timeline に DER の miss・false alarm・confusion を
    重ねて出す。DER の設定 `der_collar_width`、`der_overlap`、`uem` は `evaluate` と同じ。
    `hyp_b` を渡したときは timeline を出さない。

    `embed_audio="errors"` を渡すと、誤りを含む行の発話と DER の誤りの区間だけを
    WAV (PCM か float) から切り出して HTML に埋め込む。`audio_path` は `audio_dir`
    (省略すると今の作業 folder) からの相対 path として探す。HTML を書き出す folder を
    `audio_dir` に渡すと、埋め込まなかった区間も同じ path で参照できる。

    `hyp_b` を渡すと、`hypothesis` を A として 2 つの hyp を比べる HTML にする。片方だけの誤りに
    絞り込め、誤り率の差 (B - A) と `compare` の既定と同じ設定の信頼区間を出す。

    Raises:
        FormatError: 入力が読めない、形式が正しくない、または検証に通らない。音声を
            埋め込むとき、音声の file が読めないか WAV (PCM か float) でないときもこれになる。
        MissingKeyError: 選んだ指標に必要な key が入力に無い。
        ConfigError: 引数の値や組み合わせが不正。知らない `language` や `embed_audio` もこれになる。
    """

def wer(
    reference: str | Sequence[str],
    hypothesis: str | Sequence[str],
    *,
    normalizer: _Normalizer | None = None,
) -> Score:
    """文字列どうし、または同じ長さの文字列の list どうしの WER を求める。"""

def cer(
    reference: str | Sequence[str],
    hypothesis: str | Sequence[str],
    *,
    normalizer: _Normalizer | None = None,
    cer_space: _CerSpace = "ignore",
) -> Score:
    """文字列どうし、または同じ長さの文字列の list どうしの CER を求める。"""

class TmolusError(Exception):
    """tmolus の例外の親。"""

class FormatError(TmolusError):
    """file が読めない、または形式が正しくない。"""

class MissingKeyError(TmolusError):
    """選んだ指標に必要な key が入力に無い。"""

class ConfigError(TmolusError):
    """引数の組み合わせが不正。"""
