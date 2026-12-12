__version__: str

class TmolusError(Exception):
    """tmolus の例外の親。"""

class FormatError(TmolusError):
    """file が読めない、または形式が正しくない。"""

class MissingKeyError(TmolusError):
    """選んだ指標に必要な key が入力に無い。"""

class ConfigError(TmolusError):
    """引数の組み合わせが不正。"""
