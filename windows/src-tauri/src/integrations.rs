// pollers for Stripe, GitHub, Vercel, n8n, Resend, Notion and Cal.com, each needs a key

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::island::WINDOW_LABEL;
use crate::log;
use crate::secrets;

const TIMEOUT: Duration = Duration::from_secs(10);

/// What the island receives, `event` only when something actually changed
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationUpdate {
    pub id: &'static str,
    pub data: Value,
    pub error: Option<String>,
    pub event: Option<IntegrationEvent>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationEvent {
    pub success: bool,
    pub label: String,
    pub detail: Option<String>,
}

/// Last payload per integration; a poll that returns the same numbers wakes no one
static LAST_UPDATE: OnceLock<Mutex<HashMap<&'static str, String>>> = OnceLock::new();

fn emit(app: &AppHandle, update: IntegrationUpdate) {
    if update.event.is_none() {
        let cache = LAST_UPDATE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Ok(mut seen) = cache.lock() {
            let key = update.data.to_string();
            if seen.get(update.id).map(|k| k == &key).unwrap_or(false) {
                return;
            }
            seen.insert(update.id, key);
        }
    }
    let _ = app.emit_to(WINDOW_LABEL, "integration", update);
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(TIMEOUT)
        .build()
        .unwrap_or_default()
}

/// Set from the tray's Pause item. While it is on, nothing reaches the network:
/// pausing Oczi has to mean pausing Oczi, not just hiding the island.
pub static PAUSED: AtomicBool = AtomicBool::new(false);

pub fn set_paused(on: bool) {
    PAUSED.store(on, Ordering::Relaxed);
}

/// True when this integration is on and the app is not paused
pub fn active(app: &AppHandle, id: &str) -> bool {
    !PAUSED.load(Ordering::Relaxed) && enabled(app, id)
}

/// One update to the island, for a poller outside this module.
pub fn emit_update(app: &AppHandle, id: &'static str, data: Value, event: Option<IntegrationEvent>) {
    emit(app, IntegrationUpdate { id, data, error: None, event });
}

/// Spawns every poller with the macOS delays and intervals.
pub fn start(app: AppHandle) {
    spawn(app.clone(), "integration_n8n", 3, 15, true, poll_n8n);
    spawn(app.clone(), "integration_vercel", 5, 30, true, poll_vercel);
    spawn(app.clone(), "integration_stripe", 6, 30, true, poll_stripe);
    spawn(app.clone(), "integration_resend", 6, 60, false, poll_resend);
    spawn(app.clone(), "integration_github", 7, 300, false, poll_github);
    spawn(app.clone(), "integration_calcom", 8, 300, false, poll_calcom);
    spawn(app.clone(), "integration_notion", 9, 300, false, poll_notion);
    // Local agent sessions, no network: cheap enough to keep fresh every few seconds
    spawn(app.clone(), "integration_claude", 2, 5, true, crate::agents::poll);
    spawn(app.clone(), "integration_hermes", 2, 5, true, crate::agents::poll);
    // The machine poller walks every process, so it runs on its own cadence.
    spawn_pc(app);
}

/// One second: the card only samples while its own card is on screen, so it can be live.
const PC_EVERY_SECS: u64 = 1;

/// Raised by the page while the PC view is open
static PC_WATCH: AtomicBool = AtomicBool::new(false);

pub fn set_pc_watch(on: bool) {
    PC_WATCH.store(on, Ordering::Relaxed);
}

/// True while the island is folded away with nothing near it (`set_asleep` on the page).
fn island_asleep(app: &AppHandle) -> bool {
    app.try_state::<crate::Shared>()
        .map(|shared| shared.gate.asleep.load(Ordering::Relaxed))
        .unwrap_or(false)
}

fn spawn_pc(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(4)).await;
        let mut ticker = tokio::time::interval(Duration::from_secs(1));
        let mut waited = PC_EVERY_SECS;
        let mut skipped = false;
        loop {
            ticker.tick().await;
            if PAUSED.load(Ordering::Relaxed)
                || !enabled(&app, "integration_pc")
                || island_asleep(&app)
                || !PC_WATCH.load(Ordering::Relaxed)
            {
                skipped = true;
                continue;
            }
            if skipped {
                skipped = false;
                waited = PC_EVERY_SECS;
            }
            waited += 1;
            if waited < PC_EVERY_SECS {
                continue;
            }
            waited = 0;
            poll_pc(app.clone()).await;
        }
    });
}

