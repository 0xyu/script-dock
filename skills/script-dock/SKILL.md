---
name: script-dock
description: List, run and register the project scripts saved in ScriptDock, a local macOS script launcher (~/.config/script-dock/config.yaml), with the right environment and without exposing secret values. Use when the user mentions ScriptDock, names one of its projects together with its env, scripts, dev server, build or deploy, asks which saved scripts a project has, or asks to save a script or parameter there.
---

# ScriptDock

ScriptDock is a Mac app that stores projects, their scripts, and named environments (sets of parameters such as AWS keys) in `~/.config/script-dock/config.yaml`. The app has no command line or API. The bundled `sm.rb` reads the same file and starts scripts by the same rules. If that file does not exist, both use the one from the app's old name, `~/.config/script-manager/config.yaml`.

```bash
SM="${CLAUDE_SKILL_DIR}/scripts/sm.rb"
"$SM" list                                   # projects
"$SM" show my-api                            # scripts, bound environments, parameter names
"$SM" run my-api status -- --verbose        # run; what follows -- replaces the saved args
"$SM" run PROJECT SCRIPT --env sandbox --set PORT=47821
"$SM" run PROJECT SCRIPT --with CLOUDFLARE_API_TOKEN   # include a parameter that is off by default
"$SM" add-script PROJECT NAME --file ./x.sh [--group G] [--confirm]
"$SM" set-param prod AWS_REGION=ap-southeast-1
```

`CLAUDE_SKILL_DIR` is the folder that contains this file. Claude Code fills it in; in other agents, write the full path yourself.

Start with `list` and `show`: projects and scripts change, so don't rely on names remembered from earlier.

If `sm.rb` reports that there is no config, ScriptDock has not been set up on this Mac. Tell the user, and point to https://github.com/0xyu/script-dock for the build steps. Don't install it or create the config yourself unless they ask.

## Secrets

The config holds secrets in plain text. `sm.rb` prints parameter names only.

- Don't `cat`, `grep` or Read `config.yaml` or its backups, or a project's `.env`, in a way that shows values.
- To use a parameter, run a registered script, which receives it as an environment variable. Don't copy values into commands, files or replies.
- If a secret is missing, ask the user to add it in the app under **Environments**. `set-param` refuses names that look like secrets.

## Running

- The default environment is the first one bound to the project, which may be production. Check with `show`, and tell the user which one you used.
- Parameters shown as `(off by default)` are not passed to the script. If a script needs one, add `--with KEY` and say so in your reply.
- Scripts marked `CONFIRM` need the user's explicit OK for that run. Only then pass `--yes`.
- Read an unfamiliar script before running it. Being registered does not make it read-only.
- Run dev servers and other long scripts in the background. A run started here does not appear in the app, and the app's Stop button does not affect it.
- Precedence: `--set` > environment > script env > group env > project env.

## Changing the config

- `add-script` and `set-param` keep the previous version in `config.yaml.agent.bak` and, like the app, drop hand-written comments.
- Afterwards, tell the user to press ⌘R in the app before editing anything there. The app's dialogs save the values they loaded, so an edit made before reloading can undo yours. If a parameter you set is missing later, this is the likely cause.
- New `.sh` files in a project's folder can also be picked up with the app's **Scan scripts** button.
- For a deploy or anything destructive, add `--confirm`.
- Scripts run from the app have no stdin, so they must not prompt.

## Activity log

If the user turned on the activity log in the app, `sm.rb` adds an entry (marked `"source":"agent"`) for each run and config change to `~/Library/Logs/ScriptDock/audit-YYYY-MM.jsonl`. Entries hold names only. Read these files when the user asks what was run or changed; never edit or delete them, and leave the on/off setting to the user.

## Fields not covered here

The full config format is in the README.md of the ScriptDock repository.
