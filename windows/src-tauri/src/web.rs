// Live web access: keyless free engines first, the user's key when set

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::secrets;

const TIMEOUT: Duration = Duration::from_secs(15);
/// One engine may not hold the turn: a search that takes ten seconds is a search
/// the user already stopped waiting for
const ENGINE_TIMEOUT: Duration = Duration::from_secs(7);
/// The whole keyless chain, engines on cooldown included; past this the model
/// answers with what it has instead of keeping the island spinning
const FREE_BUDGET: Duration = Duration::from_secs(16);
/// Results per search: enough to cross-check, short enough to stay one paragraph
const SEARCH_RESULTS: usize = 6;
/// Body text shipped with each result; enough for a wiki table, six still fit
const PAGE_IN_SNIPPET: usize = 1200;
/// Answer farms that rank high and invent answers; the wiki and dev blog do not
const JUNK_HOSTS: [&str; 6] = [
    "facebook.com",
    "vortexgaming.io",
    "quora.com",
    "answers.com",
    "pinterest.",
    "linkedin.com",
];
/// The wiki and the developer's own blog lead; the rest are summaries with mistakes.
/// The fextralife mirror is on the list because the main wiki refuses this client.
const CANON_HOSTS: [&str; 3] = ["pzwiki.net", "projectzomboid.com", "fextralife.com"];

fn tidy(hits: Vec<Hit>) -> Vec<Hit> {
    let mut hits: Vec<Hit> = hits
        .into_iter()
        .filter(|hit| !JUNK_HOSTS.iter().any(|junk| hit.url.contains(junk)))
        .collect();
    // A host that just refused this client is not a source for this turn: the model
    // would spend the round on a page that answers nothing.
    let reachable: Vec<Hit> = hits
        .iter()
        .filter(|hit| !host_is_refused(&hit.url))
        .cloned()
        .collect();
    // Everything came from a refusing host: the links are still better than none
    if !reachable.is_empty() {
        hits = reachable;
    }
    hits.sort_by_key(|hit| !CANON_HOSTS.iter().any(|canon| hit.url.contains(canon)));
    hits
}

fn host_is_refused(url: &str) -> bool {
    host_of(url).map(|host| host_refused(&host)).unwrap_or(false)
}
/// Text kept per page: the footer is noise and the body has to fit one request
const PAGE_CHARS: usize = 12_000;
/// Hard cap on bytes read off the wire for one page
const PAGE_BYTES: usize = 512 * 1024;
const MAX_PAGE_BYTES: u64 = 4 * 1024 * 1024;
pub(crate) const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                          (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";

/// Backends the settings window offers, in display order.
pub const PROVIDERS: [&str; 3] = ["duckduckgo", "brave", "tavily"];

pub fn provider_key(provider: &str) -> Option<&'static str> {
    match provider {
        "brave" => Some("brave-api-key"),
        "tavily" => Some("tavily-api-key"),
        _ => None,
    }
}

#[derive(Clone)]
pub struct Hit {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

/// One search. `provider` names a backend the settings window can select; an
/// unknown name, a missing key or a failed call falls back to the keyless chain
/// rather than failing the turn — but the reason rides along in the error, so the
/// answer says something true about why nothing was read. A key is optional: the
/// keyless engines are what an ordinary install searches with.
pub async fn search(provider: &str, query: &str) -> Result<Vec<Hit>, String> {
    let query = query.trim();
    if query.is_empty() {
        return Err("Puste zapytanie.".to_string());
    }
    let client = client()?;

    // What went wrong with the keyed engine when one was picked; `None` means the
    // keyless chain was the whole plan
    let mut keyed_note: Option<String> = None;
    if let Some(key_name) = provider_key(provider) {
        match secrets::get(key_name) {
            Some(key) => {
                let attempt = match provider {
                    "brave" => brave(&client, &key, query).await,
                    _ => tavily(&client, &key, query).await,
                };
                match attempt {
                    Ok(hits) if !hits.is_empty() => {
                        crate::log::line(format!("web  search {provider} „{query}” → {} hits", hits.len()));
                        return Ok(hits);
                    }
                    Ok(_) => keyed_note = Some(format!("{provider}: no results")),
                    Err(err) => {
                        // A stale key or a hiccup at the API should not cost the user
                        // their answer: log it and use the keyless engines instead.
                        crate::log::line(format!(
                            "web  {provider} failed ({err}) — falling back to the free engines"
                        ));
                        keyed_note = Some(format!("{provider}: {err}"));
                    }
                }
            }
            None => {
                crate::log::line(format!(
                    "web  no {provider} key stored — using the free engines"
                ));
                keyed_note = Some(format!("{provider}: no key set"));
            }
        }
    }

    match free_search(&client, query).await {
        Ok(hits) => {
            crate::log::line(format!("web  search {provider} „{query}” → {} hits", hits.len()));
            Ok(hits)
        }
        Err(free_notes) => {
            let details = match &keyed_note {
                Some(note) => format!("{note}; {free_notes}"),
                None => free_notes,
            };
            // i18n-ok: model-facing tool error; the model says it in the user's own language.
            Err(format!("Wyszukiwanie w sieci nie odpowiedziało ({details}). Powiedz krótko, że nie udało się sprawdzić, a prostą definicję podaj z wiedzy z zaznaczeniem, że nie jest sprawdzona. Nie odsyłaj użytkownika do Ustawień ani do wklejania klucza — darmowe wyszukiwanie klucza nie potrzebuje."))
        }
    }
}

/// One page, as plain text. Only http(s) is accepted, and only on the public
/// internet, a fetched page is untrusted input, and it must not be able to
/// point the app back at the machine it runs on.
pub async fn fetch(url: &str) -> Result<String, String> {
    let body = fetch_html(url, PAGE_BYTES).await.map_err(|err| {
        // A refused page is exactly what the user hears about second-hand ("the wiki blocked me"),
        // so the reason belongs in the log where it can be checked.
        crate::log::line(format!("web  fetch {url} failed: {err}"));
        err
    })?;
    let text = page_text(&body);
    if text.trim().is_empty() {
        return Err("The page has no readable text (it may need JavaScript).".to_string());
    }
    crate::log::line(format!("web  fetch {url} → {} chars", text.len()));
    Ok(text)
}

/// Raw page markup, the caller sets the size cap.
pub(crate) async fn fetch_html(url: &str, cap: usize) -> Result<String, String> {
    let url = url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("The address must start with http:// or https://".to_string());
    }
    let host = host_of(url).ok_or_else(|| "Cannot read the host from that address.".to_string())?;
    if is_private_host(&host) {
        return Err(format!("{host} to adres lokalny — nie czytam go."));
    }
    if host_refused(&host) {
        return Err(format!(
            "{host} refused this client a moment ago (403). Read a different source for this."
        ));
    }

    let response = client()?
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Could not open the page: {e}"))?;
    let status = response.status();
    if !status.is_success() {
        // A refusal belongs to the host, not to this one address: the whole wiki answers the same
        // way, and asking again is a round the answer does not get — the model is told to use
        // another source, and results from this host stop coming back for a while.
        if status == reqwest::StatusCode::FORBIDDEN
            || status == reqwest::StatusCode::UNAUTHORIZED
            || status == reqwest::StatusCode::TOO_MANY_REQUESTS
        {
            refuse_host(&host);
        }
        return Err(format!(
            "The page answered {status}. Use another source for this question."
        ));
    }
    let kind = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !kind.is_empty() && !kind.contains("text/html") && !kind.contains("text/plain") {
        return Err(format!("That is not a text page ({kind})."));
    }
    // Refuse an oversized page before download; the cap below only trims after
    if let Some(size) = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
    {
        if size > MAX_PAGE_BYTES {
            return Err(format!("The page is too large ({size} B)."));
        }
    }

    let bytes = response
        .bytes()
        .await
        .map_err(|e| format!("Could not read the page: {e}"))?;
    Ok(String::from_utf8_lossy(&bytes[..bytes.len().min(cap)]).into_owned())
}

/// Tool result the model reads: numbered, plain, URL spelled out so it can cite it
pub fn format_hits(hits: &[Hit]) -> String {
    let mut out = String::new();
    for (i, hit) in hits.iter().enumerate() {
        out.push_str(&format!("{}. {}\n   {}\n", i + 1, hit.title, hit.url));
        if !hit.snippet.is_empty() {
            out.push_str(&format!("   {}\n", hit.snippet));
        }
    }
    // truncate panics on a char boundary and these snippets are often Polish
    truncate_chars(&mut out, 6_000);
    // Headline-only backends leave the model guessing; say the pages are unread
    let body_chars: usize = hits.iter().map(|hit| hit.snippet.chars().count()).sum();
    if !hits.is_empty() && body_chars / hits.len() < 300 {
        out.push_str("These are headlines only. Read at least one page with fetch_url before you answer, and say what you could not read.\n");
    }
    out
}

