# ScriptDock：macOS 用スクリプトランチャー

[English](README.md) | 日本語 | [한국어](README.ko.md) | [繁體中文](README.zh-TW.md)

sh / ps1 / npm スクリプトをプロジェクトごとに整理し、ログをリアルタイムで見ながら実行できる、軽量なオープンソースの macOS 用ランチャーです。sandbox や production などの環境を選んで実行でき、Claude Code などの AI コーディングエージェントも、付属の agent skill で同じスクリプトを実行できます。

**100% ローカルで動作：クラウドなし、アカウント不要、テレメトリなし。データは Mac の外に出ません。** 詳しくは[プライバシー](#プライバシー)をご覧ください。

![ScriptDock のメイン画面](docs/images/main.png)

- Tauri 2 + 素の HTML/JS（React などのフレームワークは不使用）
- アイドル時の CPU 使用率はほぼ 0：ポーリングもファイル監視もせず、出力は 80 ms ごとにまとめて更新
- ログはスクリプトごとに最大 3000 行まで保持するため、メモリ使用量が増え続けません
- 各スクリプトは独立したプロセスグループで動くため、「停止」で子プロセスも一緒に終了します
- アプリを終了すると、実行中のスクリプトはすべて停止します

## こんなときに

- 複数のリポジトリに散らばった開発サーバー、ビルド、デプロイ、マイグレーションのスクリプトを 1 つのウィンドウで管理したい
- 同じスクリプトを、変数の異なる複数の環境で実行する
- パラメータの値を表示させずに、保存済みのスクリプトをコーディングエージェントに実行させたい

定期実行ツールや CI システムではありません。対応 OS は macOS 11 以降のみです。ビルド済みのダウンロードはまだないため、ソースからビルドします。

## ビルド（最初の 1 回だけ）

```bash
# 1. ツールチェーン（インストール済みのものは省略可。npm には Node.js が必要）
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# 2. ビルド
git clone https://github.com/0xyu/script-dock.git
cd script-dock
./build.sh
```

`build.sh` はツールチェーンを確認し、npm の依存パッケージをインストールしてアプリをビルドします。完成したアプリは `src-tauri/target/release/bundle/macos/ScriptDock.app` にあります。「アプリケーション」フォルダにドラッグしてください。

開発時は、最初に一度 `npm install` を実行し、その後は `npm run dev` を使います。

## 設定

初回起動時に、サンプル入りの `~/.config/script-dock/config.yaml` が作成されます。
旧名称の Script Manager を使っていて、新しい設定ファイルがまだない場合は、引き続き `~/.config/script-manager/config.yaml` を使います。

左下の「設定ファイルを編集」で開き、編集後に ⌘R を押すと再読み込みします。

```yaml
projects:
  - name: my-web
    cwd: ~/code/my-web
    npm: true                 # package.json の scripts を一覧表示（npm/pnpm/yarn/bun は lockfile で判定）
    env:
      NODE_ENV: development
    scripts:
      - name: Dev server
        cmd: npm run dev      # 1 行のシェルコマンド
      - name: Deploy prod
        file: ./scripts/deploy.sh   # スクリプトファイル（cwd からの相対パス）
        args: [production]
        confirm: true         # 誤操作防止のため、2 回クリックで実行
      - name: Build (PowerShell)
        file: ./build.ps1     # 必要：brew install powershell

  - name: api
    cwd: ~/code/api
    scripts:
      - name: Start
        cmd: docker compose up
      - name: Migrate
        cmd: ./bin/migrate
        cwd: ~/code/api/tools # スクリプトごとに別のフォルダを指定可能
```

### グループ

プロジェクトのスクリプトはグループに分けて表示できます。グループ名をクリックすると折りたたみ / 展開します（折りたたんでも、実行中のスクリプト数は表示されます）。

```
shop        ▾
  start:dev
  deploy
admin       ▾
  ...
```

```yaml
projects:
  - name: work
    cwd: ~/code
    groups:
      - name: shop
        cwd: ./shop           # 任意。プロジェクトのフォルダからの相対パス。既定はプロジェクトの cwd
        env: { PORT: "47821" } # 任意。プロジェクトの env に追加
        scripts:
          - name: start:dev
            cmd: npm run start:dev
          - name: deploy
            file: ./scripts/deploy.sh
            confirm: true
      - name: admin
        cwd: ./admin
        npm: true             # このグループに admin/package.json の scripts を一覧表示
    scripts:
      - name: 単独のスクリプトもグループに追加可能
        cmd: echo hi
        group: shop           # 省略記法：スクリプトに直接 group を書く
```

`file:` は拡張子でインタープリタを選びます：`.sh/.bash` → bash、`.zsh` → zsh、`.ps1` → pwsh、`.py` → python3、`.js` → node。その他のファイルは直接実行します（`chmod +x` が必要）。

任意のグローバル設定 `shell: /bin/zsh` で、`cmd:` を実行するシェルを指定できます（既定は `$SHELL`）。

### 環境

環境とは、sandbox や production のような名前を付けた既定パラメータのセットです。プロジェクトに紐付けると、そのプロジェクトのスクリプトを実行するときに選択できます。

![ScriptDock の環境設定](docs/images/environments.png)

- 左下の「環境の管理」：環境の追加・編集・削除、既定パラメータの設定、使用するプロジェクトの選択
- 「プロジェクトを編集」でも環境を選択でき、複数ある場合は既定の環境を選べます
- 1 つの環境を複数のプロジェクトに、1 つのプロジェクトに複数の環境を紐付けられます

```yaml
environments:
  - name: sandbox
    params:
      AWS_PROFILE: my-sandbox
      PORT: "47821"           # 数値と true/false は引用符で囲む
projects:
  - name: api
    cwd: ~/code/api
    environments: [sandbox]   # 先頭の環境が最初から選択される
```

パラメータは環境変数としてスクリプトに渡されます（`$AWS_PROFILE` で参照）。同じ名前が複数の場所にある場合の優先順位は次のとおりです。
実行ダイアログでの変更 > 環境 > スクリプトの `env` > グループの `env` > プロジェクトの `env`。

各パラメータの前にあるチェックボックスで、既定で渡すかどうかを決めます。チェックのないパラメータも実行ダイアログには表示されますが、その実行でチェックを入れない限りスクリプトには渡されません。一部のスクリプトだけが必要とするシークレットに便利です。`config.yaml` では `optional` に列挙します。

```yaml
environments:
  - name: prod
    params:
      AWS_REGION: ap-southeast-1
      CLOUDFLARE_API_TOKEN: "..."
    optional: [CLOUDFLARE_API_TOKEN]   # 既定では渡さない
```

スクリプト、グループ、プロジェクトの `env` に同名のパラメータがあり、環境側にチェックがない場合は、`env` の値が使われます。

パラメータは `config.yaml` に平文で保存されるため、パスワードやキーは書かないことをおすすめします。

### 実行ダイアログ

「実行」をクリックすると、まずダイアログが開きます。今回の実行に使うパラメータ（選択した環境の既定値と、プロジェクト / グループ / スクリプトの `env`）と、コマンドライン引数（スクリプトの `args`）が表示されます。必要に応じて変更・追加・削除し、「実行」をクリックします。やめる場合は「閉じる」をクリックします。

![ScriptDock の実行ダイアログ](docs/images/run-dialog.png)

- 変更は `config.yaml` には保存されません。「このスクリプト用に記憶し、次回の実行時に使う」にチェックがあると（既定でオン）、今回の環境・パラメータ・引数が、次に同じスクリプトを実行するときに入力済みになります。前回の値には「前回」と表示されます
- チェックを外して実行すると、次回は既定値に戻ります。記憶したパラメータは、実行時と同じ環境を選んだときだけ使われます。agent skill では使われません
- 環境を切り替えると既定値が読み込み直されます。手動で追加したパラメータは残ります
- Enter = 実行、⇧Enter = 値の中で改行、Esc = 閉じる
- `confirm: true` のスクリプトは「実行」を 2 回クリックする必要があります

### アプリでプロジェクトとスクリプトを編集する

YAML を手書きする必要はありません。

- 左下の「＋ 新規プロジェクト」（⇧⌘N）：名前とフォルダを入力します（「選択…」でも選べます）。package.json の scripts を一覧表示することもできます。
  既定では、フォルダ内のすべての `.sh` ファイルをグループなしのスクリプトとして読み込みます（最大 4 階層。隠しフォルダと `node_modules` などの依存フォルダは除外）。読み込んだ後に編集・削除できます
- 右上の「スキャン」（⇧⌘R）：プロジェクトのフォルダを再度スキャンし、新しい `.sh` ファイルを追加します。
  すでに一覧にあるファイルは、名前やグループを変えていても重複して追加されません。一覧から削除したスクリプトは、ファイルが残っていれば再び追加されます。
  ファイルがなくなったスクリプトは一覧で示され、削除をクリックしたときだけ取り除かれます
- 右上の「プロジェクトを編集」：名前、フォルダ、環境変数の変更、またはスクリプトを含むプロジェクト全体の削除（2 回クリックが必要）
- 右上の「＋ 新規スクリプト」（⌘N）。グループ名にマウスを重ねて「＋」をクリックすると、そのグループに追加できます
- スクリプトにマウスを重ねて「編集」をクリックします。「削除」はダイアログの左下にあります（2 回クリックが必要）
- グループは既存のものを選ぶか、新しい名前を入力して作成します。空欄ならグループなしです
- `package.json` から読み込んだスクリプトはここでは編集できません。実行中のスクリプトは先に停止してください

注意：アプリで保存すると `config.yaml` 全体が書き直されるため、手書きのコメントは失われます。初回の保存前に、元のファイルが `config.yaml.bak` としてバックアップされます。

## プライバシー

アプリはネットワーク通信を一切行いません。保存するデータはすべて Mac 上のファイルにあります。

| データ | 場所 |
|---|---|
| プロジェクト、スクリプト、環境 | `~/.config/script-dock/config.yaml` |
| 操作履歴（有効にした場合のみ） | `~/Library/Logs/ScriptDock/audit-YYYY-MM.jsonl` |
| 操作履歴が有効かどうか | `~/Library/Application Support/ScriptDock/settings.json` |
| グループの折りたたみ、言語、記憶した実行内容（変更したパラメータの値を平文で含む） | `~/Library/WebKit/io.github.0xyu.scriptdock` |

アプリが制御できないことが 2 つあります。スクリプト自体がネットワークを使う場合があること、そして agent skill を使うと、スクリプト名、パラメータ名、スクリプトの出力がエージェントとそのモデルの提供元に見えることです。

### 操作履歴

初回起動時に、スクリプトの実行と変更の履歴を残すかどうかを確認します。「有効にする」を選ばない限り、何も記録されません。左下の「操作履歴」から、最新 500 件の履歴を表示し、操作者を「人」（アプリでの操作）または「Agent」（agent skill 経由の操作）で絞り込めます。有効 / 無効の切り替え、フォルダを開く操作、履歴の消去もできます。

> ⚠️ **履歴は失われる可能性があります。** 履歴はシステムのログフォルダに保存されます。macOS やクリーンアップツールによって削除されることがあり、復元はできません。長期間残したい場合は、ご自身でバックアップしてください。

- 記録する内容：スクリプトの開始・停止・終了（時刻、プロジェクト、スクリプト、環境、パラメータ名、終了コード、所要時間）と、アプリでのプロジェクト・スクリプト・環境の追加・変更・削除
- 記録しない内容：パラメータの値、コマンド、引数、スクリプトの出力、`config.yaml` を手動で編集した内容
- agent skill による操作には `"source":"agent"` が付きます。その実行については開始のみを記録し、終了コードと所要時間は記録しません
- アプリの終了時に実行中だったスクリプトは停止として記録されます（`"reason":"app_quit"`）。終了の記録が残らない場合があります
- 月ごとに 1 ファイル、1 行に 1 つの JSON オブジェクトで、自分のユーザーアカウントだけが読み取れます。アプリが自動で削除することはありません

```json
{"time":"2026-12-27T18:09:00+08:00","source":"app","action":"script.start","project":"api","script":"Deploy","environment":"sandbox","params":["AWS_PROFILE"],"pid":4321}
```

## Agent skill（Claude Code などのエージェントから ScriptDock を使う）

`skills/script-dock` は agent skill です。これを使うと、Claude Code などのコーディングエージェントがプロジェクトの一覧表示、環境を指定したスクリプトの実行、スクリプトや機密でないパラメータの追加を行えます。表示するのはパラメータ名だけで、値は表示しません。

次のいずれかの方法でインストールします。Claude Code のプラグインとして：

```
/plugin marketplace add 0xyu/script-dock
/plugin install script-dock@script-dock
```

Claude Code、Codex、Cursor などで、[skills CLI](https://github.com/vercel-labs/skills) を使って：

```bash
npx skills add 0xyu/script-dock -g
```

Claude Code に手動で入れる場合は、このリポジトリのフォルダで次を実行します（更新時も同じ）。

```bash
mkdir -p ~/.claude/skills && cp -R skills/script-dock ~/.claude/skills/
```

その後、新しいセッションを開始して `/script-dock`（プラグインの場合は `/script-dock:script-dock`）と入力するか、「script-dock でプロジェクトを一覧表示して」と伝えます。
特定のプロジェクトだけで使う場合は、そのプロジェクトの `.claude/skills/` にコピーします。macOS に付属する `/usr/bin/ruby` を使うため、ほかに必要なものはありません。

## 言語

アプリは英語（既定）、簡体字中国語、繁体字中国語、日本語、韓国語に対応しています。左下のメニューで切り替えると、選択が記憶されます。

言語を追加するには、`src-tauri/locales/en.json` をコピーしてテキストを翻訳し、そのファイルを `src-tauri/src/lib.rs` の `LOCALES` に追加します。翻訳のないテキストは英語で表示されます。`cargo test` は、すべての言語に抜けがないかを確認します。

## ショートカット

| キー | 動作 |
|---|---|
| ⌘K | 全プロジェクトのスクリプトを検索。Enter で実行ダイアログを開く、または実行中のスクリプトを停止 |
| ⌘R | 設定を再読み込み |
| ⇧⌘R | プロジェクトのフォルダをスキャンし、新しいスクリプトを追加 |
| ⌘E | 設定ファイルを編集 |
| ⌘N | 新規スクリプト |
| ⇧⌘N | 新規プロジェクト |
| ⌘1…9 | プロジェクトを切り替え |
| スクリプトをダブルクリック | 実行ダイアログを開く |

## 補足

- 起動時にログインシェルの環境（PATH、nvm、pyenv、export した変数）を一度読み込むため、スクリプトはターミナルと同じように動作します。`.zshrc` を変更した後は、アプリを再起動してください。
- スクリプトは対話入力（stdin）に対応していません。途中で y/n を尋ねるコマンドには、`-y` などの非対話用オプションを付けてください。デプロイ前に確認したい場合は `confirm: true` を使います。
- 「停止」は SIGINT（Ctrl+C と同じ）→ 2.5 秒後に SIGTERM → さらに 2.5 秒後に SIGKILL を送ります。

## ライセンス

[MIT](LICENSE)
