//! ScriptDock — a tiny launcher for project scripts.
//!
//! Design goals: idle CPU ~0 (no polling, no file watchers), low RAM
//! (plain HTML UI, output batched and capped), and processes that can be
//! stopped cleanly (each script runs in its own process group).

mod audit;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State};

/// Longest line sent to the UI; longer lines are cut.
const MAX_LINE: usize = 4000;
/// Output is sent to the UI in batches at most this often.
const FLUSH_EVERY: Duration = Duration::from_millis(80);
/// Max lines per batch.
const MAX_BATCH: usize = 500;

const EXAMPLE_CONFIG: &str = r#"# ScriptDock config
# After editing, click "Reload" (⌘R) in the app.
#
# Each project:
#   name:  display name
#   cwd:   project folder (~ works)
#   npm:   true = list the scripts in package.json (npm/pnpm/yarn/bun, chosen by lockfile)
#   env:   environment variables for every script of the project (optional)
#   scripts: your own scripts, each with one of:
#     cmd:  a one-line shell command (run by your login shell)
#     file: path of a script file (relative to cwd); .sh/.zsh/.ps1/.py/.js pick their interpreter
#           .ps1 needs PowerShell: brew install powershell
#   optional: args (for file), cwd (another folder), env, confirm: true (click twice to run, good for deploys)
#   environments: names of the environments to use (optional); the first is preselected
#   groups: show scripts in collapsible groups. Each has a name and scripts, and can have
#           its own cwd (relative to the project folder), env and npm: true
#           To group a single script, you can also write group: NAME on it
#
# environments (optional, next to projects): each has a name and params (KEY: "value");
#   optional: [KEY] lists parameters that are not passed by default. You can also edit
#   them under "Environments" at the bottom left of the app

projects:
  - name: Example
    cwd: ~/
    scripts:
      - name: Hello
        cmd: echo "Hello from ScriptDock"; sleep 1; echo "done"
      - name: Disk space
        cmd: df -h /
      - name: Tick every second (click Stop to end)
        cmd: 'i=0; while true; do i=$((i+1)); echo "tick $i"; sleep 1; done'

  # - name: work
  #   cwd: ~/code
  #   groups:
  #     - name: shop
  #       cwd: ./shop
  #       scripts:
  #         - name: start:dev
  #           cmd: npm run start:dev
  #         - name: deploy
  #           file: ./scripts/deploy.sh
  #           confirm: true
  #     - name: admin
  #       cwd: ./admin
  #       npm: true
  #
  # - name: my-web
  #   cwd: ~/code/my-web
  #   npm: true
  #   scripts:
  #     - name: Deploy production
  #       file: ./scripts/deploy.sh
  #       args: [production]
  #       confirm: true
  #     - name: Build (PowerShell)
  #       file: ./build.ps1
"#;

// ---------- language ----------

/// Code, name shown in the app, texts. English comes first: it is the default
/// and fills in for texts missing from other languages. To add a language, add
/// its file here.
const LOCALES: &[(&str, &str, &str)] = &[
    ("en", "English", include_str!("../locales/en.json")),
    ("zh", "简体中文", include_str!("../locales/zh.json")),
    ("zh-TW", "繁體中文", include_str!("../locales/zh-TW.json")),
    ("ja", "日本語", include_str!("../locales/ja.json")),
    ("ko", "한국어", include_str!("../locales/ko.json")),
];

/// Index of the current language in LOCALES.
static LANGUAGE: AtomicUsize = AtomicUsize::new(0);

type Texts = BTreeMap<String, String>;

fn texts(language: usize) -> &'static Texts {
    static ALL: OnceLock<Vec<Texts>> = OnceLock::new();
    &ALL.get_or_init(|| {
        let mut all: Vec<Texts> = Vec::new();
        for (code, _, json) in LOCALES {
            let own: Texts = serde_json::from_str(json).unwrap_or_else(|e| panic!("locales/{code}.json: {e}"));
            let mut merged = all.first().cloned().unwrap_or_default();
            merged.extend(own);
            all.push(merged);
        }
        all
    })[language]
}

/// Look up a text and fill in its {placeholders}.
fn translate(language: usize, key: &str, vars: &[(&str, String)]) -> String {
    let mut rest = texts(language).get(key).map_or(key, String::as_str);
    let mut out = String::new();
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let var = after.split_once('}').and_then(|(name, tail)| Some((vars.iter().find(|v| v.0 == name)?, tail)));
        match var {
            Some(((_, value), tail)) => {
                out.push_str(value);
                rest = tail;
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out + rest
}

/// tr!("key") or tr!("key", name = value): a text in the current language.
macro_rules! tr {
    ($key:literal $(, $name:ident = $value:expr)*) => {
        translate(LANGUAGE.load(Ordering::Relaxed), $key, &[$((stringify!($name), $value.to_string())),*])
    };
}

#[derive(Serialize)]
struct LanguageResult {
    current: &'static str,
    languages: Vec<(&'static str, &'static str)>,
    strings: &'static Texts,
}

/// Switch the language (unknown codes mean English) and return its texts.
#[tauri::command]
fn set_language(code: String) -> LanguageResult {
    let i = LOCALES.iter().position(|l| l.0 == code).unwrap_or(0);
    LANGUAGE.store(i, Ordering::Relaxed);
    LanguageResult {
        current: LOCALES[i].0,
        languages: LOCALES.iter().map(|l| (l.0, l.1)).collect(),
        strings: texts(i),
    }
}

// ---------- config ----------

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Deserialize, Serialize, Default)]
struct Config {
    /// Shell used for `cmd:` scripts. Defaults to $SHELL, then /bin/zsh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shell: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    environments: Vec<EnvironmentCfg>,
    #[serde(default)]
    projects: Vec<ProjectCfg>,
}

/// A named set of default parameters (sandbox, production...). Projects refer
/// to environments by name; scripts receive the parameters as env variables.
#[derive(Deserialize, Serialize, Clone, Default)]
struct EnvironmentCfg {
    name: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    params: BTreeMap<String, String>,
    /// Names in `params` that a run does not get unless they are ticked in the
    /// run dialog. Everything else is passed by default.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    optional: BTreeSet<String>,
}

#[derive(Deserialize, Serialize)]
struct ProjectCfg {
    name: String,
    cwd: String,
    #[serde(default, skip_serializing_if = "is_false")]
    npm: bool,
    /// Names of the bound environments; the first is preselected on Run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    environments: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    scripts: Vec<ScriptCfg>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    groups: Vec<GroupCfg>,
}

/// A named, collapsible set of scripts inside a project. It can have its
/// own directory (relative to the project's), env and package.json.
#[derive(Deserialize, Serialize, Default)]
struct GroupCfg {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cwd: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    npm: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    scripts: Vec<ScriptCfg>,
}

/// One script as written in the config. The editor in the UI sends and
/// receives exactly this shape.
#[derive(Deserialize, Serialize, Clone, Default)]
struct ScriptCfg {
    name: String,
    /// Shorthand for putting one script into a group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cmd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cwd: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "is_false")]
    confirm: bool,
}

// ---------- what the UI sees ----------

#[derive(Serialize)]
struct ScriptView {
    id: String,
    name: String,
    preview: String,
    /// The command without its arguments, for the run dialog.
    base: String,
    /// Defaults for the run dialog: arguments, and project + group + script env.
    args: Vec<String>,
    env: BTreeMap<String, String>,
    confirm: bool,
    source: &'static str,
    group: Option<String>,
    /// The config entry, for scripts that can be edited in the app.
    #[serde(skip_serializing_if = "Option::is_none")]
    raw: Option<ScriptCfg>,
}

#[derive(Serialize)]
struct ProjectView {
    name: String,
    cwd: String,
    /// As written in the config (before expanding ~), for the editor.
    raw_cwd: String,
    npm: bool,
    /// Bound environments that exist, default first.
    environments: Vec<String>,
    env: BTreeMap<String, String>,
    scripts: Vec<ScriptView>,
    warnings: Vec<String>,
}