/// True when the user has this integration switched on in settings.
fn enabled(app: &AppHandle, id: &str) -> bool {
    app.try_state::<crate::Shared>()
        .map(|shared| {
            let settings = shared.settings.lock().unwrap();
            settings.active_integrations.iter().any(|x| x == id)
        })
        .unwrap_or(false)
}

/// `notifies` pollers can raise a notification, so they keep running while the island is
/// folded; the others only feed a card and sleep until it is visible again.
fn spawn<F, Fut>(
    app: AppHandle,
    id: &'static str,
    delay_secs: u64,
    every_secs: u64,
    notifies: bool,
    poll: F,
) where
    F: Fn(AppHandle) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(delay_secs)).await;
        let mut ticker = tokio::time::interval(Duration::from_secs(1));
        let mut waited = every_secs;
        let mut skipped = false;
        loop {
            ticker.tick().await;
            // A disabled integration or a paused app makes no network calls at all.
            let idle = PAUSED.load(Ordering::Relaxed)
                || !enabled(&app, id)
                || (!notifies && island_asleep(&app));
            if idle {
                skipped = true;
                continue;
            }
            if skipped {
                skipped = false;
                waited = every_secs;
            }
            waited += 1;
            if waited < every_secs {
                continue;
            }
            waited = 0;
            poll(app.clone()).await;
        }
    });
}

/// One-shot refresh from the Refresh buttons in the island.
pub async fn poll_once(app: AppHandle, id: &str) {
    match id {
        "integration_stripe" => poll_stripe(app).await,
        "integration_github" => poll_github(app).await,
        "integration_vercel" => poll_vercel(app).await,
        "integration_n8n" => poll_n8n(app).await,
        "integration_resend" => poll_resend(app).await,
        "integration_notion" => poll_notion(app).await,
        "integration_calcom" => poll_calcom(app).await,
        "integration_pc" => poll_pc(app).await,
        "integration_claude" | "integration_hermes" => crate::agents::poll(app).await,
        _ => {}
    }
}