fn truncate_chars(text: &mut String, max: usize) {
    if text.len() <= max {
        return;
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
}

// ── Backends ──────────────────────────────────────────────────────────────────

/// What one keyless engine said; the chain treats a block differently from a failure
enum Attempt {
    Hits(Vec<Hit>),
    /// Answered and parsed, nothing found; no cooldown
    Empty,
    /// Rate limit, captcha or empty 202
    Blocked(String),
    /// Timeout, 5xx, unparseable body
    Failed(String),
}

/// Keyless engines in try order; no single one survives a whole session. DDG's
/// lite endpoint sits right after the full one because they throttle apart: when
/// the html page answers 202, lite still has results. Brave's page follows (it
/// answers once the request looks like a browser's), then Bing, then the two
/// APIs that are meant for programs and do not throttle: Wikipedia and Steam —
/// Steam is what still answers about a game once every scraped page refuses us.
const FREE_BACKENDS: [&str; 6] = ["duckduckgo", "duckduckgo-lite", "brave", "bing", "wiki", "steam"];

/// How long a refusing engine is skipped: long enough to matter, short enough to forget
const BLOCK_COOLDOWN: Duration = Duration::from_secs(300);
const FAIL_COOLDOWN: Duration = Duration::from_secs(60);

/// Per-process: a block belongs to this machine and engine together
fn cool_downs() -> &'static Mutex<HashMap<&'static str, Instant>> {
    static CELL: OnceLock<Mutex<HashMap<&'static str, Instant>>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cooling(engine: &str) -> bool {
    let mut cell = cool_downs().lock().unwrap_or_else(|e| e.into_inner());
    match cell.get(engine).copied() {
        Some(until) if until > Instant::now() => true,
        Some(_) => {
            // Expired: forget it, so the map does not grow across a long run.
            cell.remove(engine);
            false
        }
        None => false,
    }
}

fn cool_down(engine: &'static str, for_: Duration) {
    cool_downs()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(engine, Instant::now() + for_);
}

/// DDG's html and lite pages are one engine behind two addresses: they throttle
/// together, so one 202 means "do not ask either of them now".
const DDG: [&str; 2] = ["duckduckgo", "duckduckgo-lite"];

fn cool_family(engine: &'static str, for_: Duration) {
    cool_down(engine, for_);
    if DDG.contains(&engine) {
        for sibling in DDG {
            cool_down(sibling, for_);
        }
    }
}

/// A WAF answers 403 every time; asking again costs a round and teaches nothing
const HOST_REFUSAL: Duration = Duration::from_secs(30 * 60);

fn refused_hosts() -> &'static Mutex<HashMap<String, Instant>> {
    static CELL: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(HashMap::new()))
}

fn host_refused(host: &str) -> bool {
    let mut cell = refused_hosts().lock().unwrap_or_else(|e| e.into_inner());
    match cell.get(host).copied() {
        Some(until) if until > Instant::now() => true,
        Some(_) => {
            cell.remove(host);
            false
        }
        None => false,
    }
}

fn refuse_host(host: &str) {
    refused_hosts()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(host.to_string(), Instant::now() + HOST_REFUSAL);
}

/// The chain in two parts: engines that are not cooling us down yet, and the
/// ones that are. Split in one place, so a stale cooldown can never leave the
/// chain with nothing to ask — which is the "no engine answers" the user sees.
fn engine_split() -> (Vec<&'static str>, Vec<&'static str>) {
    FREE_BACKENDS.iter().copied().partition(|engine| !cooling(engine))
}

/// One engine, one bounded attempt. `None` means it did not answer with hits;
/// why is in `notes`, and the whole exchange is in the log.
async fn try_engine(
    client: &reqwest::Client,
    engine: &'static str,
    query: &str,
    started: Instant,
    notes: &mut Vec<String>,
) -> Option<Vec<Hit>> {
    if started.elapsed() >= FREE_BUDGET {
        notes.push(format!("{engine}: out of time"));
        return None;
    }
    let attempt = match tokio::time::timeout(ENGINE_TIMEOUT, ask(engine, client, query)).await {
        Ok(attempt) => attempt,
        Err(_) => Attempt::Failed(format!("no answer in {} s", ENGINE_TIMEOUT.as_secs())),
    };
    match attempt {
        Attempt::Hits(hits) if !hits.is_empty() => {
            crate::log::line(format!("web  {engine} „{query}” → {} hits", hits.len()));
            Some(hits)
        }
        Attempt::Hits(_) | Attempt::Empty => {
            notes.push(format!("{engine}: no results"));
            None
        }
        Attempt::Blocked(why) => {
            crate::log::line(format!(
                "web  {engine} blocked ({why}) — skipped for {} s",
                BLOCK_COOLDOWN.as_secs()
            ));
            cool_family(engine, BLOCK_COOLDOWN);
            notes.push(format!("{engine}: blocked"));
            None
        }
        Attempt::Failed(why) => {
            crate::log::line(format!("web  {engine} failed ({why})"));
            cool_down(engine, FAIL_COOLDOWN);
            notes.push(format!("{engine}: failed"));
            None
        }
    }
}

/// Which function a backend name means; one place, so the chain and the log
/// can never disagree about what ran.
async fn ask(engine: &str, client: &reqwest::Client, query: &str) -> Attempt {
    match engine {
        "bing" => bing(client, query).await,
        "brave" => brave_page(client, query).await,
        "duckduckgo-lite" => duckduckgo_lite(client, query).await,
        "wiki" => wiki(client, query).await,
        "steam" => steam(client, query).await,
        _ => duckduckgo(client, query).await,
    }
}

/// Wikimedia's API policy wants a client that names itself and a way to reach it
const WIKI_AGENT: &str = "Oczi/0.5 (Windows desktop assistant; https://github.com/Adamowyy/oczi)";

/// Wikipedia's own search API: no key, no account and no throttle worth noticing.
/// It is the last engine in the chain because it only knows what an encyclopedia
/// has a page on — but when the scraped engines are all cooling it is the one that
/// still answers, and for a definition or an entity that is the answer.
async fn wiki(client: &reqwest::Client, query: &str) -> Attempt {
    let terms = core_terms(query);
    let host = if looks_polish(query) { "pl.wikipedia.org" } else { "en.wikipedia.org" };
    let other = if host.starts_with("pl") { "en.wikipedia.org" } else { "pl.wikipedia.org" };
    // The Polish index has nothing on most English terms: the other wiki gets one
    // try before the chain gives up
    for target in [host, other] {
        match wiki_on(client, target, &terms).await {
            Attempt::Hits(hits) if !hits.is_empty() => return Attempt::Hits(hits),
            Attempt::Blocked(why) => return Attempt::Blocked(why),
            Attempt::Failed(why) if target == other => return Attempt::Failed(why),
            _ => continue,
        }
    }
    Attempt::Empty
}

/// One Wikipedia search, parsed into hits
async fn wiki_on(client: &reqwest::Client, host: &str, query: &str) -> Attempt {
    // Wikimedia turns a bare browser User-Agent away with 429; their API wants a
    // client that says who it is, and a plain one answers at once (measured).
    let response = match client
        .get(format!("https://{host}/w/api.php"))
        .header(reqwest::header::USER_AGENT, WIKI_AGENT)
        .query(&[
            ("action", "query"),
            ("list", "search"),
            ("srsearch", query),
            ("srlimit", "6"),
            ("srprop", "snippet"),
            ("format", "json"),
        ])
        .send()
        .await
    {
        Ok(response) => response,
        Err(e) => return Attempt::Failed(format!("did not answer: {e}")),
    };
    let status = response.status();
    if status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Attempt::Blocked(format!("answered {status}"));
    }
    if !status.is_success() {
        return Attempt::Failed(format!("answered {status}"));
    }
    let body: Value = match response.json().await {
        Ok(body) => body,
        Err(e) => return Attempt::Failed(format!("bad response: {e}")),
    };
    let hits = body
        .pointer("/query/search")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let title = item.get("title")?.as_str()?.to_string();
                    let raw = item.get("snippet").and_then(Value::as_str).unwrap_or("");
                    let snippet = one_line(&html_unescape(&strip_tags(raw)));
                    let url = format!("https://{host}/wiki/{}", title.replace(' ', "_"));
                    Some(Hit { title, url, snippet })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    settled(hits, "", query)
}

/// The words a question asks with, which no encyclopedia indexes: "co oznacza
/// drenching equipment" has to reach Wikipedia as "drenching equipment".
fn core_terms(query: &str) -> String {
    // i18n-ok: question words in both languages, matched and never shown.
    const ASKING: [&str; 28] = [
        "co", "oznacza", "znaczy", "to", "jest", "czym", "jak", "czy", "gdzie", "kto",
        "dlaczego", "ile", "what", "does", "do", "is", "are", "the", "a", "an", "mean",
        "means", "meaning", "of", "in", "on", "for", "about",
    ];
    const ASKING_EXTRA: [&str; 2] = ["definition", "define"]; // i18n-ok: same list, kept apart for its length
    let kept: Vec<&str> = query
        .split_whitespace()
        .filter(|word| {
            let plain = word
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase();
            !ASKING.contains(&plain.as_str()) && !ASKING_EXTRA.contains(&plain.as_str())
        })
        .collect();
    if kept.is_empty() {
        query.trim().to_string()
    } else {
        kept.join(" ")
    }
}

/// Steam's store and news API: keyless, built for programs, and the one source
/// that still answers about a game when the scraped engines throttle this address.
/// The store finds the game by name, the news feed carries its patch notes.
async fn steam(client: &reqwest::Client, query: &str) -> Attempt {
    let lower = query.to_lowercase();
    let terms = core_terms(query);
    for term in terms
        .split_whitespace()
        .filter(|word| word.chars().filter(|c| c.is_alphanumeric()).count() >= 4)
        .take(3)
    {
        let Some((id, name)) = steam_app(client, term, &lower).await else {
            continue;
        };
        return steam_answer(steam_hits(client, id, &name).await, query, &name);
    }
    Attempt::Empty
}

/// One app from the store search, taken only when its name really is in the
/// question: the store answers any word, so a common word would find some
/// unrelated game and feed its page to the user.
async fn steam_app(
    client: &reqwest::Client,
    term: &str,
    query_lower: &str,
) -> Option<(u64, String)> {
    let body = get_json(
        client,
        "https://store.steampowered.com/api/storesearch/",
        &[("term", term), ("cc", "us"), ("l", "en")],
    )
    .await?;
    for item in body.get("items")?.as_array()? {
        let Some(name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        let Some(id) = item.get("id").and_then(Value::as_u64) else {
            continue;
        };
        let name_lower = name.to_lowercase();
        // A long word of the app's name showing up in the question is the match
        if name_lower
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| word.chars().count() >= 4 && query_lower.contains(word))
        {
            return Some((id, name.to_string()));
        }
    }
    None
}