#[derive(Serialize)]
struct LoadResult {
    config_path: String,
    environments: Vec<EnvironmentCfg>,
    projects: Vec<ProjectView>,
    running: Vec<String>,
}

#[derive(Serialize, Clone)]
struct OutputEvt<'a> {
    id: &'a str,
    lines: &'a [String],
}

#[derive(Serialize, Clone)]
struct StatusEvt {
    id: String,
    state: &'static str,
    code: Option<i32>,
    signal: Option<i32>,
    /// What was started (only with state "running").
    command: Option<String>,
}

// ---------- state ----------

/// How to start a script, before its arguments are known.
#[derive(Clone)]
enum Launch {
    Shell { shell: String, cmd: String },
    Npm { shell: String, pm: &'static str, script: String },
    File(PathBuf),
}

impl Launch {
    fn argv(&self, args: &[String]) -> Vec<String> {
        match self {
            Launch::File(path) => file_argv(path, args),
            Launch::Shell { shell, .. } | Launch::Npm { shell, .. } => {
                vec![shell.clone(), "-c".into(), self.display(args)]
            }
        }
    }

    /// The command line as shown to the user (and run by the shell).
    fn display(&self, args: &[String]) -> String {
        let quoted = |v: &[String]| v.iter().map(|a| sh_quote(a)).collect::<Vec<_>>().join(" ");
        let mut line = match self {
            Launch::File(path) => return quoted(&file_argv(path, args)),
            Launch::Shell { cmd, .. } => cmd.clone(),
            Launch::Npm { pm, script, .. } => format!("{pm} run {}", sh_quote(script)),
        };
        if !args.is_empty() {
            // npm keeps options for itself unless they come after `--`.
            if matches!(self, Launch::Npm { pm: "npm", .. }) {
                line.push_str(" --");
            }
            line.push(' ');
            line.push_str(&quoted(args));
        }
        line
    }
}

#[derive(Clone)]
struct RunSpec {
    launch: Launch,
    cwd: PathBuf,
}

/// What the run dialog sends: the final arguments and variables. They replace
/// the configured defaults, so a parameter removed in the dialog is not set.
#[derive(Deserialize)]
struct RunParams {
    args: Vec<String>,
    env: BTreeMap<String, String>,
    /// Name of the chosen environment, for the activity log.
    environment: Option<String>,
}

#[derive(Default)]
struct AppState {
    /// script id -> how to run it (the UI only sends ids and parameters)
    specs: Mutex<HashMap<String, RunSpec>>,
    /// script id -> process group id of the running script
    running: Arc<Mutex<HashMap<String, i32>>>,
}

// ---------- helpers ----------

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()))
}

fn config_path() -> PathBuf {
    config_path_in(&home())
}

/// The app used to be called Script Manager. Keep using that config file
/// unless a new one exists.
fn config_path_in(home: &Path) -> PathBuf {
    let current = home.join(".config/script-dock/config.yaml");
    let legacy = home.join(".config/script-manager/config.yaml");
    if !current.exists() && legacy.exists() {
        legacy
    } else {
        current
    }
}

fn expand(p: &str, base: &Path) -> PathBuf {
    if p == "~" {
        home()
    } else if let Some(rest) = p.strip_prefix("~/") {
        home().join(rest)
    } else if Path::new(p).is_absolute() {
        PathBuf::from(p)
    } else {
        base.join(p.trim_start_matches("./"))
    }
}

fn user_shell() -> String {
    std::env::var("SHELL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/bin/zsh".into())
}

fn sh_quote(s: &str) -> String {
    let safe = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_:./@+=,%".contains(c));
    if safe {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', r#"'\''"#))
    }
}

/// Apps opened from Finder don't get the PATH and variables from your
/// shell profile (nvm, pyenv, brew, exported tokens...). Read them once from
/// an interactive login shell, so scripts behave like they do in Terminal.
static BASE_ENV: OnceLock<Vec<(String, String)>> = OnceLock::new();

fn base_env() -> &'static Vec<(String, String)> {
    BASE_ENV.get_or_init(|| load_shell_env().unwrap_or_else(fallback_env))
}

fn fallback_env() -> Vec<(String, String)> {
    let mut vars: Vec<(String, String)> = std::env::vars().collect();
    let extra = "/opt/homebrew/bin:/usr/local/bin";
    match vars.iter_mut().find(|(k, _)| k == "PATH") {
        Some((_, v)) => *v = format!("{extra}:{v}"),
        None => vars.push(("PATH".into(), format!("{extra}:/usr/bin:/bin:/usr/sbin:/sbin"))),
    }
    vars
}

fn load_shell_env() -> Option<Vec<(String, String)>> {
    const MARK: &[u8] = b"__SM_ENV_BEGIN__\n";
    let mut child = Command::new(user_shell())
        .args(["-ilc", "printf '\\n__SM_ENV_BEGIN__\\n'; /usr/bin/env -0"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let reader = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out.read_to_end(&mut buf);
        buf
    });
    // Don't hang forever on a slow/broken shell profile.
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < Duration::from_secs(6) => {
                thread::sleep(Duration::from_millis(30))
            }
            _ => {
                unsafe { libc::killpg(child.id() as i32, libc::SIGKILL) };
                let _ = child.wait();
                return None;
            }
        }
    }
    let buf = reader.join().ok()?;
    let pos = buf.windows(MARK.len()).position(|w| w == MARK)?;
    let vars: Vec<(String, String)> = buf[pos + MARK.len()..]
        .split(|b| *b == 0)
        .filter_map(|kv| {
            let s = String::from_utf8_lossy(kv);
            let (k, v) = s.split_once('=')?;
            let k = k.trim_start_matches('\n');
            if k.is_empty() || matches!(k, "SHLVL" | "PWD" | "OLDPWD" | "_") {
                return None;
            }
            Some((k.to_string(), v.to_string()))
        })
        .collect();
    vars.iter().any(|(k, _)| k == "PATH").then_some(vars)
}

fn resolve_program(prog: &str, env: &[(String, String)]) -> Option<PathBuf> {
    if prog.contains('/') {
        return Some(PathBuf::from(prog));
    }
    let path = env.iter().find(|(k, _)| k == "PATH").map(|(_, v)| v.as_str())?;
    path.split(':')
        .map(|dir| Path::new(dir).join(prog))
        .find(|p| p.is_file())
}

fn file_argv(path: &Path, args: &[String]) -> Vec<String> {
    let p = path.to_string_lossy().into_owned();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut v: Vec<String> = match ext.as_str() {
        "sh" | "bash" => vec!["/bin/bash".into(), p],
        "zsh" => vec!["/bin/zsh".into(), p],
        "ps1" => vec!["pwsh".into(), "-NoLogo".into(), "-NoProfile".into(), "-File".into(), p],
        "py" => vec!["python3".into(), p],
        "js" | "mjs" | "cjs" => vec!["node".into(), p],
        _ => vec![p],
    };
    v.extend(args.iter().cloned());
    v
}

fn npm_scripts(cwd: &Path) -> Result<Vec<(String, String)>, String> {
    let file = cwd.join("package.json");
    let txt = fs::read_to_string(&file).map_err(|_| tr!("file_missing", path = file.display()))?;
    let v: serde_json::Value =
        serde_json::from_str(&txt).map_err(|e| tr!("package_json_bad", error = e))?;
    Ok(v.get("scripts")
        .and_then(|s| s.as_object())
        .map(|o| {
            o.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string()))
                .collect()
        })
        .unwrap_or_default())
}

fn package_manager(cwd: &Path) -> &'static str {
    let has = |f: &str| cwd.join(f).exists();
    if has("bun.lockb") || has("bun.lock") {
        "bun"
    } else if has("pnpm-lock.yaml") {
        "pnpm"
    } else if has("yarn.lock") {
        "yarn"
    } else {
        "npm"
    }
}

