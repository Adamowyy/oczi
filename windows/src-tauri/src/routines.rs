// Routines: tool calls the model planned, stored with a time and run by this module

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Emitter};

use crate::reminders as rem;

/// Upper bound on the scheduler sleep; a due routine cuts it short
const TICK: Duration = Duration::from_secs(20);

/// Later than this is reported as missed, never replayed; a late launch still runs it
const MISSED_GRACE_SECS: i64 = 120;

/// A routine is a short sequence; more belongs in the chat
const MAX_STEPS: usize = 4;

/// Machine actions a routine may perform; each needs terminal access at plan time
pub const STEP_TOOLS: [&str; 5] = [
    "launch_app",
    "open_url",
    "play_video",
    "run_terminal",
    "kill_process",
];

/// Lookups a routine may run, whose finding is the card; needs web search on
pub const CHECK_TOOLS: [&str; 1] = ["web_search"];

// ── What a routine is ─────────────────────────────────────────────────────────

/// One tool call as the model planned it; args are passed untouched
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Step {
    pub tool: String,
    pub args: Value,
}

/// What one step did: the tool, the name it acted on and whether it worked
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub tool: String,
    pub arg: String,
    pub ok: bool,
    /// What a check step found, as the card reads it; absent for a machine action
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<String>,
}

/// Result of a run, kept in the file until the user has seen it
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub outcomes: Vec<Outcome>,
    pub late_seconds: i64,
    /// It never ran: due while Oczi was off, or a run was interrupted
    pub missed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Routine {
    pub id: u64,
    /// Short name the model wrote, shown as the card title
    pub label: String,
    pub at: i64,
    pub created: i64,
    /// Absent for a one-off; a repeating routine runs at the same clock time again
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<rem::Repeat>,
    pub steps: Vec<Step>,
    /// Due time of this run; a repeating routine at already points past it
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<i64>,
    /// Persisted before the first step, so a crash cannot run the same routine twice
    #[serde(default)]
    pub running: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<Report>,
    /// The report has been on screen at least once; ready() shows one that was not
    #[serde(default)]
    pub shown: bool,
    /// What the last check run found, kept after the card is put away so
    /// list_routines can still answer what it found
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
}

// ── The file ──────────────────────────────────────────────────────────────────

fn path() -> PathBuf {
    crate::settings::config_dir().join("routines.json")
}

/// An unreadable file counts as empty; a bad file must never block startup
fn load() -> Vec<Routine> {
    match std::fs::read(path()) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            crate::log::line(format!("routines unreadable ({e}), starting empty"));
            Vec::new()
        }),
        Err(_) => Vec::new(),
    }
}

fn save(list: &[Routine]) -> Result<(), String> {
    let dir = crate::settings::config_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let json = serde_json::to_vec_pretty(list).map_err(|e| e.to_string())?;
    std::fs::write(path(), json).map_err(|e| e.to_string())
}

pub fn all() -> Vec<Routine> {
    let mut list = load();
    list.sort_by_key(|r| r.at);
    list
}

pub fn add(
    label: &str,
    at: i64,
    repeat: Option<rem::Repeat>,
    steps: Vec<Step>,
) -> Result<Routine, String> {
    let label = label.trim();
    if label.is_empty() {
        return Err("Pusta rutyna — podaj, co ma się stać.".to_string());
    }
    if steps.is_empty() {
        return Err("Rutyna bez kroków nic nie robi.".to_string());
    }
    let mut list = load();
    let id = list.iter().map(|r| r.id).max().unwrap_or(0) + 1;
    let routine = Routine {
        id,
        // Card title: long text gets clipped
        label: label.chars().take(120).collect(),
        at,
        created: rem::now_local(),
        repeat,
        steps,
        due: None,
        running: false,
        report: None,
        shown: false,
        last: None,
    };
    list.push(routine.clone());
    save(&list)?;
    Ok(routine)
}

