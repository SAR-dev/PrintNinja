# ⚡ テンプレートと自動化

> **対象者：** 自分でテンプレートを作りたい方、スクリプト・レジ・Web ページから印刷したい方
> **読後わかること：** テンプレートとプレースホルダーの仕組み、ローカル REST API での印刷、リンクからの印刷

印刷自体にこれらは不要です。より細かく制御したいときのためにあります。

## 🎨 テンプレートをデザインする

**ドキュメントテンプレート** は、データが入る `&#123;&#123;placeholders&#125;&#125;` と用紙サイズを持つ HTML です。（サーマルプリンター向けのラベルテンプレートはキャンバスに描画します — [ラベル](./FEATURES.md#-labels) を参照。）次の完全な例は 80 mm ロール紙に小さな荷札を印刷します：

```html
<body class="p-2 text-xs font-sans">
  <p class="uppercase tracking-widest text-slate-500">PrintNinja Post</p>
  <h1 class="text-lg font-bold">To: &#123;&#123;customer.name&#125;&#125;</h1>
  <p>&#123;&#123;customer.address&#125;&#125;, &#123;&#123;customer.city&#125;&#125; &#123;&#123;customer.zip&#125;&#125;</p>
  &#123;&#123;barcode "code128" order.tracking width=60 text=false&#125;&#125;
  <p class="font-mono">&#123;&#123;order.tracking&#125;&#125;</p>
</body>
```

データは次の JSON です：

```json
{
  "customer": { "name": "John Doe", "address": "45 Oak Lane, Apt 2", "city": "Gulshan", "zip": "1212" },
  "order": { "tracking": "PN-7X9K-4242-BD" }
}
```

覚えておくべき 3 点：

- **`&#123;&#123;dotted.paths&#125;&#125;` は文字を出力します。** ネストしたキーをたどり（`&#123;&#123;customer.name&#125;&#125;`）、`&#123;&#123;#each order.items&#125;&#125;...&#123;&#123;/each&#125;&#125;` はリストの要素ごとにブロックを繰り返します。`currency`、`date`、`upper`、`lower`、`number`、`padLeft` などのヘルパーも使えます。
- **`&#123;&#123;barcode&#125;&#125;` はバーコードを描きます。** `&#123;&#123;barcode "code128" order.tracking&#125;&#125;` はデータからインライン画像を作るため、画像ファイルは不要です。QR コードも `"qrcode"` で同じように使えます。
- **ページサイズが用紙です。** ロール紙ならページ設定で幅 80 mm（4×6 ラベルなら 102 × 152 mm）にします。プレビューはまさにそのサイズを表示します。`p-2` や `font-bold` のような Tailwind クラスも使え、印刷結果に反映されます。印刷時にネットワークで取得できないもの（リモート画像、Web フォント）は読み込まれないため、`data:` リンクとして埋め込んでください。

新しいドキュメントテンプレートは既製のサンプル（レシート、納品書、請求書、配送ラベル、厨房伝票、白紙）から始まるので、常に編集できる実物があります。ラベルテンプレートはキャンバス上に配置する白紙のラベルから始まります。

## 🤖 印刷を自動化する

PrintNinja はローカル REST API を動かしているため、同じ PC 上のスクリプト、レジ、バックオフィスシステムから印刷できます。既定のアドレスは `127.0.0.1:17717` です。ポートは **自動化 → API サーバー** で変更できます。

```bash
curl -X POST http://127.0.0.1:17717/v1/print \
  -H "Content-Type: application/json" \
  -H "Idempotency-Key: order-1042" \
  -d '{
        "template": "Receipt",
        "printer": "Front Desk",
        "data": { "order": { "id": "1042", "total": 18.5 } },
        "settings": { "copies": 2 }
      }'
```

- **API キーは不要。** PC 自身からの呼び出しはそのまま通ります。ネットワーク上の他の端末は PC とペアリングし、独自の端末トークンを提示する必要があります。
- **安全な再試行。** 同じ `Idempotency-Key` を再送しても 2 部印刷されません。
- **正直な応答。** レスポンスは実際の結果（印刷された、またはその理由）を返します。`GET /v1/jobs/{id}` で任意のジョブを追跡でき、再試行やキャンセルもできます。
- **ドキュメントとラベルのジョブは分離されています。** `"format": "html"` または `"format": "scene"` を指定できます。省略するとテンプレート側の種類を使います。テンプレートと一致しない要求は、壊れた印刷の代わりに `track_mismatch` エラーで拒否されます。ラベルジョブの `data` はレコードのリストにでき、各レコードが 1 枚のラベルとして印刷されます。
- **コールバック。** 印刷要求に `"callback_url": "https://..."` を追加すると、ジョブ終了時に結果（`print.succeeded` または `print.failed`）を POST し、失敗時は数回再試行します。`https` アドレスのみ受け付けます（プライベートホストはオプトイン時のみ）。共有シークレットを設定すると `X-PrintNinja-Signature` ヘッダーで署名されます。設定は [`ENV.md`](../ENV.md) の `PRINTNINJA_CALLBACK_*` を参照してください。
- **観測可能。** ヘルスチェック、メトリクス（JSON と Prometheus）、`/v1/openapi.json` のライブ OpenAPI ドキュメント。
- **アプリで試す。** **自動化 → API を試す** でテスト要求を送れます（デスクトップアプリのみ）。

### 各入口の関係

```mermaid
flowchart LR
    SCRIPT["スクリプト · レジ · バックオフィス"] -->|"POST /v1/print"| API["ローカル REST API"]
    REMOTE["他の端末"] -->|"端末トークン"| API
    LINK["Web ページのリンク"] -->|"printninja://print?"| GATE{"信頼できるソース?"}
    GATE -->|はい| CORE
    GATE -->|いいえ| CONFIRM["確認画面"]
    CONFIRM --> CORE
    UI["印刷画面 · 再印刷"] --> CORE["単一の印刷パイプライン"]
    API --> CORE
    CORE --> CB["任意の HTTPS コールバック<br/>print.succeeded / print.failed"]
```

4 つの入口はすべて同じパイプラインを通るため、冪等キー、安全な再試行、
正直な結果はどこでも同じように働きます。

## 🔗 ディープリンク

ディープリンクは Web ページのリンクやボタンから印刷します：

```
printninja://print?template=My+Receipt&printer=Desk&copies=2
```

その他のオプション：`url`（データリンク）、`data`（ラベルジョブのレコード）、`format`（`html` または `scene`）、`test=1`、`orientation`、`fit`、`preset`。信頼していないソースからのリンクは最初に確認を求めます。信頼済みソースは **自動化 → ディープリンク** で管理します。

## 📚 さらに詳しく

- [アーキテクチャ](./ARCHITECTURE.md) — 印刷がデータから用紙へ至るまで
- [キューと履歴](../architecture/QUEUE_AND_HISTORY.md) — キュー、時間計測、メトリクス、コールバック
- [用語集](./GLOSSARY.md) — このページの用語の平易な意味

[⬅️ 目次に戻る](./index.md)
