// Live coding-agent sessions for the Claude and Hermes pills.
//
// Claude Code runs `oczi.exe --hook` on its hook events; the Hook CLI reads the
// event JSON on stdin and forwards it over a loopback port whose number and
// token sit in %APPDATA%\Oczi\agents.ipc. Hermes Agent does the same from a
// small Python plugin written by `hermes_plugin_install`. This module keeps one
// small list of sessions in memory, renders it for the island, and installs or
// removes the Claude Code hooks (never touching anyone else's hooks, always
// backing the file up first).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::log;

/// Events Oczi listens to in Claude Code's settings.json
const CLAUDE_EVENTS: [&str; 8] = [
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "Notification",
    "Stop",
    "StopFailure",
    "SessionEnd",
];

/// Fields that can be huge (tool output, whole transcripts) and are never shown
const DROPPED: [&str; 4] = ["tool_response", "tool_output", "transcript_path", "last_assistant_message"];
/// Edits that count towards a session's file counter
const EDIT_TOOLS: [&str; 4] = ["Edit", "MultiEdit", "Write", "NotebookEdit"];
/// How many sessions the island keeps
const MAX_SESSIONS: usize = 8;
/// A session untouched for this long is dropped from the list
const STALE_MS: u64 = 3 * 60 * 60 * 1000;

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentSession {
    pub id: String,
    pub agent: String,
    pub project: String,
    pub state: String,
    pub prompt: String,
    pub action: String,
    pub edits: u32,
    pub started: u64,
    pub updated: u64,
    /// A short tail of the last answer, shown when the turn is done
    pub answer: String,
    /// When the current prompt went in; 0 while the session is at rest
    pub turn_started: u64,
}

static SESSIONS: LazyLock<Mutex<Vec<AgentSession>>> = LazyLock::new(|| Mutex::new(Vec::new()));
static TOKEN: OnceLock<String> = OnceLock::new();

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

fn last_segment(path: &str) -> String {
    let cleaned = path.trim_end_matches(['/', '\\']);
    cleaned
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(cleaned)
        .to_string()
}

fn file_of(input: &Map<String, Value>) -> Option<String> {
    for key in ["file_path", "path", "notebook_path"] {
        if let Some(s) = input.get(key).and_then(|v| v.as_str()) {
            if !s.is_empty() {
                return Some(last_segment(s));
            }
        }
    }
    None
}

/// One short line naming what the tool is doing, e.g. `Edit · web.rs`
fn describe_tool(tool: &str, input: &Map<String, Value>) -> String {
    let detail = if tool == "approval" {
        // Hermes asks before it runs something: lead with its own description,
        // fall back to the command when there is none
        input
            .get("description")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| input.get("command").and_then(|v| v.as_str()))
            .map(|c| clip(c, 42))
    } else if tool == "Bash" || tool == "bash" || tool == "terminal" || tool == "run_command" {
        input
            .get("command")
            .or_else(|| input.get("cmd"))
            .and_then(|v| v.as_str())
            .map(|c| clip(c, 42))
    } else if tool == "WebFetch" || tool == "WebSearch" {
        input
            .get("url")
            .or_else(|| input.get("query"))
            .and_then(|v| v.as_str())
            .map(|c| clip(c, 42))
    } else {
        file_of(input)
    };
    match detail {
        Some(d) if !d.is_empty() => format!("{tool} · {d}"),
        _ => tool.to_string(),
    }
}

fn find_index(sessions: &[AgentSession], agent: &str, id: &str) -> Option<usize> {
    sessions
        .iter()
        .position(|s| s.agent == agent && s.id == id)
}