/// Takes a routine off the list; the model cancel_routine
pub fn remove(id: u64) -> Result<bool, String> {
    let mut list = load();
    let before = list.len();
    list.retain(|r| r.id != id);
    if list.len() == before {
        return Ok(false);
    }
    save(&list)?;
    Ok(true)
}

/// Report read: a one-off leaves, a repeating one keeps its place and next time
pub fn answered(id: u64) -> Result<bool, String> {
    let mut list = load();
    let Some(pos) = list.iter().position(|r| r.id == id) else {
        return Ok(false);
    };
    if list[pos].repeat.is_none() {
        list.remove(pos);
    } else {
        list[pos].report = None;
        list[pos].due = None;
        list[pos].shown = false;
    }
    save(&list)?;
    Ok(true)
}

/// The list as the model reads it: what is set, the steps and the last run
pub fn describe() -> String {
    let list = all();
    if list.is_empty() {
        return "Brak zaplanowanych rutyn.".to_string();
    }
    let mut out = format!("Zaplanowane rutyny ({}):", list.len());
    for r in list {
        let mut line = format!("\n#{} {} — {}", r.id, rem::format_local(r.at), r.label);
        if let Some(repeat) = r.repeat {
            line.push_str(&format!(" [{}]", rem::repeat_word(repeat)));
        }
        line.push_str(&format!(" — {} kroków", r.steps.len()));
        for (i, s) in r.steps.iter().enumerate() {
            line.push_str(&format!("\n    {}. {} {}", i + 1, s.tool, short_arg(&s.tool, &s.args)));
        }
        if let Some(rep) = &r.report {
            let done = rep.outcomes.iter().filter(|o| o.ok).count();
            line.push_str(&format!("\n    ostatni wynik: {}/{} kroków", done, rep.outcomes.len()));
            if rep.missed {
                line.push_str(" — nie odpaliła (Oczi nie działał)");
            } else if r.shown {
                line.push_str(" — karta pokazana, czeka na zamknięcie");
            }
            for o in &rep.outcomes {
                if let Some(found) = &o.found {
                    line.push_str(&format!("\n    wynik: {found}"));
                }
            }
        } else if let Some(last) = &r.last {
            line.push_str(&format!("\n    ostatnio sprawdzone: {last}"));
        }
        out.push_str(&line);
    }
    out
}

// ── Reading a plan ────────────────────────────────────────────────────────────

/// Validates planned steps before storing: refuse while the model can still fix it
pub fn parse_steps(raw: Option<&Value>, terminal: bool, web: bool) -> Result<Vec<Step>, String> {
    let Some(raw) = raw else {
        return Err("Brak kroków — podaj „steps”.".to_string());
    };
    let steps: Vec<Step> = serde_json::from_value(raw.clone())
        .map_err(|_| "Każdy krok to {\"tool\": \"…\", \"args\": {…}}.".to_string())?;
    if steps.is_empty() {
        return Err("Rutyna bez kroków nic nie robi.".to_string());
    }
    if steps.len() > MAX_STEPS {
        return Err(format!(
            "Maksymalnie {MAX_STEPS} kroki w jednej rutynie — więcej zrób w rozmowie teraz."
        ));
    }
    for step in &steps {
        check_step(step, terminal, web)?;
    }
    Ok(steps)
}

