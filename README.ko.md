# ScriptDock: macOS용 스크립트 런처

[English](README.md) | [日本語](README.ja.md) | 한국어 | [繁體中文](README.zh-TW.md)

sh / ps1 / npm 스크립트를 프로젝트별로 정리하고 실시간 로그를 보며 실행하는 가벼운 오픈 소스 macOS 런처입니다. sandbox나 production 같은 환경을 골라 실행할 수 있고, Claude Code 같은 AI 코딩 에이전트도 포함된 agent skill로 같은 스크립트를 실행할 수 있습니다.

**100% 로컬: 클라우드도, 계정도, 텔레메트리도 없습니다. 데이터는 Mac에만 보관됩니다.** 자세한 내용은 [개인정보 보호](#개인정보-보호)를 참고하세요.

![ScriptDock 기본 화면](docs/images/main.png)

- Tauri 2 + 순수 HTML/JS (React 같은 프레임워크 없음)
- 유휴 상태에서 CPU 사용률이 거의 0: 폴링과 파일 감시가 없으며 출력은 80 ms마다 묶어서 갱신
- 스크립트마다 로그를 최대 3000줄까지만 보관하므로 메모리 사용량이 계속 늘지 않음
- 각 스크립트는 별도의 프로세스 그룹에서 실행되므로 “중지”를 누르면 하위 프로세스도 함께 종료
- 앱을 종료하면 실행 중인 스크립트가 모두 중지됨

## 이런 경우에 적합합니다

- 여러 저장소에 흩어진 개발 서버, 빌드, 배포, 마이그레이션 스크립트를 한 창에서 관리하고 싶을 때
- 같은 스크립트를 변수가 서로 다른 여러 환경에서 실행할 때
- 코딩 에이전트가 매개변수 값을 표시하지 않고 저장된 스크립트를 실행하게 하고 싶을 때

예약 실행 도구나 CI 시스템은 아닙니다. macOS 11 이상에서만 동작하며, 아직 빌드된 다운로드 파일이 없어 소스에서 직접 빌드해야 합니다.

## 빌드 (처음 한 번만)

```bash
# 1. 도구 체인 (이미 있는 것은 건너뛰기, npm에는 Node.js 필요)
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# 2. 빌드
git clone https://github.com/0xyu/script-dock.git
cd script-dock
./build.sh
```

`build.sh`는 도구 체인을 확인하고 npm 의존성을 설치한 뒤 앱을 빌드합니다. 결과물은 `src-tauri/target/release/bundle/macos/ScriptDock.app`입니다. “응용 프로그램” 폴더로 드래그하세요.

개발할 때는 먼저 `npm install`을 한 번 실행한 다음 `npm run dev`를 사용하세요.

## 설정

처음 실행하면 예시가 포함된 `~/.config/script-dock/config.yaml`이 만들어집니다.
이전 이름인 Script Manager로 앱을 사용했고 아직 새 설정 파일이 없다면 `~/.config/script-manager/config.yaml`을 계속 사용합니다.

왼쪽 아래의 “설정 파일 편집”을 클릭해 열고, 편집한 뒤 ⌘R을 눌러 다시 불러오세요.

```yaml
projects:
  - name: my-web
    cwd: ~/code/my-web
    npm: true                 # package.json의 scripts를 표시 (lockfile에 따라 npm/pnpm/yarn/bun 선택)
    env:
      NODE_ENV: development
    scripts:
      - name: Dev server
        cmd: npm run dev      # 한 줄짜리 셸 명령어
      - name: Deploy prod
        file: ./scripts/deploy.sh   # 스크립트 파일, cwd 기준 상대 경로
        args: [production]
        confirm: true         # 실수를 막기 위해 두 번 클릭해야 실행
      - name: Build (PowerShell)
        file: ./build.ps1     # 필요: brew install powershell

  - name: api
    cwd: ~/code/api
    scripts:
      - name: Start
        cmd: docker compose up
      - name: Migrate
        cmd: ./bin/migrate
        cwd: ~/code/api/tools # 스크립트마다 다른 폴더를 사용할 수 있음
```

### 그룹

프로젝트의 스크립트를 그룹으로 나누어 표시할 수 있습니다. 그룹 이름을 클릭하면 접거나 펼칩니다 (접어도 실행 중인 스크립트 수는 표시됩니다).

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
        cwd: ./shop           # 선택 사항, 프로젝트 폴더 기준 상대 경로. 기본값은 프로젝트의 cwd
        env: { PORT: "47821" } # 선택 사항, 프로젝트의 env에 추가
        scripts:
          - name: start:dev
            cmd: npm run start:dev
          - name: deploy
            file: ./scripts/deploy.sh
            confirm: true
      - name: admin
        cwd: ./admin
        npm: true             # 이 그룹에 admin/package.json의 scripts를 표시
    scripts:
      - name: 개별 스크립트도 그룹에 넣을 수 있음
        cmd: echo hi
        group: shop           # 간단한 방법: 스크립트에 직접 group 작성
```

`file:`은 확장자에 따라 인터프리터를 선택합니다: `.sh/.bash` → bash, `.zsh` → zsh, `.ps1` → pwsh, `.py` → python3, `.js` → node. 그 밖의 파일은 직접 실행합니다 (`chmod +x` 필요).

선택 사항인 전역 설정 `shell: /bin/zsh`로 `cmd:`를 실행할 셸을 지정할 수 있습니다 (기본값: 사용자의 `$SHELL`).

### 환경

환경은 sandbox나 production처럼 이름을 붙인 기본 매개변수 모음입니다. 프로젝트에 연결하면 그 프로젝트의 스크립트를 실행할 때 선택할 수 있습니다.

![ScriptDock 환경 설정](docs/images/environments.png)

- 왼쪽 아래의 “환경 관리”: 환경을 추가, 편집, 삭제하고 기본 매개변수를 설정하며 사용할 프로젝트를 체크
- “프로젝트 편집”에서도 환경을 체크할 수 있으며, 여러 개라면 기본 환경을 선택할 수 있음
- 환경 하나를 여러 프로젝트에, 프로젝트 하나에 여러 환경을 연결할 수 있음

```yaml
environments:
  - name: sandbox
    params:
      AWS_PROFILE: my-sandbox
      PORT: "47821"           # 숫자와 true/false는 따옴표로 묶기
projects:
  - name: api
    cwd: ~/code/api
    environments: [sandbox]   # 첫 번째 환경이 미리 선택됨
```

매개변수는 환경 변수로 스크립트에 전달됩니다 (`$AWS_PROFILE`로 읽기). 같은 이름이 여러 곳에 있으면 우선순위는 다음과 같습니다.
실행 대화상자에서 변경한 값 > 환경 > 스크립트 `env` > 그룹 `env` > 프로젝트 `env`.

각 매개변수 앞의 체크박스는 기본으로 전달할지를 정합니다. 체크하지 않은 매개변수도 실행 대화상자에 표시되지만, 해당 실행에서 체크하지 않으면 스크립트에 전달되지 않습니다. 일부 스크립트에만 필요한 비밀 값에 적합합니다. `config.yaml`에서는 `optional`에 나열합니다.

```yaml
environments:
  - name: prod
    params:
      AWS_REGION: ap-southeast-1
      CLOUDFLARE_API_TOKEN: "..."
    optional: [CLOUDFLARE_API_TOKEN]   # 기본으로 전달하지 않음
```

스크립트, 그룹 또는 프로젝트의 `env`에 같은 이름의 매개변수가 있고 환경 쪽이 체크되어 있지 않으면 `env`의 값을 사용합니다.

매개변수는 `config.yaml`에 일반 텍스트로 저장되므로 비밀번호나 키는 넣지 않는 것이 좋습니다.

### 실행 대화상자

“실행”을 클릭하면 먼저 대화상자가 열립니다. 이번 실행에 쓰일 매개변수(선택한 환경의 기본값과 프로젝트 / 그룹 / 스크립트의 `env`)와 명령줄 인수(스크립트의 `args`)가 표시됩니다. 변경, 추가, 제거한 다음 “실행”을 클릭하거나 “닫기”를 클릭해 취소하세요.

![ScriptDock 실행 대화상자](docs/images/run-dialog.png)

- 변경한 내용은 `config.yaml`에 저장되지 않음. “이 스크립트에 기억해 두고 다음 실행 때 사용”을 선택하면(기본값) 이번에 쓴 환경, 매개변수, 인수가 다음에 같은 스크립트를 실행할 때 미리 채워지며, 지난번 값에는 “지난번”이라고 표시됨
- 선택을 해제하고 실행하면 다음에는 기본값으로 돌아감. 기억한 매개변수는 실행할 때와 같은 환경에서만 쓰이며, agent skill에서는 쓰이지 않음
- 환경을 바꾸면 기본값을 다시 불러오며, 직접 추가한 매개변수는 유지됨
- Enter = 실행, ⇧Enter = 값 안에서 줄바꿈, Esc = 닫기
- `confirm: true`인 스크립트는 “실행”을 두 번 클릭해야 함

### 앱에서 프로젝트와 스크립트 편집

YAML을 직접 작성하지 않아도 됩니다.

- 왼쪽 아래의 “＋ 새 프로젝트” (⇧⌘N): 이름과 폴더를 입력하고(또는 “선택…”으로 고르고), 원하면 package.json의 scripts도 표시할 수 있습니다.
  기본적으로 폴더의 모든 `.sh` 파일을 그룹 없는 스크립트로 가져옵니다 (최대 4단계 깊이, 숨김 폴더와 `node_modules` 같은 의존성 폴더는 제외). 이후 편집하거나 삭제할 수 있습니다
- 오른쪽 위의 “스크립트 스캔” (⇧⌘R): 프로젝트 폴더를 다시 스캔하여 새 `.sh` 파일을 추가합니다.
  이미 목록에 있는 파일은 이름이나 그룹을 바꿨더라도 중복으로 추가되지 않습니다. 목록에서 삭제한 스크립트는 파일이 남아 있으면 다시 추가됩니다.
  파일이 없어진 스크립트는 목록으로 보여 주며, 제거를 클릭해야만 제거됩니다
- 오른쪽 위의 “프로젝트 편집”: 이름, 폴더, 환경 변수를 변경하거나 모든 스크립트와 함께 삭제 (두 번 클릭 필요)
- 오른쪽 위의 “＋ 새 스크립트” (⌘N), 또는 그룹 이름에 마우스를 올리고 “＋”를 클릭해 해당 그룹에 추가
- 스크립트에 마우스를 올리고 “편집”을 클릭. “삭제”는 대화상자 왼쪽 아래에 있음 (두 번 클릭 필요)
- 그룹은 기존 그룹을 선택하거나 새 이름을 입력해 만들 수 있으며, 비워 두면 그룹 없음
- `package.json`에서 읽은 스크립트는 여기서 편집할 수 없으며, 실행 중인 스크립트는 먼저 중지해야 함

참고: 앱에서 저장하면 `config.yaml` 전체를 다시 쓰므로 직접 작성한 주석은 사라집니다. 처음 저장하기 전에 원본이 `config.yaml.bak`으로 백업됩니다.

## 개인정보 보호

앱은 네트워크 요청을 전혀 보내지 않습니다. 저장하는 모든 내용은 Mac의 파일에 있습니다.

| 데이터 | 위치 |
|---|---|
| 프로젝트, 스크립트, 환경 | `~/.config/script-dock/config.yaml` |
| 활동 기록 (켠 경우에만) | `~/Library/Logs/ScriptDock/audit-YYYY-MM.jsonl` |
| 활동 기록 사용 여부 | `~/Library/Application Support/ScriptDock/settings.json` |
| 그룹 접힘 상태, 언어, 기억한 실행 설정 (변경한 매개변수 값이 일반 텍스트로 포함됨) | `~/Library/WebKit/io.github.0xyu.scriptdock` |

앱이 제어할 수 없는 것이 두 가지 있습니다. 스크립트 자체가 네트워크를 사용할 수 있고, agent skill을 사용하면 에이전트와 그 모델 제공업체가 스크립트 이름, 매개변수 이름, 스크립트 출력을 볼 수 있습니다.

### 활동 기록

처음 실행할 때 스크립트를 실행하고 변경한 기록을 남길지 묻습니다. “켜기”를 선택하지 않으면 아무것도 기록하지 않습니다. 왼쪽 아래의 “활동 기록”에서 최신 기록 500개를 보고 작업자를 “사람”(앱에서 한 작업) 또는 “Agent”(agent skill로 한 작업)로 걸러 볼 수 있습니다. 기록을 켜거나 끄고, 폴더를 열고, 기록을 지울 수도 있습니다.

> ⚠️ **기록이 사라질 수 있습니다.** 기록은 시스템 로그 폴더에 저장되므로 macOS나 정리 도구가 삭제할 수 있으며 복구할 수 없습니다. 오래 보관하려면 직접 백업하세요.

- 기록하는 내용: 스크립트의 시작, 중지, 종료(시간, 프로젝트, 스크립트, 환경, 매개변수 이름, 종료 코드, 소요 시간)와 앱에서 프로젝트, 스크립트, 환경을 추가, 변경, 삭제한 내역
- 기록하지 않는 내용: 매개변수 값, 명령어, 인수, 스크립트 출력, `config.yaml`을 직접 편집한 내용
- agent skill을 통한 작업에는 `"source":"agent"`가 표시됩니다. 이 방식으로 실행한 스크립트는 시작만 기록하고 종료 코드와 소요 시간은 기록하지 않습니다
- 앱을 종료할 때 실행 중이던 스크립트는 중지된 것으로 기록되며(`"reason":"app_quit"`), 종료 기록이 없을 수 있습니다
- 매달 파일 하나에 한 줄마다 JSON 객체 하나를 저장하며, 본인 사용자 계정만 읽을 수 있습니다. 앱이 스스로 삭제하지는 않습니다

```json
{"time":"2026-12-27T18:09:00+08:00","source":"app","action":"script.start","project":"api","script":"Deploy","environment":"sandbox","params":["AWS_PROFILE"],"pid":4321}
```

## Agent skill (Claude Code 등의 에이전트에서 ScriptDock 사용)

`skills/script-dock`은 agent skill입니다. 이를 사용하면 코딩 에이전트가 프로젝트를 나열하고, 선택한 환경으로 스크립트를 실행하고, 스크립트와 비밀이 아닌 매개변수를 추가할 수 있습니다. 매개변수 이름만 표시하고 값은 표시하지 않습니다.

다음 방법 중 하나로 설치하세요. Claude Code 플러그인으로 설치:

```
/plugin marketplace add 0xyu/script-dock
/plugin install script-dock@script-dock
```

Claude Code, Codex, Cursor 등에서 [skills CLI](https://github.com/vercel-labs/skills)로 설치:

```bash
npx skills add 0xyu/script-dock -g
```

Claude Code에 직접 설치하려면 이 저장소 폴더에서 실행 (업데이트할 때도 동일):

```bash
mkdir -p ~/.claude/skills && cp -R skills/script-dock ~/.claude/skills/
```

그런 다음 새 세션을 시작해 `/script-dock`(플러그인으로 설치했다면 `/script-dock:script-dock`)을 입력하거나 “script-dock으로 내 프로젝트를 나열해 줘”라고 말하세요.
한 프로젝트에서만 사용하려면 해당 프로젝트의 `.claude/skills/`에 복사하세요. macOS에 포함된 `/usr/bin/ruby`를 사용하므로 다른 것은 필요 없습니다.

## 언어

앱은 영어(기본값), 중국어 간체, 중국어 번체, 일본어, 한국어를 지원합니다. 왼쪽 아래의 메뉴에서 전환하면 앱이 선택을 기억합니다.

언어를 추가하려면 `src-tauri/locales/en.json`을 복사해 텍스트를 번역하고, 그 파일을 `src-tauri/src/lib.rs`의 `LOCALES`에 추가하세요. 번역이 없는 텍스트는 영어로 표시되며, `cargo test`가 모든 언어에 빠진 항목이 없는지 확인합니다.

## 단축키

| 키 | 동작 |
|---|---|
| ⌘K | 모든 프로젝트의 스크립트 검색. Enter로 실행 대화상자를 열거나 실행 중인 스크립트를 중지 |
| ⌘R | 설정 다시 불러오기 |
| ⇧⌘R | 프로젝트 폴더를 스캔하여 새 스크립트 추가 |
| ⌘E | 설정 파일 편집 |
| ⌘N | 새 스크립트 |
| ⇧⌘N | 새 프로젝트 |
| ⌘1…9 | 프로젝트 전환 |
| 스크립트 더블 클릭 | 실행 대화상자 열기 |

## 참고 사항

- 앱은 시작할 때 로그인 셸의 환경(PATH, nvm, pyenv, export한 변수)을 한 번 읽으므로 스크립트가 터미널에서와 똑같이 동작합니다. `.zshrc`를 변경한 뒤에는 앱을 다시 시작하세요.
- 스크립트는 대화형 입력(stdin)을 받을 수 없습니다. 중간에 y/n을 묻는 명령어에는 `-y` 같은 비대화형 옵션이 필요합니다. 배포 전에 확인하려면 `confirm: true`를 사용하세요.
- “중지”는 SIGINT(Ctrl+C와 동일) → 2.5초 후 SIGTERM → 다시 2.5초 후 SIGKILL을 보냅니다.

## 라이선스

[MIT](LICENSE)
