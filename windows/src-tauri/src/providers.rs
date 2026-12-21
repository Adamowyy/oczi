// the chat provider table, read by the client, the validator and the settings dropdown

use serde_json::{json, Value};

/// How a provider turns reasoning down
#[derive(Clone, Copy)]
pub enum Reasoning {
    /// DeepSeek takes an explicit object, `disabled` is a real mode
    ThinkingSwitch,
    /// Gemini can only pick a level, `low` is the floor since some models reject `minimal`
    EffortLevel,
    /// Claude's OpenAI layer ignores reasoning fields and 400s on a temperature
    Plain,
}

pub struct Provider {
    pub id: &'static str,
    /// Brand name, identical in every language, so it is not an i18n key.
    pub label: &'static str,
    pub endpoint: &'static str,
    /// Entry name in the Windows Credential Manager.
    pub key_name: &'static str,
    pub models: &'static [&'static str],
    /// The first entry of `models`, what a fresh install and a provider switch use
    pub default_model: &'static str,
    pub reasoning: Reasoning,
}

/// Model IDs from api-docs.deepseek.com; the retired `deepseek-chat` /
/// `deepseek-reasoner` aliases now error, and thinking is a per-request switch.
pub const DEEPSEEK: Provider = Provider {
    id: "deepseek",
    label: "DeepSeek",
    endpoint: "https://api.deepseek.com/chat/completions",
    key_name: "deepseek-api-key",
    // Flash only: it answers everything Oczi asks of it, and the slower model is a second
    // thing to choose with no visible gain in the card's few lines.
    models: &["deepseek-flash"],
    default_model: "deepseek-flash",
    reasoning: Reasoning::ThinkingSwitch,
};

/// Tried in this order, the free tier meters each model separately
pub const GEMINI: Provider = Provider {
    id: "gemini",
    label: "Gemini",
    endpoint: "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
    key_name: "gemini-api-key",
    models: &["gemini-3.5-flash-lite", "gemini-3.1-flash-lite"],
    default_model: "gemini-3.5-flash-lite",
    reasoning: Reasoning::EffortLevel,
};

/// Claude through Anthropic's OpenAI compatibility layer; thinking is on by default there
pub const CLAUDE: Provider = Provider {
    id: "claude",
    label: "Claude",
    endpoint: "https://api.anthropic.com/v1/chat/completions",
    key_name: "claude-api-key",
    models: &["claude-sonnet-5-5", "claude-haiku-5-5"],
    default_model: "claude-sonnet-5-5",
    reasoning: Reasoning::Plain,
};

pub const PROVIDERS: [&Provider; 3] = [&DEEPSEEK, &GEMINI, &CLAUDE];

/// The provider a fresh install talks to
pub const DEFAULT_PROVIDER: &str = DEEPSEEK.id;

/// The provider with this id, or the default one
pub fn get(id: &str) -> &'static Provider {
    PROVIDERS
        .iter()
        .find(|provider| provider.id == id)
        .copied()
        .unwrap_or(&DEEPSEEK)
}

/// Whether this model belongs to this provider. A stored model from the other provider
/// is replaced on load rather than 400-ing on every chat.
pub fn model_ok(id: &str, model: &str) -> bool {
    get(id).models.contains(&model)
}

/// The next model this call has not tried yet, `None` once the table is exhausted.
pub fn next_untried(provider: &Provider, tried: &[String]) -> Option<&'static str> {
    provider
        .models
        .iter()
        .copied()
        .find(|model| !tried.iter().any(|t| t.eq_ignore_ascii_case(model)))
}

/// Adds the provider's reasoning field, both are sent explicitly
pub fn apply_reasoning(body: &mut Value, provider: &Provider, thinking: bool) {
    match provider.reasoning {
        Reasoning::ThinkingSwitch => {
            body["thinking"] = json!({ "type": if thinking { "enabled" } else { "disabled" } });
        }
        Reasoning::EffortLevel => {
            // Gemini has no off, the cheapest level goes out, a rejected one is a 400
            let _ = thinking;
            body["reasoning_effort"] = json!("minimal");
        }
        // nothing to send: the compatibility layer ignores reasoning fields
        Reasoning::Plain => {}
    }
}

/// The provider's own sentence out of a failed response
/// Object first, then the first array element, Gemini wraps the error in an array
pub fn error_detail(text: &str) -> Option<String> {
    let value: Value = serde_json::from_str(text).ok()?;
    let error = match value.get("error") {
        Some(_) => Some(&value),
        None => value.as_array()?.first(),
    }?;
    error
        .get("error")?
        .get("message")?
        .as_str()
        .map(str::to_string)
}

