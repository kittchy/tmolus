"""package を読み込めることと、公開する名前を確かめる。"""

import tmolus


def test_version_matches_package_metadata() -> None:
    from importlib.metadata import version

    assert tmolus.__version__ == version("tmolus")


def test_exceptions_share_parent() -> None:
    for exc in (tmolus.FormatError, tmolus.MissingKeyError, tmolus.ConfigError):
        assert issubclass(exc, tmolus.TmolusError)
    assert issubclass(tmolus.TmolusError, Exception)


def test_exceptions_belong_to_public_module_and_pickle() -> None:
    import pickle

    err = tmolus.FormatError("x")
    assert type(err).__module__ == "tmolus"
    restored = pickle.loads(pickle.dumps(err))
    assert type(restored) is tmolus.FormatError
    assert restored.args == ("x",)