fn clean_line(mut buf: Vec<u8>) -> String {
    while matches!(buf.last(), Some(b'\n') | Some(b'\r')) {
        buf.pop();
    }
    // Progress bars redraw with \r: keep only the latest state.
    if let Some(i) = buf.iter().rposition(|b| *b == b'\r') {
        buf.drain(..=i);
    }
    let mut s = String::from_utf8_lossy(&buf).into_owned();
    if s.len() > MAX_LINE {
        let mut i = MAX_LINE;
        while !s.is_char_boundary(i) {
            i -= 1;
        }
        s.truncate(i);
        s.push_str(" …");
    }
    s
}

fn spawn_reader<R: Read + Send + 'static>(r: R, tx: mpsc::Sender<String>) {
    thread::spawn(move || {
        let mut rd = BufReader::with_capacity(16 * 1024, r);
        loop {
            let mut buf = Vec::with_capacity(128);
            match rd.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if tx.send(clean_line(buf)).is_err() {
                        break;
                    }
                }
            }
        }
    });
}

fn kill_group(pid: i32, sig: i32) {
    if pid > 0 {
        unsafe { libc::killpg(pid, sig) };
    }
}

// ---------- reading and editing the config file ----------

fn read_config() -> Result<Config, String> {
    let path = config_path();
    if !path.exists() {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        fs::write(&path, EXAMPLE_CONFIG).map_err(|e| e.to_string())?;
    }
    let txt = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    if txt.trim().is_empty() {
        Ok(Config::default())
    } else {
        serde_yaml::from_str(&txt).map_err(|e| tr!("config_bad", error = e))
    }
}