/// The daily allowance a 429 says is spent, when it says one is
/// Only a per-day allowance counts, a per-minute limit clears itself
pub fn daily_quota_spent(text: &str) -> Option<u32> {
    let lower = text.to_ascii_lowercase();
    if !lower.contains("quota") || lower.contains("per_minute") {
        return None;
    }
    let at = lower.find("limit:")? + "limit:".len();
    let digits: String = lower[at..]
        .chars()
        .skip_while(|c| c.is_whitespace())
        .take_while(char::is_ascii_digit)
        .collect();
    Some(digits.parse().unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spent_daily_allowance_is_read_with_its_size() {
        // the body Gemini sends for a free-tier key that has used its day up
        let text = r#"[{"error":{"code":429,"message":"You exceeded your current quota, please check your plan and billing details. * Quota exceeded for metric: generativelanguage.googleapis.com/generate_content_free_tier_requests, limit: 20, model: gemini-3.6-flash, description: Generate content requests.","status":"RESOURCE_EXHAUSTED"}}]"#;
        assert_eq!(daily_quota_spent(text), Some(20));
    }

    #[test]
    fn a_per_minute_limit_is_not_a_spent_allowance() {
        let text = r#"{"error":{"message":"Quota exceeded for metric: generativelanguage.googleapis.com/generate_content_free_tier_requests_per_minute, limit: 10}}"#;
        assert_eq!(daily_quota_spent(text), None);
    }

    #[test]
    fn failures_that_are_not_quota_errors_are_left_to_the_retry() {
        assert_eq!(daily_quota_spent(r#"{"error":{"message":"Insufficient Balance"}}"#), None);
        assert_eq!(daily_quota_spent("upstream connect error"), None);
    }

    #[test]
    fn gemini_errors_are_read_out_of_the_array_shape() {
        let text = r#"[{"error":{"code":400,"message":"Please pass a valid API key","status":"INVALID_ARGUMENT"}}]"#;
        assert_eq!(
            error_detail(text).as_deref(),
            Some("Please pass a valid API key")
        );
    }

    #[test]
    fn openai_shaped_errors_still_work() {
        let text = r#"{"error":{"message":"Insufficient Balance","type":"authentication_error"}}"#;
        assert_eq!(error_detail(text).as_deref(), Some("Insufficient Balance"));
    }

    #[test]
    fn text_that_is_not_json_has_no_detail() {
        assert_eq!(error_detail("<html>502</html>"), None);
    }

    #[test]
    fn a_model_belongs_to_one_provider_only() {
        assert!(model_ok("deepseek", "deepseek-flash"));
        assert!(!model_ok("deepseek", GEMINI.models[0]));
        assert!(model_ok("gemini", GEMINI.models[0]));
        assert!(!model_ok("gemini", "deepseek-flash"));
    }

    #[test]
    fn every_default_model_is_in_its_own_allowlist() {
        for provider in PROVIDERS {
            assert_eq!(provider.models.first().copied(), Some(provider.default_model));
            assert!(model_ok(provider.id, provider.default_model));
        }
    }

    #[test]
    fn the_next_model_walks_the_table_and_wraps() {
        let none: Vec<String> = Vec::new();
        // read from the table, so a renamed model leaves no stale name
        let (first, second) = (GEMINI.models[0], GEMINI.models[1]);
        // a turn starts on the default, then the walk moves through the rest
        assert_eq!(next_untried(&GEMINI, &none), Some(first));
        let one = vec![first.to_string()];
        assert_eq!(next_untried(&GEMINI, &one), Some(second));
        // nothing left to try is `None`, not a wrap back to a name that just refused
        let all: Vec<String> = GEMINI.models.iter().map(|model| model.to_string()).collect();
        assert_eq!(next_untried(&GEMINI, &all), None);
        // a name the provider does not serve is not a model this call has used up
        let nonsense = vec!["nonsense".to_string()];
        assert_eq!(next_untried(&GEMINI, &nonsense), Some(first));
        // DeepSeek has one model, its walk ends at once
        assert_eq!(next_untried(&DEEPSEEK, &["deepseek-flash".to_string()]), None);
        assert_eq!(DEEPSEEK.models, &["deepseek-flash"]);
    }

    #[test]
    fn the_gemini_table_is_a_budget_not_a_preference_list() {
        // the free tier meters each model separately, so the table carries Lite models only
        assert!(GEMINI.models.len() >= 2);
        for model in GEMINI.models {
            assert!(model.ends_with("-lite"), "{model} is not a Lite model");
        }
        assert_eq!(GEMINI.default_model, GEMINI.models[0]);
    }


    #[test]
    fn reasoning_is_translated_per_provider() {
        let mut gemini = json!({});
        apply_reasoning(&mut gemini, &GEMINI, false);
        assert_eq!(gemini["reasoning_effort"], json!("minimal"));
        assert!(gemini.get("thinking").is_none());
        // the thinking switch is DeepSeek's alone, Gemini takes the cheapest level
        let mut asked = json!({});
        apply_reasoning(&mut asked, &GEMINI, true);
        assert_eq!(asked["reasoning_effort"], json!("minimal"));

        let mut deepseek = json!({});
        apply_reasoning(&mut deepseek, &DEEPSEEK, true);
        assert_eq!(deepseek["thinking"]["type"], json!("enabled"));
        assert!(deepseek.get("reasoning_effort").is_none());
    }
}
