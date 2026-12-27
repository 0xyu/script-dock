// ScriptDock UI — plain JS, no framework.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const MAX_LOG_LINES = 3000; // per script, older lines are dropped
const ANSI = /\x1b\[[0-?]*[ -\/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[@-Z\\-_]/g;

const $ = (s) => document.querySelector(s);
const el = (tag, cls, text) => {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text != null) n.textContent = text;
  return n;
};

let projects = [];
let environments = [];   // [{ name, params, optional? }]
let current = 0;         // index of selected project
let selected = null;     // id of script whose log is shown
const logs = new Map();  // id -> string[]
const status = new Map(); // id -> { state: 'running' | 'exited', code, signal }
const scriptById = new Map();
// Collapsed groups ("project/group"), remembered between launches.
const collapsed = new Set(JSON.parse(localStorage.getItem("collapsed-groups") || "[]"));

// ---------- language ----------

// The texts live in src-tauri/locales/*.json and are shared with the backend.
let strings = {};
let language = "en";

// Look up a text and fill in its {placeholders}. "key_one" is used when n is 1.
function t(key, vars = {}) {
  const text = (vars.n === 1 && strings[`${key}_one`]) || strings[key] || key;
  return text.replace(/\{(\w+)\}/g, (all, name) => (name in vars ? String(vars[name]) : all));
}

async function setLanguage(code) {
  const res = await invoke("set_language", { code });
  strings = res.strings;
  language = res.current;
  document.documentElement.lang = language;
  document.querySelectorAll("[data-i18n]").forEach((n) => { n.textContent = t(n.dataset.i18n); });
  document.querySelectorAll("[data-i18n-title]").forEach((n) => { n.title = t(n.dataset.i18nTitle); });
  document.querySelectorAll("[data-i18n-placeholder]").forEach((n) => { n.placeholder = t(n.dataset.i18nPlaceholder); });
  for (const select of document.querySelectorAll(".lang")) {
    select.replaceChildren(...res.languages.map(([c, name]) => new Option(name, c)));
    select.value = language;
  }
}

// ---------- data ----------

async function load() {
  try {
    const res = await invoke("load_projects");
    projects = res.projects;
    environments = res.environments;
    scriptById.clear();
    projects.forEach((p, pi) => p.scripts.forEach((s) => scriptById.set(s.id, { ...s, pi })));
    for (const id of res.running) if (!status.has(id)) status.set(id, { state: "running" });
    if (current >= projects.length) current = 0;
    if (selected && !scriptById.has(selected)) selected = null;
    renderAll();
  } catch (e) {
    projects = [];
    renderAll();
    showBanner(String(e), true);
  }
}

function isRunning(id) {
  return status.get(id)?.state === "running";
}

// ---------- rendering ----------

function renderAll() {
  renderSidebar();
  renderProject();
  renderLog();
}

function renderSidebar() {
  const nav = $("#projects");
  nav.replaceChildren();
  projects.forEach((p, i) => {
    const item = el("div", "proj" + (i === current ? " active" : ""));
    item.append(el("span", "name", p.name));
    const n = p.scripts.filter((s) => isRunning(s.id)).length;
    if (n) item.append(el("span", "count", `● ${n}`));
    if (p.warnings.length) item.append(el("span", "warn", "!"));
    item.onclick = () => {
      current = i;
      renderAll();
    };
    nav.append(item);
  });
}

function showBanner(text, isError = false) {
  const b = $("#banner");
  b.hidden = !text;
  b.textContent = text || "";
  b.className = isError ? "error" : "";
}

function renderProject() {
  const p = projects[current];
  const box = $("#scripts");
  box.replaceChildren();
  if (!p) {
    $("#p-name").textContent = t("no_projects");
    $("#p-cwd").textContent = t("no_projects_hint");
    $("#btn-term").hidden = true;
    $("#btn-add").hidden = true;
    $("#btn-edit-proj").hidden = true;
    $("#btn-scan").hidden = true;
    showBanner("");
    return;
  }
  $("#btn-term").hidden = false;
  $("#btn-edit-proj").hidden = false;
  $("#btn-scan").hidden = false;
  $("#btn-add").hidden = false;
  $("#p-name").textContent = p.name;
  $("#p-cwd").textContent = p.cwd;
  showBanner(p.warnings.join("\n"));

  if (!p.scripts.length) box.append(el("div", "empty", t("no_scripts")));

  const loose = p.scripts.filter((s) => !s.group);
  const named = new Map(); // group name -> scripts, in config order
  for (const s of p.scripts) {
    if (!s.group) continue;
    if (!named.has(s.group)) named.set(s.group, []);
    named.get(s.group).push(s);
  }

  const own = loose.filter((s) => s.source === "config");
  const npm = loose.filter((s) => s.source === "npm");
  if (own.length && (npm.length || named.size)) box.append(el("div", "group-title", t("scripts")));
  for (const s of own) box.append(renderRow(s));

  for (const [name, list] of named) {
    const key = groupKey(p.name, name);
    const isClosed = collapsed.has(key);
    const head = el("div", "group-head" + (isClosed ? " closed" : ""));
    head.dataset.group = key;
    head.append(el("span", "chev", "▾"), el("span", "gname", name), el("span", "gcount", String(list.length)));
    head.append(el("span", "grun"));
    const add = el("button", "ghost small hover-only", "＋");
    add.title = t("new_script_in", { name });
    add.onclick = (e) => { e.stopPropagation(); openEditor(null, name); };
    head.append(add);
    head.onclick = () => toggleGroup(key);
    box.append(head);
    const body = el("div", "group-body");
    body.hidden = isClosed;
    for (const s of list) body.append(renderRow(s));
    box.append(body);
    refreshGroupHead(key);
  }

  if (npm.length) box.append(el("div", "group-title", "package.json"));
  for (const s of npm) box.append(renderRow(s));
}

function groupKey(project, group) {
  return `${project}/${group}`;
}

function toggleGroup(key) {
  collapsed.has(key) ? collapsed.delete(key) : collapsed.add(key);
  localStorage.setItem("collapsed-groups", JSON.stringify([...collapsed]));
  const head = document.querySelector(`.group-head[data-group="${CSS.escape(key)}"]`);
  if (!head) return;
  head.classList.toggle("closed", collapsed.has(key));
  head.nextElementSibling.hidden = collapsed.has(key);
}

// Show how many scripts of the group are running (visible even when collapsed).
function refreshGroupHead(key) {
  const head = document.querySelector(`.group-head[data-group="${CSS.escape(key)}"]`);
  if (!head) return;
  const p = projects[current];
  const n = p.scripts.filter((s) => s.group && groupKey(p.name, s.group) === key && isRunning(s.id)).length;
  head.querySelector(".grun").textContent = n ? `● ${n}` : "";
}

function dotClass(id) {
  const st = status.get(id);
  if (!st) return "dot";
  if (st.state === "running") return "dot running";
  if (st.signal) return "dot"; // stopped by you, not a failure
  return st.code === 0 ? "dot ok" : "dot fail";
}

function renderRow(s) {
  const row = el("div", "row" + (s.id === selected ? " selected" : ""));
  row.dataset.id = s.id;
  row.append(el("span", dotClass(s.id)));
  const info = el("div", "info");
  info.append(el("div", "sname", s.name), el("div", "prev", s.preview));
  info.title = s.preview;
  row.append(info);

  if (s.raw) {
    const edit = el("button", "ghost small hover-only", t("edit"));
    edit.onclick = (e) => { e.stopPropagation(); openEditor(s); };
    edit.ondblclick = (e) => e.stopPropagation();
    row.append(edit);
  }

  const btn = el("button", "run");
  if (isRunning(s.id)) {
    btn.textContent = t("stop");
    btn.classList.add("stop");
  } else {
    btn.textContent = t("run");
    btn.classList.add("go");
  }
  btn.onclick = (e) => {
    e.stopPropagation();
    toggle(s.id);
  };
  row.append(btn);
  row.onclick = () => select(s.id);
  row.ondblclick = () => !isRunning(s.id) && toggle(s.id);
  return row;
}

function refreshRow(id) {
  const old = document.querySelector(`.row[data-id="${CSS.escape(id)}"]`);
  const s = scriptById.get(id);
  if (old && s) old.replaceWith(renderRow(s));
}

function statusText(id) {
  const st = status.get(id);
  if (!st) return ["", ""];
  if (st.state === "running") return [t("running"), "running"];
  if (st.signal) return [t("stopped", { signal: st.signal }), ""];
  return st.code === 0 ? [t("done"), ""] : [t("failed", { code: st.code }), "fail"];
}

function renderLog() {
  const body = $("#log-body");
  const s = selected && scriptById.get(selected);
  $("#log-title").textContent = s ? s.name : t("log");
  const [txt, cls] = s ? statusText(selected) : ["", ""];
  $("#log-status").textContent = txt;
  $("#log-status").className = cls;
  const lines = (s && logs.get(selected)) || [];
  body.textContent = lines.length ? lines.join("\n") + "\n" : s ? "" : t("select_script");
  body.scrollTop = body.scrollHeight;
}

// ---------- actions ----------

function select(id) {
  selected = id;
  const sc = scriptById.get(id);
  if (sc?.group && sc.pi === current) {
    const key = groupKey(projects[sc.pi].name, sc.group);
    if (collapsed.has(key)) toggleGroup(key); // make sure the selected script is visible
  }
  document.querySelectorAll(".row.selected").forEach((r) => r.classList.remove("selected"));
  document.querySelector(`.row[data-id="${CSS.escape(id)}"]`)?.classList.add("selected");
  renderLog();
}

function pushLog(id, lines) {
  let arr = logs.get(id);
  if (!arr) logs.set(id, (arr = []));
  for (const l of lines) arr.push(l);
  if (arr.length > MAX_LOG_LINES) arr.splice(0, arr.length - MAX_LOG_LINES);

  if (id !== selected) return;
  const body = $("#log-body");
  const atBottom = body.scrollHeight - body.scrollTop - body.clientHeight < 40;
  if (body.childNodes.length > 300) {
    body.textContent = arr.join("\n") + "\n"; // compact occasionally
  } else {
    body.append(document.createTextNode(lines.join("\n") + "\n"));
  }
  if (atBottom) body.scrollTop = body.scrollHeight;
}

async function toggle(id) {
  const s = scriptById.get(id);
  if (!s) return;
  select(id);
  if (isRunning(id)) {
    await invoke("stop_script", { id });
    return;
  }
  openRunner(s);
}

// Look for new .sh files in the project's folder. Scripts whose file is gone
// are listed, and only removed if the user asks for it.
async function scanProject() {
  const name = projects[current]?.name;
  if (!name || $("#btn-scan").disabled) return;
  $("#btn-scan").disabled = true;
  try {
    const { added, missing } = await invoke("scan_project", { name });
    await load();
    const p = projects[current];
    if (p?.name !== name) return;
    const summary = added ? t("scripts_added", { n: added }) : t("no_new_scripts");
    showBanner([summary, ...p.warnings].join("\n"));
    if (!p.warnings.length) $("#banner").className = "info";
    if (missing.length) {
      const btn = el("button", "small", t("remove_missing", { n: missing.length }));
      btn.onclick = () => removeScripts(missing);
      $("#banner").append(el("br"), btn);
    }
  } catch (e) {
    showBanner(String(e), true);
  } finally {
    $("#btn-scan").disabled = false;
  }
}

async function removeScripts(ids) {
  const errors = [];
  for (const id of ids) {
    try {
      await invoke("delete_script", { id });
      logs.delete(id);
      status.delete(id);
    } catch (e) {
      errors.push(t("named_error", { name: scriptById.get(id)?.name || id, error: e }));
    }
  }
  await load();
  if (errors.length) showBanner(errors.join("\n"), true);
}

// ---------- events from the backend ----------

listen("script-output", ({ payload }) => {
  pushLog(payload.id, payload.lines.map((l) => l.replace(ANSI, "")));
});

listen("script-status", ({ payload }) => {
  const { id, state, code, signal, command } = payload;
  status.set(id, { state, code, signal });
  if (state === "running") {
    const env = runEnv.get(id);
    pushLog(id, [`▶ ${new Date().toLocaleTimeString(language)}  ${env ? `[${env}] ` : ""}${command}`]);
  }
  if (state === "exited") {
    const time = new Date().toLocaleTimeString(language);
    const how = signal ? t("stopped", { signal }) : `exit ${code}`;
    pushLog(id, [`■ ${time}  ${how}`, ""]);
  }
  refreshRow(id);
  renderSidebar();
  const sc = scriptById.get(id);
  if (sc?.group && sc.pi === current) refreshGroupHead(groupKey(projects[sc.pi].name, sc.group));
  if (id === selected) {
    const [txt, cls] = statusText(id);
    $("#log-status").textContent = txt;
    $("#log-status").className = cls;
  }
});

// ---------- palette (⌘K) ----------

let palItems = [];
let palIndex = 0;

function openPalette() {
  $("#palette").hidden = false;
  $("#pal-input").value = "";
  renderPalette();
  $("#pal-input").focus();
}
function closePalette() {
  $("#palette").hidden = true;
}
function renderPalette() {
  const q = $("#pal-input").value.trim().toLowerCase().split(/\s+/).filter(Boolean);
  palItems = [...scriptById.values()].filter((s) => {
    const hay = `${projects[s.pi].name} ${s.group || ""} ${s.name}`.toLowerCase();
    return q.every((w) => hay.includes(w));
  });
  palIndex = Math.min(palIndex, Math.max(0, palItems.length - 1));
  const ul = $("#pal-list");
  ul.replaceChildren();
  palItems.slice(0, 60).forEach((s, i) => {
    const li = el("li", i === palIndex ? "on" : "");
    li.append(el("span", "pp", projects[s.pi].name + " ›" + (s.group ? ` ${s.group} ›` : "")), el("span", "", s.name));
    li.append(el("span", "tag", isRunning(s.id) ? t("running_enter_stops") : s.source === "npm" ? "npm" : ""));
    li.onclick = () => { palIndex = i; palRun(); };
    ul.append(li);
  });
}
function palRun() {
  const s = palItems[palIndex];
  if (!s) return;
  closePalette();
  current = s.pi;
  selected = s.id;
  renderAll();
  toggle(s.id);
}
$("#pal-input").addEventListener("input", () => { palIndex = 0; renderPalette(); });
$("#pal-input").addEventListener("keydown", (e) => {
  if (e.key === "ArrowDown") { palIndex = Math.min(palIndex + 1, palItems.length - 1); renderPalette(); e.preventDefault(); }
  else if (e.key === "ArrowUp") { palIndex = Math.max(palIndex - 1, 0); renderPalette(); e.preventDefault(); }
  else if (e.key === "Enter") { palRun(); e.preventDefault(); }
});
$("#palette").addEventListener("mousedown", (e) => { if (e.target.id === "palette") closePalette(); });

// ---------- editor (add / edit / delete a script) ----------

let editing = null; // { project, originalId } while the dialog is open
let deleteArmed = null;

function splitArgs(str) {
  const out = [];
  let cur = "", quote = null, started = false;
  for (const ch of str) {
    if (quote) {
      if (ch === quote) quote = null;
      else cur += ch;
    } else if (ch === '"' || ch === "'") {
      quote = ch;
      started = true;
    } else if (/\s/.test(ch)) {
      if (cur || started) out.push(cur);
      cur = "";
      started = false;
    } else cur += ch;
  }
  if (cur || started) out.push(cur);
  return out;
}
function joinArgs(args) {
  return args.map((a) => {
    if (/^[^\s"']+$/.test(a)) return a;
    if (!a.includes('"')) return `"${a}"`;
    return `'${a.replaceAll("'", `'"'"'`)}'`; // both kinds of quotes: 'it'"'"'s'
  }).join(" ");
}

function edKind() {
  return document.querySelector('input[name="ed-kind"]:checked').value;
}
function syncKind() {
  $("#ed-cmd-wrap").hidden = edKind() !== "cmd";
  $("#ed-file-wrap").hidden = edKind() !== "file";
}
function edError(text) {
  $("#ed-error").hidden = !text;
  $("#ed-error").textContent = text || "";
}
function resetDelete() {
  clearTimeout(deleteArmed);
  deleteArmed = null;
  $("#ed-delete").textContent = t("delete");
}

// `s` = script to edit, or null to add a new one (optionally into `group`).
function openEditor(s, group) {
  const p = projects[s ? scriptById.get(s.id).pi : current];
  if (!p) return;
  closePalette();
  const raw = s?.raw || {};
  editing = { project: p.name, originalId: s ? s.id : null };
  $("#ed-title").textContent = s ? t("edit_script_title", { project: p.name }) : t("new_script_title", { project: p.name });
  $("#ed-name").value = raw.name || "";
  $("#ed-group").value = (s ? s.group : group) || "";
  $("#ed-groups").replaceChildren(
    ...[...new Set(p.scripts.map((x) => x.group).filter(Boolean))].map((g) => {
      const o = el("option");
      o.value = g;
      return o;
    })
  );
  const kind = raw.cmd == null && raw.file != null ? "file" : "cmd";
  document.querySelector(`input[name="ed-kind"][value="${kind}"]`).checked = true;
  $("#ed-cmd").value = raw.cmd || "";
  $("#ed-file").value = raw.file || "";
  $("#ed-args").value = joinArgs(raw.args || []);
  $("#ed-cwd").value = raw.cwd || "";
  $("#ed-env").value = Object.entries(raw.env || {}).map(([k, v]) => `${k}=${v}`).join("\n");
  $("#ed-confirm").checked = !!raw.confirm;
  $("#ed-delete").hidden = !s;
  resetDelete();
  edError("");
  syncKind();
  $("#editor").hidden = false;
  $("#ed-name").focus();
}

function closeEditor() {
  $("#editor").hidden = true;
  editing = null;
  resetDelete();
}

async function saveEditor() {
  if (!editing) return;
  const env = {};
  for (const line of $("#ed-env").value.split("\n")) {
    if (!line.trim()) continue;
    const i = line.indexOf("=");
    if (i < 1) return edError(t("env_format", { line: line.trim() }));
    env[line.slice(0, i).trim()] = line.slice(i + 1).trim();
  }
  const kind = edKind();
  const script = {
    name: $("#ed-name").value,
    group: $("#ed-group").value.trim() || null,
    cmd: kind === "cmd" ? $("#ed-cmd").value : null,
    file: kind === "file" ? $("#ed-file").value : null,
    args: splitArgs($("#ed-args").value),
    cwd: $("#ed-cwd").value.trim() || null,
    env,
    confirm: $("#ed-confirm").checked,
  };
  const { project, originalId } = editing;
  try {
    const id = await invoke("save_script", { project, originalId, script });
    if (originalId && originalId !== id) {
      // Renamed or moved: keep its log and last result.
      for (const m of [logs, status, remembered]) {
        if (m.has(originalId)) m.set(id, m.get(originalId));
        m.delete(originalId);
      }
      saveRemembered();
    }
    closeEditor();
    await load();
    if (scriptById.has(id)) select(id);
  } catch (e) {
    edError(String(e));
  }
}

async function deleteEditor() {
  if (!editing?.originalId) return;
  if (!deleteArmed) {
    $("#ed-delete").textContent = t("confirm_delete");
    deleteArmed = setTimeout(resetDelete, 3000);
    return;
  }
  const id = editing.originalId;
  try {
    await invoke("delete_script", { id });
    logs.delete(id);
    status.delete(id);
    remembered.delete(id);
    saveRemembered();
    closeEditor();
    await load();
  } catch (e) {
    resetDelete();
    edError(String(e));
  }
}

$("#ed-form").addEventListener("submit", (e) => { e.preventDefault(); saveEditor(); });
$("#ed-form").addEventListener("keydown", (e) => {
  if (e.key === "Enter" && e.metaKey) { e.preventDefault(); saveEditor(); }
});
document.querySelectorAll('input[name="ed-kind"]').forEach((r) => r.addEventListener("change", syncKind));
$("#ed-cancel").onclick = closeEditor;
$("#ed-delete").onclick = deleteEditor;
$("#editor").addEventListener("mousedown", (e) => { if (e.target.id === "editor") closeEditor(); });
$("#btn-add").onclick = () => openEditor(null);

// ---------- parameter rows (shared by the environment manager and the run dialog) ----------

// `from` says where a default comes from; leave it out to hide that column.
// `on` = passed to the script (run dialog), or passed by default (environment).
function addParam(box, key = "", value = "", from = null, on = true) {
  const row = el("div", "param");
  const use = el("input", "use");
  use.type = "checkbox";
  use.checked = on;
  use.title = from == null ? t("pass_by_default") : t("pass_this_run");
  const sync = () => row.classList.toggle("off", !use.checked);
  use.onchange = sync;
  sync();
  const k = el("input", "key");
  k.placeholder = "KEY";
  k.spellcheck = false;
  k.value = key;
  // A textarea, because an <input> would silently drop line breaks in a value.
  const v = el("textarea", "val");
  v.placeholder = t("value");
  v.spellcheck = false;
  v.value = value;
  v.rows = Math.min(value.split("\n").length, 5);
  const del = el("button", "ghost small", "✕");
  del.type = "button";
  del.title = t("remove_param");
  del.onclick = () => {
    row.remove();
    box.dispatchEvent(new Event("input", { bubbles: true })); // removing a row is a change too
  };
  row.append(use, k, v);
  if (from != null) {
    const tag = el("span", "from", from);
    tag.title = from;
    row.append(tag);
  }
  row.append(del);
  box.append(row);
  return k;
}

// Returns { params: { KEY: value }, off: [KEY] }, where `off` lists the
// parameters that are not ticked. Throws a message for the user.
function readParams(box) {
  const out = new Map();
  const off = [];
  for (const row of box.children) {
    const key = row.querySelector(".key").value.trim();
    const value = row.querySelector(".val").value;
    if (!key && !value) continue;
    if (!key) throw t("param_name_missing", { value });
    if (/[\s=]/.test(key)) throw t("param_name_bad", { key });
    if (out.has(key)) throw t("param_duplicate", { key });
    out.set(key, value);
    if (!row.querySelector(".use").checked) off.push(key);
  }
  return { params: Object.fromEntries(out), off };
}

function showError(sel, text) {
  $(sel).hidden = !text;
  $(sel).textContent = text || "";
}

// Enter submits (Shift+Enter = line break). Ignores a held-down key, and the
// Enter that picks a word in a Chinese input method.
function submitOnEnter(form, submit) {
  form.addEventListener("submit", (e) => { e.preventDefault(); submit(); });
  form.addEventListener("keydown", (e) => {
    if (e.key !== "Enter" || e.isComposing || e.keyCode === 229) return;
    if (e.repeat) return e.preventDefault();
    if (e.target.tagName === "TEXTAREA" && !e.shiftKey) { e.preventDefault(); submit(); }
  });
}

function checkbox(label, value, checked) {
  const wrap = el("label", "check");
  const box = el("input");
  box.type = "checkbox";
  box.value = value;
  box.checked = checked;
  wrap.append(box, label);
  return wrap;
}
const checkedValues = (sel) => [...document.querySelectorAll(`${sel} input:checked`)].map((c) => c.value);

// ---------- run dialog ----------

let runner = null; // { id, defaults } while the dialog is open
let runArmed = null; // timeout, while a confirm: true script waits for the second click
const runEnv = new Map(); // id -> environment name of the last run, for the log
// Script id -> what to start the run dialog with next time, kept between launches:
// { environment, args?, params: { KEY: { value?, on? } } }. Only differences from
// the defaults are kept, so later changes to the config still come through.
const remembered = new Map(Object.entries(JSON.parse(localStorage.getItem("remembered-runs") || "{}")));

function saveRemembered() {
  localStorage.setItem("remembered-runs", JSON.stringify(Object.fromEntries(remembered)));
}

function resetRunArmed() {
  clearTimeout(runArmed);
  runArmed = null;
  $("#run-go").textContent = t("run");
  $("#run-go").classList.remove("armed");
}

function openRunner(s) {
  const p = projects[s.pi];
  // Ignored if the environment is no longer bound: its values may not fit another one.
  let last = remembered.get(s.id);
  if (last?.environment && !p.environments.includes(last.environment)) last = null;
  runner = { id: s.id, defaults: {}, optional: new Set(), last };
  $("#run-title").textContent = t("run_title", { script: `${p.name} › ${s.group ? `${s.group} › ` : ""}${s.name}` });
  $("#run-base").textContent = s.base;
  const options = p.environments.map((n) => new Option(n, n));
  $("#run-env").replaceChildren(...options, new Option(t("no_environment"), ""));
  $("#run-env").value = last ? last.environment : p.environments[0] || "";
  $("#run-env-wrap").hidden = !p.environments.length;
  $("#run-args").value = last?.args ?? joinArgs(s.args);
  $("#run-remember").checked = true;
  $("#run-params").replaceChildren();
  fillRunParams();
  resetRunArmed();
  showError("#run-error", "");
  $("#run-go").disabled = false;
  $("#runner").hidden = false;
  $("#run-go").focus();
}

// Load the defaults of the chosen environment, on top of the script's own env.
// Parameters added by hand stay, unless the environment defines them too.
// What was remembered applies only to the environment it was used with.
function fillRunParams() {
  const s = scriptById.get(runner.id);
  const env = environments.find((e) => e.name === $("#run-env").value);
  const before = runner.defaults;
  // A parameter that is off by default doesn't hide the script's own value.
  const optional = new Set((env?.optional || []).filter((k) => !Object.hasOwn(s.env, k)));
  const fromEnv = Object.fromEntries(
    Object.entries(env?.params || {}).filter(([k]) => optional.has(k) || !env.optional?.includes(k))
  );
  const defaults = { ...s.env, ...fromEnv };
  const box = $("#run-params");
  const added = [...box.children]
    .map((row) => [row.querySelector(".key").value.trim(), row.querySelector(".val").value, row.querySelector(".use").checked])
    .filter(([k, v]) => (k || v) && !Object.hasOwn(before, k) && !Object.hasOwn(defaults, k));
  const last = runner.last?.environment === $("#run-env").value ? runner.last.params : {};
  box.replaceChildren();
  for (const [k, v] of Object.entries(defaults)) {
    const was = Object.hasOwn(last, k) ? last[k] : null;
    const from = was ? t("from_last_run") : Object.hasOwn(fromEnv, k) ? env.name : t("from_config");
    addParam(box, k, was?.value ?? v, from, was?.on ?? !optional.has(k));
  }
  for (const [k, { value, on }] of Object.entries(last)) {
    if (value == null || Object.hasOwn(defaults, k) || added.some(([name]) => name === k)) continue;
    addParam(box, k, value, t("from_last_run"), on ?? true);
  }
  for (const [k, v, on] of added) addParam(box, k, v, "", on);
  runner.defaults = defaults;
  runner.optional = optional;
}

// What differs from the defaults, in the form kept in `remembered`.
function runChanges(params, off) {
  const { id, defaults, optional } = runner;
  const changes = {};
  for (const [k, value] of Object.entries(params)) {
    const isDefault = Object.hasOwn(defaults, k);
    const on = !off.includes(k);
    const change = {};
    if (!isDefault || value !== defaults[k]) change.value = value;
    if (on !== (isDefault ? !optional.has(k) : true)) change.on = on;
    if (Object.keys(change).length) changes[k] = change;
  }
  // A default that was removed comes back unticked, so it can be found again.
  for (const k of Object.keys(defaults)) {
    if (!Object.hasOwn(params, k) && !optional.has(k)) changes[k] = { on: false };
  }
  const args = $("#run-args").value;
  const last = { environment: $("#run-env").value, params: changes };
  if (args !== joinArgs(scriptById.get(id).args)) last.args = args;
  return last;
}

function closeRunner() {
  $("#runner").hidden = true;
  runner = null;
  resetRunArmed();
}

async function submitRunner() {
  if (!runner || $("#run-go").disabled) return;
  const { id } = runner;
  let env;
  let last;
  try {
    const { params, off } = readParams($("#run-params"));
    last = runChanges(params, off);
    for (const k of off) delete params[k];
    env = params;
  } catch (e) {
    resetRunArmed();
    return showError("#run-error", String(e));
  }
  showError("#run-error", "");
  if (scriptById.get(id)?.confirm && !runArmed) {
    $("#run-go").textContent = t("confirm_run");
    $("#run-go").classList.add("armed");
    runArmed = setTimeout(resetRunArmed, 3000);
    return;
  }
  resetRunArmed();
  $("#run-go").disabled = true;
  runEnv.set(id, last.environment);
  const remember = $("#run-remember").checked;
  try {
    await invoke("run_script", { id, params: { args: splitArgs($("#run-args").value), env, environment: last.environment } });
    if (remember) remembered.set(id, last);
    else remembered.delete(id);
    saveRemembered();
    if (runner?.id === id) closeRunner();
  } catch (e) {
    // Stay open, so what was typed isn't lost.
    showError("#run-error", String(e));
  }
  $("#run-go").disabled = false;
}

submitOnEnter($("#run-form"), submitRunner);
$("#run-form").addEventListener("input", resetRunArmed);
$("#run-env").onchange = fillRunParams;
$("#run-add").onclick = () => addParam($("#run-params"), "", "", "").focus();
$("#run-close").onclick = closeRunner;

// ---------- environment manager ----------

let envEditing = null; // { original, saved } while the dialog is open (original = null for a new one)
let envDeleteArmed = null;
let envDiscardArmed = false;

function resetEnvDelete() {
  clearTimeout(envDeleteArmed);
  envDeleteArmed = null;
  $("#em-delete").textContent = t("delete_environment");
}

// Everything in the form, to notice unsaved changes.
function envSnapshot() {
  const rows = [...$("#em-params").children].map((r) => [r.querySelector(".key").value, r.querySelector(".val").value, r.querySelector(".use").checked]);
  return JSON.stringify([$("#em-name").value, rows.filter(([k, v]) => k || v), checkedValues("#em-projects")]);
}

// Save is only available while there is something to save.
function syncEnvSave() {
  $("#em-save").disabled = envSnapshot() === envEditing.saved;
}

// True if it is fine to leave the form; unsaved changes need a second try.
function envMayLeave() {
  if (envSnapshot() === envEditing.saved || envDiscardArmed) return true;
  envDiscardArmed = true;
  showError("#em-error", t("unsaved"));
  return false;
}

// `name` = environment to edit, or null for a new one.
function openEnvManager(name) {
  const env = environments.find((e) => e.name === name);
  envEditing = { original: env ? env.name : null };
  $("#em-list").replaceChildren(
    ...environments.map((e) => {
      const item = el("div", "env-item" + (e === env ? " active" : ""), e.name);
      item.title = e.name;
      item.onclick = () => e.name !== envEditing.original && envMayLeave() && openEnvManager(e.name);
      return item;
    })
  );
  $("#em-new").disabled = !env;
  $("#em-name").value = env ? env.name : "";
  $("#em-params").replaceChildren();
  for (const [k, v] of Object.entries(env?.params || {})) {
    addParam($("#em-params"), k, v, null, !env.optional?.includes(k));
  }
  if (!env) addParam($("#em-params"));
  $("#em-projects").replaceChildren(
    ...projects.map((p) => checkbox(p.name, p.name, !!env && p.environments.includes(env.name)))
  );
  if (!projects.length) $("#em-projects").append(el("span", "none", t("none_projects")));
  $("#em-delete").hidden = !env;
  resetEnvDelete();
  envDiscardArmed = false;
  showError("#em-error", "");
  envEditing.saved = envSnapshot();
  syncEnvSave();
  $("#env-manager").hidden = false;
  if (!env) $("#em-name").focus();
}

function closeEnvManager() {
  if (!envMayLeave()) return;
  $("#env-manager").hidden = true;
  envEditing = null;
  resetEnvDelete();
}

async function saveEnvManager() {
  if (!envEditing || $("#em-save").disabled) return;
  try {
    const { params, off } = readParams($("#em-params"));
    const environment = { name: $("#em-name").value, params, optional: off };
    const name = await invoke("save_environment", {
      original: envEditing.original,
      environment,
      projects: checkedValues("#em-projects"),
    });
    await load();
    openEnvManager(name);
  } catch (e) {
    showError("#em-error", String(e));
  }
}

async function deleteEnvManager() {
  const name = envEditing?.original;
  if (!name) return;
  if (!envDeleteArmed) {
    const n = projects.filter((p) => p.environments.includes(name)).length;
    $("#em-delete").textContent = n ? t("confirm_delete_env", { n }) : t("confirm_delete");
    envDeleteArmed = setTimeout(resetEnvDelete, 4000);
    return;
  }
  try {
    await invoke("delete_environment", { name });
    await load();
    openEnvManager(environments[0]?.name);
  } catch (e) {
    resetEnvDelete();
    showError("#em-error", String(e));
  }
}

submitOnEnter($("#em-form"), saveEnvManager);
$("#em-form").addEventListener("input", () => { envDiscardArmed = false; showError("#em-error", ""); syncEnvSave(); });
$("#em-add").onclick = () => addParam($("#em-params")).focus();
$("#em-new").onclick = () => envMayLeave() && openEnvManager(null);
$("#em-close").onclick = closeEnvManager;
$("#em-delete").onclick = deleteEnvManager;
$("#btn-envs").onclick = async () => {
  closePalette();
  await load(); // saving replaces the whole environment, so start from what is on disk
  openEnvManager((projects[current]?.environments[0]) || environments[0]?.name);
};

// ---------- project editor (add / edit / delete a project) ----------

let projEditing = null; // { original } while the dialog is open (original = null for a new one)
let projDeleteArmed = null;

function peError(text) {
  $("#pe-error").hidden = !text;
  $("#pe-error").textContent = text || "";
}
function resetProjDelete() {
  clearTimeout(projDeleteArmed);
  projDeleteArmed = null;
  $("#pe-delete").textContent = t("delete_project");
}

// Offer the ticked environments as the default one, keeping the choice if possible.
function syncDefaultEnv(preferred) {
  const names = checkedValues("#pe-envs");
  $("#pe-default").replaceChildren(...names.map((n) => new Option(n, n)));
  if (names.includes(preferred)) $("#pe-default").value = preferred;
  $("#pe-default-wrap").hidden = names.length < 2;
}

// `p` = project to edit, or null to add a new one.
function openProjEditor(p) {
  closePalette();
  closeEditor();
  projEditing = { original: p ? p.name : null };
  $("#pe-title").textContent = p ? t("edit_project_title", { project: p.name }) : t("new_project");
  $("#pe-name").value = p ? p.name : "";
  $("#pe-cwd").value = p ? p.raw_cwd : "";
  $("#pe-npm").checked = p ? p.npm : false;
  $("#pe-env").value = Object.entries(p?.env || {}).map(([k, v]) => `${k}=${v}`).join("\n");
  const bound = p?.environments || [];
  $("#pe-envs").replaceChildren(...environments.map((e) => checkbox(e.name, e.name, bound.includes(e.name))));
  if (!environments.length) $("#pe-envs").append(el("span", "none", t("none_environments")));
  syncDefaultEnv(bound[0]);
  $("#pe-delete").hidden = !p;
  $("#pe-sh-wrap").hidden = !!p; // only when creating a project
  $("#pe-sh").checked = true;
  resetProjDelete();
  peError("");
  $("#proj-editor").hidden = false;
  $("#pe-name").focus();
}

function closeProjEditor() {
  $("#proj-editor").hidden = true;
  projEditing = null;
  resetProjDelete();
}

// Scripts are keyed by "project::...", so a rename moves their logs and results.
function renameProjectKeys(from, to) {
  for (const m of [logs, status, remembered]) {
    for (const [id, v] of [...m]) {
      if (!id.startsWith(from + "::")) continue;
      m.delete(id);
      m.set(to + id.slice(from.length), v);
    }
  }
  saveRemembered();
  for (const key of [...collapsed]) {
    if (!key.startsWith(from + "/")) continue;
    collapsed.delete(key);
    collapsed.add(to + key.slice(from.length));
  }
  localStorage.setItem("collapsed-groups", JSON.stringify([...collapsed]));
  if (selected?.startsWith(from + "::")) selected = to + selected.slice(from.length);
}

async function saveProjEditor() {
  if (!projEditing) return;
  const env = {};
  for (const line of $("#pe-env").value.split("\n")) {
    if (!line.trim()) continue;
    const i = line.indexOf("=");
    if (i < 1) return peError(t("env_format", { line: line.trim() }));
    env[line.slice(0, i).trim()] = line.slice(i + 1).trim();
  }
  // The first bound environment is the default one.
  const first = $("#pe-default").value;
  const bound = checkedValues("#pe-envs").sort((a, b) => (b === first) - (a === first));
  const project = { environments: bound, name: $("#pe-name").value, cwd: $("#pe-cwd").value, npm: $("#pe-npm").checked, env };
  const { original } = projEditing;
  try {
    const name = await invoke("save_project", { original, project, importSh: !original && $("#pe-sh").checked });
    if (original && original !== name) renameProjectKeys(original, name);
    closeProjEditor();
    await load();
    const i = projects.findIndex((p) => p.name === name);
    if (i >= 0 && i !== current) { current = i; renderAll(); }
  } catch (e) {
    peError(String(e));
  }
}

async function deleteProjEditor() {
  const name = projEditing?.original;
  if (!name) return;
  if (!projDeleteArmed) {
    const n = projects.find((p) => p.name === name)?.scripts.filter((s) => s.raw).length || 0;
    $("#pe-delete").textContent = n ? t("confirm_delete_project", { n }) : t("confirm_delete");
    projDeleteArmed = setTimeout(resetProjDelete, 4000);
    return;
  }
  try {
    await invoke("delete_project", { name });
    for (const m of [logs, status, remembered]) for (const id of [...m.keys()]) if (id.startsWith(name + "::")) m.delete(id);
    saveRemembered();
    closeProjEditor();
    await load();
  } catch (e) {
    resetProjDelete();
    peError(String(e));
  }
}

$("#pe-form").addEventListener("submit", (e) => { e.preventDefault(); saveProjEditor(); });
$("#pe-form").addEventListener("keydown", (e) => {
  if (e.key === "Enter" && e.metaKey) { e.preventDefault(); saveProjEditor(); }
});
$("#pe-envs").addEventListener("change", () => syncDefaultEnv($("#pe-default").value));
$("#pe-cancel").onclick = closeProjEditor;
$("#pe-delete").onclick = deleteProjEditor;
$("#pe-pick").onclick = async () => {
  const dir = await invoke("pick_dir").catch(() => null);
  if (!dir || !projEditing) return;
  $("#pe-cwd").value = dir;
  if (!$("#pe-name").value.trim()) $("#pe-name").value = dir.split("/").filter(Boolean).pop() || "";
};
$("#proj-editor").addEventListener("mousedown", (e) => { if (e.target.id === "proj-editor") closeProjEditor(); });
$("#btn-add-proj").onclick = () => openProjEditor(null);
$("#btn-edit-proj").onclick = () => projects[current] && openProjEditor(projects[current]);

// ---------- activity log ----------

let audit = null; // the backend's status while the dialog is open; enabled = null means not asked yet
let auditClearArmed = null;
let auditSource = ""; // whose entries are listed: "app" (a person), "agent" or "" for all
let auditLoads = 0; // counts requests, so a slow older answer is ignored

function resetAuditClear() {
  clearTimeout(auditClearArmed);
  auditClearArmed = null;
  $("#au-clear").textContent = t("audit_clear");
}

// "9 ms", "1.4 s", "2 min 5 s"
function formatDuration(ms) {
  if (ms < 1000) return `${ms} ms`;
  if (ms < 60000) return `${(ms / 1000).toFixed(ms < 10000 ? 1 : 0)} s`;
  const s = Math.round(ms / 1000);
  return `${Math.floor(s / 60)} min ${s % 60} s`;
}

function auditRow(e) {
  const row = el("div", "au-row");
  row.setAttribute("role", "listitem");
  const time = String(e.time || "");
  const who = { app: t("audit_person"), agent: t("audit_agent") }[e.source] || String(e.source || "?");
  // Entries with an action this version doesn't know show its name.
  const action = String(e.action || "?");
  const label = strings[`audit_action_${action.replace(".", "_")}`] || action;
  const info = el("div", "info");
  const target = [e.project, e.script].filter(Boolean).join(" › ") || e.environment || "";
  info.append(el("div", "target", target));
  const details = [];
  if (e.renamed_from) details.push(t("audit_renamed", { name: e.renamed_from }));
  if (e.environment && e.environment !== target) details.push(`${t("environment")}: ${e.environment}`);
  if (e.params?.length) details.push(`${t("audit_params")}: ${e.params.join(", ")}`);
  if (e.imported?.length) details.push(`${t("audit_imported")}: ${e.imported.join(", ")}`);
  if (e.reason === "app_quit") details.push(t("audit_app_quit"));
  if (details.length) {
    const line = el("div", "details", details.join(" · "));
    line.title = line.textContent;
    info.append(line);
  }
  const result = [];
  if (e.code != null) result.push(t("audit_code", { code: e.code }));
  if (e.signal != null) result.push(t("audit_signal", { signal: e.signal }));
  if (e.duration_ms != null) result.push(formatDuration(e.duration_ms));
  const failed = e.action === "script.start_failed" || e.signal != null || (e.code != null && e.code !== 0);
  row.append(
    el("span", "time", `${time.slice(0, 10)} ${time.slice(11, 19)}`),
    el("span", `who ${e.source === "agent" ? "agent" : ""}`, who),
    el("span", "action", label),
    info,
    el("span", `result${failed ? " fail" : ""}`, result.join(" · ")),
  );
  return row;
}

async function loadAuditEntries() {
  const request = ++auditLoads;
  for (const b of document.querySelectorAll("#au-filter button")) {
    b.setAttribute("aria-pressed", String(b.dataset.source === auditSource));
  }
  let res = { entries: [], more: false };
  let error = "";
  try {
    res = await invoke("audit_entries", { source: auditSource || null });
  } catch (e) {
    error = String(e);
  }
  if (!audit || request !== auditLoads) return;
  const rows = res.entries.map(auditRow);
  $("#au-list").replaceChildren(...(rows.length ? rows : [el("div", error ? "empty ed-error" : "empty", error || t("audit_empty"))]));
  $("#au-list").scrollTop = 0;
  $("#au-more").hidden = !res.more;
  $("#au-more").textContent = t("audit_more", { n: rows.length });
}

function renderAudit() {
  const asking = audit.enabled === null;
  $("#au-title").textContent = asking ? t("audit_ask") : t("audit_log");
  $("#au-box").classList.toggle("viewing", !asking);
  $("#au-view").hidden = asking;
  $("#au-info").classList.toggle("asking", asking);
  if (asking) $("#au-info").open = true; // must be read before choosing
  $("#au-lang").hidden = !asking; // the sidebar's menu is covered by the dialog
  $("#au-state").hidden = asking;
  $("#au-state").className = audit.enabled ? "on" : "";
  $("#au-state").textContent = audit.enabled ? t("audit_is_on") : t("audit_is_off");
  $("#au-off").hidden = audit.enabled === false;
  $("#au-off").textContent = asking ? t("audit_not_now") : t("audit_disable");
  $("#au-on").hidden = audit.enabled === true;
  $("#au-close").hidden = asking;
  $("#au-open").hidden = $("#au-clear").hidden = asking || !audit.has_logs;
  resetAuditClear();
  showError("#au-error", audit.error ? t("audit_write_failed", { error: audit.error }) : "");
  $("#audit").hidden = false;
  if (!asking) loadAuditEntries();
}

async function openAudit(onlyIfUnanswered) {
  const res = await invoke("audit_status");
  if (onlyIfUnanswered && res.enabled !== null) return;
  audit = res;
  $("#au-info").open = false;
  renderAudit();
}

function closeAudit() {
  $("#audit").hidden = true;
  audit = null;
  resetAuditClear();
}

async function chooseAudit(enabled) {
  const asking = audit.enabled === null;
  try {
    audit = await invoke("set_audit", { enabled });
    asking ? closeAudit() : renderAudit();
  } catch (e) {
    showError("#au-error", String(e));
    $("#au-close").hidden = false; // don't lock the user out if the choice can't be saved
  }
}

async function clearAudit() {
  if (!auditClearArmed) {
    $("#au-clear").textContent = t("audit_confirm_clear");
    auditClearArmed = setTimeout(resetAuditClear, 4000);
    return;
  }
  try {
    audit = await invoke("clear_audit");
    renderAudit();
  } catch (e) {
    resetAuditClear();
    showError("#au-error", String(e));
  }
}

$("#btn-audit").onclick = () => { closePalette(); openAudit(false); };
$("#au-on").onclick = () => chooseAudit(true);
$("#au-off").onclick = () => chooseAudit(false);
$("#au-close").onclick = closeAudit;
$("#au-reload").onclick = () => openAudit(false); // also shows Clear once there is something to clear
$("#au-filter").onclick = (e) => {
  const button = e.target.closest("button");
  if (!button) return;
  auditSource = button.dataset.source;
  loadAuditEntries();
};
$("#au-clear").onclick = clearAudit;
$("#au-open").onclick = () => invoke("open_dir", { path: audit.dir, terminal: false }).catch((e) => showError("#au-error", String(e)));

// ---------- wiring ----------

$("#btn-reload").onclick = load;
$("#btn-scan").onclick = scanProject;
$("#btn-edit").onclick = () => invoke("open_config").catch((e) => showBanner(String(e), true));
$("#btn-palette").onclick = openPalette;
$("#btn-clear").onclick = () => { if (selected) { logs.set(selected, []); renderLog(); } };
$("#p-cwd").onclick = () => projects[current] && invoke("open_dir", { path: projects[current].cwd, terminal: false }).catch((e) => showBanner(String(e), true));
$("#btn-term").onclick = () => projects[current] && invoke("open_dir", { path: projects[current].cwd, terminal: true }).catch((e) => showBanner(String(e), true));

document.addEventListener("keydown", (e) => {
  if (audit) {
    if (e.key === "Escape" && !$("#au-close").hidden) closeAudit();
    return;
  }
  if (e.key === "Escape") return runner ? closeRunner() : envEditing ? closeEnvManager() : projEditing ? closeProjEditor() : editing ? closeEditor() : closePalette();
  if (!e.metaKey || editing || projEditing || envEditing || runner) return;
  const k = e.key.toLowerCase();
  if (k === "n") { e.preventDefault(); e.shiftKey || !projects.length ? openProjEditor(null) : openEditor(null); }
  else if (k === "k") { e.preventDefault(); openPalette(); }
  else if (k === "r") { e.preventDefault(); e.shiftKey ? scanProject() : load(); }
  else if (k === "e") { e.preventDefault(); $("#btn-edit").click(); }
  else if (/^[1-9]$/.test(k) && projects[+k - 1]) { e.preventDefault(); current = +k - 1; renderAll(); }
});
document.addEventListener("contextmenu", (e) => {
  if (!e.target.closest("#log-body, input, textarea")) e.preventDefault();
});

async function chooseLanguage(e) {
  await setLanguage(e.target.value);
  localStorage.setItem("language", language);
  if (audit) renderAudit();
  await load(); // the backend's warnings are translated too
}
document.querySelectorAll(".lang").forEach((select) => { select.onchange = chooseLanguage; });

setLanguage(localStorage.getItem("language") || "en").finally(load).finally(() => openAudit(true));
