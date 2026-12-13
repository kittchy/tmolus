# DER と JER（話者分離）

0.2.0 から使えます。`speaker`、`start_time`、`end_time` があれば、`words` は要りません。RTTM も入力にできます。

```python
result = tmolus.evaluate(ref, hyp, metrics=["der"], der_collar_width=0.5)
print(result["der"])  # DerScore(rate=..., miss=..., false_alarm=..., confusion=..., total=...)
```

```sh
tmolus score ref.seglst.json hyp.seglst.json --metrics der --der-collar-width 0.5
```

`report` も同じ option を受け、miss・false alarm・confusion の位置を timeline に描きます（[使い方](usage.md#cli)）。

- miss、false alarm、confusion、total は「話者 × 秒」です。2 人が同時に話した 1 秒は 2 秒と数えます。
- 時間は frame に区切らず、発話の端の時刻で厳密に足します。
- 話者の対応は、重なった時間の合計が最大になる 1 対 1 の対応です（pyannote.metrics と同じ）。
- `--der-overlap exclude`（Python は `der_overlap="exclude"`）で、ref の発話が重なる時間を採点から外します。同じ話者の発話どうしの重なりも外します（pyannote.metrics の `skip_overlap=True` と同じ）。

collar の意味は、ツールによって 2 倍違います。tmolus は pyannote.metrics と同じく、境界を中心とした**全幅**の秒数を取ります。

| 外す幅 | tmolus | pyannote.metrics | md-eval |
| --- | --- | --- | --- |
| 境界の前後 0.25 秒ずつ | `der_collar_width=0.5` | `collar=0.5` | `-c 0.25` |

話者の対応は、collar と重なりを外した後の範囲で決めます（pyannote.metrics と同じ）。md-eval は外す前の範囲で決めるので、対応が入れ替わる入力では数字がずれることがあります。

同じ話者の発話どうしが重なる入力（読み込み時に警告が出ます）では、重なった時間を発話の数だけ数えます（pyannote.metrics と同じ。md-eval は 1 回と数えます）。`exclude` のときはその時間を外します。

長さ 0 の発話は無視します（pyannote.metrics と同じ）。md-eval は、その境界にも collar を作ります。

## 評価区間（UEM）

`--uem`（Python は `uem=`）に評価区間を渡すと、その区間だけを採点します。区間の外にかかる発話は、区間の端で切って数えます。

```sh
tmolus score ref.rttm hyp.rttm --metrics der --uem eval.uem
```

```python
result = tmolus.evaluate(
    ref, hyp, metrics=["der"], uem={"ES2004a": [(0.0, 600.0), (620.0, 1049.72)]}
)
```

- UEM の file は `<file> <channel> <begin> <end>` を 1 行 1 区間で書きます。1 つの session に複数の行を書けます（重なる区間は error）。
- 1 列目は session の id とそのまま比べます。md-eval のように file 名の一部を削ることはしません。
- UEM が無いとき、または UEM に無い session は、ref と hyp の発話のうち最も早い始まりから最も遅い終わりまでを採点します（pyannote.metrics、dscore と同じ）。UEM に無い session と、ref に無い UEM の session は警告を出します。
- md-eval は UEM が無いと ref の発話の範囲だけを採点するので、ref の範囲の外にある hyp の発話を false alarm に数えません。md-eval と比べるときは、両方に同じ UEM を渡してください。
- UEM は DER と JER だけに効きます。どちらも選ばずに渡すと error です。

signature には全幅と片側の両方と、評価区間の取り方（UEM を渡したら `uem=given`、無ければ `uem=extent`）を出します（例: `DER | collar=0.50s(±0.25s) | overlap=include | uem=extent | tmolus 0.2.0`）。

## JER

main の版で使えます（0.2.0 には入っていません）。JER（Jaccard error rate）は ref の話者ごとの誤り率を平均するので、発話の少ない話者の誤りが、よく話す話者に埋もれません。pyannote.metrics 4.3.0 の `JaccardErrorRate` に合わせています。

```python
result = tmolus.evaluate(ref, hyp, metrics=["der", "jer"], der_collar_width=0.5)
print(result["jer"])  # JerScore(rate=..., speaker_count=...)
print(result.sessions[0]["jer"]["speakers"])  # reference, hypothesis, rate, ...
```

```sh
tmolus score ref.rttm hyp.rttm --metrics der,jer --der-collar-width 0.5
```

- ref の話者ごとの率は (union − intersection) / union です。intersection は ref の話者と対応した hyp の話者がどちらも話している時間、union は少なくとも一方が話している時間です。
- `--der-collar-width`、`--der-overlap`、`--uem` は JER にも効きます。話者の対応は DER と同じです。
- 対応する hyp の話者がいない ref の話者の率は 1 です。余った hyp の話者は数えません。
- 同じ話者の発話どうしの重なりは 1 回だけ数えます（pyannote.metrics と同じ。DER とは違います）。
- 全体の値は、全 session の ref の話者をまとめて平均します。ref の話者がいない session の率は無し（`None`）です。pyannote.metrics はここで 1 を返します。
- 重なった時間がちょうど同じ話者の組が 2 つあると、pyannote.metrics は float の丸めで片方を選ぶので、tmolus と値がずれることがあります。