/// Checks one step against the tool it names, so a bad plan fails here, not at the hour
fn check_step(step: &Step, terminal: bool, web: bool) -> Result<(), String> {
    let machine = STEP_TOOLS.contains(&step.tool.as_str());
    let check = CHECK_TOOLS.contains(&step.tool.as_str());
    if !machine && !check {
        let allowed: Vec<&str> = STEP_TOOLS.iter().chain(CHECK_TOOLS.iter()).copied().collect();
        return Err(format!(
            "Nie znam kroku „{}” — rutyna może się składać tylko z: {}.",
            step.tool,
            allowed.join(", ")
        ));
    }
    // A routine can never do more than the chat could: the switches are honoured per step
    if machine && !terminal {
        return Err(format!(
            "Dostęp do terminala jest wyłączony w ustawieniach, więc nie mogę zaplanować kroku „{}” — powiedz użytkownikowi, żeby go włączył.",
            step.tool
        ));
    }
    if check && !web {
        return Err(format!(
            "Wyszukiwanie w sieci jest wyłączone w ustawieniach, więc nie mogę zaplanować kroku „{}” — powiedz użytkownikowi, żeby je włączyło.",
            step.tool
        ));
    }
    let field = |key: &str| {
        step.args
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    };
    match step.tool.as_str() {
        "launch_app" => {
            let target = match field("target") {
                t if t.is_empty() => field("path"),
                t => t,
            };
            if target.is_empty() {
                return Err("Krok launch_app potrzebuje „target” — nazwy albo ścieżki do otwarcia.".to_string());
            }
        }
        "open_url" => {
            let url = field("url");
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err(format!(
                    "Krok open_url potrzebuje „url” z http:// albo https:// — dostałem „{url}”."
                ));
            }
        }
        "play_video" => {
            if field("query").is_empty() {
                return Err("Krok play_video potrzebuje „query” — czego poszukać i puścić.".to_string());
            }
        }
        "run_terminal" => {
            if field("command").is_empty() {
                return Err("Krok run_terminal potrzebuje „command”.".to_string());
            }
        }
        "kill_process" => {
            // Same check the tool makes, so a name refused at the hour is refused now
            crate::shell::image_name(&field("name"))?;
        }
        "web_search" => {
            if field("query").is_empty() {
                return Err("Krok web_search potrzebuje „query” — czego szukać.".to_string());
            }
        }
        _ => {}
    }
    Ok(())
}

/// What a step acted on, short enough for one card line: a program, host or process
fn short_arg(tool: &str, args: &Value) -> String {
    let text = match tool {
        "launch_app" => args
            .get("target")
            .or_else(|| args.get("path"))
            .and_then(Value::as_str)
            .unwrap_or(""),
        "open_url" => args.get("url").and_then(Value::as_str).unwrap_or(""),
        // The query, not the resolved title: the title is only known after the step runs
        "play_video" => args.get("query").and_then(Value::as_str).unwrap_or(""),
        "run_terminal" => args.get("command").and_then(Value::as_str).unwrap_or(""),
        "kill_process" => args.get("name").and_then(Value::as_str).unwrap_or(""),
        "web_search" => args.get("query").and_then(Value::as_str).unwrap_or(""),
        _ => "",
    };
    let text = text.trim();
    // On a card an address is unreadable; the host is the name
    let text = if tool == "open_url" {
        host_of(text)
    } else {
        text.to_string()
    };
    let clipped: String = text.chars().take(48).collect();
    if text.chars().count() > 48 {
        format!("{clipped}…")
    } else {
        clipped
    }
}

fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    rest.split(['/', '?', '#']).next().unwrap_or(rest).to_string()
}

/// What a check found, as the card and list_routines read it: one paragraph, no links
fn check_summary(result: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    for raw in result.lines() {
        let line = raw.trim();
        if line.is_empty() || line.eq_ignore_ascii_case("sources:") {
            continue;
        }
        // A bare address tells the user nothing on a card, and the prose already says it
        if line.starts_with("http://") || line.starts_with("https://") {
            continue;
        }
        let line = strip_hit_number(line);
        if !line.is_empty() {
            parts.push(line.to_string());
        }
    }
    clip_chars(parts.join(" ").trim(), 460)
}

/// "3. Title" → "Title": a numbered hit's index is noise inside a sentence
fn strip_hit_number(line: &str) -> &str {
    match line.split_once('.') {
        Some((head, rest)) if !head.is_empty() && head.chars().all(|c| c.is_ascii_digit()) => {
            rest.trim()
        }
        _ => line,
    }
}

/// Cuts at a word boundary so the card never ends mid-word
fn clip_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max).collect();
    match cut.rfind(' ') {
        Some(at) if at > max / 2 => format!("{}…", cut[..at].trim_end()),
        _ => format!("{}…", cut.trim_end()),
    }
}