fn apply(sessions: &mut Vec<AgentSession>, payload: &Map<String, Value>) -> bool {
    let agent = payload.get("agent").and_then(|v| v.as_str()).unwrap_or("claude");
    let event = payload
        .get("hook_event_name")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let id = payload
        .get("session_id")
        .or_else(|| payload.get("task_id"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if event.is_empty() || id.is_empty() {
        return false;
    }
    let now = now_ms();
    let existing = find_index(sessions, agent, id);

    // SessionEnd on Claude means the process is gone; on Hermes it closes every
    // run_conversation call, so the session stays visible as done.
    if event == "SessionEnd" && agent == "claude" {
        if let Some(i) = existing {
            sessions.remove(i);
            return true;
        }
        return false;
    }

    if existing.is_none() {
        // SessionStart, or a hook without it because Oczi started mid-session
        sessions.push(AgentSession {
            id: id.to_string(),
            agent: agent.to_string(),
            project: project_from(payload),
            state: "idle".into(),
            prompt: String::new(),
            action: String::new(),
            edits: 0,
            started: now,
            updated: now,
            answer: String::new(),
            turn_started: 0,
        });
    }
    let Some(index) = find_index(sessions, agent, id) else {
        return false;
    };
    let session = &mut sessions[index];
    session.updated = now;

    match event {
        "SessionStart" => {
            session.project = project_from(payload);
            session.state = "idle".into();
            session.prompt.clear();
            session.action.clear();
            session.answer.clear();
            session.started = now;
            session.edits = 0;
            session.turn_started = 0;
        }
        "UserPromptSubmit" => {
            session.state = "thinking".into();
            if let Some(p) = payload.get("prompt").and_then(|v| v.as_str()) {
                session.prompt = clip(&p.replace('\n', " "), 120);
            }
            session.action.clear();
            session.answer.clear();
            session.turn_started = now;
        }
        "PreToolUse" | "PostToolUse" | "on_tool_start" => {
            let tool = payload.get("tool_name").and_then(|v| v.as_str()).unwrap_or("");
            let input = payload.get("tool_input").and_then(|v| v.as_object());
            // Hermes's approval observer is its own state: the agent waits on a person
            if event == "PreToolUse" && tool == "approval" {
                session.state = "waiting".into();
                session.action = describe_tool(tool, input.unwrap_or(&Map::new()));
            } else {
                session.state = "working".into();
                if !tool.is_empty() && event != "PostToolUse" {
                    session.action = describe_tool(tool, input.unwrap_or(&Map::new()));
                }
                if event == "PostToolUse" && EDIT_TOOLS.contains(&tool) {
                    session.edits = session.edits.saturating_add(1);
                }
            }
        }
        "Stop" => {
            session.state = "done".into();
            session.action.clear();
            if let Some(a) = payload.get("answer").and_then(|v| v.as_str()) {
                session.answer = clip(&a.replace(['\n', '\r'], " "), 140);
            }
            session.turn_started = 0;
        }
        "StopFailure" => {
            session.state = "error".into();
            session.action = payload
                .get("message")
                .and_then(|v| v.as_str())
                .map(|m| clip(m, 80))
                .unwrap_or_default();
            session.turn_started = 0;
        }
        "SessionEnd" => {
            session.state = "done".into();
            session.action.clear();
            session.turn_started = 0;
        }
        _ => {}
    }
    true
}

fn project_from(payload: &Map<String, Value>) -> String {
    if let Some(cwd) = payload.get("cwd").and_then(|v| v.as_str()) {
        if !cwd.is_empty() {
            return last_segment(cwd);
        }
    }
    if let Some(platform) = payload.get("platform").and_then(|v| v.as_str()) {
        if !platform.is_empty() {
            return platform.to_string();
        }
    }
    "Hermes".into()
}

fn prune(sessions: &mut Vec<AgentSession>) {
    let cutoff = now_ms().saturating_sub(STALE_MS);
    sessions.retain(|s| s.updated >= cutoff);
    sessions.sort_by(|a, b| b.updated.cmp(&a.updated));
    if sessions.len() > MAX_SESSIONS {
        sessions.truncate(MAX_SESSIONS);
    }
}

/// Applies one wire line (already parsed) if its token matches the running app.
fn accept(payload: &Map<String, Value>, expected: &str) -> bool {
    let token = payload.get("token").and_then(|v| v.as_str()).unwrap_or("");
    if token.is_empty() || token != expected {
        return false;
    }
    let mut sessions = SESSIONS.lock().unwrap();
    let changed = apply(&mut sessions, payload);
    if changed {
        prune(&mut sessions);
    }
    changed
}

fn sessions_for(agent: &str) -> Vec<AgentSession> {
    SESSIONS
        .lock()
        .unwrap()
        .iter()
        .filter(|s| s.agent == agent)
        .cloned()
        .collect()
}

/// A Hermes conversation ends with SessionEnd (the final answer) or StopFailure
fn hermes_finish(agent: &str, event: &str) -> Option<bool> {
    if agent != "hermes" {
        return None;
    }
    match event {
        "SessionEnd" => Some(true),
        "StopFailure" => Some(false),
        _ => None,
    }
}

// ── Claude Code hooks in %USERPROFILE%\.claude\settings.json ────────────────

fn user_home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(PathBuf::from)
}

fn claude_settings_path() -> Option<PathBuf> {
    Some(user_home()?.join(".claude").join("settings.json"))
}

fn our_command() -> String {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| "oczi.exe".to_string());
    format!("\"{exe}\" --hook")
}

fn is_our_hook(command: &str) -> bool {
    let lower = command.to_lowercase().replace('\\', "/");
    lower.contains("--hook") && lower.contains("oczi")
}

fn has_ours(groups: &[Value]) -> bool {
    groups.iter().any(|group| {
        group
            .get("hooks")
            .and_then(|h| h.as_array())
            .map(|hooks| {
                hooks.iter().any(|hook| {
                    hook.get("command")
                        .and_then(|c| c.as_str())
                        .map(is_our_hook)
                        .unwrap_or(false)
                })
            })
            .unwrap_or(false)
    })
}

