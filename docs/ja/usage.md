# 使い方

下の例は、repo の [`examples/`](../../examples) にある 2 session の入力で動きます。
`mtg-001` は、hyp が 3 つ目の発話（A の「資料は送ります」）を別の話者 `spk1` にしている例です。文字はほぼ合っているので CER は低く、話者の取り違えで cpCER が上がります。

## Python

```python
import tmolus

result = tmolus.evaluate(
    "examples/ref.seglst.json",
    "examples/hyp.seglst.json",
    metrics=["cer", "cpcer"],
)
print(result["cpcer"].rate)  # 0.3114754098360656（全体の値）
print(result["cpcer"].signature)  # cpCER | tok=char | norm=none | tmolus 0.3.1
for s in result.sessions:  # session ごとの内訳
    print(s["session_id"], s["cpcer"]["rate"], s["cpcer"]["assignment"])
print(result.warnings)  # 採点は続けたが知らせたい事柄（str の list）

tmolus.cer("きょうはいい天気", "きょうはいい天気だ")
# Score(rate=0.125, errors=1, n=8, substitutions=0, deletions=0, insertions=1)
```

- `evaluate` の `metrics` に選べるのは `"wer"`、`"cer"`、`"cpwer"`、`"cpcer"`、`"tcpwer"`、`"tcpcer"`、`"orcwer"`、`"orccer"`、`"greedy-orcwer"`、`"greedy-orccer"`、`"der"`、`"jer"` です。tcp 系には `collar` が要ります（[下](#時刻を見る指標tcpwer--tcpcer)）。ORC-WER は[下](#話者の名前を見ない採点orc-wer)にあります。DER と JER は [DER と JER](der.md) にあります。
- 全体の値（`result["cpcer"]`）は、全 session の件数を足してから割った率です。
- 話者の対応（ref の話者 → hyp の話者）は、`sessions` の cp 系の内訳にだけ載ります。`unmatched_ref`、`unmatched_hyp` は相手のいない話者です。
- `result.to_dict()` は `{"metrics", "sessions", "warnings"}` の `dict` を、`result.to_json()` は同じ中身の JSON を返します。
- ref の token 数が 0 のとき、`rate` は `None` です（件数は返します）。

入力には、file の path のほかに、`tmolus.load()` で読んだ `Segments`、SegLST と同じ形の `list[dict]`、session の id と文字列の `dict` も渡せます。

```python
tmolus.evaluate({"s1": "a b c"}, {"s1": "a x c"}, metrics=["wer"])["wer"].rate  # 0.333…
```

誤りの位置は `align()` で取り出せます。

```python
alignments = tmolus.align("examples/ref.seglst.json", "examples/hyp.seglst.json", metric="cpcer")
a = alignments[0]
print(a.session_id, a.assignment)  # mtg-001 {'A': 'spk0', 'B': 'spk1'}
print(next(op for op in a.ops if op["op"] != "match"))  # 最初の誤り
# {'op': 'sub', 'ref': [0, 14], 'hyp': [0, 14], 'ref_token': 'っ', 'hyp_token': 'か'}
```

`ref` と `hyp` の組は、session の中での segment の番号（入力の順）と、その segment の中での token の番号です。形式の詳細は [DD 8 章](../dd.html#align-json) にあります。

## CLI

```console
$ tmolus score examples/ref.seglst.json examples/hyp.seglst.json --metrics cer,cpcer
metric    rate  errors   n  sub  del  ins
cer      8.20%       5  61    2    2    1
cpcer   31.15%      19  61    2    9    8

cer    CER | tok=char | norm=none | tmolus 0.3.1
cpcer  cpCER | tok=char | norm=none | tmolus 0.3.1
```

`--per-session` で session ごとの行も出ます。`--format json` で JSON になります。

```console
$ tmolus align examples/ref.seglst.json examples/hyp.seglst.json --metric cpcer --only-errors
mtg-001   cpCER 55.2%   (S 1 / D 8 / I 7 / N 29)
 0.0s A     来週の定例って何時からでした[っ→か][-け-]
 5.3s A     [-資料は送ります-]
 5.4s spk1  {+資料は送ります+}

mtg-002   cpCER 9.4%   (S 1 / D 1 / I 1 / N 32)
 0.0s C  [t→T]hebudgetisready{+.+}
 2.6s D  great[-,-]sendittome

cpCER | tok=char | norm=none | tmolus 0.3.1
```

`[a→b]` は置換、`[-a-]` は削除、`{+a+}` は挿入です。`--session` で 1 session だけ、`--format json` で JSON を出します。

```console
$ tmolus report examples/ref.seglst.json examples/hyp.seglst.json --metric cpcer -o report.html
```

`report` は、session 一覧、よく間違える組み合わせ、timeline、alignment を 1 つの HTML file に出します。timeline は話者ごとの行に発話を並べ、DER の miss・false alarm・confusion を帯で重ねます。話者と時刻がすべての発話にあるときだけ出し、DER の設定は `score` と同じ `--der-collar-width`、`--der-overlap`、`--uem` で渡します。file を開くだけで見られ、外部への通信はしません。segment に `audio_path` があれば、HTML の場所からの相対 path として発話の区間を再生します。`http://` などの URL の `audio_path` は、外部への通信になるので使いません。音声が開けないときは、画面に file を drop できます。音声があれば、timeline の発話や帯を押すとそこから再生し、再生位置に縦線を引きます。画面の文言は英語で、`--language ja`（Python は `language="ja"`）で日本語になります。Python では `tmolus.report(ref, hyp, metric="cpcer")` が同じ HTML を文字列で返します。

```console
$ tmolus report ref.seglst.json hyp_a.seglst.json hyp_b.seglst.json --metric cpcer -o compare.html
```

hyp を 2 つ渡すと、2 つを比べる HTML になります。片方だけが間違えた箇所に絞り込め、誤り率の差（B − A）と信頼区間も出します。Python では `hyp_b=` に渡します。比べる HTML には timeline を出しません。

```console
$ tmolus report ref.seglst.json hyp.seglst.json --metric cpcer -o report.html --embed-audio errors
```

`--embed-audio errors`（Python は `embed_audio="errors"`）を付けると、誤りを含む発話と DER の誤りの区間だけを WAV から切り出して HTML に埋め込みます。HTML 1 つを渡せば、相手は音声 file なしで誤りを聞けます。`audio_path` は `-o` の folder からの相対 path として探します。Python では `audio_dir=` に基準の folder を渡します（省略すると今の作業 folder）。読めるのは PCM か float の WAV だけで、音声が読めないときは error になります。16 kHz mono なら、埋め込む区間 1 分ぶんで HTML が約 2.6 MB 増えます。

```console
$ tmolus convert examples/ref.seglst.json ref.jsonl
```

`convert` は SegLST と JSONL を相互に変換します。読み込み時と同じ検証を通します。

## 時刻を見る指標（tcpWER / tcpCER）

tcpWER と tcpCER は、cpWER と cpCER に「時刻が重ならない ref と hyp の token は、一致や置換として結ばない」という規則を足した指標です。`speaker`、`start_time`、`end_time` が要り、`--collar`（Python は `collar=`）の指定は必須です。

```console
$ tmolus score examples/ref.seglst.json examples/hyp.seglst.json --metrics cpcer,tcpcer --collar 5
metric    rate  errors   n  sub  del  ins
cpcer   31.15%      19  61    2    9    8
tcpcer  31.15%      19  61    2    9    8

cpcer   cpCER | tok=char | norm=none | tmolus 0.3.1
tcpcer  tcpCER | tok=char | norm=none | collar=5.0s | timing=ref:segment,hyp:segment | tmolus 0.3.1
```

token の時刻は MeetEval の既定と同じ方法で推定します。[単語ごとの時刻](formats.md#単語ごとの時刻)を持つ segment では、その値を使います。

| 側 | token の時刻（推定） | token の時刻（単語ごとの時刻あり） |
| --- | --- | --- |
| ref | 発話の区間を token の文字数に比例して分けた区間 | 単語の区間 |
| hyp | 同じ方法で分けた区間の中心の 1 点を、前後に collar 秒広げた範囲 | 単語の区間を、前後に collar 秒広げた範囲 |

- tcpWER の件数は MeetEval 0.4.3 の tcpWER と一致します。MeetEval に tcpCER は無く、tcpCER は区間を 1 文字ずつ等分します。
- `--collar` は tcp 系の指標にだけ効きます。DER は `--der-collar-width` を使います。
- signature の `timing` は、側ごとに時刻を推定したか（`segment`）、単語ごとの時刻を使ったか（`word`）、混ざっているか（`mixed`。MeetEval では再現できません）を示します。

## 話者の名前を見ない採点（ORC-WER）

ORC-WER は ref の話者を見ず、ref の発話ごとに hyp の話者を 1 人選び、誤りが最も少なくなる割り当てで比べます。話者の取り違えは誤りにならないので、cpWER との差が話者の割り当てによる誤りの量になります。`mtg-001` では 3 つ目の発話が `spk1` に割り当てられ、cpCER より低くなります。

```console
$ tmolus score examples/ref.seglst.json examples/hyp.seglst.json --metrics cpcer,orccer,greedy-orccer
metric           rate  errors   n  sub  del  ins
cpcer          31.15%      19  61    2    9    8
orccer          8.20%       5  61    2    2    1
greedy-orccer   8.20%       5  61    2    2    1

cpcer          cpCER | tok=char | norm=none | tmolus 0.3.1
orccer         orcCER | tok=char | norm=none | tmolus 0.3.1
greedy-orccer  greedy-orcCER | tok=char | norm=none | tmolus 0.3.1
```

| 指標 | 割り当て | 計算量 |
| --- | --- | --- |
| `orcwer`、`orccer` | 誤りが最も少ない割り当て（MeetEval の `orcwer` と同じ） | hyp の話者ごとの token 数の積で増える。hyp の話者が 3 人以上だと計算できないことが多く、表が 1 億セルを超えると error を返す |
| `greedy-orcwer`、`greedy-orccer` | cpWER の対応から始め、誤りが減る限り発話を動かす（MeetEval の `greedy_orcwer` と同じ）。誤りは `orcwer` より多くなることがある | cpWER と同じくらい。AMI ES2004a（17 分、hyp の話者 4 人）で約 0.1 秒 |

session ごとの内訳には、ref の segment ごとの hyp の話者 `segment_assignment` が入力の順に載ります。token の無い segment は `None`（JSON では `null`）です。

```python
result = tmolus.evaluate("examples/ref.seglst.json", "examples/hyp.seglst.json", metrics=["orccer"])
result.sessions[0]["orccer"]["segment_assignment"]  # ['spk0', 'spk1', 'spk1']
```

## 信頼区間と 2 つのモデルの比較

誤り率がどのくらい揺れうるかは、session を重複ありで選び直す bootstrap で見積もります。区間は percentile 法で取り、既定は 95%・乱数の種 12345 です。同じ種なら同じ区間が出ます。session が 1 つしかないときは区間を出さず、警告を返します。

`score` は `--bootstrap N` を付けたときだけ区間を出します。Python は `evaluate(..., bootstrap=N)` で、`result["cpcer"].interval` が `(low, high)` になります。

```console
$ tmolus score examples/ref.seglst.json examples/hyp.seglst.json --metrics cpcer --bootstrap 1000
metric    rate               ci  errors   n  sub  del  ins
cpcer   31.15%  [9.38%, 55.17%]      19  61    2    9    8

cpcer  cpCER | tok=char | norm=none | tmolus 0.3.1
ci: percentile bootstrap over sessions, confidence=0.95, resamples=1000, seed=12345
```

2 つのモデルを比べるときは `compare` を使います。同じ session の組を両方の hyp に使い（対応のある bootstrap）、誤り率の差 B − A の区間を出します。区間が 0 をまたがなければ、その差は偶然とは言いにくい差です。下の例は、説明のため hyp B に ref そのものを渡しています。

```console
$ tmolus compare examples/ref.seglst.json examples/hyp.seglst.json examples/ref.seglst.json --metrics cpcer
metric   hyp A  hyp B     B - A           ci (B - A)
cpcer   31.15%  0.00%  -31.15pt  [-55.17pt, -9.38pt]

cpcer  cpCER | tok=char | norm=none | tmolus 0.3.1
ci: paired percentile bootstrap over sessions, confidence=0.95, resamples=1000, seed=12345
```

```python
comparison = tmolus.compare("ref.stm", "model_a.stm", "model_b.stm", metrics=["cpwer"])
d = comparison["cpwer"]
print(d.difference, d.interval)  # B − A と、その 95% 区間
```

`compare` は既定で 1000 回選び直します（`--bootstrap` / `bootstrap=` で変えられます）。ref にあって片方の hyp に無い session は、その hyp を空として採点し、`hyp A:` か `hyp B:` を付けて警告します。