/// Remembers the newest id per integration so an event fires once, not on every poll.
struct Seen(Mutex<std::collections::HashMap<&'static str, String>>);

static SEEN: std::sync::LazyLock<Seen> =
    std::sync::LazyLock::new(|| Seen(Mutex::new(std::collections::HashMap::new())));

/// The first time this id is seen, false on the first load which only fills the card
fn is_new(key: &'static str, id: &str) -> bool {
    let mut map = SEEN.0.lock().unwrap();
    match map.insert(key, id.to_string()) {
        Some(previous) => previous != id,
        None => false, // first poll: populate silently, like the Swift pollers
    }
}

fn status_error(code: u16, unauthorised_hint: &str) -> String {
    match code {
        401 => "Invalid API key (401)".into(),
        403 => unauthorised_hint.into(),
        _ => format!("API error {code}"),
    }
}

// ── Stripe ────────────────────────────────────────────────────────────────────

/// Stripe's balance carries one bucket per currency. Adding them together would
/// report cents of euros plus cents of dollars as one sum, so the card keeps the
/// first currency and adds only the buckets that share it.
fn parse_stripe_balance(json: &Value) -> (i64, String) {
    let mut buckets: Vec<&Value> = Vec::new();
    for k in ["available", "pending"] {
        if let Some(arr) = json.get(k).and_then(Value::as_array) {
            buckets.extend(arr.iter());
        }
    }
    let currency = buckets
        .first()
        .and_then(|b| b.get("currency"))
        .and_then(Value::as_str)
        .unwrap_or("eur")
        .to_string();
    let amount: i64 = buckets
        .iter()
        .filter(|b| b.get("currency").and_then(Value::as_str) == Some(currency.as_str()))
        .filter_map(|b| b.get("amount").and_then(Value::as_i64))
        .sum();
    (amount, currency)
}

async fn poll_stripe(app: AppHandle) {
    let Some(key) = secrets::get("stripe-api-key") else { return };
    let auth = format!("Basic {}", crate::util::base64_for(format!("{key}:").as_bytes()));
    let http = client();

    let balance = http
        .get("https://api.stripe.com/v1/balance")
        .header("Authorization", &auth)
        .send()
        .await;

    let (amount, currency) = match balance {
        Ok(r) if r.status().is_success() => {
            let json: Value = r.json().await.unwrap_or(json!({}));
            parse_stripe_balance(&json)
        }
        Ok(r) => {
            let code = r.status().as_u16();
            emit(&app, IntegrationUpdate {
                id: "integration_stripe",
                data: json!({}),
                error: Some(status_error(code, "Use a secret key (sk_live_… not pk_live_…)")),
                event: None,
            });
            return;
        }
        Err(e) => {
            emit(&app, IntegrationUpdate {
                id: "integration_stripe",
                data: json!({}),
                error: Some(format!("No connection: {e}")),
                event: None,
            });
            return;
        }
    };

    let charges = http
        .get("https://api.stripe.com/v1/charges?limit=3")
        .header("Authorization", &auth)
        .send()
        .await;
    let Ok(response) = charges else { return };
    if !response.status().is_success() {
        return;
    }
    let json: Value = response.json().await.unwrap_or(json!({}));
    let payments: Vec<Value> = json
        .get("data")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|c| {
                    let description = c
                        .get("description")
                        .and_then(Value::as_str)
                        .or_else(|| {
                            c.get("billing_details")
                                .and_then(|b| b.get("name"))
                                .and_then(Value::as_str)
                        })
                        .map(str::to_string);
                    Some(json!({
                        "id": c.get("id")?.as_str()?,
                        "amount": c.get("amount")?.as_i64()?,
                        "currency": c.get("currency")?.as_str()?,
                        "description": description,
                        "createdAt": c.get("created").and_then(Value::as_i64).unwrap_or(0) * 1000,
                        "status": c.get("status").and_then(Value::as_str).unwrap_or("succeeded"),
                    }))
                })
                .collect()
        })
        .unwrap_or_default();

    let newest = payments
        .first()
        .and_then(|p| p.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let event = if !newest.is_empty() && is_new("stripe", &newest) {
        let label = payments[0]
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| {
                let cents = payments[0].get("amount").and_then(Value::as_i64).unwrap_or(0);
                format!("{:.2}", cents as f64 / 100.0)
            });
        Some(IntegrationEvent { success: true, label, detail: None })
    } else {
        None
    };

    emit(&app, IntegrationUpdate {
        id: "integration_stripe",
        data: json!({ "balance": amount, "currency": currency, "payments": payments }),
        error: None,
        event,
    });
}

// ── GitHub ────────────────────────────────────────────────────────────────────

async fn poll_github(app: AppHandle) {
    let Some(token) = secrets::get("github-token") else { return };
    let http = client();

    let user = http
        .get("https://api.github.com/user")
        .header("Authorization", format!("Bearer {token}"))
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "Oczi")
        .send()
        .await;
    let Ok(response) = user else { return };
    if !response.status().is_success() {
        emit(&app, IntegrationUpdate {
            id: "integration_github",
            data: json!({}),
            error: Some(status_error(response.status().as_u16(), "Token lacks the needed scope")),
            event: None,
        });
        return;
    }
    let json: Value = response.json().await.unwrap_or(json!({}));
    let public = json.get("public_repos").and_then(Value::as_i64).unwrap_or(0);
    let private = json
        .get("owned_private_repos")
        .or_else(|| json.get("total_private_repos"))
        .and_then(Value::as_i64)
        .unwrap_or(0);

    let total_repos = public + private;
    let mut stars: i64 = 0;
    // One page only counts the first hundred repositories; walk the rest in
    // hundred-row pages until a short page or the API says no more.
    for page in 1..=repo_pages(total_repos) {
        let url = format!(
            "https://api.github.com/user/repos?per_page=100&affiliation=owner&sort=pushed&page={page}"
        );
        let response = http
            .get(&url)
            .header("Authorization", format!("Bearer {token}"))
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "Oczi")
            .send()
            .await;
        match response {
            Ok(r) if r.status().is_success() => {
                let Ok(list) = r.json::<Vec<Value>>().await else { break };
                stars += sum_repo_stars(&list);
                if list.len() < 100 {
                    break;
                }
            }
            _ => break,
        }
    }

    emit(&app, IntegrationUpdate {
        id: "integration_github",
        data: json!({ "totalRepos": total_repos, "totalStars": stars }),
        error: None,
        event: None,
    });
}