// ── Firing ────────────────────────────────────────────────────────────────────

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Fired {
    id: u64,
    label: String,
    /// Due time, formatted: the card does no calendar arithmetic
    at_text: String,
    late_seconds: i64,
    missed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    repeat: Option<rem::Repeat>,
    outcomes: Vec<Outcome>,
    /// A missed routine opens a program, so the card asks about launching it
    opens_app: bool,
}

/// Whether the card has to ask about launching an app rather than doing "it"
fn opens_app(steps: &[Step]) -> bool {
    steps.iter().any(|s| s.tool == "launch_app")
}

static LISTENING: AtomicBool = AtomicBool::new(false);

/// What the clock says about one routine.
#[derive(Debug, PartialEq, Eq)]
enum Decision {
    Run,
    /// Due long ago, or interrupted by a crash: reported, never replayed.
    Missed,
    NotYet,
}

fn decide(r: &Routine, now: i64) -> Decision {
    // Without this a one-off would run on every pass while its report waits
    if r.report.is_some() {
        return Decision::NotYet;
    }
    if r.running {
        return Decision::Missed;
    }
    if r.at > now {
        return Decision::NotYet;
    }
    if now - r.at > MISSED_GRACE_SECS {
        return Decision::Missed;
    }
    Decision::Run
}

fn next_in(now: i64) -> Option<i64> {
    all()
        .into_iter()
        .filter(|r| r.report.is_none() && !r.running)
        .map(|r| (r.at - now).max(0))
        .min()
}

/// Re-hand only reports that never reached the screen; a shown one was folded, not lost
fn settle_reports(list: &mut Vec<Routine>, log: &mut dyn FnMut(String)) -> bool {
    let before = list.len();
    list.retain(|r| !(r.report.is_some() && r.shown && r.repeat.is_none()));
    let mut changed = list.len() != before;
    if changed {
        log("one-off routines whose report was put away are gone".to_string());
    }
    for r in list.iter_mut() {
        if r.report.is_some() && r.shown && r.repeat.is_some() {
            r.report = None;
            r.due = None;
            r.shown = false;
            changed = true;
            log(format!("routine {}: report put away, next run kept", r.id));
        }
    }
    changed
}

/// Hands the island every report that never reached the screen, then the loop starts
pub fn ready(app: &AppHandle) {
    LISTENING.store(true, Ordering::Relaxed);
    let now = rem::now_local();
    let mut list = load();
    let mut changed = false;
    // A run a crash interrupted is reported, never replayed: half of it may have happened
    for r in list.iter_mut() {
        if r.running {
            r.running = false;
            r.report = Some(Report {
                outcomes: Vec::new(),
                late_seconds: r.due.map(|due| (now - due).max(0)).unwrap_or(0),
                missed: true,
            });
            r.shown = false;
            changed = true;
        }
    }
    let mut log = |line: String| crate::log::line(line);
    changed |= settle_reports(&mut list, &mut log);
    if changed {
        if let Err(e) = save(&list) {
            crate::log::line(format!("routines could not be saved: {e}"));
        }
    }
    for r in load() {
        if r.report.is_some() && !r.shown {
            show(app, &r);
        }
    }
}

/// Polls the file and runs what is due; started from lib.rs. Steps run without a listener
pub fn start(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            let wait = match next_in(rem::now_local()) {
                Some(0) => 1,
                Some(secs) => secs.min(TICK.as_secs() as i64),
                None => TICK.as_secs() as i64,
            };
            tokio::time::sleep(Duration::from_secs(wait.max(1) as u64)).await;
            fire(&app);
        }
    });
}

