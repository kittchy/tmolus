# 他のツールとの違い

同じ入力でも、ツールによって数え方が違います。下の表は、各ツールの公式の source と文書を読んで確かめた違いです。

| | tmolus 0.3.1 | jiwer 4.0.0 | MeetEval 0.4.3 | ESPnet（v.202612 の `asr.sh`） |
| --- | --- | --- | --- | --- |
| 指標 | WER、CER、cpWER、cpCER、tcpWER、tcpCER、DER | WER、CER（MER、WIL、WIP も） | WER、cpWER、ORC WER、MIMO WER、tcpWER など。CER は無い | WER、CER、TER（BPE の token） |
| 話者の扱い | cp 系と tcp 系は session ごとに話者を 1 対 1 で対応させる（Hungarian 法） | 扱わない | cp 系は session ごとに話者を 1 対 1 で対応させる（tmolus はこれに合わせている） | 扱わない。複数話者の分離 model では、発話ごとに出力と ref の最良の順列を選ぶ |
| alignment の cost（一致・挿入・削除・置換） | 0・1・1・1 | 0・1・1・1（rapidfuzz の Levenshtein） | 0・1・1・1（kaldialign） | 0・3・3・4（sclite） |
| 単語の区切り | `str.isspace` の空白すべて | 半角 space だけ（続く空白は 1 つにまとめる） | `str.split()`（空白すべて） | `str.split()` で区切り直して半角 space でつなぐ |
| CER の空白 | 既定は数えない。`count` で、両端を除き 1 つずつ数える | 両端を除き 1 つずつ数える | ― | 単語の間を `<space>` という 1 token として数える。続く空白は 1 つにまとめる |
| 既定の正規化 | なし | なし（空白の整理だけ） | なし。`--normalizer` で `lower,rm(.?!,)`、`chime6` などを選べる | recipe の `cleaner`（既定 `none`）と、非言語記号の除去 |
| ref が空のときの率 | `None` | 挿入数 | `None` | 確かめていない |
| install | abi3 の wheel | pure Python（rapidfuzz に依存） | sdist だけ。install 時に Cython と C++ の build が走る | toolkit 全体と SCTK（sclite） |

tmolus と数字が一致するもの:

- **jiwer**: WER と CER（`cer_space="count"`）の件数。[`tests/parity/jiwer/`](../../tests/parity/jiwer) で確かめています。
- **MeetEval**: cpWER の件数、内訳、話者の対応。[`tests/parity/meeteval-cpwer/`](../../tests/parity/meeteval-cpwer) で、MeetEval の example と AMI の 1 会議を使って確かめています。
- **MeetEval**: tcpWER の件数、内訳、話者の対応。[`tests/parity/meeteval-tcpwer/`](../../tests/parity/meeteval-tcpwer) で、同じ入力と単語ごとの時刻を持つ入力を使って確かめています。
- **MeetEval**: ORC-WER（`orcwer`、`greedy-orcwer`）の件数、内訳、segment ごとの割り当て。[`tests/parity/meeteval-orcwer/`](../../tests/parity/meeteval-orcwer) で確かめています。AMI の会議は、厳密な `orcwer` を MeetEval でも計算できないので、`greedy-orcwer` だけで比べています。
- **pyannote.metrics 4.3.0 と md-eval**: DER の miss、false alarm、confusion。[`tests/parity/der/`](../../tests/parity/der) で確かめています。pyannote.metrics とはすべての case で一致します。md-eval とは [DER と JER](der.md) に書いた差が出ない case（AMI ES2004a を含む）だけを比べ、一致しています。
- **pyannote.metrics 4.3.0（JER）**: ref の話者の数と、話者ごとの率の合計。[`tests/parity/der/`](../../tests/parity/der) の同じ case で確かめ、すべて一致します。

一致しない条件と理由は [`tests/parity/README.md` の「分かっている差」](../../tests/parity/README.md#分かっている差) にあります。主なものは次のとおりです。

- **jiwer と単語の区切り**: tab や全角空白が 1 つだけ挟まった `a\tb` は、jiwer では 1 単語、tmolus では 2 単語です。jiwer と比べるときは、入力の空白を半角 space に揃えてください。
- **jiwer と ref が空のとき**: jiwer は挿入数を率として返し、tmolus は `None` を返します。件数は同じです。
- **MeetEval の WER**: MeetEval の WER は、1 session に発話が 2 つ以上あると error にします。tmolus は `start_time` の順につないで比べます。
- **ESPnet（sclite）**: alignment の cost が違うので、S / D / I の内訳が合わないことがあります。CER では、続く空白を 1 つにまとめる点も違います。ESPnet とは数字を突き合わせていません。

出典:
[jiwer 4.0.0 の transformations.py](https://github.com/jitsi/jiwer/blob/v4.0.0/src/jiwer/transformations.py)、
[process.py](https://github.com/jitsi/jiwer/blob/v4.0.0/src/jiwer/process.py)、
[MeetEval 0.4.3 の README](https://github.com/fgnt/meeteval/blob/v0.4.3/README.md)、
[normalizer.py](https://github.com/fgnt/meeteval/blob/v0.4.3/meeteval/wer/normalizer.py)、
[preprocess.py](https://github.com/fgnt/meeteval/blob/v0.4.3/meeteval/wer/preprocess.py)、
[PyPI の meeteval 0.4.3](https://pypi.org/project/meeteval/0.4.3/#files)、
[ESPnet の asr.sh](https://github.com/espnet/espnet/blob/v.202612/egs2/TEMPLATE/asr1/asr.sh)、
[tokenize_text.py](https://github.com/espnet/espnet/blob/v.202612/espnet2/bin/tokenize_text.py)、
[char_tokenizer.py](https://github.com/espnet/espnet/blob/v.202612/espnet2/text/char_tokenizer.py)、
[eval_perm_free_error.py](https://github.com/espnet/espnet/blob/v.202612/egs2/TEMPLATE/asr1/pyscripts/utils/eval_perm_free_error.py)、
[sclite の文書](https://github.com/usnistgov/SCTK/blob/master/doc/sclite.htm)

## 速さ

README の速さの表は、次の条件で測りました。

- 入力は AMI ES2004a の参照と VibeVoice-ASR の仮説（[`tests/parity/ami/ES2004a/`](../../tests/parity/ami/ES2004a)）。xN は、この会議を時刻をずらして N 回並べた 1 session です。正規化はしていません。
- tcpWER の collar は 5 秒。MeetEval の時刻の推定は既定のままです。
- DER の入力は同じ会議の RTTM と UEM（`ref.rttm`、`vibevoice.rttm`、`ref.uem`）です。collar は全幅 0.5 秒（境界の前後 0.25 秒ずつ）、重なりは採点に含めます。pyannote.metrics には、file を読んで `Annotation` を作るところから測っています。
- MeetEval の DER（md-eval-22.pl を呼ぶ）は測っていません。
- API は file の path を渡してから結果が返るまで、CLI は process の起動から結果を読み取るまでの時間です。1 回空回ししてから 5 回測った中央値です。
- machine: Intel Xeon @ 2.10GHz（cloud の VM、4 論理 core）、Linux、Python 3.13。tmolus は PR #96 の版を release build しました。

`uv run --reinstall-package tmolus tools/bench.py` で同じ表を作れます（手順は [`tools/README.md`](../../tools/README.md)）。
