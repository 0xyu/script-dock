# ScriptDock：macOS 腳本啟動器

[English](README.md) | [日本語](README.ja.md) | [한국어](README.ko.md) | 繁體中文

輕量的開源 macOS 腳本啟動器：依專案管理 sh / ps1 / npm 腳本，選擇 sandbox、production 等環境執行，並即時查看日誌。Claude Code 等 AI 程式開發 agent 也能透過內附的 agent skill 執行同一批腳本。

**100% 在本機執行：沒有雲端、不需帳號、不做任何遙測。資料都留在你的 Mac 上。** 詳見[隱私](#隱私)。

![ScriptDock 主畫面](docs/images/main.png)

- Tauri 2 + 原生 HTML/JS（沒有 React 之類的框架）
- 閒置時 CPU 使用率接近 0：不輪詢、不監看檔案，輸出每 80 ms 批次更新一次
- 每個腳本最多保留 3000 行日誌，記憶體用量不會持續增加
- 每個腳本都在獨立的行程群組中執行，按「停止」會一併結束它啟動的子行程
- 結束 App 時，所有還在執行的腳本都會停止

## 適合的情況

- 開發伺服器、建置、部署、資料庫遷移等腳本散落在多個 repository，想集中在一個視窗管理
- 同一個腳本要在多個環境執行，每個環境的變數不同
- 想讓 AI 程式開發 agent 執行已儲存的腳本，又不顯示參數值

它不是排程工具或 CI 系統，只支援 macOS 11 以上版本；目前沒有預先建置的下載檔，需要從原始碼建置。

## 建置（只需要做一次）

```bash
# 1. 工具鏈（已安裝的可略過；npm 需要 Node.js）
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# 2. 建置
git clone https://github.com/0xyu/script-dock.git
cd script-dock
./build.sh
```

`build.sh` 會檢查工具鏈、安裝 npm 相依套件並建置 App。產物位於 `src-tauri/target/release/bundle/macos/ScriptDock.app`，把它拖進「應用程式」即可。

開發時先執行一次 `npm install`，之後使用 `npm run dev`。

## 設定

第一次啟動時會建立 `~/.config/script-dock/config.yaml`，裡面附有範例。
如果你用過舊名稱 Script Manager 的版本，而且還沒有新的設定檔，App 會繼續使用 `~/.config/script-manager/config.yaml`。

點左下角「編輯設定檔」開啟，改完按 ⌘R 重新載入。

```yaml
projects:
  - name: my-web
    cwd: ~/code/my-web
    npm: true                 # 列出 package.json 裡的 scripts（依 lockfile 選擇 npm/pnpm/yarn/bun）
    env:
      NODE_ENV: development
    scripts:
      - name: Dev server
        cmd: npm run dev      # 一行 shell 指令
      - name: Deploy prod
        file: ./scripts/deploy.sh   # 腳本檔案，相對於 cwd
        args: [production]
        confirm: true         # 要點兩次才會執行，避免誤觸
      - name: Build (PowerShell)
        file: ./build.ps1     # 需要：brew install powershell

  - name: api
    cwd: ~/code/api
    scripts:
      - name: Start
        cmd: docker compose up
      - name: Migrate
        cmd: ./bin/migrate
        cwd: ~/code/api/tools # 單一腳本可以使用其他資料夾
```

### 群組

專案裡的腳本可以分組顯示。點群組名稱可以收合或展開（收合時仍會顯示群組裡有幾個腳本正在執行）：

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
        cwd: ./shop           # 選填，相對於專案資料夾；預設使用專案的 cwd
        env: { PORT: "47821" } # 選填，疊加在專案的 env 上
        scripts:
          - name: start:dev
            cmd: npm run start:dev
          - name: deploy
            file: ./scripts/deploy.sh
            confirm: true
      - name: admin
        cwd: ./admin
        npm: true             # 這個群組會列出 admin/package.json 裡的 scripts
    scripts:
      - name: 單一腳本也能加入群組
        cmd: echo hi
        group: shop           # 簡寫：直接在腳本上寫 group
```

`file:` 會依副檔名選擇直譯器：`.sh/.bash` → bash、`.zsh` → zsh、`.ps1` → pwsh、`.py` → python3、`.js` → node。其他檔案會直接執行（需要 `chmod +x`）。

選填的全域設定 `shell: /bin/zsh` 用來指定執行 `cmd:` 的 shell（預設為你的 `$SHELL`）。

### 環境

環境是一組有名稱的預設參數，例如 sandbox 或 production。綁定到專案後，執行該專案的腳本時就可以選用。

![ScriptDock 環境設定](docs/images/environments.png)

- 左下角「環境管理」：新增、編輯和刪除環境，設定預設參數，並勾選要使用它的專案
- 「編輯專案」裡也可以勾選環境；有多個環境時，可以選擇預設的那一個
- 一個環境可以綁定多個專案，一個專案也可以綁定多個環境

```yaml
environments:
  - name: sandbox
    params:
      AWS_PROFILE: my-sandbox
      PORT: "47821"           # 數字和 true/false 要加引號
projects:
  - name: api
    cwd: ~/code/api
    environments: [sandbox]   # 第一個會預先選取
```

參數會以環境變數的形式傳給腳本（用 `$AWS_PROFILE` 讀取）。同一個名稱在多處設定時，優先順序為：
執行對話框裡的修改 > 環境 > 腳本 `env` > 群組 `env` > 專案 `env`。

每個參數前面的勾選框決定是否預設帶入。未勾選的參數仍會列在執行對話框裡，但不會傳給腳本，除非你在該次執行時勾選。這適合只有少數腳本才需要的密鑰。在 `config.yaml` 裡，它們列在 `optional` 底下：

```yaml
environments:
  - name: prod
    params:
      AWS_REGION: ap-southeast-1
      CLOUDFLARE_API_TOKEN: "..."
    optional: [CLOUDFLARE_API_TOKEN]   # 預設不帶入
```

如果腳本、群組或專案的 `env` 裡有同名參數，而環境裡的那個沒有勾選，就會使用 `env` 裡的值。

參數以純文字儲存在 `config.yaml` 裡，因此不建議把密碼或金鑰放在裡面。

### 執行對話框

點「執行」會先開啟對話框，列出這次執行的參數（所選環境的預設值，加上專案 / 群組 / 腳本的 `env`）和命令列引數（腳本的 `args`）。你可以修改、新增或移除，然後點「執行」，或點「關閉」取消。

![ScriptDock 執行對話框](docs/images/run-dialog.png)

- 修改不會存回 `config.yaml`。勾選「為這個腳本記住，下次執行時預設帶入」時（預設勾選），下次執行同一個腳本會自動帶入這次的環境、參數和引數；來自上次的值會標示「上次」
- 取消勾選後執行，下次就會回到預設值。記住的參數只會用在當時選擇的環境，agent skill 不會使用它們
- 切換環境會重新載入它的預設值；手動新增的參數會保留
- Enter = 執行，⇧Enter = 在值裡換行，Esc = 關閉
- 設了 `confirm: true` 的腳本，需要點兩次「執行」

### 在 App 裡編輯專案和腳本

不必手寫 YAML：

- 左下角「＋ 新增專案」（⇧⌘N）：輸入名稱和資料夾（或點「選擇…」挑選），也可以選擇列出 package.json 裡的 scripts。
  預設會把資料夾裡所有 `.sh` 檔案匯入成未分組的腳本（最多往下 4 層，略過隱藏資料夾和 `node_modules` 之類的相依套件資料夾），之後可以再編輯或刪除
- 右上角「掃描腳本」（⇧⌘R）：重新掃描專案資料夾，加入新的 `.sh` 檔案。
  已經在清單裡的檔案不會重複加入，改過名稱或分過組也一樣。從清單刪除的腳本，如果檔案還在，就會重新加入。
  檔案已不存在的腳本會列出來，點「移除」才會移除
- 右上角「編輯專案」：重新命名、更換資料夾或環境變數，或連同所有腳本一起刪除（需要點兩次）
- 右上角「＋ 新增腳本」（⌘N），或把滑鼠移到群組名稱上點「＋」，直接加進該群組
- 把滑鼠移到腳本上點「編輯」；「刪除」在對話框左下角（需要點兩次）
- 群組可以選擇現有的，或輸入新名稱來建立；留空就是不分組
- 從 `package.json` 讀取的腳本不能在這裡編輯；正在執行的腳本要先停止

注意：在 App 裡儲存會重寫整個 `config.yaml`，手寫的註解會遺失。第一次儲存前，原始檔案會備份成 `config.yaml.bak`。

## 隱私

App 不會發出任何網路請求。它儲存的所有內容都在你 Mac 上的檔案裡：

| 資料 | 位置 |
|---|---|
| 專案、腳本、環境 | `~/.config/script-dock/config.yaml` |
| 操作記錄（啟用後才有） | `~/Library/Logs/ScriptDock/audit-YYYY-MM.jsonl` |
| 是否啟用操作記錄 | `~/Library/Application Support/ScriptDock/settings.json` |
| 群組收合狀態、語言、記住的執行設定（包含修改過的參數值，以純文字儲存） | `~/Library/WebKit/io.github.0xyu.scriptdock` |

有兩件事不受 App 控制：你的腳本本身可能會使用網路；如果你使用 agent skill，agent 和它的模型供應商會看到腳本名稱、參數名稱和腳本輸出。

### 操作記錄

第一次啟動時，App 會詢問是否記錄你執行和修改腳本的歷史。只有選擇「啟用」才會開始記錄。之後可以在左下角「操作記錄」裡查看最新的 500 筆記錄，依操作者篩選「人」（在 App 裡操作）或「Agent」（透過 agent skill 操作），也可以啟用或停用、打開資料夾，或清除記錄。

> ⚠️ **記錄可能會遺失。** 它存放在系統的日誌資料夾，可能被 macOS 或清理工具刪除，且無法復原。如需長期保留，請自行備份。

- 會記錄：腳本的啟動、停止和結束（時間、專案、腳本、環境、參數名稱、結束代碼、耗時），以及在 App 裡新增、修改或刪除專案、腳本和環境
- 不會記錄：參數值、指令、引數、腳本輸出，以及手動對 `config.yaml` 所做的修改
- 透過 agent skill 執行的操作會標記 `"source":"agent"`。它執行的腳本只記錄啟動，不記錄結束代碼和耗時
- 結束 App 時還在執行的腳本會記錄為停止（`"reason":"app_quit"`），可能沒有對應的結束記錄
- 每月一個檔案，每行一個 JSON 物件，只有你的使用者帳號可以讀取。App 不會自行刪除這些檔案

```json
{"time":"2026-12-27T18:09:00+08:00","source":"app","action":"script.start","project":"api","script":"Deploy","environment":"sandbox","params":["AWS_PROFILE"],"pid":4321}
```

## Agent skill（在 Claude Code 等 agent 中使用 ScriptDock）

`skills/script-dock` 是一個 agent skill。有了它，Claude Code 等 AI 程式開發 agent 可以列出你的專案、用指定的環境執行腳本，以及新增腳本和非機密參數。它只會顯示參數名稱，不會顯示參數值。

選擇以下任一種方式安裝。在 Claude Code 中以外掛安裝：

```
/plugin marketplace add 0xyu/script-dock
/plugin install script-dock@script-dock
```

在 Claude Code、Codex、Cursor 等 agent 中，使用 [skills CLI](https://github.com/vercel-labs/skills)：

```bash
npx skills add 0xyu/script-dock -g
```

或在這個 repository 的資料夾裡手動安裝到 Claude Code（更新時再執行一次）：

```bash
mkdir -p ~/.claude/skills && cp -R skills/script-dock ~/.claude/skills/
```

接著開啟新的工作階段，輸入 `/script-dock`（以外掛安裝時為 `/script-dock:script-dock`），或直接說「用 script-dock 列出我的專案」。
如果只想在某個專案裡使用，把它複製到該專案的 `.claude/skills/`。它使用 macOS 內建的 `/usr/bin/ruby`，不需要安裝其他東西。

## 語言

App 支援英文（預設）、簡體中文、繁體中文、日文和韓文。用左下角的選單切換，App 會記住你的選擇。

要新增語言，請複製 `src-tauri/locales/en.json`、翻譯裡面的文字，再把檔案加進 `src-tauri/src/lib.rs` 的 `LOCALES`。沒有翻譯的文字會顯示英文；`cargo test` 會檢查每種語言是否完整。

## 快速鍵

| 按鍵 | 作用 |
|---|---|
| ⌘K | 搜尋所有專案的腳本；按 Enter 開啟執行對話框，或停止執行中的腳本 |
| ⌘R | 重新載入設定檔 |
| ⇧⌘R | 掃描專案資料夾，加入新腳本 |
| ⌘E | 編輯設定檔 |
| ⌘N | 新增腳本 |
| ⇧⌘N | 新增專案 |
| ⌘1…9 | 切換專案 |
| 點兩下腳本 | 開啟執行對話框 |

## 說明

- App 啟動時會讀取一次你的登入 shell 環境（PATH、nvm、pyenv、export 的變數），所以腳本的行為和在終端機裡一樣。修改 `.zshrc` 之後，請重新啟動 App。
- 腳本沒有互動式輸入（stdin）。會停下來詢問 y/n 的指令，需要加上 `-y` 之類的非互動參數；如果要在部署前確認，請使用 `confirm: true`。
- 「停止」會先送出 SIGINT（和 Ctrl+C 一樣）→ 2.5 秒後送出 SIGTERM → 再過 2.5 秒送出 SIGKILL。

## 授權條款

[MIT](LICENSE)