fn fire(app: &AppHandle) {
    let now = rem::now_local();
    let mut list = load();
    let mut to_run: Vec<(Routine, i64)> = Vec::new();
    let mut to_report: Vec<Routine> = Vec::new();
    let mut changed = false;

    for r in list.iter_mut() {
        match decide(r, now) {
            Decision::NotYet => continue,
            Decision::Missed => {
                r.report = Some(Report {
                    outcomes: Vec::new(),
                    late_seconds: (now - r.at).max(0),
                    missed: true,
                });
                r.due = Some(r.at);
                r.shown = false;
                if let Some(repeat) = r.repeat {
                    r.at = rem::next_after(r.at, repeat, now);
                }
                to_report.push(r.clone());
                changed = true;
            }
            Decision::Run => {
                let due = r.at;
                r.due = Some(due);
                r.running = true;
                if let Some(repeat) = r.repeat {
                    r.at = rem::next_after(r.at, repeat, now);
                }
                to_run.push((r.clone(), due));
                changed = true;
            }
        }
    }
    if changed {
        if let Err(e) = save(&list) {
            crate::log::line(format!("routines could not be saved: {e}"));
            return;
        }
    }
    for r in to_report {
        show(app, &r);
    }
    for (r, due) in to_run {
        execute(app.clone(), r, due, now);
    }
}

/// Runs a routine now; the card reports it like any other run
pub fn run_now(app: &AppHandle, id: u64) -> Result<(), String> {
    let mut list = load();
    let Some(pos) = list.iter().position(|r| r.id == id) else {
        return Err(format!("Nie ma rutyny #{id}."));
    };
    if list[pos].running {
        return Err(format!("Rutyna #{id} właśnie się wykonuje."));
    }
    let due = rem::now_local();
    list[pos].due = Some(due);
    list[pos].running = true;
    list[pos].report = None;
    list[pos].shown = false;
    let routine = list[pos].clone();
    save(&list)?;
    execute(app.clone(), routine, due, due);
    Ok(())
}

/// Steps run off the runtime threads: a command can take as long as it takes
fn execute(app: AppHandle, r: Routine, due: i64, now: i64) {
    crate::log::line(format!(
        "routine {} running: {} ({} steps, due {}, {}s late)",
        r.id,
        r.label,
        r.steps.len(),
        rem::format_local(due),
        (now - due).max(0)
    ));
    let late = (now - due).max(0);
    tauri::async_runtime::spawn(async move {
        let steps = r.steps.clone();
        let outcomes = tauri::async_runtime::spawn_blocking(move || run_steps(steps))
            .await
            .unwrap_or_default();
        let done = outcomes.iter().filter(|o| o.ok).count();
        crate::log::line(format!(
            "routine {} ran: {done}/{} steps ok",
            r.id,
            outcomes.len()
        ));
        finish(
            &app,
            r.id,
            Report {
                outcomes,
                late_seconds: late,
                missed: false,
            },
        );
    });
}

/// A failing step does not stop the rest; switches are honoured as they were at plan time
fn run_steps(steps: Vec<Step>) -> Vec<Outcome> {
    let mut out = Vec::new();
    for step in steps {
        let arg = short_arg(&step.tool, &step.args);
        let result = tauri::async_runtime::block_on(crate::deepseek::run_step(&step.tool, &step.args));
        let mut found = None;
        let ok = match &result {
            Ok(text) => {
                crate::log::line(format!("routine step ok: {} {arg}", step.tool));
                if CHECK_TOOLS.contains(&step.tool.as_str()) {
                    found = Some(check_summary(text));
                }
                true
            }
            Err(e) => {
                crate::log::line(format!("routine step failed: {} {arg}: {e}", step.tool));
                false
            }
        };
        out.push(Outcome {
            tool: step.tool,
            arg,
            ok,
            found,
        });
    }
    out
}

