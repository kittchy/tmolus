"""package を読み込めることと、公開する名前を確かめる。"""

import tmolus


def test_version_matches_package_metadata() -> None:
    from importlib.metadata import version

    assert tmolus.__version__ == version("tmolus")


def test_exceptions_share_parent() -> None:
    for exc in (tmolus.FormatError, tmolus.MissingKeyError, tmolus.ConfigError):
        assert issubclass(exc, tmolus.TmolusError)
    assert issubclass(tmolus.TmolusError, Exception)
