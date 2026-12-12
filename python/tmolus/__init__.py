"""Meeting 音声の書き起こしと話者分離を評価する。"""

from tmolus._tmolus import (
    Alignment,
    Alignments,
    ConfigError,
    DerScore,
    FormatError,
    MissingKeyError,
    Result,
    Score,
    Segments,
    TmolusError,
    __version__,
    align,
    cer,
    evaluate,
    load,
    wer,
)

__all__ = [
    "Alignment",
    "Alignments",
    "ConfigError",
    "DerScore",
    "FormatError",
    "MissingKeyError",
    "Result",
    "Score",
    "Segments",
    "TmolusError",
    "__version__",
    "align",
    "cer",
    "evaluate",
    "load",
    "wer",
]