/// Writes the report first, then shows it: a card that cannot show is still on disk
fn finish(app: &AppHandle, id: u64, report: Report) {
    let mut list = load();
    let Some(rec) = list.iter_mut().find(|r| r.id == id) else {
        // Cancelled while it ran: the work happened, nobody to tell
        crate::log::line(format!("routine {id} finished but is no longer on the list"));
        return;
    };
    rec.running = false;
    // A check's finding outlives its card: list_routines still answers what it found
    if let Some(found) = report.outcomes.iter().find_map(|o| o.found.clone()) {
        rec.last = Some(found);
    }
    rec.report = Some(report);
    rec.shown = false;
    let routine = rec.clone();
    if let Err(e) = save(&list) {
        crate::log::line(format!("routines could not be saved: {e}"));
    }
    show(app, &routine);
}

/// Shows a report if the island is listening; otherwise ready() hands it over next launch
fn show(app: &AppHandle, r: &Routine) {
    let Some(rep) = &r.report else {
        return;
    };
    let due = r.due.unwrap_or(r.at);
    let payload = Fired {
        id: r.id,
        label: r.label.clone(),
        at_text: rem::format_local(due),
        late_seconds: rep.late_seconds,
        missed: rep.missed,
        repeat: r.repeat,
        outcomes: rep.outcomes.clone(),
        opens_app: opens_app(&r.steps),
    };
    let done = rep.outcomes.iter().filter(|o| o.ok).count();
    crate::log::line(format!(
        "routine {} report ready: {done}/{} steps, due {}{}",
        r.id,
        rep.outcomes.len(),
        payload.at_text,
        if rep.missed { ", missed" } else { "" }
    ));
    if !LISTENING.load(Ordering::Relaxed) {
        crate::log::line(format!(
            "routine {} held: the island is not listening yet",
            r.id
        ));
        return;
    }
    match app.emit_to(crate::island::WINDOW_LABEL, "routine", payload) {
        Ok(()) => {
            let mut list = load();
            if let Some(rec) = list.iter_mut().find(|x| x.id == r.id) {
                rec.shown = true;
                if let Err(e) = save(&list) {
                    crate::log::line(format!("routines could not be saved: {e}"));
                }
            }
        }
        Err(e) => crate::log::line(format!("routine {} could not be shown: {e}", r.id)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn step(tool: &str, args: Value) -> Step {
        Step {
            tool: tool.to_string(),
            args,
        }
    }

    fn plan(steps: Vec<Step>) -> Value {
        serde_json::to_value(steps).unwrap()
    }

    #[test]
    fn a_plan_of_real_tool_calls_is_taken() {
        let steps = plan(vec![
            step("launch_app", json!({ "target": "spotify" })),
            step("open_url", json!({ "url": "https://www.youtube.com/results?search_query=urbex+history" })),
            step("kill_process", json!({ "name": "Steam" })),
            step("run_terminal", json!({ "command": "C:\\Users\\me\\Desktop\\FiveM\\start.cmd" })),
        ]);
        let parsed = parse_steps(Some(&steps), true, true).expect("a plan");
        assert_eq!(parsed.len(), 4);
        assert_eq!(parsed[2].tool, "kill_process");
    }

    #[test]
    fn a_check_is_a_step_and_its_finding_reaches_the_card() {
        // A lookup is now what "check every day whether X is out and tell me" is made of
        let check = plan(vec![step(
            "web_search",
            json!({ "query": "Czy gra XYZ miała już premierę na Steamie?" }),
        )]);
        // No terminal needed for a check; web search has to be on
        let parsed = parse_steps(Some(&check), false, true).expect("a check plan");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].tool, "web_search");
        let err = parse_steps(Some(&check), true, false).unwrap_err();
        assert!(err.contains("web_search"), "{err}");

        // A search result reads as one paragraph: links and hit numbers are noise on a card
        let digest = "Gra XYZ nie miała jeszcze premiery. Planowana data: 14 maja 2027.\n\nSources:\nhttps://store.steampowered.com/app/1";
        assert_eq!(
            check_summary(digest),
            "Gra XYZ nie miała jeszcze premiery. Planowana data: 14 maja 2027."
        );
        let hits = "1. Premiera XYZ — Steam\n   https://store.steampowered.com/news/1\n   Gra wyjdzie w 2027 roku.\n";
        assert_eq!(
            check_summary(hits),
            "Premiera XYZ — Steam Gra wyjdzie w 2027 roku."
        );
        let long = "słowo ".repeat(200);
        // the hard ceiling sits under what the growing check card can show in full
        assert!(check_summary(&long).chars().count() <= 461);
        assert!(check_summary(&long).ends_with('…'));
        // The query is what the card names, clipped like any other argument
        assert_eq!(
            short_arg("web_search", &json!({ "query": "premiera XYZ Steam" })),
            "premiera XYZ Steam"
        );
    }

    #[test]
    fn a_step_the_app_cannot_run_is_turned_down_while_the_user_is_still_there() {
        for tool in ["remind", "list_routines", "cancel_routine", "startup_items", "fetch_url"] {
            let bad = plan(vec![step(tool, json!({}))]);
            assert!(
                parse_steps(Some(&bad), true, true).is_err(),
                "{tool} must be refused"
            );
        }
    }

    #[test]
    fn a_step_without_its_argument_is_refused() {
        for (tool, args) in [
            ("launch_app", json!({})),
            ("launch_app", json!({ "target": "   " })),
            ("open_url", json!({ "url": "youtube.com" })),
            ("open_url", json!({ "url": "file:///C:/x.html" })),
            ("run_terminal", json!({})),
            ("kill_process", json!({ "name": "" })),
            // A wildcard is how one mistake closes half the machine.
            ("kill_process", json!({ "name": "*" })),
            ("kill_process", json!({ "name": "explorer" })),
            ("kill_process", json!({ "name": "msedgewebview2" })),
            ("web_search", json!({})),
            ("web_search", json!({ "query": "   " })),
        ] {
            let bad = plan(vec![step(tool, args.clone())]);
            assert!(
                parse_steps(Some(&bad), true, true).is_err(),
                "{tool} {args} should not be a step"
            );
        }
    }

    #[test]
    fn launch_app_takes_the_old_path_key_too() {
        let ok = plan(vec![step("launch_app", json!({ "path": "C:\\x\\y.exe" }))]);
        assert!(parse_steps(Some(&ok), true, true).is_ok());
    }

    #[test]
    fn an_empty_or_overlong_plan_is_refused() {
        assert!(parse_steps(Some(&json!([])), true, true).is_err());
        assert!(parse_steps(None, true, true).is_err());
        let many = plan((0..MAX_STEPS + 1)
            .map(|i| step("launch_app", json!({ "target": format!("app{i}") })))
            .collect());
        assert!(parse_steps(Some(&many), true, true).is_err());
    }

    #[test]
    fn a_machine_step_is_planned_without_terminal_access_but_a_check_is_not() {
        let machine = plan(vec![step("launch_app", json!({ "target": "spotify" }))]);
        assert!(parse_steps(Some(&machine), true, true).is_ok());
        assert!(parse_steps(Some(&machine), false, true).is_err());
        // A check needs no terminal; it needs web search on instead
        let check = plan(vec![step("web_search", json!({ "query": "wiadomości XYZ" }))]);
        assert!(parse_steps(Some(&check), false, true).is_ok());
        assert!(parse_steps(Some(&check), true, false).is_err());
    }

    #[test]
    fn a_name_on_the_card_is_a_name_not_a_query_string() {
        assert_eq!(
            short_arg(
                "open_url",
                &json!({ "url": "https://www.youtube.com/results?search_query=urbex+history" })
            ),
            "www.youtube.com"
        );
        assert_eq!(
            short_arg("launch_app", &json!({ "target": "spotify" })),
            "spotify"
        );
        assert_eq!(
            short_arg("kill_process", &json!({ "name": "Discord" })),
            "Discord"
        );
        let long = "x".repeat(60);
        assert_eq!(short_arg("run_terminal", &json!({ "command": long })).chars().count(), 49);
    }

    #[test]
    fn a_due_routine_runs_and_one_that_has_gone_is_only_reported() {
        let base = Routine {
            id: 1,
            label: "youtube".to_string(),
            at: 1_000,
            created: 0,
            repeat: None,
            steps: vec![step("launch_app", json!({ "target": "spotify" }))],
            due: None,
            running: false,
            report: None,
            shown: false,
            last: None,
        };
        // Five seconds late: it still runs, the user just asked for it.
        assert_eq!(decide(&base, 1_005), Decision::Run);
        // Not yet.
        assert_eq!(decide(&base, 999), Decision::NotYet);
        // Ten minutes late: Oczi was off, and opening a page now is a surprise.
        assert_eq!(decide(&base, 1_600), Decision::Missed);

        // An unread report holds the routine: a one-off at stays past while it waits
        let waiting = Routine {
            report: Some(Report {
                outcomes: Vec::new(),
                late_seconds: 0,
                missed: false,
            }),
            ..base.clone()
        };
        assert_eq!(decide(&waiting, 1_600), Decision::NotYet);

        // A run a crash interrupted is reported, never replayed.
        let interrupted = Routine {
            running: true,
            ..base
        };
        assert_eq!(decide(&interrupted, 1_005), Decision::Missed);
    }

    #[test]
    fn a_repeating_routine_keeps_its_place_after_it_has_run() {
        let daily = rem::Repeat::Daily;
        let base = 20_000i64;
        // Same next-occurrence rule as reminders, hence the call
        assert_eq!(rem::next_after(base, daily, base), base + 86_400);
        assert!(rem::next_after(base, daily, base + 3 * 86_400) > base + 3 * 86_400);
    }

    #[test]
    fn reads_the_forms_the_tool_documents() {
        assert!(rem::parse_when("+10m").is_ok());
        assert_eq!(rem::parse_repeat("codziennie"), Ok(Some(rem::Repeat::Daily)));
    }

    #[test]
    fn a_missed_routine_that_opens_an_app_asks_about_the_app() {
        let app = vec![step("launch_app", json!({ "target": "notepad" }))];
        let other = vec![step("run_terminal", json!({ "command": "shutdown /s /t 0" }))];
        assert!(opens_app(&app));
        assert!(!opens_app(&other));
        // Any launch_app among the steps makes it an "open the app" question
        assert!(opens_app(&[
            step("kill_process", json!({ "name": "Steam" })),
            step("launch_app", json!({ "target": "spotify" })),
        ]));
    }

    #[test]
    fn a_report_that_was_shown_does_not_come_back_forever() {
        let base = |id: u64, repeat: Option<rem::Repeat>, shown: bool| Routine {
            id,
            label: format!("r{id}"),
            at: 1_000,
            created: 0,
            repeat,
            steps: vec![step("launch_app", json!({ "target": "spotify" }))],
            due: Some(1_000),
            running: false,
            report: Some(Report {
                outcomes: Vec::new(),
                late_seconds: 0,
                missed: false,
            }),
            shown,
            last: None,
        };

        // Report shown and put away: a one-off is finished and leaves the list
        let mut list = vec![base(1, None, true)];
        assert!(settle_reports(&mut list, &mut |_| {}));
        assert!(list.is_empty());

        // Report never reached the screen: keep it so its card still gets shown
        let mut list = vec![base(2, None, false)];
        assert!(!settle_reports(&mut list, &mut |_| {}));
        assert_eq!(list.len(), 1);
        assert!(list[0].report.is_some());

        // A repeating routine keeps its place; only the read report goes
        let mut list = vec![base(3, Some(rem::Repeat::Daily), true)];
        assert!(settle_reports(&mut list, &mut |_| {}));
        assert_eq!(list.len(), 1);
        assert!(list[0].report.is_none());
        assert_eq!(list[0].repeat, Some(rem::Repeat::Daily));

        let mut list = vec![Routine {
            report: None,
            shown: false,
            ..base(4, None, false)
        }];
        assert!(!settle_reports(&mut list, &mut |_| {}));
        assert_eq!(list.len(), 1);
    }
}
