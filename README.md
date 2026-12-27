# ScriptDock: script launcher for macOS

English | [日本語](README.ja.md) | [한국어](README.ko.md) | [繁體中文](README.zh-TW.md)

ScriptDock is a free, open-source macOS app that organizes your sh / ps1 / npm scripts by project and runs them with live logs and named environments such as sandbox or production. AI coding agents such as Claude Code can list and run the same scripts through the included [agent skill](#agent-skill-use-scriptdock-from-claude-code-and-other-agents).

**100% local: no cloud, no account, no telemetry. Your data stays on your Mac.** See [Privacy](#privacy).

![ScriptDock main window: scripts grouped by project, with the live log of a running dev server](docs/images/main.png)

- Tauri 2 + plain HTML/JS (no React or other framework)
- Close to 0 CPU when idle: no polling, no file watching, and output is refreshed in batches every 80 ms
- Keeps at most 3000 log lines per script, so memory doesn't keep growing
- Each script runs in its own process group, so Stop also ends the child processes it started
- Quitting the app stops every script that is still running

## When to use it

- Your dev servers, builds, deploys and migrations are spread over many repositories, and you want them in one window
- You run the same script against several environments, each with its own variables
- You want a coding agent to run your saved scripts without printing the parameter values

It is not a scheduler or a CI system, it runs on macOS only (11 or later), and there is no prebuilt download yet, so you build it from source.

## Build (only needed once)

```bash
# 1. Toolchain (skip what you already have; npm needs Node.js)
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# 2. Build
git clone https://github.com/0xyu/script-dock.git
cd script-dock
./build.sh
```

`build.sh` checks the toolchain, installs the npm dependencies and builds the app. The result is `src-tauri/target/release/bundle/macos/ScriptDock.app`. Drag it into Applications.

For development, run `npm install` once, then use `npm run dev`.

## Configuration

The first launch creates `~/.config/script-dock/config.yaml` with examples.
If you used the app under its old name, Script Manager, and have no new config file yet, it keeps using `~/.config/script-manager/config.yaml`.

Click **Edit config** at the bottom left to open it, then press ⌘R to reload.

```yaml
projects:
  - name: my-web
    cwd: ~/code/my-web
    npm: true                 # list the scripts in package.json (npm/pnpm/yarn/bun, chosen by lockfile)
    env:
      NODE_ENV: development
    scripts:
      - name: Dev server
        cmd: npm run dev      # a one-line shell command
      - name: Deploy prod
        file: ./scripts/deploy.sh   # a script file, relative to cwd
        args: [production]
        confirm: true         # needs two clicks to run, to prevent accidents
      - name: Build (PowerShell)
        file: ./build.ps1     # needs: brew install powershell

  - name: api
    cwd: ~/code/api
    scripts:
      - name: Start
        cmd: docker compose up
      - name: Migrate
        cmd: ./bin/migrate
        cwd: ~/code/api/tools # a single script can use another folder
```

### Groups

Scripts of a project can be shown in groups. Click a group name to collapse or expand it (a collapsed group still shows how many of its scripts are running):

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
        cwd: ./shop           # optional, relative to the project folder; defaults to the project's cwd
        env: { PORT: "47821" } # optional, added on top of the project's env
        scripts:
          - name: start:dev
            cmd: npm run start:dev
          - name: deploy
            file: ./scripts/deploy.sh
            confirm: true
      - name: admin
        cwd: ./admin
        npm: true             # this group lists the scripts in admin/package.json
    scripts:
      - name: A single script can join a group too
        cmd: echo hi
        group: shop           # shorthand: write group on the script itself
```

`file:` picks the interpreter by extension: `.sh/.bash` → bash, `.zsh` → zsh, `.ps1` → pwsh, `.py` → python3, `.js` → node. Other files are run directly (they need `chmod +x`).

The optional global setting `shell: /bin/zsh` sets the shell for `cmd:` (default: your `$SHELL`).

### Environments

An environment is a named set of default parameters, such as sandbox or production. Once it is bound to a project, you can choose it when running that project's scripts.

![ScriptDock environments: the parameters of a sandbox environment and the projects that use it](docs/images/environments.png)

- **Environments** at the bottom left: add, edit and delete environments, set default parameters, and tick the projects that use them
- **Edit project** also lets you tick environments, and choose the default one if there are several
- An environment can be bound to several projects, and a project to several environments

```yaml
environments:
  - name: sandbox
    params:
      AWS_PROFILE: my-sandbox
      PORT: "47821"           # quote numbers and true/false
projects:
  - name: api
    cwd: ~/code/api
    environments: [sandbox]   # the first one is preselected
```

Parameters are passed to the script as environment variables (read them with `$AWS_PROFILE`). If a name is set in several places, the order is:
changes in the run dialog > environment > script `env` > group `env` > project `env`.

The checkbox in front of each parameter decides whether it is passed by default. Unticked parameters are still listed in the run dialog, but are not passed to the script unless you tick them for that run. This suits secrets that only a few scripts need. In `config.yaml` they are listed under `optional`:

```yaml
environments:
  - name: prod
    params:
      AWS_REGION: ap-southeast-1
      CLOUDFLARE_API_TOKEN: "..."
    optional: [CLOUDFLARE_API_TOKEN]   # not passed by default
```

If the script, group or project `env` has a parameter of the same name and the environment's one is not ticked, the value from `env` is used.

Parameters are stored as plain text in `config.yaml`, so it is better not to keep passwords or keys there.

### Run dialog

**Run** first opens a dialog with the parameters for this run (the defaults of the chosen environment, plus the project / group / script `env`) and the command-line arguments (the script's `args`). Change, add or remove them, then click **Run**, or **Close** to cancel.

![ScriptDock run dialog: environment, parameters and arguments for a deploy script](docs/images/run-dialog.png)

- Changes are not saved to `config.yaml`. With **Remember for this script and use next time** ticked (the default), the environment, parameters and arguments of this run are filled in the next time you run this script; values that came from there are marked “last run”
- Untick it to go back to the defaults next time. Remembered parameters are only used with the environment they were run with, and the agent skill ignores them
- Switching the environment reloads its defaults; parameters you added by hand stay
- Enter = run, ⇧Enter = line break in a value, Esc = close
- Scripts with `confirm: true` need two clicks on **Run**

### Editing projects and scripts in the app

You don't have to write YAML by hand:

- **＋ New project** at the bottom left (⇧⌘N): enter a name and folder (or pick one with **Choose…**), and optionally list the scripts in package.json.
  By default, all `.sh` files in the folder are imported as ungrouped scripts (up to 4 levels deep, skipping hidden folders and dependency folders such as `node_modules`). You can edit or delete them afterwards
- **Scan scripts** at the top right (⇧⌘R): scans the project folder again and adds new `.sh` files.
  Files already in the list are not added twice, even if you renamed or grouped them. Scripts you deleted from the list come back if their file still exists.
  Scripts whose file is gone are listed, and only removed if you click **Remove**
- **Edit project** at the top right: rename it, change its folder or environment variables, or delete it with all its scripts (needs two clicks)
- **＋ New script** at the top right (⌘N), or hover over a group name and click **＋** to add one to that group
- Hover over a script and click **Edit**; **Delete** is at the bottom left of the dialog (needs two clicks)
- For the group, choose an existing one or type a new name to create it; leave it empty for no group
- Scripts read from `package.json` can't be edited here, and running scripts must be stopped first

Note: saving in the app rewrites the whole `config.yaml`, so hand-written comments are lost. Before the first save, the original is backed up as `config.yaml.bak`.

## Privacy

The app makes no network requests. Everything it stores is in files on your Mac:

| Data | Location |
|---|---|
| Projects, scripts, environments | `~/.config/script-dock/config.yaml` |
| Activity log (only if you enable it) | `~/Library/Logs/ScriptDock/audit-YYYY-MM.jsonl` |
| Whether the activity log is on | `~/Library/Application Support/ScriptDock/settings.json` |
| Collapsed groups, language, remembered run settings (including changed parameter values, in plain text) | `~/Library/WebKit/io.github.0xyu.scriptdock` |

Two things are outside the app's control: your scripts may use the network themselves, and if you use the agent skill, the agent and its model provider see script names, parameter names and script output.

### Activity log

At first launch the app asks whether to keep a history of the scripts you run and change. Nothing is recorded unless you choose **Enable**. Under **Activity log** at the bottom left you can view the newest 500 entries, show only those by a **Person** (done in the app) or an **Agent** (done through the agent skill), turn the log on or off, open its folder, or clear it.

> ⚠️ **The history can be lost.** It is kept in the system's log folder, where macOS or cleanup tools may delete it, and it cannot be recovered. If you need to keep it, back it up yourself.

- Recorded: when a script starts, is stopped or exits (time, project, script, environment, parameter names, exit code, duration), and when projects, scripts or environments are added, changed or deleted in the app
- Not recorded: parameter values, commands, arguments, script output, and edits made to `config.yaml` by hand
- Actions through the agent skill are marked `"source":"agent"`. For its runs only the start is recorded, not the exit code or duration
- Scripts still running when you quit the app are recorded as stopped (`"reason":"app_quit"`), possibly without an exit entry
- There is one file per month with one JSON object per line, readable only by your user account. The app never deletes them by itself

```json
{"time":"2026-12-27T18:09:00+08:00","source":"app","action":"script.start","project":"api","script":"Deploy","environment":"sandbox","params":["AWS_PROFILE"],"pid":4321}
```

## Agent skill (use ScriptDock from Claude Code and other agents)

`skills/script-dock` is an agent skill. With it, a coding agent can list your projects, run scripts with a chosen environment, and add scripts and non-secret parameters. It shows parameter names only, never their values.

Install it in one of these ways. In Claude Code, as a plugin:

```
/plugin marketplace add 0xyu/script-dock
/plugin install script-dock@script-dock
```

In Claude Code, Codex, Cursor and other agents, with the [skills CLI](https://github.com/vercel-labs/skills):

```bash
npx skills add 0xyu/script-dock -g
```

Or by hand for Claude Code, in the repository folder (run it again to update):

```bash
mkdir -p ~/.claude/skills && cp -R skills/script-dock ~/.claude/skills/
```

Then start a new session and type `/script-dock` (`/script-dock:script-dock` if you installed the plugin), or just say "list my projects with script-dock".
To use it in one project only, copy it to that project's `.claude/skills/`. It uses `/usr/bin/ruby`, which comes with macOS; nothing else is needed.

## Languages

The app is available in English (default), Simplified Chinese, Traditional Chinese, Japanese and Korean. Switch with the menu at the bottom left; the app remembers your choice.

To add a language, copy `src-tauri/locales/en.json`, translate the texts, and add the file to `LOCALES` in `src-tauri/src/lib.rs`. Texts without a translation are shown in English; `cargo test` checks that every language is complete.

## Shortcuts

| Key | Action |
|---|---|
| ⌘K | Search the scripts of all projects; Enter opens the run dialog, or stops a running script |
| ⌘R | Reload the config |
| ⇧⌘R | Scan the project folder and add new scripts |
| ⌘E | Edit the config |
| ⌘N | New script |
| ⇧⌘N | New project |
| ⌘1…9 | Switch projects |
| Double-click a script | Open the run dialog |

## Notes

- At launch the app reads your login shell's environment once (PATH, nvm, pyenv, exported variables), so scripts behave as they do in Terminal. After changing `.zshrc`, restart the app.
- Scripts have no interactive input (stdin). Commands that stop to ask y/n need a non-interactive flag such as `-y`; to confirm before a deploy, use `confirm: true`.
- Stop sends SIGINT (like Ctrl+C) → SIGTERM after 2.5 seconds → SIGKILL after another 2.5 seconds.

## License

[MIT](LICENSE)
