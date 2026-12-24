// bug reports and ideas: one webhook, carried obfuscated, and a cooldown file

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::log;

/// Two sends are allowed inside the window, the next one waits for the oldest to age out
const ALLOWED: usize = 2;
const COOLDOWN_SECS: i64 = 3 * 3600;
/// Discord caps content at 2000; the footer takes the rest
const MAX_CHARS: usize = 1800;

const XOR_KEY: [u8; 6] = [0x5A, 0x37, 0xC4, 0x19, 0x6E, 0xA2];
// base64 of the xored webhook, split so no single literal reads as an address
// i18n-ok: encoded blob, not copy
const HOOK_A: &str = "MkOwaR2YdRigcB3BNUWgNw3NNxilaQeNLVKmcQHNMUTrKFuabwP3Ll+RYgf9LlqSbw7xK0Hqd07zQSjLaw";
const HOOK_B: &str = "OWNBrXMgWOYzjjG3avciWUEQT9bz6SPHW0dheQH3KlaznGNkSUWCf3blSyTkPNHHW3NDfzPkOrUBbEAA==";

// ── pure helpers ──────────────────────────────────────────────────────────────

fn decode(input: &str) -> Vec<u8> {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u32;
    for ch in input.bytes() {
        if ch == b'=' {
            break;
        }
        let Some(idx) = TABLE.iter().position(|c| *c == ch) else { continue };
        buf = (buf << 6) | idx as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    out
}

/// Seconds left before another send is allowed, 0 when one is allowed now
fn wait_secs(sent: &[i64], now: i64) -> i64 {
    let mut recent: Vec<i64> = sent.iter().copied().filter(|t| now - *t < COOLDOWN_SECS).collect();
    if recent.len() < ALLOWED {
        return 0;
    }
    recent.sort_unstable();
    let oldest = recent[recent.len() - ALLOWED];
    (oldest + COOLDOWN_SECS - now).max(0)
}

// ── the store ─────────────────────────────────────────────────────────────────

#[derive(Serialize, Deserialize, Default)]
struct History {
    #[serde(default)]
    sent: Vec<i64>,
}

fn history_path() -> PathBuf {
    crate::settings::config_dir().join("report.json")
}

fn load_history() -> History {
    std::fs::read(history_path())
        .ok()
        .and_then(|bytes| serde_json::from_slice::<History>(&bytes).ok())
        .unwrap_or_default()
}

fn save_history(history: &History) {
    let dir = crate::settings::config_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    if let Ok(json) = serde_json::to_vec_pretty(history) {
        let _ = std::fs::write(history_path(), json);
    }
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn hook() -> String {
    let raw = decode(&format!("{HOOK_A}{HOOK_B}"));
    raw.iter()
        .enumerate()
        .map(|(i, b)| (b ^ XOR_KEY[i % XOR_KEY.len()]) as char)
        .collect()
}

// ── what the window calls ─────────────────────────────────────────────────────

pub fn cooldown() -> i64 {
    wait_secs(&load_history().sent, now_secs())
}

pub async fn send(text: String) -> Result<(), String> {
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("empty".to_string());
    }
    let count = text.chars().count();
    if count > MAX_CHARS {
        return Err("tooLong".to_string());
    }
    let mut history = load_history();
    let wait = wait_secs(&history.sent, now_secs());
    if wait > 0 {
        return Err(format!("cooldown:{wait}"));
    }
    let content = format!("{text}\n\n— Oczi {} · Windows", env!("CARGO_PKG_VERSION"));
    let body = serde_json::json!({
        "content": content,
        "username": "Oczi",
        "allowed_mentions": { "parse": [] },
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| format!("failed:{e}"))?;
    let res = client
        .post(hook())
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("failed:{e}"))?;
    if !res.status().is_success() {
        return Err(format!("failed:HTTP {}", res.status().as_u16()));
    }
    let now = now_secs();
    history.sent.retain(|t| now - *t < COOLDOWN_SECS);
    history.sent.push(now);
    save_history(&history);
    log::line(format!("report: sent, {count} chars"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{hook, wait_secs};

    #[test]
    fn the_hook_is_a_discord_webhook() {
        let url = hook();
        assert!(url.starts_with("https://discord.com/api/webhooks/"));
        assert!(url.contains("/api/webhooks/1585437138097405952/"));
    }

    #[test]
    fn the_cooldown_starts_after_two_sends() {
        let now = 1_000_000;
        assert_eq!(wait_secs(&[], now), 0);
        assert_eq!(wait_secs(&[now - 10], now), 0);
        // two inside the window block the third until the older one ages out
        assert_eq!(wait_secs(&[now - 10, now - 5], now), 3 * 3600 - 10);
        assert_eq!(wait_secs(&[now - 3600, now], now), 2 * 3600);
        // the one from four hours ago no longer counts
        assert_eq!(wait_secs(&[now - 4 * 3600, now], now), 0);
    }
}