/// Saving from the app rewrites the whole file, which drops hand-written
/// comments. The first time, the original is kept as config.yaml.bak.
fn write_config(cfg: &Config) -> Result<(), String> {
    let path = config_path();
    let bak = path.with_extension("yaml.bak");
    if path.exists() && !bak.exists() {
        fs::copy(&path, &bak).map_err(|e| tr!("backup_failed", error = e))?;
    }
    let body = serde_yaml::to_string(cfg).map_err(|e| e.to_string())?;
    let txt = format!("{}\n\n{body}", tr!("config_header"));
    let tmp = path.with_extension("yaml.tmp");
    fs::write(&tmp, txt).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

/// Ungrouped ids stay exactly as they were before groups existed.
fn script_id(project: &str, group: Option<&str>, name: &str) -> String {
    match group {
        Some(g) => format!("{project}::{g}/{name}"),
        None => format!("{project}::{name}"),
    }
}

/// How a script is named in the activity log.
fn audit_target(id: &str) -> Value {
    let (project, script) = id.split_once("::").unwrap_or(("", id));
    json!({ "project": project, "script": script })
}

/// Add fields to a JSON object.
fn with(mut target: Value, more: Value) -> Value {
    if let (Value::Object(target), Value::Object(more)) = (&mut target, more) {
        target.extend(more);
    }
    target
}

/// The group named by a script's own `group:` field, if any.
fn loose_group(s: &ScriptCfg) -> Option<&str> {
    s.group.as_deref().filter(|g| !g.trim().is_empty())
}

#[derive(Clone, Copy, PartialEq)]
enum Loc {
    /// Index into the project's own `scripts`.
    Loose(usize),
    /// Group index, then index into that group's `scripts`.
    Group(usize, usize),
}

fn locate(p: &ProjectCfg, id: &str) -> Option<Loc> {
    if let Some(i) = p.scripts.iter().position(|s| script_id(&p.name, loose_group(s), &s.name) == id) {
        return Some(Loc::Loose(i));
    }
    p.groups.iter().enumerate().find_map(|(gi, g)| {
        let i = g.scripts.iter().position(|s| script_id(&p.name, Some(&g.name), &s.name) == id)?;
        Some(Loc::Group(gi, i))
    })
}

/// Groups that only existed to hold scripts disappear with their last one.
fn prune_groups(p: &mut ProjectCfg) {
    p.groups.retain(|g| !(g.scripts.is_empty() && g.cwd.is_none() && !g.npm && g.env.is_empty()));
}

fn blank_to_none(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Add a script (`original_id` = None) or replace an existing one.
/// Returns the id of the saved script.
fn apply_save(
    cfg: &mut Config,
    project: &str,
    original_id: Option<&str>,
    mut script: ScriptCfg,
) -> Result<String, String> {
    script.name = script.name.trim().to_string();
    if script.name.is_empty() {
        return Err(tr!("name_required"));
    }
    script.cmd = blank_to_none(script.cmd.take());
    script.file = blank_to_none(script.file.take());
    script.cwd = blank_to_none(script.cwd.take());
    if script.cmd.is_none() && script.file.is_none() {
        return Err(tr!("command_required"));
    }
    let group = blank_to_none(script.group.take());

    let p = cfg
        .projects
        .iter_mut()
        .find(|p| p.name == project)
        .ok_or_else(|| tr!("project_not_found"))?;
    let old = match original_id {
        Some(id) => Some(locate(p, id).ok_or_else(|| tr!("original_script_not_found"))?),
        None => None,
    };
    let new_id = script_id(&p.name, group.as_deref(), &script.name);
    if original_id != Some(new_id.as_str()) && locate(p, &new_id).is_some() {
        return Err(tr!("script_exists", name = script.name));
    }

    // Where it goes: a `groups:` entry if there is one, else next to other
    // scripts that use the `group:` shorthand, else a new `groups:` entry.
    let dest_group = match &group {
        None => None,
        Some(g) => match p.groups.iter().position(|x| &x.name == g) {
            Some(gi) => Some(gi),
            None if p.scripts.iter().any(|s| loose_group(s) == Some(g.as_str())) => {
                script.group = group.clone();
                None
            }
            None => {
                p.groups.push(GroupCfg { name: g.clone(), ..Default::default() });
                Some(p.groups.len() - 1)
            }
        },
    };

    match (old, dest_group) {
        // Same place: keep its position in the list.
        (Some(Loc::Loose(i)), None) => p.scripts[i] = script,
        (Some(Loc::Group(gi, i)), Some(d)) if gi == d => p.groups[gi].scripts[i] = script,
        _ => {
            match old {
                Some(Loc::Loose(i)) => drop(p.scripts.remove(i)),
                Some(Loc::Group(gi, i)) => drop(p.groups[gi].scripts.remove(i)),
                None => {}
            }
            match dest_group {
                Some(d) => p.groups[d].scripts.push(script),
                None => p.scripts.push(script),
            }
        }
    }
    prune_groups(p);
    Ok(new_id)
}

fn apply_delete(cfg: &mut Config, id: &str) -> Result<(), String> {
    for p in &mut cfg.projects {
        match locate(p, id) {
            Some(Loc::Loose(i)) => drop(p.scripts.remove(i)),
            Some(Loc::Group(gi, i)) => drop(p.groups[gi].scripts.remove(i)),
            None => continue,
        }
        prune_groups(p);
        return Ok(());
    }
    Err(tr!("script_not_found"))
}

/// Names and values the OS would refuse, or silently misread.
fn check_params(params: &BTreeMap<String, String>) -> Result<(), String> {
    for (k, v) in params {
        if k.is_empty() || k.contains(|c: char| c == '=' || c == '\0' || c.is_whitespace()) {
            return Err(tr!("param_name_invalid", key = k));
        }
        if v.contains('\0') {
            return Err(tr!("param_value_invalid", key = k));
        }
    }
    Ok(())
}

/// Add an environment (`original` = None) or change an existing one, and bind
/// it to exactly the given projects. Returns the saved name.
fn apply_save_environment(
    cfg: &mut Config,
    original: Option<&str>,
    mut environment: EnvironmentCfg,
    projects: &[String],
) -> Result<String, String> {
    let name = environment.name.trim().to_string();
    if name.is_empty() {
        return Err(tr!("environment_name_required"));
    }
    check_params(&environment.params)?;
    if original != Some(name.as_str()) && cfg.environments.iter().any(|e| e.name == name) {
        return Err(tr!("environment_exists", name = name));
    }
    environment.name = name.clone();
    let EnvironmentCfg { params, optional, .. } = &mut environment;
    optional.retain(|k| params.contains_key(k));
    match original {
        Some(o) => {
            let e = cfg
                .environments
                .iter_mut()
                .find(|e| e.name == o)
                .ok_or_else(|| tr!("environment_not_found"))?;
            *e = environment;
        }
        None => cfg.environments.push(environment),
    }
    for p in &mut cfg.projects {
        // Rename in place: the order decides which environment is the default.
        for e in &mut p.environments {
            if Some(e.as_str()) == original {
                *e = name.clone();
            }
        }
        if !projects.contains(&p.name) {
            p.environments.retain(|e| *e != name);
        } else if !p.environments.contains(&name) {
            p.environments.push(name.clone());
        }
    }
    Ok(name)
}

fn apply_delete_environment(cfg: &mut Config, name: &str) -> Result<(), String> {
    let i = cfg
        .environments
        .iter()
        .position(|e| e.name == name)
        .ok_or_else(|| tr!("environment_not_found"))?;
    cfg.environments.remove(i);
    for p in &mut cfg.projects {
        p.environments.retain(|e| e != name);
    }
    Ok(())
}

/// What the project editor sends: everything about a project except its scripts.
#[derive(Deserialize)]
struct ProjectInput {
    name: String,
    cwd: String,
    #[serde(default)]
    npm: bool,
    #[serde(default)]
    environments: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
}

/// Add a project (`original` = None) or change an existing one, keeping its
/// scripts and groups. Returns the saved name.
fn apply_save_project(cfg: &mut Config, original: Option<&str>, input: ProjectInput) -> Result<String, String> {
    let name = input.name.trim().to_string();
    let cwd = input.cwd.trim().to_string();
    if name.is_empty() {
        return Err(tr!("name_required"));
    }
    if cwd.is_empty() {
        return Err(tr!("project_folder_required"));
    }
    if original != Some(name.as_str()) && cfg.projects.iter().any(|p| p.name == name) {
        return Err(tr!("project_exists", name = name));
    }
    let mut environments: Vec<String> = Vec::new();
    for e in input.environments {
        if !cfg.environments.iter().any(|x| x.name == e) {
            return Err(tr!("environment_not_found_named", name = e));
        }
        if !environments.contains(&e) {
            environments.push(e);
        }
    }
    match original {
        Some(o) => {
            let p = cfg
                .projects
                .iter_mut()
                .find(|p| p.name == o)
                .ok_or_else(|| tr!("project_not_found"))?;
            p.name = name.clone();
            p.cwd = cwd;
            p.npm = input.npm;
            p.environments = environments;
            p.env = input.env;
        }
        None => cfg.projects.push(ProjectCfg {
            name: name.clone(),
            cwd,
            npm: input.npm,
            environments,
            env: input.env,
            scripts: Vec::new(),
            groups: Vec::new(),
        }),
    }
    Ok(name)
}

/// Folders that never hold the user's own scripts (and can be huge).
const SKIP_DIRS: &[&str] = &["node_modules", "target", "dist", "build", "vendor", "Pods", "venv", "__pycache__"];
const SCAN_DEPTH: usize = 4;
const SCAN_LIMIT: usize = 200;

/// All .sh files under `root`, as paths relative to it, sorted with the
/// top-level ones first. Hidden folders and dependency folders are skipped.
fn find_sh_files(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, rel: &str, depth: usize, out: &mut Vec<String>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            if out.len() >= SCAN_LIMIT {
                return;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(ft) = e.file_type() else { continue }; // symlinks are not followed
            let child = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            if ft.is_dir() {
                if depth < SCAN_DEPTH && !name.starts_with('.') && !SKIP_DIRS.contains(&name.as_str()) {
                    walk(&e.path(), &child, depth + 1, out);
                }
            } else if ft.is_file() && name.len() > 3 && name.to_ascii_lowercase().ends_with(".sh") {
                out.push(child);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, "", 0, &mut out);
    out.sort_by(|a, b| (a.matches('/').count(), a.as_str()).cmp(&(b.matches('/').count(), b.as_str())));
    out
}

/// Id and resolved path of every script that runs a file, in any group.
fn script_files(p: &ProjectCfg) -> Vec<(String, PathBuf)> {
    let root = expand(&p.cwd, &home());
    let mut out = Vec::new();
    let mut add = |group: Option<&str>, dir: &Path, list: &[ScriptCfg]| {
        for s in list {
            let (None, Some(f)) = (&s.cmd, &s.file) else { continue };
            let cwd = s.cwd.as_deref().map(|c| expand(c, dir)).unwrap_or_else(|| dir.to_path_buf());
            out.push((script_id(&p.name, group.or(loose_group(s)), &s.name), expand(f, &cwd)));
        }
    };
    add(None, &root, &p.scripts);
    for g in &p.groups {
        let dir = g.cwd.as_deref().map(|c| expand(c, &root)).unwrap_or_else(|| root.clone());
        add(Some(&g.name), &dir, &g.scripts);
    }
    out
}

/// Add every .sh file under the project's folder as an ungrouped script,
/// except files that some script already runs (whatever its name or group).
/// Returns how many were added.
fn import_sh_scripts(p: &mut ProjectCfg) -> usize {
    let root = expand(&p.cwd, &home());
    let known: HashSet<PathBuf> = script_files(p).iter().filter_map(|(_, f)| fs::canonicalize(f).ok()).collect();
    let mut added = 0;
    for rel in find_sh_files(&root) {
        if fs::canonicalize(root.join(&rel)).is_ok_and(|f| known.contains(&f)) {
            continue;
        }
        // The path is the name: unique, and tells apart scripts/a.sh and tools/a.sh.
        if locate(p, &script_id(&p.name, None, &rel)).is_some() {
            continue;
        }
        p.scripts.push(ScriptCfg { name: rel.clone(), file: Some(format!("./{rel}")), ..Default::default() });
        added += 1;
    }
    added
}

fn apply_delete_project(cfg: &mut Config, name: &str) -> Result<(), String> {
    let i = cfg
        .projects
        .iter()
        .position(|p| p.name == name)
        .ok_or_else(|| tr!("project_not_found"))?;
    cfg.projects.remove(i);
    Ok(())
}

struct Collected<'a> {
    specs: &'a mut HashMap<String, RunSpec>,
    scripts: &'a mut Vec<ScriptView>,
    warnings: &'a mut Vec<String>,
}

/// Turn one list of configured scripts (a project's own, or one group's)
/// into run specs and UI rows.
#[allow(clippy::too_many_arguments)]
fn collect_scripts(
    out: &mut Collected,
    shell: &str,
    project: &str,
    group: Option<&str>,
    cwd: &Path,
    base_env: &BTreeMap<String, String>,
    list: &[ScriptCfg],
    npm: bool,
) {
    let make_id = |g: Option<&str>, name: &str| script_id(project, g, name);

    for s in list {
        let g = group.or(loose_group(s));
        let scwd = s.cwd.as_deref().map(|c| expand(c, cwd)).unwrap_or_else(|| cwd.to_path_buf());
        let launch = match (&s.cmd, &s.file) {
            (Some(c), _) => Launch::Shell { shell: shell.to_string(), cmd: c.clone() },
            (None, Some(f)) => {
                let fp = expand(f, &scwd);
                if !fp.is_file() {
                    out.warnings.push(tr!("script_file_missing", name = s.name, path = fp.display()));
                }
                Launch::File(fp)
            }
            (None, None) => {
                out.warnings.push(tr!("script_needs_command", name = s.name));
                continue;
            }
        };
        let id = make_id(g, &s.name);
        if out.specs.contains_key(&id) {
            out.warnings.push(tr!("script_duplicate", name = s.name));
            continue;
        }
        let mut env = base_env.clone();
        env.extend(s.env.clone());
        out.scripts.push(ScriptView {
            id: id.clone(),
            name: s.name.clone(),
            preview: launch.display(&s.args),
            base: launch.display(&[]),
            args: s.args.clone(),
            env,
            confirm: s.confirm,
            source: "config",
            group: g.map(str::to_string),
            raw: Some(s.clone()),
        });
        out.specs.insert(id, RunSpec { launch, cwd: scwd });
    }

    if npm {
        match npm_scripts(cwd) {
            Ok(found) => {
                let pm = package_manager(cwd);
                for (name, body) in found {
                    let id = make_id(group, &format!("npm:{name}"));
                    let launch = Launch::Npm { shell: shell.to_string(), pm, script: name.clone() };
                    let base = launch.display(&[]);
                    out.specs.insert(id.clone(), RunSpec { launch, cwd: cwd.to_path_buf() });
                    out.scripts.push(ScriptView {
                        id,
                        name,
                        preview: format!("{pm} · {body}"),
                        base,
                        args: Vec::new(),
                        env: base_env.clone(),
                        confirm: false,
                        source: "npm",
                        group: group.map(str::to_string),
                        raw: None,
                    });
                }
            }
            Err(e) => out.warnings.push(match group {
                Some(g) => tr!("group_error", group = g, error = e),
                None => e,
            }),
        }
    }
}

// ---------- commands ----------

#[tauri::command]
fn load_projects(state: State<AppState>) -> Result<LoadResult, String> {
    let path = config_path();
    let cfg = read_config()?;
    let shell = cfg.shell.clone().unwrap_or_else(user_shell);

    let mut specs = HashMap::new();
    let mut projects = Vec::new();
    for p in &cfg.projects {
        let cwd = expand(&p.cwd, &home());
        let mut warnings = Vec::new();
        let mut scripts = Vec::new();
        if !cwd.is_dir() {
            warnings.push(tr!("folder_missing", path = cwd.display()));
        }

        let (environments, missing): (Vec<String>, Vec<String>) =
            p.environments.iter().cloned().partition(|n| cfg.environments.iter().any(|e| e.name == *n));
        for n in missing {
            warnings.push(tr!("environment_missing", name = n));
        }

        let penv = p.env.clone();
        let mut out = Collected { specs: &mut specs, scripts: &mut scripts, warnings: &mut warnings };
        collect_scripts(&mut out, &shell, &p.name, None, &cwd, &penv, &p.scripts, p.npm);
        for g in &p.groups {
            let gcwd = g.cwd.as_deref().map(|c| expand(c, &cwd)).unwrap_or_else(|| cwd.clone());
            if g.cwd.is_some() && !gcwd.is_dir() {
                out.warnings.push(tr!("group_folder_missing", group = g.name, path = gcwd.display()));
            }
            let mut env = penv.clone();
            env.extend(g.env.clone());
            collect_scripts(&mut out, &shell, &p.name, Some(&g.name), &gcwd, &env, &g.scripts, g.npm);
        }

        projects.push(ProjectView {
            name: p.name.clone(),
            cwd: cwd.to_string_lossy().into_owned(),
            raw_cwd: p.cwd.clone(),
            npm: p.npm,
            environments,
            env: p.env.clone(),
            scripts,
            warnings,
        });
    }

    *state.specs.lock().unwrap() = specs;
    let running = state.running.lock().unwrap().keys().cloned().collect();
    Ok(LoadResult {
        config_path: path.to_string_lossy().into_owned(),
        environments: cfg.environments,
        projects,
        running,
    })
}

#[tauri::command]
fn run_script(app: AppHandle, state: State<AppState>, id: String, params: RunParams) -> Result<(), String> {
    check_params(&params.env)?;
    let spec = state
        .specs
        .lock()
        .unwrap()
        .get(&id)
        .cloned()
        .ok_or_else(|| tr!("script_not_found"))?;
    if state.running.lock().unwrap().contains_key(&id) {
        return Err(tr!("already_running"));
    }
    if !spec.cwd.is_dir() {
        return Err(tr!("folder_missing", path = spec.cwd.display()));
    }
    let argv = spec.launch.argv(&params.args);
    let env = base_env();
    let program = resolve_program(&argv[0], env).ok_or_else(|| {
        if argv[0] == "pwsh" {
            tr!("pwsh_missing")
        } else {
            tr!("command_missing", command = argv[0])
        }
    })?;

    let mut cmd = Command::new(&program);
    // Make sure Ctrl+C-style stop works even if our own process ignores SIGINT.
    unsafe {
        cmd.pre_exec(|| {
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            libc::signal(libc::SIGQUIT, libc::SIG_DFL);
            Ok(())
        });
    }
    let mut child = cmd
        .args(&argv[1..])
        .current_dir(&spec.cwd)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .envs(&params.env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0) // so Stop also kills child processes
        .spawn()
        .map_err(|e| tr!("start_failed", error = e))?;

    let started = Instant::now();
    let pid = child.id() as i32;
    audit::record("script.start", with(audit_target(&id), json!({
        "environment": blank_to_none(params.environment),
        "params": params.env.keys().collect::<Vec<_>>(),
        "pid": pid,
    })));
    state.running.lock().unwrap().insert(id.clone(), pid);
    let _ = app.emit("script-status", StatusEvt {
        id: id.clone(),
        state: "running",
        code: None,
        signal: None,
        command: Some(spec.launch.display(&params.args)),
    });

    let (tx, rx) = mpsc::channel::<String>();
    spawn_reader(child.stdout.take().unwrap(), tx.clone());
    spawn_reader(child.stderr.take().unwrap(), tx);

    let running = state.running.clone();
    thread::spawn(move || {
        let mut batch: Vec<String> = Vec::new();
        let mut last_flush = Instant::now();
        let mut last_check = Instant::now();
        let mut exited: Option<(ExitStatus, Instant)> = None;
        let flush = |batch: &mut Vec<String>| {
            if !batch.is_empty() {
                let _ = app.emit("script-output", OutputEvt { id: &id, lines: batch });
                batch.clear();
            }
        };
        loop {
            match rx.recv_timeout(FLUSH_EVERY) {
                Ok(line) => {
                    batch.push(line);
                    if batch.len() >= MAX_BATCH || last_flush.elapsed() >= FLUSH_EVERY {
                        flush(&mut batch);
                        last_flush = Instant::now();
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    flush(&mut batch);
                    last_flush = Instant::now();
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
            // A script may leave a background process holding the output open;
            // once the script itself has exited, stop waiting shortly after.
            if exited.is_none() && last_check.elapsed() >= Duration::from_millis(250) {
                last_check = Instant::now();
                if let Ok(Some(st)) = child.try_wait() {
                    exited = Some((st, Instant::now()));
                }
            }
            if matches!(exited, Some((_, t)) if t.elapsed() > Duration::from_millis(600)) {
                break;
            }
        }
        flush(&mut batch);
        let status = match exited {
            Some((st, _)) => Some(st),
            None => child.wait().ok(),
        };
        {
            let mut r = running.lock().unwrap();
            if r.get(&id) == Some(&pid) {
                r.remove(&id);
            }
        }
        audit::record("script.exit", with(audit_target(&id), json!({
            "code": status.and_then(|s| s.code()),
            "signal": status.and_then(|s| s.signal()),
            "duration_ms": started.elapsed().as_millis() as u64,
            "pid": pid,
        })));
        let _ = app.emit(
            "script-status",
            StatusEvt {
                id: id.clone(),
                state: "exited",
                code: status.and_then(|s| s.code()),
                signal: status.and_then(|s| s.signal()),
                command: None,
            },
        );
    });
    Ok(())
}

#[tauri::command]
fn stop_script(state: State<AppState>, id: String) {
    let Some(pid) = state.running.lock().unwrap().get(&id).copied() else { return };
    kill_group(pid, libc::SIGINT); // like Ctrl+C
    audit::record("script.stop", with(audit_target(&id), json!({ "pid": pid })));
    let running = state.running.clone();
    thread::spawn(move || {
        for (wait, sig) in [(2500, libc::SIGTERM), (2500, libc::SIGKILL)] {
            thread::sleep(Duration::from_millis(wait));
            if running.lock().unwrap().get(&id) != Some(&pid) {
                return;
            }
            kill_group(pid, sig);
        }
    });
}

#[tauri::command]
fn save_script(
    state: State<AppState>,
    project: String,
    original_id: Option<String>,
    script: ScriptCfg,
) -> Result<String, String> {
    if let Some(id) = &original_id {
        if state.running.lock().unwrap().contains_key(id) {
            return Err(tr!("stop_before_edit"));
        }
    }
    let mut cfg = read_config()?;
    let id = apply_save(&mut cfg, &project, original_id.as_deref(), script)?;
    write_config(&cfg)?;
    match original_id {
        None => audit::record("script.create", audit_target(&id)),
        Some(old) => {
            let old = Some(old).filter(|o| *o != id).map(|o| audit_target(&o)["script"].clone());
            audit::record("script.update", with(audit_target(&id), json!({ "renamed_from": old })));
        }
    }
    Ok(id)
}

#[tauri::command]
fn delete_script(state: State<AppState>, id: String) -> Result<(), String> {
    if state.running.lock().unwrap().contains_key(&id) {
        return Err(tr!("stop_before_delete"));
    }
    let mut cfg = read_config()?;
    apply_delete(&mut cfg, &id)?;
    write_config(&cfg)?;
    audit::record("script.delete", audit_target(&id));
    Ok(())
}

fn has_running(state: &AppState, project: &str) -> bool {
    let prefix = format!("{project}::");
    state.running.lock().unwrap().keys().any(|id| id.starts_with(&prefix))
}

#[tauri::command]
fn save_project(
    state: State<AppState>,
    original: Option<String>,
    project: ProjectInput,
    import_sh: Option<bool>,
) -> Result<String, String> {
    if let Some(o) = &original {
        if o != project.name.trim() && has_running(&state, o) {
            return Err(tr!("stop_before_rename"));
        }
    }
    let mut cfg = read_config()?;
    let name = apply_save_project(&mut cfg, original.as_deref(), project)?;
    let mut imported = None;
    if original.is_none() && import_sh == Some(true) {
        if let Some(p) = cfg.projects.iter_mut().find(|p| p.name == name) {
            let added = import_sh_scripts(p);
            imported = Some(last_names(p, added));
        }
    }
    write_config(&cfg)?;
    let action = if original.is_none() { "project.create" } else { "project.update" };
    audit::record(action, json!({
        "project": name,
        "renamed_from": original.filter(|o| *o != name),
        "imported": imported,
    }));
    Ok(name)
}

/// Names of the scripts an import just added at the end.
fn last_names(p: &ProjectCfg, added: usize) -> Vec<String> {
    p.scripts[p.scripts.len() - added..].iter().map(|s| s.name.clone()).collect()
}

#[derive(Serialize)]
struct ScanResult {
    added: usize,
    /// Ids of scripts whose file is gone. They are only reported: the file may
    /// be back after a git checkout, and the entry can hold arguments and env.
    missing: Vec<String>,
}

/// Look for new .sh files in the project's folder and add them.
#[tauri::command(async)]
fn scan_project(name: String) -> Result<ScanResult, String> {
    let mut cfg = read_config()?;
    let p = cfg.projects.iter_mut().find(|p| p.name == name).ok_or_else(|| tr!("project_not_found"))?;
    let root = expand(&p.cwd, &home());
    fs::read_dir(&root).map_err(|e| tr!("folder_unreadable", path = root.display(), error = e))?;
    let added = import_sh_scripts(p);
    let imported = last_names(p, added);
    let missing = script_files(p).into_iter().filter(|(_, f)| !f.is_file()).map(|(id, _)| id).collect();
    if added > 0 {
        write_config(&cfg)?;
        audit::record("project.scan", json!({ "project": name, "imported": imported }));
    }
    Ok(ScanResult { added, missing })
}

#[tauri::command]
fn delete_project(state: State<AppState>, name: String) -> Result<(), String> {
    if has_running(&state, &name) {
        return Err(tr!("stop_before_delete_project"));
    }
    let mut cfg = read_config()?;
    apply_delete_project(&mut cfg, &name)?;
    write_config(&cfg)?;
    audit::record("project.delete", json!({ "project": name }));
    Ok(())
}

/// Names of the parameters that were added, changed or removed.
fn changed_names(before: &BTreeMap<String, String>, after: &BTreeMap<String, String>) -> Vec<String> {
    let names: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    names.into_iter().filter(|k| before.get(*k) != after.get(*k)).cloned().collect()
}

#[tauri::command]
fn save_environment(
    original: Option<String>,
    environment: EnvironmentCfg,
    projects: Vec<String>,
) -> Result<String, String> {
    let mut cfg = read_config()?;
    let before = cfg.environments.iter().find(|e| Some(&e.name) == original.as_ref()).map(|e| e.params.clone());
    let changed = changed_names(&before.unwrap_or_default(), &environment.params);
    let name = apply_save_environment(&mut cfg, original.as_deref(), environment, &projects)?;
    write_config(&cfg)?;
    let action = if original.is_none() { "environment.create" } else { "environment.update" };
    audit::record(action, json!({
        "environment": name,
        "renamed_from": original.filter(|o| *o != name),
        "params": changed,
    }));
    Ok(name)
}

#[tauri::command]
fn delete_environment(name: String) -> Result<(), String> {
    let mut cfg = read_config()?;
    apply_delete_environment(&mut cfg, &name)?;
    write_config(&cfg)?;
    audit::record("environment.delete", json!({ "environment": name }));
    Ok(())
}

/// Native folder picker. Returns None if the user cancels.
#[tauri::command(async)]
fn pick_dir() -> Option<String> {
    let out = Command::new("osascript")
        .args(["-e", &format!("POSIX path of (choose folder with prompt \"{}\")", tr!("pick_folder"))])
        .output()
        .ok()?;
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || path.is_empty() {
        return None;
    }
    let path = if path.len() > 1 { path.trim_end_matches('/').to_string() } else { path };
    // Show paths under the home folder as ~/..., like a hand-written config.
    let home = home().to_string_lossy().into_owned();
    Some(match path.strip_prefix(&home) {
        Some("") => "~".into(),
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ => path,
    })
}

#[tauri::command]
fn open_config() -> Result<(), String> {
    Command::new("open").arg("-t").arg(config_path()).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
fn open_dir(path: String, terminal: bool) -> Result<(), String> {
    if !Path::new(&path).is_dir() {
        return Err(tr!("folder_gone"));
    }
    let mut c = Command::new("open");
    if terminal {
        c.args(["-a", "Terminal"]);
    }
    c.arg(&path).spawn().map(|_| ()).map_err(|e| e.to_string())
}

pub fn run() {
    // Warm up the shell environment in the background so the first Run is instant.
    thread::spawn(|| {
        base_env();
    });

    let app = tauri::Builder::default()
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![set_language, load_projects, run_script, stop_script, save_script, delete_script, save_project, scan_project, delete_project, save_environment, delete_environment, pick_dir, open_config, open_dir, audit::audit_status, audit::audit_entries, audit::set_audit, audit::clear_audit])
        .build(tauri::generate_context!())
        .expect("failed to start ScriptDock");

    app.run(|handle, event| {
        // Quitting the app stops everything it started.
        if let RunEvent::Exit = event {
            let state = handle.state::<AppState>();
            for (id, pid) in state.running.lock().unwrap().iter() {
                kill_group(*pid, libc::SIGTERM);
                audit::record("script.stop", with(audit_target(id), json!({ "pid": pid, "reason": "app_quit" })));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const YAML: &str = r#"
projects:
  - name: work
    cwd: ~/code
    scripts:
      - name: lint
        cmd: npm run lint
      - name: tagged
        cmd: echo hi
        group: tools
    groups:
      - name: shop
        cwd: ./shop
        scripts:
          - name: start:dev
            cmd: npm run start:dev
          - name: deploy
            file: ./deploy.sh
            confirm: true
"#;

    fn placeholders(text: &str) -> BTreeSet<&str> {
        text.split('{').skip(1).filter_map(|s| s.split_once('}')).map(|s| s.0).collect()
    }

    #[test]
    fn locales_match() {
        let own: Vec<Texts> = LOCALES.iter().map(|l| serde_json::from_str(l.2).unwrap()).collect();
        for (texts, locale) in own.iter().zip(LOCALES) {
            assert!(texts.keys().eq(own[0].keys()), "keys of {} differ from English", locale.0);
            for (key, text) in texts {
                if !key.ends_with("_one") {
                    assert_eq!(placeholders(text), placeholders(&own[0][key]), "{}: {key}", locale.0);
                }
            }
        }
    }

    #[test]
    fn every_used_text_exists() {
        let sources = [
            (include_str!("lib.rs"), concat!(" tr", "!(\"")),
            (include_str!("lib.rs"), concat!("(tr", "!(\"")),
            (include_str!("../../ui/app.js"), " t(\""),
            (include_str!("../../ui/app.js"), "(t(\""),
            (include_str!("../../ui/app.js"), "[t(\""),
            (include_str!("../../ui/index.html"), "data-i18n=\""),
            (include_str!("../../ui/index.html"), "data-i18n-title=\""),
            (include_str!("../../ui/index.html"), "data-i18n-placeholder=\""),
        ];
        for (source, start) in sources {
            for part in source.split(start).skip(1) {
                let key = part.split('"').next().unwrap();
                assert!(key == "key" || texts(0).contains_key(key), "no text for {key:?}");
            }
        }
    }

    #[test]
    fn translates() {
        let vars = [("group", "{error}".to_string()), ("error", "x".to_string())];
        assert_eq!(translate(0, "group_error", &vars), "Group “{error}”: x");
        assert_eq!(translate(1, "group_error", &vars), "分组「{error}」：x");
        assert_eq!(translate(1, "group_error", &[]), "分组「{group}」：{error}");
    }

    #[test]
    fn config_path_falls_back_to_the_old_name() {
        let home = std::env::temp_dir().join(format!("script-dock-test-{}", std::process::id()));
        let current = home.join(".config/script-dock/config.yaml");
        let legacy = home.join(".config/script-manager/config.yaml");
        assert_eq!(config_path_in(&home), current);
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        fs::write(&legacy, "").unwrap();
        assert_eq!(config_path_in(&home), legacy);
        fs::create_dir_all(current.parent().unwrap()).unwrap();
        fs::write(&current, "").unwrap();
        assert_eq!(config_path_in(&home), current);
        fs::remove_dir_all(&home).unwrap();
    }

    fn cfg() -> Config {
        serde_yaml::from_str(YAML).unwrap()
    }
    fn cmd(name: &str, group: Option<&str>) -> ScriptCfg {
        ScriptCfg { name: name.into(), group: group.map(Into::into), cmd: Some("echo x".into()), ..Default::default() }
    }

    #[test]
    fn add_to_existing_new_and_shorthand_groups() {
        let mut c = cfg();
        assert_eq!(apply_save(&mut c, "work", None, cmd("build", Some("shop"))).unwrap(), "work::shop/build");
        assert_eq!(apply_save(&mut c, "work", None, cmd("up", Some("admin"))).unwrap(), "work::admin/up");
        assert_eq!(apply_save(&mut c, "work", None, cmd("fmt", Some("tools"))).unwrap(), "work::tools/fmt");
        assert_eq!(apply_save(&mut c, "work", None, cmd("test", None)).unwrap(), "work::test");
        let p = &c.projects[0];
        assert_eq!(p.groups[0].scripts.len(), 3);
        assert_eq!(p.groups[1].name, "admin");
        assert_eq!(p.scripts.last().unwrap().name, "test");
        assert_eq!(p.scripts[2].group.as_deref(), Some("tools"));
        // The result still parses and every script is found again by id.
        let back: Config = serde_yaml::from_str(&serde_yaml::to_string(&c).unwrap()).unwrap();
        for id in ["work::lint", "work::tools/tagged", "work::tools/fmt", "work::shop/deploy", "work::admin/up"] {
            assert!(locate(&back.projects[0], id).is_some(), "{id}");
        }
        assert!(back.projects[0].groups[0].scripts[1].confirm);
    }

    #[test]
    fn edit_in_place_rename_and_move() {
        let mut c = cfg();
        let id = apply_save(&mut c, "work", Some("work::shop/start:dev"), cmd("dev", Some("shop"))).unwrap();
        assert_eq!(id, "work::shop/dev");
        assert_eq!(c.projects[0].groups[0].scripts[0].name, "dev"); // kept its position
        let id = apply_save(&mut c, "work", Some("work::shop/dev"), cmd("dev", None)).unwrap();
        assert_eq!(id, "work::dev");
        assert_eq!(c.projects[0].groups[0].scripts.len(), 1);
        assert!(c.projects[0].scripts.last().unwrap().group.is_none());
    }

    #[test]
    fn rejects_duplicates_and_empty() {
        let mut c = cfg();
        assert!(apply_save(&mut c, "work", None, cmd("lint", None)).is_err());
        assert!(apply_save(&mut c, "work", Some("work::lint"), cmd("deploy", Some("shop"))).is_err());
        assert!(apply_save(&mut c, "work", Some("work::lint"), cmd("lint", None)).is_ok());
        assert!(apply_save(&mut c, "work", None, cmd("  ", None)).is_err());
        assert!(apply_save(&mut c, "work", None, ScriptCfg { name: "x".into(), ..Default::default() }).is_err());
        assert!(apply_save(&mut c, "nope", None, cmd("x", None)).is_err());
    }

    #[test]
    fn projects_add_edit_delete() {
        let mut c = cfg();
        let inp = |name: &str, cwd: &str| ProjectInput { name: name.into(), cwd: cwd.into(), npm: true, environments: Vec::new(), env: BTreeMap::new() };
        assert_eq!(apply_save_project(&mut c, None, inp(" admin ", "~/code/admin")).unwrap(), "admin");
        assert!(apply_save_project(&mut c, None, inp("work", "~/x")).is_err());
        assert!(apply_save_project(&mut c, None, inp("", "~/x")).is_err());
        assert!(apply_save_project(&mut c, None, inp("x", " ")).is_err());
        assert!(apply_save_project(&mut c, Some("admin"), inp("work", "~/x")).is_err());
        // Renaming keeps scripts and groups.
        assert_eq!(apply_save_project(&mut c, Some("work"), inp("shop", "~/code/shop")).unwrap(), "shop");
        let back: Config = serde_yaml::from_str(&serde_yaml::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.projects.len(), 2);
        assert_eq!(back.projects[0].cwd, "~/code/shop");
        assert!(back.projects[0].npm);
        assert!(locate(&back.projects[0], "shop::shop/deploy").is_some());
        assert!(back.projects[1].scripts.is_empty());
        apply_delete_project(&mut c, "shop").unwrap();
        assert_eq!(c.projects.len(), 1);
        assert!(apply_delete_project(&mut c, "shop").is_err());
    }

    fn environment(name: &str, params: &[(&str, &str)]) -> EnvironmentCfg {
        EnvironmentCfg {
            name: name.into(),
            params: params.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            optional: BTreeSet::new(),
        }
    }

    #[test]
    fn environments_crud_and_binding() {
        let mut c = cfg();
        let work = ["work".to_string()];
        assert_eq!(apply_save_environment(&mut c, None, environment(" sandbox ", &[("PORT", "47821")]), &work).unwrap(), "sandbox");
        apply_save_environment(&mut c, None, environment("prod", &[]), &work).unwrap();
        assert_eq!(c.projects[0].environments, ["sandbox", "prod"]);
        // Bad names, duplicates and bad parameters are refused.
        assert!(apply_save_environment(&mut c, None, environment("prod", &[]), &[]).is_err());
        assert!(apply_save_environment(&mut c, Some("prod"), environment("sandbox", &[]), &[]).is_err());
        assert!(apply_save_environment(&mut c, None, environment(" ", &[]), &[]).is_err());
        assert!(apply_save_environment(&mut c, None, environment("x", &[("A=B", "1")]), &[]).is_err());
        assert!(apply_save_environment(&mut c, Some("gone"), environment("x", &[]), &[]).is_err());
        assert_eq!(c.projects[0].environments, ["sandbox", "prod"]);
        // Renaming keeps the binding and its position; values stay strings.
        apply_save_environment(&mut c, Some("sandbox"), environment("dev", &[("PORT", "47822")]), &work).unwrap();
        let mut c: Config = serde_yaml::from_str(&serde_yaml::to_string(&c).unwrap()).unwrap();
        assert_eq!(c.projects[0].environments, ["dev", "prod"]);
        assert_eq!(c.environments[0].params["PORT"], "47822");
        // Unbinding, then deleting.
        apply_save_environment(&mut c, Some("dev"), environment("dev", &[]), &[]).unwrap();
        assert_eq!(c.projects[0].environments, ["prod"]);
        apply_delete_environment(&mut c, "prod").unwrap();
        assert!(c.projects[0].environments.is_empty());
        assert!(apply_delete_environment(&mut c, "prod").is_err());
        // The project editor can bind too, but only environments that exist.
        let inp = |e: &str| ProjectInput {
            name: "work".into(),
            cwd: "~/code".into(),
            npm: false,
            environments: vec![e.into(), e.into()],
            env: BTreeMap::new(),
        };
        apply_save_project(&mut c, Some("work"), inp("dev")).unwrap();
        assert_eq!(c.projects[0].environments, ["dev"]);
        assert!(apply_save_project(&mut c, Some("work"), inp("nope")).is_err());
    }

    #[test]
    fn optional_params() {
        let mut c = cfg();
        let mut e = environment("prod", &[("A", "1"), ("B", "2")]);
        e.optional = ["B", "GONE"].map(String::from).into();
        apply_save_environment(&mut c, None, e, &[]).unwrap();
        let back: Config = serde_yaml::from_str(&serde_yaml::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.environments[0].params.len(), 2);
        assert!(back.environments[0].optional.iter().eq(["B"])); // unknown names are dropped
        // Configs from before this field existed pass everything.
        let old: EnvironmentCfg = serde_yaml::from_str("{name: x, params: {A: '1'}}").unwrap();
        assert!(old.optional.is_empty());
    }

    #[test]
    fn launch_adds_arguments() {
        let args = ["--tag".to_string(), "it's v1; ls".to_string()];
        let sh = Launch::Shell { shell: "/bin/sh".into(), cmd: "printf '%s|' a".into() };
        assert_eq!(sh.display(&[]), "printf '%s|' a");
        let argv = sh.argv(&args);
        let out = Command::new(&argv[0]).args(&argv[1..]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "a|--tag|it's v1; ls|");

        let npm = |pm| Launch::Npm { shell: "/bin/sh".into(), pm, script: "build".into() };
        assert_eq!(npm("npm").display(&[]), "npm run build");
        assert_eq!(npm("npm").display(&args[..1]), "npm run build -- --tag");
        assert_eq!(npm("pnpm").display(&args[..1]), "pnpm run build --tag");

        let file = Launch::File("/x/a.sh".into());
        assert_eq!(file.argv(&args), ["/bin/bash", "/x/a.sh", "--tag", "it's v1; ls"]);
    }

    #[test]
    fn imports_sh_files() {
        let root = std::env::temp_dir().join(format!("sm-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for d in ["scripts/deep", "node_modules/pkg", ".git/hooks"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        for f in ["build.sh", "Run.SH", "notes.txt", "scripts/deploy.sh", "scripts/deep/x.sh", "node_modules/pkg/i.sh", ".git/hooks/h.sh"] {
            fs::write(root.join(f), "").unwrap();
        }
        assert_eq!(find_sh_files(&root), ["Run.SH", "build.sh", "scripts/deploy.sh", "scripts/deep/x.sh"]);

        let mut p = ProjectCfg {
            name: "shop".into(),
            cwd: root.to_string_lossy().into_owned(),
            npm: false,
            environments: Vec::new(),
            env: BTreeMap::new(),
            scripts: Vec::new(),
            groups: Vec::new(),
        };
        assert_eq!(import_sh_scripts(&mut p), 4);
        assert_eq!(import_sh_scripts(&mut p), 0); // nothing twice
        assert_eq!(p.scripts[2].name, "scripts/deploy.sh");
        assert_eq!(p.scripts[2].file.as_deref(), Some("./scripts/deploy.sh"));
        assert!(p.scripts.iter().all(|s| s.group.is_none()));
        assert!(locate(&p, "shop::scripts/deploy.sh").is_some());

        // Renamed and grouped scripts still count as imported; only new files are added.
        let mut moved = p.scripts.remove(2);
        moved.name = "deploy".into();
        moved.file = Some("deploy.sh".into());
        p.groups.push(GroupCfg { name: "ops".into(), cwd: Some("./scripts".into()), scripts: vec![moved], ..Default::default() });
        assert_eq!(import_sh_scripts(&mut p), 0);
        fs::write(root.join("new.sh"), "").unwrap();
        assert_eq!(import_sh_scripts(&mut p), 1);
        // A deleted file is found by the id of its script.
        fs::remove_file(root.join("scripts/deploy.sh")).unwrap();
        let gone: Vec<_> = script_files(&p).into_iter().filter(|(_, f)| !f.is_file()).map(|(id, _)| id).collect();
        assert_eq!(gone, ["shop::ops/deploy"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn audit_details_hold_names_only() {
        let map = |v: &[(&str, &str)]| v.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>();
        let before = map(&[("SAME", "1"), ("CHANGED", "1"), ("GONE", "1")]);
        let after = map(&[("SAME", "1"), ("CHANGED", "2"), ("NEW", "1")]);
        assert_eq!(changed_names(&before, &after), ["CHANGED", "GONE", "NEW"]);
        assert_eq!(audit_target("work::shop/deploy"), json!({ "project": "work", "script": "shop/deploy" }));
    }

    #[test]
    fn delete_and_prune() {
        let mut c = cfg();
        apply_save(&mut c, "work", None, cmd("up", Some("admin"))).unwrap();
        apply_delete(&mut c, "work::admin/up").unwrap();
        assert_eq!(c.projects[0].groups.len(), 1); // bare group removed
        apply_delete(&mut c, "work::shop/start:dev").unwrap();
        apply_delete(&mut c, "work::shop/deploy").unwrap();
        assert_eq!(c.projects[0].groups.len(), 1); // shop has a cwd, so it stays
        apply_delete(&mut c, "work::tools/tagged").unwrap();
        assert_eq!(c.projects[0].scripts.len(), 1);
        assert!(apply_delete(&mut c, "work::gone").is_err());
    }
}