/// Steam's store page and news are the same for every question about a game, so
/// they count only when a hit mentions what was asked about beyond the game's own
/// name — otherwise the chain ends here rather than feeding the model seven
/// identical pages, and the answer is written without them.
fn steam_answer(attempt: Attempt, query: &str, name: &str) -> Attempt {
    let Attempt::Hits(hits) = attempt else {
        return attempt;
    };
    let name_lower = name.to_lowercase();
    let extras: Vec<String> = core_terms(query)
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|word| word.chars().filter(|c| c.is_alphanumeric()).count() >= 4)
        .filter(|word| !name_lower.contains(word.as_str()))
        .collect();
    if extras.is_empty() {
        return Attempt::Hits(hits);
    }
    let kept: Vec<Hit> = hits
        .into_iter()
        .filter(|hit| {
            let text = format!("{} {}", hit.title, hit.snippet).to_lowercase();
            extras.iter().any(|word| text.contains(word.as_str()))
        })
        .collect();
    if kept.is_empty() {
        Attempt::Empty
    } else {
        Attempt::Hits(kept)
    }
}

/// The store page and the latest news items as hits
async fn steam_hits(client: &reqwest::Client, id: u64, name: &str) -> Attempt {
    let id_text = id.to_string();
    let mut hits: Vec<Hit> = Vec::new();
    if let Some(body) = get_json(
        client,
        "https://store.steampowered.com/api/appdetails",
        &[("appids", &id_text), ("l", "en")],
    )
    .await
    {
        if let Some(about) = body
            .get(&id_text)
            .and_then(|v| v.get("data"))
            .and_then(|d| d.get("short_description"))
            .and_then(Value::as_str)
        {
            let about = one_line(about);
            if !about.is_empty() {
                hits.push(Hit {
                    title: format!("{name} — Steam"),
                    url: format!("https://store.steampowered.com/app/{id}/"),
                    snippet: about.chars().take(400).collect(),
                });
            }
        }
    }
    if let Some(body) = get_json(
        client,
        "https://api.steampowered.com/ISteamNews/GetNewsForApp/v2/",
        &[("appid", &id_text), ("count", "6"), ("maxlength", "400"), ("format", "json")],
    )
    .await
    {
        if let Some(items) = body.pointer("/appnews/newsitems").and_then(Value::as_array) {
            for item in items {
                let Some(title) = item.get("title").and_then(Value::as_str) else {
                    continue;
                };
                let url = item.get("url").and_then(Value::as_str).unwrap_or("").to_string();
                let raw = item.get("contents").and_then(Value::as_str).unwrap_or("");
                let snippet: String = one_line(&strip_steam_bits(raw)).chars().take(320).collect();
                hits.push(Hit {
                    title: format!("{name}: {title}"),
                    url,
                    snippet,
                });
            }
        }
    }
    if hits.is_empty() {
        Attempt::Empty
    } else {
        Attempt::Hits(tidy(hits))
    }
}