/// How many hundred-row pages of owned repositories to walk, capped like the
/// other clients so a huge account never turns one poll into fifty calls forever.
fn repo_pages(total_repos: i64) -> i64 {
    if total_repos <= 0 {
        1
    } else {
        ((total_repos + 99) / 100).clamp(1, 50)
    }
}

fn sum_repo_stars(repos: &[Value]) -> i64 {
    repos
        .iter()
        .filter_map(|r| r.get("stargazers_count").and_then(Value::as_i64))
        .sum()
}

// ── Vercel ────────────────────────────────────────────────────────────────────

async fn poll_vercel(app: AppHandle) {
    let Some(token) = secrets::get("vercel-token") else { return };
    let response = client()
        .get("https://api.vercel.com/v6/deployments?limit=5")
        .header("Authorization", format!("Bearer {token}"))
        .header("Accept", "application/json")
        .send()
        .await;
    let Ok(response) = response else { return };
    if !response.status().is_success() {
        emit(&app, IntegrationUpdate {
            id: "integration_vercel",
            data: json!({}),
            error: Some(status_error(response.status().as_u16(), "Token lacks access")),
            event: None,
        });
        return;
    }
    let json: Value = response.json().await.unwrap_or(json!({}));
    let terminal = ["READY", "ERROR", "CANCELED"];
    let deployments: Vec<Value> = json
        .get("deployments")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|d| {
                    let state = d.get("state")?.as_str()?;
                    if !terminal.contains(&state) {
                        return None;
                    }
                    let meta = d.get("meta");
                    let pick = |keys: [&str; 3]| {
                        meta.and_then(|m| keys.iter().find_map(|k| m.get(*k).and_then(Value::as_str)))
                            .map(str::to_string)
                    };
                    Some(json!({
                        "id": d.get("uid")?.as_str()?,
                        "projectName": d.get("name")?.as_str()?,
                        "url": d.get("url").and_then(Value::as_str).unwrap_or(""),
                        "state": state,
                        "createdAt": d.get("createdAt").and_then(Value::as_f64).unwrap_or(0.0),
                        "commitMessage": pick(["githubCommitMessage", "gitlabCommitMessage", "bitbucketCommitMessage"]),
                        "branch": pick(["githubCommitRef", "gitlabCommitRef", "bitbucketBranch"]),
                    }))
                })
                .collect()
        })
        .unwrap_or_default();

    let event = deployments.first().and_then(|latest| {
        let id = latest.get("id")?.as_str()?;
        if !is_new("vercel", id) {
            return None;
        }
        let success = latest.get("state")?.as_str()? == "READY";
        Some(IntegrationEvent {
            success,
            label: latest.get("projectName")?.as_str()?.to_string(),
            detail: None,
        })
    });

    emit(&app, IntegrationUpdate {
        id: "integration_vercel",
        data: json!({ "deployments": deployments }),
        error: None,
        event,
    });
}

// ── Resend ────────────────────────────────────────────────────────────────────

async fn poll_resend(app: AppHandle) {
    let Some(key) = secrets::get("resend-api-key") else { return };
    let response = client()
        .get("https://api.resend.com/emails?limit=100")
        .header("Authorization", format!("Bearer {key}"))
        .header("Accept", "application/json")
        .send()
        .await;
    let Ok(response) = response else { return };
    if !response.status().is_success() {
        emit(&app, IntegrationUpdate {
            id: "integration_resend",
            data: json!({}),
            error: Some(status_error(response.status().as_u16(), "Key lacks access")),
            event: None,
        });
        return;
    }
    let json: Value = response.json().await.unwrap_or(json!({}));
    let total = json
        .get("total")
        .or_else(|| json.get("count"))
        .and_then(Value::as_i64);
    let emails: Vec<Value> = json
        .get("data")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .take(5)
                .filter_map(|e| {
                    let to = match e.get("to") {
                        Some(Value::Array(a)) => a.clone(),
                        Some(Value::String(s)) => vec![Value::String(s.clone())],
                        _ => vec![],
                    };
                    Some(json!({
                        "id": e.get("id")?.as_str()?,
                        "to": to,
                        "subject": e.get("subject").and_then(Value::as_str).unwrap_or(""),
                        "createdAt": e.get("created_at").and_then(Value::as_str).unwrap_or(""),
                        "lastEvent": e.get("last_event").and_then(Value::as_str).unwrap_or(""),
                    }))
                })
                .collect()
        })
        .unwrap_or_default();

    emit(&app, IntegrationUpdate {
        id: "integration_resend",
        data: json!({ "emails": emails, "total": total }),
        error: None,
        event: None,
    });
}