/// True when the SessionStart hook is present, the marker the pill reads
pub fn claude_hooks_installed() -> bool {
    let Some(path) = claude_settings_path() else {
        return false;
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return false;
    };
    let Ok(root) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    root.get("hooks")
        .and_then(|h| h.get("SessionStart"))
        .and_then(|e| e.as_array())
        .map(|a| has_ours(a))
        .unwrap_or(false)
}

fn backup(path: &std::path::Path) -> Option<PathBuf> {
    let bytes = std::fs::read(path).ok()?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut target = path.with_extension(format!("json.bak-{stamp}"));
    let mut n = 1;
    while target.exists() {
        target = path.with_extension(format!("json.bak-{stamp}-{n}"));
        n += 1;
    }
    std::fs::write(&target, bytes).ok()?;
    Some(target)
}

fn write_json(path: &std::path::Path, value: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, format!("{text}\n")).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("cannot replace {}: {e}", path.display()))
}

#[tauri::command]
pub fn claude_hooks_install() -> Result<Value, String> {
    let path = claude_settings_path().ok_or("USERPROFILE is not set")?;
    let (mut root, backup_path) = match std::fs::read_to_string(&path) {
        Ok(text) if !text.trim().is_empty() => {
            let parsed: Value = serde_json::from_str(&text)
                .map_err(|e| format!("{} is not valid JSON, left untouched ({e})", path.display()))?;
            (parsed, backup(&path))
        }
        _ => (json!({}), None),
    };
    if !root.is_object() {
        return Err(format!("{} is not a JSON object, left untouched", path.display()));
    }
    let command = our_command();
    let hooks = root
        .as_object_mut()
        .unwrap()
        .entry("hooks".to_string())
        .or_insert_with(|| json!({}));
    if !hooks.is_object() {
        return Err("settings.json has a \"hooks\" key that is not an object, left untouched".into());
    }
    let mut installed = 0;
    let hooks = hooks.as_object_mut().unwrap();
    for event in CLAUDE_EVENTS {
        let list = hooks.entry(event.to_string()).or_insert_with(|| json!([]));
        let Some(items) = list.as_array_mut() else {
            return Err(format!("\"hooks.{event}\" is not a list, left untouched"));
        };
        if !has_ours(items) {
            items.push(json!({
                "matcher": "",
                "hooks": [{ "type": "command", "command": command }]
            }));
            installed += 1;
        }
    }
    write_json(&path, &root)?;
    log::line(format!("agents: claude hooks installed ({installed} added)"));
    refresh_now();
    Ok(json!({
        "added": installed,
        "backup": backup_path.map(|p| p.to_string_lossy().to_string()),
        "settingsPath": path.to_string_lossy(),
    }))
}

#[tauri::command]
pub fn claude_hooks_remove() -> Result<Value, String> {
    let path = claude_settings_path().ok_or("USERPROFILE is not set")?;
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(json!({ "removed": 0, "settingsPath": path.to_string_lossy() }));
    };
    let mut root: Value = serde_json::from_str(&text)
        .map_err(|e| format!("{} is not valid JSON, left untouched ({e})", path.display()))?;
    let mut removed = 0;
    if let Some(hooks) = root.get_mut("hooks").and_then(|h| h.as_object_mut()) {
        let backup_path = backup(&path);
        for event in CLAUDE_EVENTS {
            let Some(items) = hooks.get_mut(event).and_then(|v| v.as_array_mut()) else {
                continue;
            };
            items.retain_mut(|group| {
                let Some(list) = group.get_mut("hooks").and_then(|h| h.as_array_mut()) else {
                    return true;
                };
                let before = list.len();
                list.retain(|hook| {
                    hook.get("command")
                        .and_then(|c| c.as_str())
                        .map(|c| !is_our_hook(c))
                        .unwrap_or(true)
                });
                removed += before - list.len();
                !list.is_empty()
            });
            if items.is_empty() {
                hooks.remove(event);
            }
        }
        let _ = backup_path;
        write_json(&path, &root)?;
    }
    log::line(format!("agents: claude hooks removed ({removed})"));
    refresh_now();
    Ok(json!({ "removed": removed, "settingsPath": path.to_string_lossy() }))
}

// ── Hermes Agent plugin in $HERMES_HOME\plugins\oczi ────────────────────────