/// Steam's news bodies carry BBCode tags, image tokens and bare links; none of
/// them is text a person wants to read on a card
fn strip_steam_bits(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut tag = false;
    for ch in text.chars() {
        match ch {
            '[' => tag = true,
            ']' => tag = false,
            _ if !tag => plain.push(ch),
            _ => {}
        }
    }
    plain
        .split_whitespace()
        .filter(|token| {
            let lower = token.to_lowercase();
            let image = lower.starts_with("http")
                && [".png", ".jpg", ".jpeg", ".gif", ".webp"]
                    .iter()
                    .any(|ext| lower.ends_with(ext));
            !lower.contains("{steam_clan") && !image
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// One JSON API response, or `None` on anything but a 200 with JSON (the caller
/// treats that as "this source has nothing", never as a reason to cool it down)
async fn get_json(client: &reqwest::Client, url: &str, params: &[(&str, &str)]) -> Option<Value> {
    let response = client.get(url).query(params).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    response.json().await.ok()
}

/// A Polish question goes to the Polish Wikipedia, an English one to the English
/// one: the search index matches words, so the language has to be right.
fn looks_polish(query: &str) -> bool {
    let text = query.trim().to_lowercase();
    // i18n-ok: diacritics that only Polish (and its neighbours) use, matched and never shown.
    if text.chars().any(|ch| "ąćęłńóśźż".contains(ch)) {
        return true;
    }
    // i18n-ok: Polish question openers, matched and never shown.
    ["co ", "jak ", "czym ", "kto ", "gdzie ", "dlaczego ", "czy ", "ile "]
        .iter()
        .any(|word| text.starts_with(word))
}

/// The free path: every keyless engine in turn. Engines on a cooldown are held
/// back, but not dropped — when the fresh ones answer nothing, the chilled ones
/// get one more try, because a block belongs to a moment and not to the app.
async fn free_search(client: &reqwest::Client, query: &str) -> Result<Vec<Hit>, String> {
    let started = Instant::now();
    let mut notes: Vec<String> = Vec::new();
    let (fresh, chilled) = engine_split();

    for engine in &fresh {
        if let Some(hits) = try_engine(client, engine, query, started, &mut notes).await {
            return Ok(hits);
        }
    }
    if !chilled.is_empty() {
        crate::log::line(format!(
            "web  nothing fresh answered — giving {} on cooldown one more try",
            chilled.join(", ")
        ));
        for engine in &chilled {
            if let Some(hits) = try_engine(client, engine, query, started, &mut notes).await {
                return Ok(hits);
            }
        }
    }
    crate::log::line(format!("web  no engine answered „{query}”: {}", notes.join("; ")));
    // The reasons ride along: they turn "it does not work" into something checkable.
    Err(notes.join("; "))
}

/// Form POST against an engine's no-JS page; the status tells a block from an outage
async fn post_page(
    client: &reqwest::Client,
    url: &'static str,
    query: &str,
) -> Result<String, Attempt> {
    let home = format!("https://{}/", url.split('/').nth(2).unwrap_or("html.duckduckgo.com"));
    for attempt in 0..2 {
        let response = match client
            .post(url)
            .header("content-type", "application/x-www-form-urlencoded")
            .header(reqwest::header::REFERER, &home)
            .header(reqwest::header::ORIGIN, home.trim_end_matches('/'))
            .form(&[("q", query), ("kl", "wt-wt")])
            .send()
            .await
        {
            Ok(response) => response,
            Err(e) => return Err(Attempt::Failed(format!("did not answer: {e}"))),
        };
        let status = response.status();
        // DDG says "slow down" with an empty 202, never with a body
        if status == reqwest::StatusCode::ACCEPTED
            || status == reqwest::StatusCode::TOO_MANY_REQUESTS
        {
            if attempt == 0 {
                tokio::time::sleep(RETRY_PAUSE).await;
                continue;
            }
            return Err(Attempt::Blocked(format!("answered {status}")));
        }
        if status == reqwest::StatusCode::FORBIDDEN {
            return Err(Attempt::Blocked(format!("answered {status}")));
        }
        let html = match response.text().await {
            Ok(html) => html,
            Err(e) => return Err(Attempt::Failed(format!("read error: {e}"))),
        };
        if !status.is_success() {
            return Err(Attempt::Failed(format!("answered {status}")));
        }
        if html.trim().is_empty() {
            return Err(Attempt::Blocked("answered an empty page".to_string()));
        }
        return Ok(html);
    }
    Err(Attempt::Blocked("still throttled after a retry".to_string()))
}

/// DDG's no-JS endpoint: no key, no setup, and the one that throttles first
async fn duckduckgo(client: &reqwest::Client, query: &str) -> Attempt {
    match post_page(client, "https://html.duckduckgo.com/html/", query).await {
        Ok(html) => settled(parse_ddg(&html), &html, query),
        Err(attempt) => attempt,
    }
}

/// The same engine's lighter page, a separate throttle: when the html endpoint
/// answers 202 this one usually still serves results, with the same markup idea
/// and single-quoted classes.
async fn duckduckgo_lite(client: &reqwest::Client, query: &str) -> Attempt {
    match post_page(client, "https://lite.duckduckgo.com/lite/", query).await {
        Ok(html) => settled(parse_ddg_lite(&html), &html, query),
        Err(attempt) => attempt,
    }
}

/// Bing's result page: markup stable for a decade, so it is the dependable second
async fn bing(client: &reqwest::Client, query: &str) -> Attempt {
    let first = match search_page(client, "https://www.bing.com/search", query).await {
        Ok(html) => settled(parse_bing(&html), &html, query),
        Err(attempt) => return attempt,
    };
    if !matches!(first, Attempt::Empty) {
        return first;
    }
    // Bing builds a SERP for the first word alone when it does not trust the
    // client — "project zomboid build 42" comes back as Microsoft Project. Asking
    // again with the distinctive word in front is what makes it answer properly.
    let Some(rewritten) = lead_with_distinctive(query) else {
        return first;
    };
    crate::log::line(format!("web  bing „{query}” → nothing, asking again as „{rewritten}”"));
    match search_page(client, "https://www.bing.com/search", &rewritten).await {
        Ok(html) => settled(parse_bing(&html), &html, &rewritten),
        Err(attempt) => attempt,
    }
}

/// The most distinctive word moved to the front, or `None` when it already is
/// (or the query is one word). Length stands in for "carries the meaning": a
/// generic word like "project" or "how" is short, a name like "zomboid" is not.
fn lead_with_distinctive(query: &str) -> Option<String> {
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.len() < 2 {
        return None;
    }
    let longest = words
        .iter()
        .enumerate()
        .filter(|(_, word)| word.chars().filter(|ch| ch.is_alphanumeric()).count() >= 4)
        .max_by_key(|(_, word)| word.chars().count())
        .map(|(index, _)| index)?;
    if longest == 0 {
        return None;
    }
    let mut out = words[longest].to_string();
    for (index, word) in words.iter().enumerate() {
        if index != longest {
            out.push(' ');
            out.push_str(word);
        }
    }
    Some(out)
}

/// Brave's server-rendered page; the API wants a key, this page does not.
/// Measured: the same client got 429 without `source=web` and the browser's
/// fetch headers and 200 with them, so the page is asked for the way the site's
/// own search box asks for it.
async fn brave_page(client: &reqwest::Client, query: &str) -> Attempt {
    let url = format!(
        "https://search.brave.com/search?q={}&source=web",
        urlencode(query)
    );
    let html = match get_page(client, &url, Some("https://search.brave.com/")).await {
        Ok(html) => html,
        Err(attempt) => return attempt,
    };
    settled(parse_brave(&html), &html, query)
}

/// A 429 or a DDG 202 is a throttle that passes in a moment; one short pause and
/// a second ask is what separates "rate limited for a second" from a real block.
const RETRY_PAUSE: Duration = Duration::from_millis(1400);

/// One GET against a result page, with one retry on a throttle
async fn search_page(client: &reqwest::Client, url: &str, query: &str) -> Result<String, Attempt> {
    let target = format!("{url}?q={}", urlencode(query));
    get_page(client, &target, None).await
}

/// Fetches one page like a browser would, retrying a throttle once and calling
/// an empty 200 a block: Brave refuses by answering 200 with nothing in it, and
/// that read as "no results" instead of "this address is throttled".
async fn get_page(
    client: &reqwest::Client,
    url: &str,
    referer: Option<&str>,
) -> Result<String, Attempt> {
    for attempt in 0..2 {
        let mut request = client.get(url);
        if let Some(referer) = referer {
            request = request.header(reqwest::header::REFERER, referer);
        }
        let response = match request.send().await {
            Ok(response) => response,
            Err(e) => return Err(Attempt::Failed(format!("did not answer: {e}"))),
        };
        let status = response.status();
        let throttled = status == reqwest::StatusCode::TOO_MANY_REQUESTS
            || status == reqwest::StatusCode::ACCEPTED;
        if throttled && attempt == 0 {
            tokio::time::sleep(RETRY_PAUSE).await;
            continue;
        }
        // 403 and 429 mean this address, later; DDG says it with an empty 202
        if throttled || status == reqwest::StatusCode::FORBIDDEN {
            return Err(Attempt::Blocked(format!("answered {status}")));
        }
        let html = match response.text().await {
            Ok(html) => html,
            Err(e) => return Err(Attempt::Failed(format!("read error: {e}"))),
        };
        if !status.is_success() {
            return Err(Attempt::Failed(format!("answered {status}")));
        }
        if html.trim().is_empty() {
            return Err(Attempt::Blocked("answered an empty page".to_string()));
        }
        return Ok(html);
    }
    Err(Attempt::Blocked("still throttled after a retry".to_string()))
}

/// Percent-encodes a query for a URL; no crate for one small table
fn urlencode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// An empty parse is no results or a block page; only a block earns a cooldown
/// Drop results that are not about the query: Bing serves Microsoft Project for a game
fn settled(hits: Vec<Hit>, html: &str, query: &str) -> Attempt {
    let hits = tidy(hits);
    let words: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 4)
        .map(str::to_lowercase)
        .collect();
    // One matching word is enough for a short question, two for a longer one; a
    // query with no long word at all ("GTA 6") cannot be scored and keeps its hits.
    let needed = if words.len() >= 3 { 2 } else { 1 };
    let mut scored: Vec<(usize, Hit)> = hits
        .into_iter()
        .map(|hit| {
            let score = words
                .iter()
                .filter(|word| shares_stem(word, &hit.title) || shares_stem(word, &hit.snippet))
                .count();
            (score, hit)
        })
        .collect();
    // The ones that answer the question lead; the rest are dropped outright
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    let relevant: Vec<Hit> = if words.is_empty() {
        scored.into_iter().map(|(_, hit)| hit).collect()
    } else {
        scored
            .into_iter()
            .filter(|(score, _)| *score >= needed)
            .map(|(_, hit)| hit)
            .collect()
    };
    if !relevant.is_empty() {
        return Attempt::Hits(relevant);
    }
    match blocked_marker(html) {
        Some(why) => Attempt::Blocked(why.to_string()),
        None => Attempt::Empty,
    }
}

/// Does `text` contain `word`, Polish inflection included: a title says "naprawa"
/// where the question said "naprawić", so the first four letters decide.
fn shares_stem(word: &str, text: &str) -> bool {
    let stem = stem_of(word);
    stem.chars().count() >= 3
        && text
            .split(|c: char| !c.is_alphanumeric())
            .any(|token| stem_of(token) == stem)
}

/// Lowercase, no diacritics, first four letters: "Broni" and "broń" meet here
fn stem_of(word: &str) -> String {
    word.to_lowercase()
        .chars()
        .map(|ch| match ch {
            // i18n-ok: a diacritic folding table, not copy
            'ą' => 'a',
            // i18n-ok: a diacritic folding table, not copy
            'ć' => 'c',
            // i18n-ok: a diacritic folding table, not copy
            'ę' => 'e',
            // i18n-ok: a diacritic folding table, not copy
            'ł' => 'l',
            // i18n-ok: a diacritic folding table, not copy
            'ń' => 'n',
            // i18n-ok: a diacritic folding table, not copy
            'ó' => 'o',
            // i18n-ok: a diacritic folding table, not copy
            'ś' => 's',
            // i18n-ok: a diacritic folding table, not copy
            'ź' => 'z',
            // i18n-ok: a diacritic folding table, not copy
            'ż' => 'z',
            other => other,
        })
        .filter(|ch| ch.is_alphanumeric())
        .take(4)
        .collect()
}

/// Text only an engine's own robot page carries
const BLOCK_MARKERS: [&str; 7] = [
    "captcha",
    "unusual traffic",
    "anomaly",
    "challenge-platform",
    "verify you are human",
    "are you a robot",
    "enable javascript and reload",
];

fn blocked_marker(html: &str) -> Option<&'static str> {
    BLOCK_MARKERS
        .iter()
        .copied()
        .find(|needle| find_ci(html, needle).is_some())
}

async fn brave(client: &reqwest::Client, key: &str, query: &str) -> Result<Vec<Hit>, String> {
    let count = SEARCH_RESULTS.to_string();
    let response = client
        .get("https://api.search.brave.com/res/v1/web/search")
        .query(&[("q", query), ("count", count.as_str())])
        .header("accept", "application/json")
        .header("x-subscription-token", key)
        .send()
        .await
        .map_err(|e| format!("Brave did not answer: {e}"))?;
    let status = response.status();
    let body: Value = response
        .json()
        .await
        .map_err(|e| format!("Brave: bad response: {e}"))?;
    if !status.is_success() {
        return Err(format!("Brave API {status}: {}", api_error(&body)));
    }
    let hits = body
        .pointer("/web/results")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    Some(Hit {
                        title: item.get("title")?.as_str()?.to_string(),
                        url: item.get("url")?.as_str()?.to_string(),
                        snippet: item
                            .get("description")
                            .and_then(Value::as_str)
                            .map(strip_tags)
                            .unwrap_or_default(),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Ok(tidy(hits).into_iter().take(SEARCH_RESULTS).collect())
}

async fn tavily(client: &reqwest::Client, key: &str, query: &str) -> Result<Vec<Hit>, String> {
    let response = client
        .post("https://api.tavily.com/search")
        .json(&serde_json::json!({
            "api_key": key,
            "query": query,
            "search_depth": "advanced",
            "include_raw_content": "markdown",
            "max_results": SEARCH_RESULTS,
        }))
        .send()
        .await
        .map_err(|e| format!("Tavily did not answer: {e}"))?;
    let status = response.status();
    let body: Value = response
        .json()
        .await
        .map_err(|e| format!("Tavily: bad response: {e}"))?;
    if !status.is_success() {
        return Err(format!("Tavily API {status}: {}", api_error(&body)));
    }
    let hits = body
        .get("results")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let lead = item.get("content").and_then(Value::as_str).unwrap_or("");
                    let page = item.get("raw_content").and_then(Value::as_str).unwrap_or("");
                    // A snippet is two lines of marketing, often a question rather than an
                    // answer ("are there bows in B42?"). The page body is what says whether
                    // there are any, and Tavily fetches it from its own side, so the wiki that
                    // refuses this client still gets read.
                    let snippet = if page.is_empty() {
                        lead.chars().take(400).collect()
                    } else {
                        format!(
                            "{}\n\n{}",
                            lead.chars().take(300).collect::<String>(),
                            page.chars().take(PAGE_IN_SNIPPET).collect::<String>()
                        )
                    };
                    Some(Hit {
                        title: item.get("title")?.as_str()?.to_string(),
                        url: item.get("url")?.as_str()?.to_string(),
                        snippet,
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Ok(tidy(hits).into_iter().take(SEARCH_RESULTS).collect())
}

fn api_error(body: &Value) -> String {
    body.get("error")
        .and_then(|e| e.get("message").or(Some(e)))
        .and_then(Value::as_str)
        .unwrap_or("unknown error")
        .chars()
        .take(200)
        .collect()
}

/// A search engine decides who is a robot from the headers, not only the agent:
/// measured on this client, DuckDuckGo's pages answered an empty 202, Brave 429
/// and an empty 200 until the request looked like a browser's — Accept, language,
/// the client hints and the fetch metadata a navigation carries.
fn client() -> Result<reqwest::Client, String> {
    let mut headers = reqwest::header::HeaderMap::new();
    let mut add = |name: &'static str, value: &'static str| {
        headers.insert(
            reqwest::header::HeaderName::from_static(name),
            reqwest::header::HeaderValue::from_static(value),
        );
    };
    add("accept", "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8");
    add("accept-language", "pl-PL,pl;q=0.9,en-US;q=0.8,en;q=0.7");
    add("sec-ch-ua", "\"Chromium\";v=\"124\", \"Google Chrome\";v=\"124\", \"Not:A-Brand\";v=\"99\"");
    add("sec-ch-ua-mobile", "?0");
    add("sec-ch-ua-platform", "\"Windows\"");
    add("sec-fetch-dest", "document");
    add("sec-fetch-mode", "navigate");
    add("sec-fetch-site", "none");
    add("sec-fetch-user", "?1");
    add("upgrade-insecure-requests", "1");
    reqwest::Client::builder()
        .timeout(TIMEOUT)
        .user_agent(USER_AGENT)
        .default_headers(headers)
        .build()
        .map_err(|e| format!("Could not build the HTTP client: {e}"))
}

// ── Parsing ───────────────────────────────────────────────────────────────────

/// Pulls the numbered results out of DuckDuckGo's HTML. Written by hand rather
/// than with a parser crate: the markup is a flat list of three anchors, and a
/// regex engine is not worth a dependency here.
fn parse_ddg(html: &str) -> Vec<Hit> {
    let mut hits = Vec::new();
    let mut rest = html;
    // Slicing to class= would lose the opening tag, so walk the whole tag
    while let Some(pos) = rest.find("<a") {
        let anchor = &rest[pos..];
        let Some(tag_end) = anchor.find('>') else { break };
        let tag = &anchor[..tag_end];
        if !tag.contains("class=\"result__a\"") {
            rest = &rest[pos + 2..];
            continue;
        }
        let url = attr(tag, "href").map(|href| clean_ddg_url(&href)).unwrap_or_default();
        let after = &anchor[tag_end + 1..];
        let Some(title_end) = after.find("</a>") else { break };
        let title = one_line(&html_unescape(&strip_tags(&after[..title_end])));

        // Snippet follows the title; the next title ends it when there is none
        let tail = &after[title_end..];
        let stop = tail.find("class=\"result__a\"").unwrap_or(tail.len());
        let snippet = tail[..stop]
            .find("class=\"result__snippet\"")
            .and_then(|s| {
                let block = &tail[s..];
                let open = block.find('>')? + 1;
                let close = block[open..].find("</a>")? + open;
                Some(one_line(&html_unescape(&strip_tags(&block[open..close]))))
            })
            .unwrap_or_default();

        if !url.is_empty() && !title.is_empty() {
            hits.push(Hit { title, url, snippet });
        }
        if hits.len() >= SEARCH_RESULTS {
            break;
        }
        rest = &after[title_end..];
    }
    hits
}

/// DuckDuckGo's lite page: one row with `a.result-link` and the next with
/// `td.result-snippet`, both class names single-quoted. No redirector wraps the
/// address here, so the href is the result itself.
fn parse_ddg_lite(html: &str) -> Vec<Hit> {
    let mut hits = Vec::new();
    let mut rest = html;
    while let Some(pos) = rest.find("<a") {
        let anchor = &rest[pos..];
        let Some(tag_end) = anchor.find('>') else { break };
        let tag = &anchor[..tag_end];
        if !(tag.contains("class='result-link'") || tag.contains("class=\"result-link\"")) {
            rest = &rest[pos + 2..];
            continue;
        }
        let url = attr(tag, "href").map(|href| html_unescape(&href)).unwrap_or_default();
        let after = &anchor[tag_end + 1..];
        let Some(title_end) = after.find("</a>") else { break };
        let title = one_line(&html_unescape(&strip_tags(&after[..title_end])));

        // The snippet is its own row under the title; the next result ends it.
        let tail = &after[title_end..];
        let stop = tail.find("result-link").unwrap_or(tail.len());
        let snippet = tail[..stop]
            .find("result-snippet")
            .and_then(|s| {
                let block = &tail[s..];
                let open = block.find('>')? + 1;
                let close = block[open..].find("</td>")? + open;
                (close > open).then(|| one_line(&html_unescape(&strip_tags(&block[open..close]))))
            })
            .unwrap_or_default();

        if !url.is_empty() && !title.is_empty() {
            hits.push(Hit { title, url, snippet });
        }
        if hits.len() >= SEARCH_RESULTS {
            break;
        }
        rest = &after[title_end..];
    }
    hits
}

// DDG wraps links; the real target is the uddg parameter
fn clean_ddg_url(href: &str) -> String {
    let href = html_unescape(href);
    let encoded = href
        .split_once("uddg=")
        .map(|(_, rest)| rest.split('&').next().unwrap_or(rest));
    match encoded {
        Some(value) => percent_decode(value),
        None => href,
    }
}

/// One result per b_algo block; the address arrives wrapped in Bing's redirector
fn parse_bing(html: &str) -> Vec<Hit> {
    let mut hits = Vec::new();
    for block in bing_blocks(html) {
        let Some(heading) = block.find("<h2") else { continue };
        let rest = &block[heading..];
        let Some(anchor_at) = rest.find("<a") else { continue };
        let anchor = &rest[anchor_at..];
        let Some(tag_end) = anchor.find('>') else { continue };
        let Some(url) = attr(&anchor[..tag_end], "href").map(|href| clean_bing_url(&href)) else {
            continue;
        };
        let Some(title_end) = anchor.find("</a>") else { continue };
        let title = one_line(&html_unescape(&strip_tags(&anchor[tag_end + 1..title_end])));
        // The caption is the `div.b_caption` under this heading; reading it from
        // the block start means one index base instead of two.
        let snippet = caption(&block[heading..]);
        if !url.is_empty() && !title.is_empty() {
            hits.push(Hit { title, url, snippet });
        }
        if hits.len() >= SEARCH_RESULTS {
            break;
        }
    }
    hits
}

/// Bing's result list items. The marker has to end where the class name ends:
/// `class="b_algoReadMore"` sits inside every caption, and cutting there lost
/// the rest of the snippet — the app shipped headlines with no body for months.
fn bing_blocks(html: &str) -> Vec<&str> {
    const MARK: &str = "class=\"b_algo";
    let mut starts = Vec::new();
    let mut from = 0;
    while let Some(pos) = html[from..].find(MARK) {
        let at = from + pos;
        let after = html[at + MARK.len()..].chars().next();
        if matches!(after, Some('"') | Some(' ')) {
            starts.push(at);
        }
        from = at + MARK.len();
    }
    starts
        .iter()
        .enumerate()
        .map(|(index, &start)| {
            let end = starts.get(index + 1).copied().unwrap_or(html.len());
            &html[start..end]
        })
        .collect()
}

/// The text of the first paragraph in `html`, or nothing when there is none.
fn paragraph(html: &str) -> String {
    let Some(start) = html.find("<p") else {
        return String::new();
    };
    let rest = &html[start..];
    let Some(gt) = rest.find('>') else {
        return String::new();
    };
    let body = &rest[gt + 1..];
    let end = body.find("</p>").unwrap_or(body.len());
    one_line(&html_unescape(&strip_tags(&body[..end])))
}

/// Bing's snippet block: `div.b_caption` and the paragraph inside it, without the
/// trailing "read more" link the page hangs on the end of every summary
fn caption(block: &str) -> String {
    let Some(at) = block.find("class=\"b_caption\"") else {
        return String::new();
    };
    let rest = &block[at..];
    let end = rest
        .find("class=\"b_algoReadMore\"")
        .unwrap_or(rest.len());
    paragraph(&rest[..end])
}

/// Bing wraps a result in `https://www.bing.com/ck/a?…&u=a1<base64url>`; the real
/// address is that parameter, base64url-encoded behind a two-character marker.
fn clean_bing_url(href: &str) -> String {
    let href = html_unescape(href);
    let Some((_, query)) = href.split_once("bing.com/ck/a?") else { return href };
    let Some(value) = query.split('&').find_map(|pair| pair.strip_prefix("u=")) else { return href };
    let encoded = value.strip_prefix("a1").unwrap_or(value);
    base64url(encoded).unwrap_or(href)
}

/// Base64url without padding, decoded by hand: the only thing this module needs
/// it for is Bing's redirector, and it is not worth a dependency.
fn base64url(text: &str) -> Option<String> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        acc = (acc << 6) | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Brave renders its results on the server, with the address on the anchor, the
/// title in the div beside it and the snippet in a `generic-snippet` block.
fn parse_brave(html: &str) -> Vec<Hit> {
    let mut hits = Vec::new();
    for block in blocks(html, "data-type=\"web\"") {
        let Some(anchor_at) = block.find("<a") else { continue };
        let anchor = &block[anchor_at..];
        let Some(tag_end) = anchor.find('>') else { continue };
        let Some(url) = attr(&anchor[..tag_end], "href") else { continue };
        let Some(title_at) = anchor.find("class=\"title ") else { continue };
        let title_block = &anchor[title_at..];
        let Some(open) = title_block.find('>') else { continue };
        let Some(close) = title_block.find("</div>") else { continue };
        if close <= open {
            continue;
        }
        let title = one_line(&html_unescape(&strip_tags(&title_block[open + 1..close])));
        let snippet = anchor
            .find("class=\"generic-snippet")
            .and_then(|s| {
                let tail = &anchor[s..];
                let open = tail.find('>')? + 1;
                let close = tail.find("</div>")?;
                (close > open).then(|| one_line(&html_unescape(&strip_tags(&tail[open..close]))))
            })
            .unwrap_or_default();
        if !url.is_empty() && !title.is_empty() {
            hits.push(Hit { title, url, snippet });
        }
        if hits.len() >= SEARCH_RESULTS {
            break;
        }
    }
    hits
}

/// Chunks of `html` starting at `marker`, cut between characters.
fn blocks<'a>(html: &'a str, marker: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(pos) = rest.find(marker) {
        let chunk = &rest[pos..];
        let end = chunk[marker.len()..]
            .find(marker)
            .map(|next| next + marker.len())
            .unwrap_or(chunk.len());
        out.push(&chunk[..end]);
        rest = &chunk[end..];
    }
    out
}

fn attr(tag: &str, name: &str) -> Option<String> {
    // Both quote styles: DDG's main page writes class="…", its lite page class='…'
    for quote in ['"', '\''] {
        let needle = format!("{name}={quote}");
        let Some(start) = tag.find(&needle) else { continue };
        let start = start + needle.len();
        let Some(end) = tag[start..].find(quote) else { continue };
        return Some(tag[start..start + end].to_string());
    }
    None
}

/// Everything outside `<script>`, `<style>`, `<noscript>` and comments, the
/// parts of a page that are never prose.
fn page_text(html: &str) -> String {
    let mut html = html.to_string();
    for (open, close) in [
        ("<script", "</script>"),
        ("<style", "</style>"),
        ("<noscript", "</noscript>"),
        ("<!--", "-->"),
    ] {
        html = drop_between(&html, open, close);
    }
    // Block boundaries become line breaks, so the text keeps a shape instead of
    // collapsing into one wall of words.
    let mut spaced = html;
    for tag in [
        "</p>", "</div>", "</li>", "</tr>", "</h1>", "</h2>", "</h3>", "</h4>", "</h5>", "</h6>",
        "</section>", "</article>", "<br", "<br/>", "<br />",
    ] {
        spaced = spaced.replace_case_insensitive(tag, "\n");
    }
    let lines = html_unescape(&strip_tags(&spaced))
        .lines()
        .map(|line| one_line(line))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    lines.chars().take(PAGE_CHARS).collect()
}

fn drop_between(html: &str, open: &str, close: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = find_ci(rest, open) {
        out.push_str(&rest[..start]);
        match find_ci(&rest[start..], close) {
            Some(end) => rest = &rest[start + end + close.len()..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

fn strip_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut depth = 0usize;
    for ch in text.chars() {
        match ch {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

/// Whitespace runs, newlines included, become single spaces.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Byte search that ignores ASCII case. Deliberately not `to_lowercase().find()`:
/// lowercasing can change a string's byte length, which would hand back an index
/// that no longer lines up with the original text.
fn find_ci(haystack: &str, needle: &str) -> Option<usize> {
    let hay = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| hay[i..i + needle.len()].eq_ignore_ascii_case(needle))
}

trait ReplaceCaseInsensitive {
    fn replace_case_insensitive(&self, needle: &str, with: &str) -> String;
}

impl ReplaceCaseInsensitive for String {
    fn replace_case_insensitive(&self, needle: &str, with: &str) -> String {
        let mut out = String::with_capacity(self.len());
        let mut rest = self.as_str();
        while let Some(pos) = find_ci(rest, needle) {
            out.push_str(&rest[..pos]);
            out.push_str(with);
            rest = &rest[pos + needle.len()..];
        }
        out.push_str(rest);
        out
    }
}

/// The handful of entities a search result or page body actually contains
fn html_unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        // The window is counted in bytes, so it has to be walked back to a character
        // boundary: what follows a `&` is not always ASCII, and a slice that splits a
        // character panics, which in a release build takes the whole app with it.
        let mut window = tail.len().min(12);
        while window > 0 && !tail.is_char_boundary(window) {
            window -= 1;
        }
        let end = tail[..window].find(';');
        let entity = end.map(|e| &tail[1..e]);
        let decoded = entity.and_then(|name| match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            "hellip" => Some('…'),
            "mdash" => Some('—'),
            "ndash" => Some('–'),
            "oacute" => Some('ó'),
            "eacute" => Some('é'),
            "aacute" => Some('á'),
            "rsquo" => Some('’'),
            "lsquo" => Some('‘'),
            "ldquo" => Some('“'),
            "rdquo" => Some('”'),
            _ => name.strip_prefix('#').and_then(|digits| {
                match digits.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => digits.parse::<u32>().ok(),
                }
                .and_then(char::from_u32)
            }),
        });
        match (decoded, end) {
            (Some(ch), Some(e)) => {
                out.push(ch);
                rest = &tail[e + 1..];
            }
            _ => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// One hex digit, straight off a byte, no string slicing involved.
fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                // Read the two digits as bytes. Slicing the string here panicked the
                // moment an escape sat next to a multi-byte character.
                match (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                    (Some(hi), Some(lo)) => {
                        out.push(hi * 16 + lo);
                        i += 3;
                    }
                    _ => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ── URL safety ────────────────────────────────────────────────────────────────

fn host_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit('@').next()?; // strip any userinfo
    let host = match authority.strip_prefix('[') {
        // An IPv6 literal keeps its colons, so the port split does not apply.
        Some(bracketed) => bracketed.split(']').next()?.to_string(),
        None => authority.split(':').next()?.to_string(),
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// A page the model chose to read must not be able to reach the machine it
/// runs on (or the LAN it sits in).
fn is_private_host(host: &str) -> bool {
    if host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") {
        return true;
    }
    if host.contains(':') {
        // Literal IPv6: loopback and the unique-local / link-local ranges.
        return host == "::1"
            || host.starts_with("fe80:")
            || host.starts_with("fc")
            || host.starts_with("fd");
    }
    let octets: Vec<u8> = host.split('.').filter_map(|part| part.parse().ok()).collect();
    match octets.as_slice() {
        [127, ..] | [10, ..] | [0, ..] | [169, 254, ..] | [192, 168, ..] => true,
        [172, second, ..] => (16..=31).contains(second),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One line about a failed attempt, for panic messages in the live test
    fn describe(attempt: &Attempt) -> String {
        match attempt {
            Attempt::Hits(hits) => format!("{} hits", hits.len()),
            Attempt::Empty => "no results".to_string(),
            Attempt::Blocked(why) => format!("blocked: {why}"),
            Attempt::Failed(why) => format!("failed: {why}"),
        }
    }

    const DDG: &str = r#"
    <div class="result">
      <a rel="nofollow" class="result__a" href="https://api-docs.deepseek.com/api/list-models/">Lists &amp; Models | <b>DeepSeek</b></a>
      <a class="result__url" href="https://api-docs.deepseek.com/api/list-models/">api-docs.deepseek.com</a>
      <a class="result__snippet" href="https://api-docs.deepseek.com/">Lists the currently available <b>models</b>.</a>
    </div>
    <div class="result">
      <a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.com%2Fa%3Fb%3D1&amp;rut=xyz">Example</a>
    </div>
    "#;

    #[test]
    fn ddg_results_and_wrapped_urls() {
        let hits = parse_ddg(DDG);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].title, "Lists & Models | DeepSeek");
        assert_eq!(hits[0].url, "https://api-docs.deepseek.com/api/list-models/");
        assert_eq!(hits[0].snippet, "Lists the currently available models.");
        assert_eq!(hits[1].url, "https://example.com/a?b=1");
        assert!(hits[1].snippet.is_empty());
    }

    /// Trimmed from the lite page's real markup: single-quoted classes, the
    /// snippet in the row under the title, no redirector around the address.
    const DDG_LITE: &str = r#"
        <tr><td valign="top">1.&nbsp;</td>
            <td><a rel="nofollow" href="https://pogoda.onet.pl/prognoza-pogody/warszawa-357732" class='result-link'>Pogoda Warszawa - Prognoza godzinowa</a></td>
        </tr>
        <tr><td>&nbsp;&nbsp;&nbsp;</td>
            <td class='result-snippet'>Sprawdź prognozę pogody dla <b>Warszawa</b> na dziś.</td>
        </tr>
        <tr><td>&nbsp;&nbsp;&nbsp;</td><td><span class='link-text'>pogoda.onet.pl</span></td></tr>
        <tr><td valign="top">2.&nbsp;</td>
            <td><a rel="nofollow" href="https://example.com/b?x=1&amp;y=2" class='result-link'>Second &amp; last</a></td>
        </tr>
    "#;

    #[test]
    fn ddg_lite_results_parse_with_single_quoted_classes() {
        let hits = parse_ddg_lite(DDG_LITE);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].title, "Pogoda Warszawa - Prognoza godzinowa");
        assert_eq!(
            hits[0].url,
            "https://pogoda.onet.pl/prognoza-pogody/warszawa-357732"
        );
        assert_eq!(hits[0].snippet, "Sprawdź prognozę pogody dla Warszawa na dziś.");
        assert_eq!(hits[1].title, "Second & last");
        assert_eq!(hits[1].url, "https://example.com/b?x=1&y=2");
        assert!(hits[1].snippet.is_empty());
    }

    /// The one that bricked search: every engine cooling meant the chain asked    /// nobody at all, so a single block silenced search until the app restarted.
    #[test]
    fn a_chain_with_every_engine_cooling_still_has_engines_to_ask() {
        for engine in FREE_BACKENDS {
            cool_down(engine, Duration::from_secs(600));
        }
        let (fresh, chilled) = engine_split();
        assert!(fresh.is_empty(), "every engine is cooling, none is fresh");
        assert_eq!(chilled.len(), FREE_BACKENDS.len(), "all of them stay in the chain");
        for engine in FREE_BACKENDS {
            cool_down(engine, Duration::ZERO);
        }
        let (fresh, chilled) = engine_split();
        assert_eq!(fresh.len(), FREE_BACKENDS.len());
        assert!(chilled.is_empty());
    }

    /// Trimmed from a real Bing answer: the address is the redirector, the title
    /// sits in the `<h2>` and the snippet in the paragraph under it.
    const BING: &str = r#"
    <ol id="b_results">
      <li class="b_algo" data-id iid=SERP.1><h2><a href="https://www.bing.com/ck/a?!&amp;&amp;p=52a1&amp;u=a1aHR0cHM6Ly9leGFtcGxlLmNvbS9hP2I9MQ&amp;ntb=1">Kursy &amp; waluty</a></h2><div class="b_caption"><p class="b_lineclamp2">Aktualne kursy&nbsp;walut &#0183; NBP</p></div></li>
      <li class="b_algo b_algoBorder"><h2><a href="https://plain.example.org/x">Plain</a></h2></li>
    </ol>"#;

    #[test]
    fn bing_results_and_redirector() {
        let hits = parse_bing(BING);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].title, "Kursy & waluty");
        assert_eq!(hits[0].url, "https://example.com/a?b=1");
        assert_eq!(hits[0].snippet, "Aktualne kursy walut · NBP");
        assert_eq!(hits[1].url, "https://plain.example.org/x");
        assert!(hits[1].snippet.is_empty());
    }

    #[test]
    fn a_bing_redirector_that_will_not_decode_keeps_its_address() {
        // Better a link that still opens than a result with no address at all.
        let href = "https://www.bing.com/ck/a?!&&p=1&u=a1!!!!&ntb=1";
        assert_eq!(clean_bing_url(href), href);
        assert_eq!(clean_bing_url("https://example.com/plain"), "https://example.com/plain");
    }

    /// Trimmed from Brave's server-rendered page: the anchor carries the address,
    /// the div beside it the title, the `generic-snippet` the text.
    const BRAVE: &str = r#"
    <div class="snippet svelte-jmfu5f" data-pos="0" data-type="web"><div class="result-body"><a href="https://apnews.com/hub/poland" target="_self" class="svelte-14r20fy l1"><div class="site-name-wrapper"></div> <div class="title search-snippet-title line-clamp-1" title="Poland | AP News">Poland | AP News</div></a><div class="generic-snippet svelte-1cwdgg3"><div class="content">2 days ago - Six people <strong>died</strong>.</div></div></div></div>
    <div class="snippet svelte-jmfu5f" data-pos="1" data-type="web"><div class="result-body"><a href="https://example.com/b" class="l1"><div class="title search-snippet-title">Second &amp; last</div></a></div></div>"#;

    #[test]
    fn brave_results_parse() {
        let hits = parse_brave(BRAVE);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].title, "Poland | AP News");
        assert_eq!(hits[0].url, "https://apnews.com/hub/poland");
        assert_eq!(hits[0].snippet, "2 days ago - Six people died.");
        assert_eq!(hits[1].title, "Second & last");
        assert!(hits[1].snippet.is_empty());
    }

    /// DuckDuckGo's block page: no results plus the word that says so; it must cool down
    /// Only headline backends need the nudge; Tavily returns bodies
    #[test]
    fn headlines_alone_ask_for_a_page_read() {
        let hit = |snippet: &str| Hit {
            title: "Project Zomboid B42".to_string(),
            url: "https://pzwiki.net/wiki/Build_42".to_string(),
            snippet: snippet.to_string(),
        };
        assert!(format_hits(&[hit("short line")]).contains("headlines only"));
        let body = "x".repeat(900);
        assert!(!format_hits(&[hit(&body)]).contains("headlines only"));
        assert!(!format_hits(&[]).contains("headlines only"));
    }

    /// Bing answers "project zomboid build 42" as Microsoft Project; the word it
    /// keeps is the first one, so the fix is to put the distinctive word there.
    #[test]
    fn a_generic_first_word_is_moved_so_bing_keeps_the_query() {
        assert_eq!(
            lead_with_distinctive("project zomboid build 42").as_deref(),
            Some("zomboid project build 42")
        );
        assert_eq!(
            lead_with_distinctive("pogoda Warszawa dziś").as_deref(),
            Some("Warszawa pogoda dziś")
        );
        // Already leading, or one word
        assert_eq!(lead_with_distinctive("zomboid build 42"), None);
        assert_eq!(lead_with_distinctive("zomboid"), None);
        // Nothing long enough to be a name: leave the question in the order it was asked
        assert_eq!(lead_with_distinctive("ok to ja"), None);
    }

    /// The caption sits in `div.b_caption > p` right under the heading; this is
    /// the structure the live page really has (2026-12), trimmed to two results.
    const BING_CAPTION: &str = r#"
    <li class="b_algo" data-id iid=SERP.5146><div class="b_tpcn"><a class="tilk" aria-label="projectzomboid.com" RedirectUrl="" tabindex="-1" target="_blank" href="https://www.bing.com/ck/a?!&amp;&amp;p=1&amp;u=a1aHR0cHM6Ly9wcm9qZWN0em9tYm9pZC5jb20vYmxvZy8&amp;ntb=1"><div class="tptxt"><div class="tptt">projectzomboid.com</div></div></a></div><h2><a target="_blank" href="https://www.bing.com/ck/a?!&amp;&amp;p=2&amp;u=a1aHR0cHM6Ly9wcm9qZWN0em9tYm9pZC5jb20vYmxvZy8&amp;ntb=1" h="ID=SERP,5146.2"><strong>Project Zomboid</strong> - The Ultimate Zombie Survival RPG</a></h2><div class="b_caption"><p class="b_lineclamp2" data-rslinkclamp-iid="">Project Zomboid is the ultimate in zombie survival. …<a class="b_algoReadMore" target="_blank" href="https://www.bing.com/ck/a?!&amp;&amp;p=3">Przeczytaj więcej</a></p></div></li>
    <li class="b_algo" data-id iid=SERP.5162><h2><a href="https://example.com/plain">Plain result</a></h2></li>
    "#;

    #[test]
    fn a_bing_caption_under_the_heading_becomes_the_snippet() {
        assert_eq!(
            paragraph("</a></h2><div class=\"b_caption\"><p class=\"b_lineclamp2\">One &amp; two <b>bold</b></p></div>"),
            "One & two bold"
        );
        assert_eq!(paragraph("<div>no paragraph here</div>"), "");
        assert_eq!(
            paragraph("</a></h2><div class=\"b_caption\"><p class=\"b_lineclamp2\">A &hellip; <a href=\"x\">B</a></p></div>"),
            "A … B"
        );
        let isolated = r#"><p class="b_lineclamp2" data-rslinkclamp-iid="">Project Zomboid is the ultimate in zombie survival. …<a class="b_algoReadMore" target="_blank" href="https://www.bing.com/ck/a?!&amp;&amp;p=3">Przeczytaj więcej</a></p></div></li>"#;
        assert_eq!(
            paragraph(isolated),
            "Project Zomboid is the ultimate in zombie survival. …Przeczytaj więcej"
        );
        assert_eq!(caption(r#"<h2 x</h2><div class="b_caption"><p>From the caption</p></div>"#), "From the caption");
        assert_eq!(caption("<h2 x</h2>"), "");
        let hits = parse_bing(BING_CAPTION);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].title, "Project Zomboid - The Ultimate Zombie Survival RPG");
        assert_eq!(hits[0].url, "https://projectzomboid.com/blog/");
        assert_eq!(
            hits[0].snippet,
            "Project Zomboid is the ultimate in zombie survival. …"
        );
        assert_eq!(hits[1].title, "Plain result");
        assert!(hits[1].snippet.is_empty());
    }

    /// Polish inflects every word, so a question's "naprawić" and a title's
    /// "Naprawa" have to count as the same word or the results all look off-topic.
    #[test]
    fn inflection_does_not_hide_a_result() {
        assert!(shares_stem("naprawić", "Naprawa broni i konserwacja"));
        assert!(shares_stem("broń", "Naprawa broni i konserwacja"));
        assert!(!shares_stem("naprawić", "Microsoft Project"));
        let hit = |title: &str| Hit {
            title: title.to_string(),
            url: "https://example.com".to_string(),
            snippet: String::new(),
        };
        // Two long words in the question, one of them enough in a title
        match settled(
            vec![hit("Bronie — Project Zomboid Wiki"), hit("Pogoda w Warszawie")],
            "",
            "jak naprawić broń w pz",
        ) {
            Attempt::Hits(hits) => assert_eq!(hits.len(), 1),
            other => panic!("the wiki page was dropped: {}", describe(&other)),
        }
    }

    /// An answer farm claimed craftable bows in vanilla B42; order decides what is read
    #[test]
    fn the_wiki_leads_and_the_answer_farm_is_dropped() {
        let hit = |url: &str| Hit {
            title: url.to_string(),
            url: url.to_string(),
            snippet: String::new(),
        };
        let tidied = tidy(vec![
            hit("https://www.facebook.com/fb-answers/project-zomboid-bow"),
            hit("https://www.reddit.com/r/projectzomboid/comments/x"),
            hit("https://pzwiki.net/wiki/Build_42.20.0"),
        ]);
        assert_eq!(tidied.len(), 2);
        assert!(tidied[0].url.contains("pzwiki.net"));
    }

    #[test]
    fn every_backend_that_needs_a_key_can_store_one() {
        for provider in PROVIDERS {
            if let Some(key) = provider_key(provider) {
                assert!(
                    crate::secrets::KNOWN_KEYS.contains(&key),
                    "{provider} needs {key}, which the store refuses"
                );
            }
        }
    }

    #[test]
    fn a_host_that_refused_is_left_alone() {
        assert!(!host_refused("pzwiki.test"));
        refuse_host("pzwiki.test");
        assert!(host_refused("pzwiki.test"));
        assert!(!host_refused("projectzomboid.test"));
    }

    /// The wiki answers 403 to this client, so its links stop coming back and the
    /// answer is built from sources that do answer
    #[test]
    fn results_from_a_host_that_refused_make_way_for_others() {
        let hit = |url: &str| Hit {
            title: url.to_string(),
            url: url.to_string(),
            snippet: String::new(),
        };
        refuse_host("blocked.example");
        let tidied = tidy(vec![
            hit("https://blocked.example/x"),
            hit("https://other.example/y"),
        ]);
        assert_eq!(tidied.len(), 1);
        assert_eq!(tidied[0].url, "https://other.example/y");
        // Nothing else left: a link the model can still try later beats an empty answer
        let only_blocked = tidy(vec![hit("https://blocked.example/x")]);
        assert_eq!(only_blocked.len(), 1);
        refuse_host("blocked.example");
    }

    #[test]
    fn a_block_page_cools_the_engine_down_and_an_empty_one_does_not() {
        let query = "euro exchange rate today";
        match settled(
            Vec::new(),
            "<html><body>No results found for that query.</body></html>",
            query,
        ) {
            Attempt::Empty => {}
            _ => panic!("an empty answer with no block word must not cool anything down"),
        }
        match settled(Vec::new(), "<html><h1>Please solve this CAPTCHA</h1></html>", query) {
            Attempt::Blocked(_) => {}
            _ => panic!("a captcha page must be reported as a block"),
        }
    }

    /// Bing answers an unknown client with unrelated results: Microsoft Project for a game
    #[test]
    fn results_about_something_else_are_not_results() {
        let hit = |title: &str| Hit {
            title: title.to_string(),
            url: "https://example.com".to_string(),
            snippet: String::new(),
        };
        let hits = vec![hit("Install Project | Microsoft Support"), hit("Project Zomboid oven guide")];
        match settled(hits, "", "project zomboid oven temperature") {
            Attempt::Hits(hits) => assert_eq!(hits.len(), 1),
            _ => panic!("the one result about the query was thrown away with the rest"),
        }
        let junk = vec![hit("Microsoft Project"), hit("project.microsoft.com")];
        match settled(junk, "", "project zomboid oven temperature") {
            Attempt::Empty => {}
            _ => panic!("a page about something else must not count as an answer"),
        }
    }

    #[test]
    fn a_blocked_engine_is_skipped_until_its_cooldown_runs_out() {
        cool_down("test-only", Duration::from_secs(60));
        assert!(cooling("test-only"));
        cool_down("test-only", Duration::ZERO);
        assert!(!cooling("test-only"));
    }

    #[test]
    fn page_text_drops_scripts_and_keeps_shape() {
        let text = page_text("<html><head><style>a{}</style><script>var x=1</script></head><body><h1>Title</h1><p>One &amp; two</p><div>Three</div></body></html>");
        assert_eq!(text, "Title\nOne & two\nThree");
    }

    #[test]
    fn numeric_entities_decode() {
        assert_eq!(html_unescape("caf&#233; &#x27;x&#x27;"), "café 'x'");
    }

    /// Both of these panicked on a slice inside a character; release is panic = abort
    #[test]
    fn entities_and_escapes_survive_multibyte_neighbours() {
        let text = format!("&{}é", "a".repeat(10)); // byte 12 is inside the é
        assert_eq!(html_unescape(&text), text);
        assert_eq!(percent_decode("%aé"), "%aé");
        assert_eq!(percent_decode("caf%C3%A9%21"), "café!");
    }

    #[test]
    fn private_hosts_are_refused() {
        assert!(is_private_host("127.0.0.1"));
        assert!(is_private_host("192.168.0.10"));
        assert!(is_private_host("172.20.1.4"));
        assert!(is_private_host("localhost"));
        assert!(!is_private_host("example.com"));
        assert!(!is_private_host("172.32.0.1"));
    }

    #[test]
    fn a_polish_question_asks_the_polish_wikipedia() {
        assert!(looks_polish("co oznacza drenching equipment"));
        assert!(looks_polish("jak naprawić broń"));
        assert!(!looks_polish("drenching equipment meaning"));
        assert!(!looks_polish("project zomboid build 42"));
    }

    #[test]
    fn the_keyless_chain_has_more_than_the_scraped_engines() {
        assert!(FREE_BACKENDS.contains(&"wiki"), "the API fallback stays in the chain");
        assert!(FREE_BACKENDS.contains(&"duckduckgo") && FREE_BACKENDS[0] == "duckduckgo");
    }

    #[test]
    fn steam_hits_answer_only_what_was_asked_about() {
        let page = || -> Attempt {
            Attempt::Hits(vec![Hit {
                title: "STALZONE — Steam".to_string(),
                url: "https://store.steampowered.com/app/1818450/".to_string(),
                snippet: "open-world MMO shooter".to_string(),
            }])
        };
        // The same store page for "how to equip an armor plate" is not an answer
        assert!(matches!(
            steam_answer(page(), "jak zalozyc armor plate w Stalzone", "STALZONE"),
            Attempt::Empty
        ));
        // A question that names only the game itself may take the store page
        assert!(matches!(
            steam_answer(page(), "Stalzone", "STALZONE"),
            Attempt::Hits(_)
        ));
    }

    #[test]
    fn steam_news_bodies_lose_their_image_tokens() {
        let cleaned = strip_steam_bits("{STEAM_CLAN_IMAGE}/41581512/abc.png [b]Server[/b] maintenance is done https://cdn.example.com/big.jpg");
        assert_eq!(cleaned, "Server maintenance is done");
    }

    #[test]
    fn the_keyless_chain_has_a_steam_source_too() {
        assert!(FREE_BACKENDS.contains(&"steam"), "Steam answers for a game with no key");
    }

    #[test]
    fn a_question_reaches_wikipedia_without_its_asking_words() {
        assert_eq!(core_terms("co oznacza drenching equipment"), "drenching equipment");
        assert_eq!(core_terms("what is the meaning of drenching"), "drenching");
        assert_eq!(core_terms("co"), "co");
    }

    #[test]
    fn host_parsing() {
        assert_eq!(host_of("https://user:pw@Example.COM:8443/x?y").as_deref(), Some("example.com"));
        assert_eq!(host_of("ftp://example.com"), None);
    }

    /// Opt-in: what each engine's page really looks like to this client
    #[test]
    fn live_engines_probe() {
        if std::env::var("OCZI_LIVE_WEB").is_err() {
            return;
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async {
            let client = client().expect("client");
            for (name, url) in [
                ("bing", "https://www.bing.com/search"),
                ("brave", "https://search.brave.com/search"),
            ] {
                let query = "zomboid project build 42";
                match search_page(&client, url, query).await {
                    Ok(html) => {
                        let hits = if name == "bing" { parse_bing(&html) } else { parse_brave(&html) };
                        println!(
                            "--- {name}: {} bytes, marker {:?}, {} parsed hits ---",
                            html.len(),
                            blocked_marker(&html),
                            hits.len()
                        );
                        for hit in hits.iter().take(3) {
                            println!("    {} | {} | snippet {} chars", hit.title, hit.url, hit.snippet.chars().count());
                        }
                        println!("    settled: {}", describe(&settled(hits, &html, query)));
                    }
                    Err(attempt) => println!("--- {name}: {} ---", describe(&attempt)),
                }
            }
        });
    }

    /// Opt-in against the real endpoints; a fixture cannot catch a markup change
    #[test]
    fn live_web() {
        if std::env::var("OCZI_LIVE_WEB").is_err() {
            return;
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async {
            let client = client().expect("client");

            // Each keyless engine on its own, so a failure names the engine
            for engine in FREE_BACKENDS {
                let attempt = ask(engine, &client, "project zomboid build 42").await;
                println!("--- {engine}: {} ---", describe(&attempt));
            }

            let hits = search("duckduckgo", "project zomboid build 42")
                .await
                .expect("duckduckgo search");
            println!("--- search ---\n{}", format_hits(&hits));
            assert!(!hits.is_empty());
            assert!(hits.iter().any(|hit| !hit.snippet.is_empty()), "no snippets parsed");

            // Some result has to be readable; the wiki refuses this client, which
            // the app reports as an error instead of pretending it read the page.
            let mut readable = None;
            for hit in &hits {
                if let Ok(text) = fetch(&hit.url).await {
                    readable = Some((hit.url.clone(), text));
                    break;
                }
            }
            let (url, page) = readable.expect("none of the results could be read");
            println!("--- page: {url} ---\n{}", &page[..page.len().min(600)]);
            assert!(!page.trim().is_empty());

            // The reported failure: DuckDuckGo throttles this address (it answers an
            // empty 202 for both of its pages), and the user still gets an answer.
            cool_family("duckduckgo", BLOCK_COOLDOWN);
            let started = Instant::now();
            let hits = search("duckduckgo", "project zomboid build 42")
                .await
                .expect("search with DuckDuckGo blocked");
            println!(
                "--- ddg blocked: {} hits in {:?}, first {} ---",
                hits.len(),
                started.elapsed(),
                hits[0].url
            );
            assert!(!hits.is_empty(), "a throttled DuckDuckGo silenced the whole search");

            // With every engine cooling the chain used to ask nobody at all
            for engine in FREE_BACKENDS {
                cool_family(engine, BLOCK_COOLDOWN);
            }
            let started = Instant::now();
            let attempt = free_search(&client, "project zomboid build 42").await;
            println!(
                "--- every engine cooling: {} in {:?} ---",
                match &attempt {
                    Ok(hits) => format!("{} hits", hits.len()),
                    Err(err) => err.clone(),
                },
                started.elapsed()
            );
            assert!(
                attempt.is_ok() || started.elapsed() < FREE_BUDGET + ENGINE_TIMEOUT,
                "the chain ran past its budget"
            );
        });
    }
}