// ── Notion ────────────────────────────────────────────────────────────────────

async fn poll_notion(app: AppHandle) {
    let Some(token) = secrets::get("notion-api-key") else { return };
    let response = client()
        .post("https://api.notion.com/v1/search")
        .header("Authorization", format!("Bearer {token}"))
        .header("Notion-Version", "2022-06-28")
        .header("Content-Type", "application/json")
        .json(&json!({
            "sort": { "direction": "descending", "timestamp": "last_edited_time" },
            "page_size": 3
        }))
        .send()
        .await;
    let Ok(response) = response else { return };
    if !response.status().is_success() {
        emit(&app, IntegrationUpdate {
            id: "integration_notion",
            data: json!({}),
            error: Some(status_error(response.status().as_u16(), "Integration lacks access")),
            event: None,
        });
        return;
    }
    let json: Value = response.json().await.unwrap_or(json!({}));
    let pages: Vec<Value> = json
        .get("results")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(parse_notion_page).collect())
        .unwrap_or_default();

    emit(&app, IntegrationUpdate {
        id: "integration_notion",
        data: json!({ "pages": pages }),
        error: None,
        event: None,
    });
}

fn parse_notion_page(obj: &Value) -> Option<Value> {
    let id = obj.get("id")?.as_str()?;
    let is_database = obj.get("object").and_then(Value::as_str) == Some("database");

    let mut title = "Untitled".to_string();
    if is_database {
        if let Some(text) = obj
            .get("title")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|t| t.get("plain_text"))
            .and_then(Value::as_str)
        {
            if !text.is_empty() {
                title = text.to_string();
            }
        }
    } else if let Some(props) = obj.get("properties").and_then(Value::as_object) {
        for prop in props.values() {
            if prop.get("type").and_then(Value::as_str) != Some("title") {
                continue;
            }
            if let Some(text) = prop
                .get("title")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|t| t.get("plain_text"))
                .and_then(Value::as_str)
            {
                if !text.is_empty() {
                    title = text.to_string();
                    break;
                }
            }
        }
    }

    let emoji = obj
        .get("icon")
        .filter(|i| i.get("type").and_then(Value::as_str) == Some("emoji"))
        .and_then(|i| i.get("emoji"))
        .and_then(Value::as_str);

    Some(json!({
        "id": id,
        "title": title,
        "emoji": emoji,
        "lastEditedAt": obj.get("last_edited_time").and_then(Value::as_str)?,
        "url": obj.get("url").and_then(Value::as_str).unwrap_or("https://notion.so"),
    }))
}

// ── Cal.com ───────────────────────────────────────────────────────────────────

async fn poll_calcom(app: AppHandle) {
    let Some(key) = secrets::get("calcom-api-key") else { return };
    let response = client()
        .get("https://api.cal.com/v2/bookings?status=upcoming")
        .header("Authorization", format!("Bearer {key}"))
        .header("cal-api-version", "2024-08-13")
        .send()
        .await;
    let Ok(response) = response else { return };
    if !response.status().is_success() {
        emit(&app, IntegrationUpdate {
            id: "integration_calcom",
            data: json!({}),
            error: Some(status_error(response.status().as_u16(), "Key lacks access")),
            event: None,
        });
        return;
    }
    let json: Value = response.json().await.unwrap_or(json!({}));
    let bookings: Vec<Value> = json
        .get("data")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|b| {
                    let start = b
                        .get("start")
                        .or_else(|| b.get("startTime"))
                        .and_then(Value::as_str)?;
                    let attendee = b.get("attendees").and_then(Value::as_array).and_then(|a| a.first());
                    let notes = b
                        .get("responses")
                        .and_then(|r| r.get("notes"))
                        .and_then(|n| n.get("value"))
                        .and_then(Value::as_str)
                        .or_else(|| b.get("description").and_then(Value::as_str))
                        .filter(|s| !s.is_empty());
                    Some(json!({
                        "id": b.get("id").map(|v| v.to_string()).unwrap_or_default(),
                        "title": b.get("title").and_then(Value::as_str).unwrap_or("Meeting"),
                        "start": start,
                        "status": b.get("status").and_then(Value::as_str).unwrap_or("accepted"),
                        "attendeeName": attendee.and_then(|a| a.get("name")).and_then(Value::as_str),
                        "attendeeEmail": attendee.and_then(|a| a.get("email")).and_then(Value::as_str),
                        "attendeeNotes": notes,
                    }))
                })
                .collect()
        })
        .unwrap_or_default();

    emit(&app, IntegrationUpdate {
        id: "integration_calcom",
        data: json!({ "bookings": bookings }),
        error: None,
        event: None,
    });
}

