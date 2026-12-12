import os
from typing import Any, Literal, final

__version__: str

_Format = Literal["seglst", "jsonl", "stm", "rttm", "ctm", "lhotse"]

@final
class Segments:
    """読み込んだ segment の列。`load` が返す。"""

    def __len__(self) -> int: ...
    def to_list(self) -> list[dict[str, Any]]:
        """SegLST と同じ形の `list[dict]` にする。"""

def load(path: str | os.PathLike[str], *, format: _Format | None = None) -> Segments:
    """file を読んで検証する。形式は `format` で指定し、無ければ拡張子で決める。

    Raises:
        FormatError: file が読めない、形式が正しくない、または検証に通らない。
        ConfigError: `format` が未知の名前。
    """

class TmolusError(Exception):
    """tmolus の例外の親。"""

class FormatError(TmolusError):
    """file が読めない、または形式が正しくない。"""

class MissingKeyError(TmolusError):
    """選んだ指標に必要な key が入力に無い。"""

class ConfigError(TmolusError):
    """引数の組み合わせが不正。"""