fn hermes_home() -> PathBuf {
    if let Some(home) = std::env::var_os("HERMES_HOME") {
        if !home.is_empty() {
            return PathBuf::from(home);
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let candidate = PathBuf::from(&local).join("hermes");
        if candidate.is_dir() {
            return candidate;
        }
    }
    user_home()
        .map(|h| h.join(".hermes"))
        .unwrap_or_else(|| PathBuf::from(".hermes"))
}

pub fn hermes_plugin_installed() -> bool {
    hermes_home().join("plugins").join("oczi").join("__init__.py").is_file()
}

/// True when HERMES_HOME/config.yaml lists the plugin under plugins.enabled
pub fn hermes_plugin_enabled() -> bool {
    let Ok(text) = std::fs::read_to_string(hermes_home().join("config.yaml")) else {
        return false;
    };
    config_lists_enabled(&text, "oczi")
}

fn config_lists_enabled(text: &str, name: &str) -> bool {
    let mut in_plugins = false;
    let mut enabled_indent: Option<usize> = None;
    for raw in text.lines() {
        let line = raw.trim_end();
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if !in_plugins {
            if indent == 0 && trimmed == "plugins:" {
                in_plugins = true;
            }
            continue;
        }
        if indent == 0 {
            // left the plugins block
            in_plugins = false;
            enabled_indent = None;
            if trimmed == "plugins:" {
                in_plugins = true;
            }
            continue;
        }
        if let Some(list_indent) = enabled_indent {
            if indent > list_indent && trimmed.starts_with("- ") {
                let item = trimmed[2..].trim().trim_matches('"').trim_matches('\'');
                if item == name {
                    return true;
                }
                continue;
            }
            if indent <= list_indent {
                enabled_indent = None;
            }
        }
        if enabled_indent.is_none() && trimmed == "enabled:" {
            enabled_indent = Some(indent);
        } else if enabled_indent.is_none() && trimmed.starts_with("enabled: [") {
            let inner = trimmed.trim_start_matches("enabled: [");
            let inner = inner.trim_end_matches(']');
            if inner
                .split(',')
                .any(|part| part.trim().trim_matches('"').trim_matches('\'') == name)
            {
                return true;
            }
        }
    }
    false
}

const HERMES_MANIFEST: &str = r#"name: oczi
version: 1.0.0
description: Shows Hermes Agent sessions live in Oczi, the pill at the top of the screen
provides_hooks:
  - on_session_start
  - pre_llm_call
  - on_tool_start
  - post_tool_call
  - pre_approval_request
  - post_llm_call
  - on_session_end
"#;

const HERMES_PLUGIN: &str = r#""""Reports Hermes Agent sessions to Oczi over its loopback port.

Fail-open by design: every send runs in a daemon thread with a 250 ms budget, so
a closed or slow Oczi never delays a turn or a tool call.
"""

import json
import os
import socket
import threading

_LAST_SESSION = {"id": ""}
_TASK_TO_SESSION = {}
_LOCK = threading.Lock()


def _ipc():
    appdata = os.environ.get("APPDATA")
    if appdata:
        path = os.path.join(appdata, "Oczi", "agents.ipc")
    else:
        path = os.path.join(os.path.expanduser("~"), ".config", "oczi", "agents.ipc")
    with open(path, "r", encoding="utf-8") as handle:
        return json.load(handle)


def _send(payload):
    try:
        ipc = _ipc()
        body = dict(payload)
        body["token"] = ipc.get("token", "")
        body["agent"] = "hermes"
        line = (json.dumps(body, ensure_ascii=False) + "\n").encode("utf-8")
        sock = socket.create_connection(("127.0.0.1", int(ipc["port"])), timeout=0.25)
        try:
            sock.settimeout(0.25)
            sock.sendall(line)
        finally:
            sock.close()
    except Exception:
        pass


def _fire(payload):
    try:
        threading.Thread(target=_send, args=(payload,), daemon=True).start()
    except Exception:
        pass


def _short_args(args):
    out = {}
    if isinstance(args, dict):
        for key in ("file_path", "path", "notebook_path", "command", "cmd", "url", "query", "pattern"):
            value = args.get(key)
            if isinstance(value, str) and value:
                out[key] = value[:300]
    return out


def register(ctx):
    def on_session_start(session_id="", model="", platform="", **kwargs):
        with _LOCK:
            _LAST_SESSION["id"] = session_id
        _fire(
            {
                "hook_event_name": "SessionStart",
                "session_id": session_id,
                "model": model,
                "platform": platform,
            }
        )

    def pre_llm_call(session_id="", user_message="", platform="", **kwargs):
        with _LOCK:
            _LAST_SESSION["id"] = session_id
        _fire(
            {
                "hook_event_name": "UserPromptSubmit",
                "session_id": session_id,
                "prompt": str(user_message)[:400],
                "platform": platform,
            }
        )

    def on_tool_start(tool_name="", args=None, task_id="", session_id="", **kwargs):
        with _LOCK:
            if session_id:
                _LAST_SESSION["id"] = session_id
                if task_id:
                    _TASK_TO_SESSION[task_id] = session_id
        _fire(
            {
                "hook_event_name": "PreToolUse",
                "session_id": session_id or _LAST_SESSION["id"],
                "tool_name": tool_name,
                "tool_input": _short_args(args),
            }
        )

    def post_tool_call(tool_name="", args=None, task_id="", **kwargs):
        with _LOCK:
            session_id = _TASK_TO_SESSION.pop(task_id, "") or _LAST_SESSION["id"]
        _fire(
            {
                "hook_event_name": "PostToolUse",
                "session_id": session_id,
                "tool_name": tool_name,
                "tool_input": _short_args(args),
            }
        )

    def pre_approval_request(command="", description="", session_key="", session_id="", **kwargs):
        # Observer only: Hermes asks and decides; Oczi just shows what waits.
        _fire(
            {
                "hook_event_name": "PreToolUse",
                "session_id": session_id or _LAST_SESSION["id"],
                "tool_name": "approval",
                "tool_input": {
                    "command": str(command or "")[:300],
                    "description": str(description or "")[:200],
                },
            }
        )

    def post_llm_call(session_id="", assistant_response="", **kwargs):
        _fire(
            {
                "hook_event_name": "Stop",
                "session_id": session_id or _LAST_SESSION["id"],
                "answer": str(assistant_response or "")[:240],
            }
        )

    def on_session_end(session_id="", completed=True, interrupted=False, failed=False, **kwargs):
        _fire(
            {
                "hook_event_name": "StopFailure" if (interrupted or failed) else "SessionEnd",
                "session_id": session_id or _LAST_SESSION["id"],
            }
        )

    ctx.register_hook("on_session_start", on_session_start)
    ctx.register_hook("pre_llm_call", pre_llm_call)
    ctx.register_hook("on_tool_start", on_tool_start)
    ctx.register_hook("post_tool_call", post_tool_call)
    ctx.register_hook("pre_approval_request", pre_approval_request)
    ctx.register_hook("post_llm_call", post_llm_call)
    ctx.register_hook("on_session_end", on_session_end)
"#;

/// Writes the two plugin files into `<home>\plugins\oczi`
fn write_hermes_plugin(home: &std::path::Path) -> Result<PathBuf, String> {
    let dir = home.join("plugins").join("oczi");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    write_atomic(&dir.join("plugin.yaml"), HERMES_MANIFEST)?;
    write_atomic(&dir.join("__init__.py"), HERMES_PLUGIN)?;
    Ok(dir)
}

/// Writes beside the target and renames over it, so a Hermes that is loading
/// the plugin at that moment never reads half a file
fn write_atomic(path: &std::path::Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn hermes_plugin_install() -> Result<Value, String> {
    let dir = write_hermes_plugin(&hermes_home())?;
    log::line(format!("agents: hermes plugin written to {}", dir.display()));
    refresh_now();
    Ok(json!({
        "path": dir.to_string_lossy(),
        "enabled": hermes_plugin_enabled(),
        "enableCommand": "hermes plugins enable oczi",
    }))
}

// ── the loopback listener and the spoken line ────────────────────────────────

struct Ipc {
    port: u16,
    token: String,
}

fn ipc_path() -> PathBuf {
    crate::settings::config_dir().join("agents.ipc")
}

fn read_ipc() -> Option<Ipc> {
    let text = std::fs::read_to_string(ipc_path()).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    Some(Ipc {
        port: v.get("port")?.as_u64()? as u16,
        token: v.get("token")?.as_str()?.to_string(),
    })
}

fn fresh_token(port: u16) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(now_ms().to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(port.to_le_bytes());
    hasher.update(std::env::current_exe().unwrap_or_default().to_string_lossy().as_bytes());
    let mark = &TOKEN as *const _ as usize;
    hasher.update(mark.to_le_bytes());
    let hex: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    hex[..32].to_string()
}

/// The `/claude/hooks/status` payload the island reads
fn claude_data() -> Value {
    json!({
        "sessions": sessions_for("claude"),
        "installed": claude_hooks_installed(),
        "settingsPath": claude_settings_path().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
    })
}

fn hermes_data() -> Value {
    json!({
        "sessions": sessions_for("hermes"),
        "installed": hermes_plugin_installed(),
        "enabled": hermes_plugin_enabled(),
        "home": hermes_home().to_string_lossy(),
        "enableCommand": "hermes plugins enable oczi",
    })
}

/// One update to the island; also sent after hooks install or an event arrives
pub fn emit(app: &tauri::AppHandle) {
    crate::integrations::emit_update(app, "integration_claude", claude_data(), None);
    crate::integrations::emit_update(app, "integration_hermes", hermes_data(), None);
}

/// Emits fresh data to the running island, if there is one
fn refresh_now() {
    if let Some(app) = crate::app() {
        emit(&app);
    }
}

/// Called by the pollers; cheap since everything lives in memory
pub async fn poll(app: tauri::AppHandle) {
    if crate::integrations::PAUSED.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    emit(&app);
}

/// Binds 127.0.0.1, writes agents.ipc and serves hook lines forever
pub fn start(app: tauri::AppHandle) {
    // Someone who turned the plugin on in an earlier version gets the current hooks
    if hermes_plugin_installed() {
        if let Err(e) = write_hermes_plugin(&hermes_home()) {
            log::line(format!("agents: cannot refresh hermes plugin: {e}"));
        }
    }
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(l) => l,
        Err(e) => {
            log::line(format!("agents: cannot bind loopback: {e}"));
            return;
        }
    };
    let Ok(addr) = listener.local_addr() else {
        return;
    };
    let token = fresh_token(addr.port());
    let _ = TOKEN.set(token.clone());
    let ipc = json!({ "port": addr.port(), "token": token });
    if let Some(parent) = ipc_path().parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(e) = std::fs::write(ipc_path(), ipc.to_string()) {
        log::line(format!("agents: cannot write agents.ipc: {e}"));
        return;
    }
    log::line(format!("agents: ipc on 127.0.0.1:{}", addr.port()));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let expected = token.clone();
            let app = app.clone();
            std::thread::spawn(move || serve_one(stream, &expected, &app));
        }
    });
}

fn serve_one(stream: TcpStream, expected: &str, app: &tauri::AppHandle) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
    let mut line = String::new();
    let mut reader = BufReader::new(stream.take(96 * 1024));
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let Ok(payload) = serde_json::from_str::<Value>(line.trim()) else {
        return;
    };
    let Some(map) = payload.as_object() else {
        return;
    };
    let agent = map.get("agent").and_then(|v| v.as_str()).unwrap_or("claude");
    let event = map.get("hook_event_name").and_then(|v| v.as_str()).unwrap_or("");
    let id = map.get("session_id").and_then(|v| v.as_str()).unwrap_or("");
    let finish = hermes_finish(agent, event);
    if accept(map, expected) {
        log::line(format!("agents: {agent} {event} {id}"));
        if let Some(success) = finish {
            let session = sessions_for("hermes").into_iter().find(|s| s.id == id);
            let worked = session.as_ref().is_some_and(|s| {
                s.updated > s.started || !s.prompt.is_empty() || !s.action.is_empty() || s.edits > 0
            });
            if worked {
                let detail = session.and_then(|s| {
                    if !s.action.is_empty() {
                        Some(s.action)
                    } else if !s.prompt.is_empty() {
                        Some(s.prompt)
                    } else {
                        None
                    }
                });
                log::line(format!(
                    "agents: hermes finished ({})",
                    if success { "ok" } else { "failed" }
                ));
                crate::integrations::emit_update(
                    app,
                    "integration_hermes",
                    hermes_data(),
                    Some(crate::integrations::IntegrationEvent {
                        success,
                        label: "Hermes".into(),
                        detail,
                    }),
                );
                crate::integrations::emit_update(app, "integration_claude", claude_data(), None);
                return;
            }
        }
        emit(app);
    }
}

/// `oczi.exe --hook`: Claude Code's hook payload on stdin, forward, exit 0.
/// Never blocks, never prints: no output is Claude Code's "no opinion".
pub fn run_hook_cli() {
    let mut buf = String::new();
    let stdin = std::io::stdin();
    let _ = stdin.take(96 * 1024).read_to_string(&mut buf);
    let Ok(mut root) = serde_json::from_str::<Value>(&buf) else {
        return;
    };
    let Some(map) = root.as_object_mut() else {
        return;
    };
    for key in DROPPED {
        map.remove(key);
    }
    if let Some(input) = map.get_mut("tool_input").and_then(|v| v.as_object_mut()) {
        for value in input.values_mut() {
            if let Some(s) = value.as_str() {
                if s.len() > 600 {
                    *value = json!(clip(s, 600));
                }
            }
        }
    }
    map.insert("agent".into(), json!("claude"));
    let Some(ipc) = read_ipc() else {
        return;
    };
    map.insert("token".into(), json!(ipc.token));
    let line = format!("{}\n", Value::Object(map.clone()));
    let addr = SocketAddr::from(([127, 0, 0, 1], ipc.port));
    if let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(250)) {
        let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
        let _ = stream.write_all(line.as_bytes());
        let _ = stream.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn a_claude_turn_walks_from_prompt_to_done() {
        let mut sessions = Vec::new();
        let mut s = payload(json!({
            "agent": "claude", "hook_event_name": "SessionStart",
            "session_id": "abc", "cwd": "D:\\Adam\\Projekty\\oczi"
        }));
        assert!(apply(&mut sessions, &s));
        assert_eq!(sessions[0].project, "oczi");
        assert_eq!(sessions[0].state, "idle");

        s = payload(json!({
            "agent": "claude", "hook_event_name": "UserPromptSubmit",
            "session_id": "abc", "prompt": "fix the build\nand the tests"
        }));
        apply(&mut sessions, &s);
        assert_eq!(sessions[0].state, "thinking");
        assert_eq!(sessions[0].prompt, "fix the build and the tests");

        s = payload(json!({
            "agent": "claude", "hook_event_name": "PreToolUse", "session_id": "abc",
            "tool_name": "Edit", "tool_input": { "file_path": "D:\\x\\src\\main.rs" }
        }));
        apply(&mut sessions, &s);
        assert_eq!(sessions[0].state, "working");
        assert_eq!(sessions[0].action, "Edit · main.rs");

        s = payload(json!({
            "agent": "claude", "hook_event_name": "PostToolUse", "session_id": "abc",
            "tool_name": "Edit"
        }));
        apply(&mut sessions, &s);
        assert_eq!(sessions[0].edits, 1);

        s = payload(json!({ "agent": "claude", "hook_event_name": "Stop", "session_id": "abc" }));
        apply(&mut sessions, &s);
        assert_eq!(sessions[0].state, "done");

        s = payload(json!({ "agent": "claude", "hook_event_name": "SessionEnd", "session_id": "abc" }));
        apply(&mut sessions, &s);
        assert!(sessions.is_empty());
    }

    #[test]
    fn a_bash_tool_shows_the_command_not_the_whole_line() {
        let tool = payload(json!({ "command": "cargo test --release --lib agents" }));
        assert_eq!(describe_tool("Bash", &tool), "Bash · cargo test --release --lib agents");
    }

    #[test]
    fn hermes_sessions_stay_visible_after_session_end() {
        let mut sessions = Vec::new();
        apply(
            &mut sessions,
            &payload(json!({
                "agent": "hermes", "hook_event_name": "SessionStart",
                "session_id": "h1", "platform": "slack"
            })),
        );
        assert_eq!(sessions[0].project, "slack");
        apply(
            &mut sessions,
            &payload(json!({ "agent": "hermes", "hook_event_name": "Stop", "session_id": "h1" })),
        );
        apply(
            &mut sessions,
            &payload(json!({ "agent": "hermes", "hook_event_name": "SessionEnd", "session_id": "h1" })),
        );
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].state, "done");
    }

    #[test]
    fn an_event_without_session_start_still_shows_up() {
        let mut sessions = Vec::new();
        apply(
            &mut sessions,
            &payload(json!({
                "agent": "claude", "hook_event_name": "PreToolUse", "session_id": "late",
                "cwd": "C:\\repo", "tool_name": "Read", "tool_input": { "file_path": "C:\\repo\\README.md" }
            })),
        );
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].action, "Read · README.md");
    }

    #[test]
    fn a_wrong_token_is_ignored() {
        let p = payload(json!({
            "token": "nope", "agent": "claude", "hook_event_name": "SessionStart", "session_id": "x"
        }));
        assert!(!accept(&p, "the-right-token"));
        let ok = payload(json!({
            "token": "the-right-token", "agent": "claude", "hook_event_name": "SessionStart", "session_id": "tok-ok"
        }));
        assert!(accept(&ok, "the-right-token"));
        let mut sessions = SESSIONS.lock().unwrap();
        sessions.retain(|s| s.id != "tok-ok");
    }

    #[test]
    fn our_hook_entries_are_recognised_and_users_are_not() {
        assert!(is_our_hook("\"C:/Program Files/Oczi/oczi.exe\" --hook"));
        assert!(is_our_hook("oczi.exe --hook"));
        assert!(!is_our_hook("other-hook.exe"));
        assert!(!is_our_hook("\"C:/tools/my-hook.exe\""));
    }

    #[test]
    fn hooks_roundtrip_keeps_someone_elses_hook() {
        let mut root = json!({
            "hooks": {
                "Stop": [
                    { "matcher": "", "hooks": [{ "type": "command", "command": "notify-send done" }] },
                    { "matcher": "", "hooks": [{ "type": "command", "command": our_command() }] }
                ]
            },
            "model": "opus"
        });
        let hooks = root.get_mut("hooks").unwrap().as_object_mut().unwrap();
        let items = hooks.get_mut("Stop").unwrap().as_array_mut().unwrap();
        assert!(has_ours(items));
        items.retain_mut(|group| {
            let list = group.get_mut("hooks").unwrap().as_array_mut().unwrap();
            list.retain(|h| !is_our_hook(h.get("command").and_then(|c| c.as_str()).unwrap_or("")));
            !list.is_empty()
        });
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["hooks"][0]["command"], "notify-send done");
        assert_eq!(root["model"], "opus");
    }

    #[test]
    fn hermes_plugin_enabled_reads_the_plugins_block() {
        let cfg = "chat:\n  model: x\nplugins:\n  enabled:\n    - google\n    - oczi\n  disabled: []\nnext: 1\n";
        assert!(config_lists_enabled(cfg, "oczi"));
        assert!(!config_lists_enabled(cfg, "other"));
        let inline = "plugins:\n  enabled: [google, oczi]\n";
        assert!(config_lists_enabled(inline, "oczi"));
        let disabled = "plugins:\n  enabled:\n    - google\n  disabled:\n    - oczi\n";
        assert!(!config_lists_enabled(disabled, "oczi"));
        let elsewhere = "other:\n  enabled:\n    - oczi\n";
        assert!(!config_lists_enabled(elsewhere, "oczi"));
    }

    #[test]
    fn the_hermes_plugin_files_land_where_hermes_reads_them() {
        let home = std::env::temp_dir().join("oczi-hermes-plugin-check");
        let _ = std::fs::remove_dir_all(&home);
        let dir = write_hermes_plugin(&home).unwrap();
        assert!(dir.join("plugin.yaml").is_file());
        let code = std::fs::read_to_string(dir.join("__init__.py")).unwrap();
        assert!(code.contains("ctx.register_hook(\"on_session_start\""));
        assert!(code.contains("APPDATA"));
        let manifest = std::fs::read_to_string(dir.join("plugin.yaml")).unwrap();
        assert!(manifest.contains("name: oczi"));
        assert!(manifest.contains("provides_hooks:"));

        // An older copy is replaced whole, temp file included
        std::fs::write(dir.join("__init__.py"), "old plugin").unwrap();
        write_hermes_plugin(&home).unwrap();
        let rewritten = std::fs::read_to_string(dir.join("__init__.py")).unwrap();
        assert!(rewritten.contains("pre_approval_request"));
        assert!(!dir.join("__init__.tmp").exists());
        assert!(!dir.join("plugin.tmp").exists());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_session_untouched_for_hours_is_pruned() {
        let old = now_ms().saturating_sub(STALE_MS + 60_000);
        let mut sessions = vec![AgentSession {
            id: "old".into(),
            agent: "claude".into(),
            project: "x".into(),
            state: "done".into(),
            prompt: String::new(),
            action: String::new(),
            edits: 0,
            started: old,
            updated: old,
            answer: String::new(),
            turn_started: 0,
        }];
        prune(&mut sessions);
        assert!(sessions.is_empty());
    }

    #[test]
    fn a_hermes_approval_waits_and_then_works() {
        let mut sessions = Vec::new();
        apply(
            &mut sessions,
            &payload(json!({
                "agent": "hermes", "hook_event_name": "SessionStart",
                "session_id": "h2", "platform": "cli"
            })),
        );
        apply(
            &mut sessions,
            &payload(json!({
                "agent": "hermes", "hook_event_name": "UserPromptSubmit",
                "session_id": "h2", "prompt": "clean the logs"
            })),
        );
        apply(
            &mut sessions,
            &payload(json!({
                "agent": "hermes", "hook_event_name": "PreToolUse", "session_id": "h2",
                "tool_name": "approval",
                "tool_input": { "command": "rm -rf C:/temp/*", "description": "Remove temp files" }
            })),
        );
        assert_eq!(sessions[0].state, "waiting");
        assert_eq!(sessions[0].action, "approval · Remove temp files");
        apply(
            &mut sessions,
            &payload(json!({
                "agent": "hermes", "hook_event_name": "PreToolUse", "session_id": "h2",
                "tool_name": "Bash", "tool_input": { "command": "rm -rf C:/temp/*" }
            })),
        );
        assert_eq!(sessions[0].state, "working");
        assert_eq!(sessions[0].action, "Bash · rm -rf C:/temp/*");
    }

    #[test]
    fn an_approval_without_a_description_shows_the_command() {
        let input = payload(json!({ "command": "del build\\*.tmp", "description": "" }));
        assert_eq!(describe_tool("approval", &input), "approval · del build\\*.tmp");
    }

    #[test]
    fn a_done_turn_keeps_a_short_answer() {
        let mut sessions = Vec::new();
        apply(
            &mut sessions,
            &payload(json!({
                "agent": "hermes", "hook_event_name": "UserPromptSubmit",
                "session_id": "h3", "prompt": "status?"
            })),
        );
        assert!(sessions[0].turn_started > 0);
        apply(
            &mut sessions,
            &payload(json!({
                "agent": "hermes", "hook_event_name": "Stop", "session_id": "h3",
                "answer": "All four builds are green."
            })),
        );
        assert_eq!(sessions[0].state, "done");
        assert_eq!(sessions[0].answer, "All four builds are green.");
        assert_eq!(sessions[0].turn_started, 0);
    }

    #[test]
    fn the_plugin_registers_the_approval_observer() {
        assert!(HERMES_PLUGIN.contains("pre_approval_request"));
        assert!(HERMES_PLUGIN.contains("register_hook(\"pre_approval_request\""));
        assert!(HERMES_MANIFEST.contains("pre_approval_request"));
    }
}