// ── This PC ───────────────────────────────────────────────────────────────────

/// The computer Oczi is running on, see `pc::sample`. No key to check and no
/// request to make, so this one card is always there; `error` stays empty even
/// when a number is missing (a desktop has no battery, and says so by omission).
async fn poll_pc(app: AppHandle) {
    emit(&app, IntegrationUpdate {
        id: "integration_pc",
        data: crate::pc::sample(),
        error: None,
        event: None,
    });
}

// ── n8n ───────────────────────────────────────────────────────────────────────

/// The execution the card shows, kept so a later poll of the same run reuses
/// its name and detail instead of asking n8n again.
#[derive(Clone, Debug, PartialEq, Eq)]
struct N8nExecution {
    id: String,
    workflow: String,
    status: String,
    detail: Option<String>,
}

static N8N_LAST: std::sync::LazyLock<Mutex<Option<N8nExecution>>> =
    std::sync::LazyLock::new(|| Mutex::new(None));

/// The n8n URL or key changed: drop what the old credentials showed and poll
/// again right away, so the first execution seen after the switch is new.
pub fn n8n_credentials_changed(app: &AppHandle) {
    SEEN.0.lock().unwrap().remove("n8n");
    *N8N_LAST.lock().unwrap() = None;
    emit(app, IntegrationUpdate {
        id: "integration_n8n",
        data: json!({}),
        error: None,
        event: None,
    });
    if !PAUSED.load(Ordering::Relaxed) && enabled(app, "integration_n8n") {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            poll_n8n(app).await;
        });
    }
}

const N8N_TERMINAL: [&str; 5] = ["success", "error", "crashed", "canceled", "failed"];

/// The newest execution that has actually finished; a run still going is skipped
/// so the card keeps saying what the last finished run did until it ends.
fn terminal_execution(list: &[Value]) -> Option<&Value> {
    list.iter().find(|item| {
        item.get("status")
            .and_then(Value::as_str)
            .map(|s| N8N_TERMINAL.contains(&s))
            .unwrap_or(false)
    })
}

fn execution_id(item: &Value) -> Option<String> {
    match item.get("id") {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

fn workflow_name(json: &Value) -> Option<String> {
    json.get("workflowData")
        .and_then(|w| w.get("name"))
        .and_then(Value::as_str)
        .or_else(|| json.get("workflowName").and_then(Value::as_str))
        .or_else(|| json.get("name").and_then(Value::as_str))
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

async fn poll_n8n(app: AppHandle) {
    if PAUSED.load(Ordering::Relaxed) || !enabled(&app, "integration_n8n") {
        return;
    }
    let (Some(key), Some(raw_base)) = (secrets::get("n8n-api-key"), secrets::get("n8n-url")) else {
        return;
    };
    let base = raw_base.trim_end_matches('/').to_string();
    let http = client();

    // Same two shapes as the Swift poller: the public API first, then /rest.
    let list_urls = [
        format!("{base}/api/v1/executions?limit=10&includeData=false"),
        format!("{base}/rest/executions?limit=10&includeData=false"),
    ];

    let mut items: Option<Vec<Value>> = None;
    let mut last_status: Option<u16> = None;
    let mut last_err: Option<String> = None;
    for url in &list_urls {
        let response = match http
            .get(url)
            .header("X-N8N-API-KEY", &key)
            .header("Accept", "application/json")
            .send()
            .await
        {
            Ok(response) => response,
            Err(e) => {
                last_err = Some(e.to_string());
                continue;
            }
        };
        if !response.status().is_success() {
            // Only the status: a self-hosted base URL can carry credentials.
            log::line(format!("n8n list HTTP {}", response.status()));
            last_status = Some(response.status().as_u16());
            continue;
        }
        let Ok(json) = response.json::<Value>().await else { continue };
        items = match &json {
            Value::Object(o) => o.get("data").and_then(Value::as_array).cloned(),
            Value::Array(a) => Some(a.clone()),
            _ => None,
        };
        if items.is_some() {
            break;
        }
    }

    let Some(list) = items else {
        let error = match (last_status, last_err) {
            (Some(code), _) => status_error(code, "Key lacks access"),
            (None, Some(err)) => format!("No connection: {err}"),
            (None, None) => "API error: no list".into(),
        };
        emit(&app, IntegrationUpdate {
            id: "integration_n8n",
            data: json!({}),
            error: Some(error),
            event: None,
        });
        return;
    };

    let Some(first) = terminal_execution(&list) else {
        // Nothing finished yet: seed the seen id so the first run ending later
        // is reported as new instead of being taken for the first load, and
        // keep the last finished run on the card while the new one is going.
        let _ = is_new("n8n", "");
        let data = match N8N_LAST.lock().unwrap().clone() {
            Some(prev) => json!({
                "id": prev.id, "workflow": prev.workflow, "status": prev.status, "detail": prev.detail
            }),
            None => json!({}),
        };
        emit(&app, IntegrationUpdate {
            id: "integration_n8n",
            data,
            error: None,
            event: None,
        });
        return;
    };
    let Some(id) = execution_id(first) else { return };

    let status = first.get("status").and_then(Value::as_str).unwrap_or("").to_string();
    let fresh = is_new("n8n", &id);
    let success = status == "success";

    let cached = {
        let guard = N8N_LAST.lock().unwrap();
        guard
            .as_ref()
            .filter(|prev| prev.id == id && prev.status == status)
            .cloned()
    };
    let (name, detail) = if let Some(prev) = cached.filter(|_| !fresh) {
        (prev.workflow, prev.detail)
    } else {
        let detail_urls = [
            format!("{base}/api/v1/executions/{id}?includeData=true"),
            format!("{base}/api/v1/executions/{id}"),
            format!("{base}/rest/executions/{id}?includeData=true"),
            format!("{base}/rest/executions/{id}"),
        ];
        let mut name = workflow_name(first).unwrap_or_else(|| "Workflow".to_string());
        let mut detail = None;
        let mut fetched = false;
        for url in &detail_urls {
            let Ok(response) = http
                .get(url)
                .header("X-N8N-API-KEY", &key)
                .header("Accept", "application/json")
                .send()
                .await
            else {
                continue;
            };
            if !response.status().is_success() {
                continue;
            }
            let Ok(json) = response.json::<Value>().await else { continue };
            name = workflow_name(&json).unwrap_or_else(|| name.clone());
            detail = n8n_detail(&json, success);
            fetched = true;
            break;
        }
        // A failed detail fetch is not worth remembering: the next poll retries it
        if fetched {
            *N8N_LAST.lock().unwrap() = Some(N8nExecution {
                id: id.clone(),
                workflow: name.clone(),
                status: status.clone(),
                detail: detail.clone(),
            });
        }
        (name, detail)
    };

    if fresh {
        log::line(format!("n8n execution {id} {status} · {name}"));
    }
    let event = if fresh {
        Some(IntegrationEvent {
            success,
            label: name.clone(),
            detail: detail.clone(),
        })
    } else {
        None
    };
    emit(&app, IntegrationUpdate {
        id: "integration_n8n",
        data: json!({ "id": id, "workflow": name, "status": status, "detail": detail }),
        error: None,
        event,
    });
}

fn n8n_detail(json: &Value, success: bool) -> Option<String> {
    let result = json.get("data")?.get("resultData")?;
    if !success {
        if let Some(error) = result.get("error") {
            let message = error.get("message").and_then(Value::as_str).unwrap_or("");
            if let Some(node) = error.get("node").and_then(|n| n.get("name")).and_then(Value::as_str) {
                if !node.is_empty() {
                    return Some(format!("{node}\n{message}"));
                }
            }
            return Some(message.to_string());
        }
        let runs = result.get("runData")?.as_object()?;
        for (node, value) in runs {
            if let Some(message) = value
                .as_array()
                .and_then(|a| a.first())
                .and_then(|r| r.get("error"))
                .and_then(|e| e.get("message"))
                .and_then(Value::as_str)
            {
                return Some(format!("{node}\n{message}"));
            }
        }
        return None;
    }

    let last_node = result.get("lastNodeExecuted")?.as_str()?;
    let items = result
        .get("runData")?
        .get(last_node)?
        .as_array()?
        .first()?
        .get("data")?
        .get("main")?
        .as_array()?
        .first()?
        .as_array()?;
    let count = items.len();
    let header = format!("→ {last_node} · {count} item{}", if count == 1 { "" } else { "s" });

    let fields = items
        .first()
        .and_then(|i| i.get("json"))
        .and_then(Value::as_object)
        .map(|obj| {
            obj.iter()
                .take(4)
                .map(|(k, v)| format!("{k}: {}", fmt_value(v)))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .filter(|s| !s.is_empty());

    Some(match fields {
        Some(f) => format!("{header}\n{f}"),
        None => header,
    })
}

fn fmt_value(v: &Value) -> String {
    match v {
        Value::String(s) => s.chars().take(50).collect(),
        Value::Array(a) => format!("[{}]", a.len()),
        Value::Object(_) => "{…}".into(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stripe_balance_sums_one_currency_only() {
        let payload = json!({
            "available": [
                { "amount": 10000, "currency": "eur" },
                { "amount": 5000, "currency": "usd" }
            ],
            "pending": [
                { "amount": 2000, "currency": "eur" },
                { "amount": 3000, "currency": "usd" }
            ]
        });
        assert_eq!(parse_stripe_balance(&payload), (12000, "eur".to_string()));
    }

    #[test]
    fn stripe_balance_defaults_to_eur_when_empty() {
        assert_eq!(parse_stripe_balance(&json!({})), (0, "eur".to_string()));
    }

    #[test]
    fn repo_pages_covers_every_hundred_repositories() {
        assert_eq!(repo_pages(0), 1);
        assert_eq!(repo_pages(100), 1);
        assert_eq!(repo_pages(101), 2);
        assert_eq!(repo_pages(500), 5);
        assert_eq!(repo_pages(9999), 50);
    }

    #[test]
    fn repo_stars_add_up_and_skip_missing_ones() {
        let repos = vec![
            json!({ "stargazers_count": 42 }),
            json!({ "stargazers_count": 10 }),
            json!({ "name": "no-count" }),
        ];
        assert_eq!(sum_repo_stars(&repos), 52);
    }

    #[test]
    fn n8n_skips_a_run_still_going() {
        let list = vec![
            json!({ "id": "1", "status": "running" }),
            json!({ "id": "2", "status": "waiting" }),
            json!({ "id": "3", "status": "error" }),
            json!({ "id": "4", "status": "success" }),
        ];
        let found = terminal_execution(&list).expect("a finished run");
        assert_eq!(execution_id(found).as_deref(), Some("3"));
    }

    #[test]
    fn n8n_reads_workflow_names_from_both_apis() {
        assert_eq!(workflow_name(&json!({ "workflowData": { "name": "Deploy" } })).as_deref(), Some("Deploy"));
        assert_eq!(workflow_name(&json!({ "workflowName": "Sync" })).as_deref(), Some("Sync"));
        assert_eq!(workflow_name(&json!({ "name": "Backup" })).as_deref(), Some("Backup"));
        assert_eq!(workflow_name(&json!({ "name": "" })), None);
    }

    #[test]
    fn n8n_seen_seed_lets_the_first_finished_run_fire() {
        let key = "test_n8n_seed";
        SEEN.0.lock().unwrap().remove(key);
        assert!(!is_new(key, ""));
        assert!(is_new(key, "101"));
        assert!(!is_new(key, "101"));
        assert!(is_new(key, "102"));
        SEEN.0.lock().unwrap().remove(key);
    }
}
