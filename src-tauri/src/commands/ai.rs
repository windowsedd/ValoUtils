use crate::ai::{self, AiFeature, AiRequest};
use serde_json::{json, Value};
fn failure(error: ai::AiError) -> Value {
    json!({"success":false,"error":error.to_string(),"code":error.code()})
}
/// The first JSON object in a model reply (models sometimes add fences or prose).
fn json_object(text: &str) -> Option<Value> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    (end > start).then(|| serde_json::from_str(&text[start..=end]).ok()).flatten()
}

/// Generates a crosshair from a description with the configured AI provider
/// (`args: [description]`): `{ success, code, name, settings }`. The model
/// only describes settings; the code is built and clamped by ValoUtils.
#[tauri::command]
pub async fn ai_crosshair_generate(args: Vec<Value>) -> Value {
    let Some(description) = args
        .first()
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty() && text.chars().count() <= 500)
    else {
        return json!({"success":false,"error":"Describe the crosshair (up to 500 characters).","code":"invalidInput"});
    };
    let prompt = ai::prompts::crosshair_request(description);
    match ai::complete(AiRequest {
        feature: AiFeature::General,
        system: ai::prompts::CROSSHAIR_DESIGNER,
        prompt: &prompt,
        max_tokens: 500,
        timeout: ai::REQUEST_TIMEOUT,
    })
    .await
    {
        Ok(text) => match json_object(&text) {
            Some(spec) => {
                let (code, settings) = crate::crosshair_code::code_from_spec(&spec);
                let name = spec
                    .get("name")
                    .and_then(Value::as_str)
                    .map(|name| name.chars().take(24).collect::<String>());
                json!({"success": true, "code": code, "name": name, "settings": settings})
            }
            None => json!({"success":false,"error":"The AI reply wasn't crosshair settings. Try rewording.","code":"emptyResponse"}),
        },
        Err(error) => failure(error),
    }
}

#[tauri::command]
pub async fn ai_models(provider: Value, settings: Value) -> Value {
    let id = provider.as_str().unwrap_or("none");
    let mut providers = serde_json::Map::new();
    providers.insert(id.to_string(), settings);
    let cfg = ai::AiConfig::parse(&provider, &Value::Object(providers));
    match ai::list_models(&cfg).await {
        Ok(models) => json!({"success":true,"models":models}),
        Err(error) => failure(error),
    }
}
/// Sends one tiny request with the main reasoning effort and one per other level a
/// feature uses. `refusedEfforts` names the levels this model turned down.
#[tauri::command]
pub async fn ai_test() -> Value {
    const REQUEST: AiRequest<'static> = AiRequest {
        feature: AiFeature::General,
        system: "Reply with OK",
        prompt: "Reply with OK",
        max_tokens: 16,
        timeout: ai::REQUEST_TIMEOUT,
    };
    let cfg = ai::config();
    let mut refused = Vec::new();
    let text = match ai::complete_reporting_effort(&cfg, &REQUEST).await {
        Ok((text, used)) => {
            if !used {
                refused.extend(cfg.effort.map(ai::ReasoningEffort::id));
            }
            text
        }
        Err(error) => return failure(error),
    };
    let mut others = tokio::task::JoinSet::new();
    for effort in cfg.other_efforts() {
        let cfg = cfg.with_effort(Some(effort));
        others.spawn(async move { (effort, ai::complete_reporting_effort(&cfg, &REQUEST).await) });
    }
    while let Some(Ok((effort, reply))) = others.join_next().await {
        match reply {
            Ok((_, true)) => {}
            Ok((_, false)) => refused.push(effort.id()),
            Err(error) => return failure(error),
        }
    }
    json!({"success":true,"provider":cfg.provider.map(|p| p.id()),"model":cfg.model,"text":text,"refusedEfforts":refused})
}

/// The app language to answer in, from the second argument.
fn reply_language(args: &[Value]) -> &'static str {
    match args.get(1).and_then(Value::as_str) {
        Some("Korean") => "Korean",
        Some("Traditional Chinese") => "Traditional Chinese",
        _ => "English",
    }
}

/// Summarizes one saved match chat and explains its slang and foreign phrases.
/// `args: [transcript, language]`; the transcript names players only by side
/// and agent (`src/pages/chat/chat-summary.ts`).
#[tauri::command]
pub async fn ai_chat_summarize(args: Vec<Value>) -> Value {
    let Some(transcript) = args
        .first()
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty() && s.chars().count() <= 20_000)
    else {
        return json!({"success":false,"error":"Invalid chat transcript (maximum 20,000 characters).","code":"invalidInput"});
    };
    let system = ai::prompts::CHAT_SUMMARY.replace("{language}", reply_language(&args));
    let prompt = ai::prompts::chat_summary_request(transcript);
    match ai::complete(AiRequest {
        feature: AiFeature::Summary,
        system: &system,
        prompt: &prompt,
        // About 500 words, with room for languages that take more tokens per word
        // and for compatible models that think without being asked.
        max_tokens: 4_000,
        timeout: ai::REQUEST_TIMEOUT * 2,
    })
    .await
    {
        Ok(text) => json!({"success":true,"text":text}),
        Err(error) => failure(error),
    }
}

#[tauri::command]
pub async fn ai_match_analyze(args: Vec<Value>) -> Value {
    let Some(context) = args
        .first()
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty() && s.chars().count() <= 20_000)
    else {
        return json!({"success":false,"error":"Invalid match context (maximum 20,000 characters).","code":"invalidInput"});
    };
    let system = ai::prompts::MATCH_COACH.replace("{language}", reply_language(&args));
    let prompt = ai::prompts::match_request(context);
    match ai::complete(AiRequest {
        feature: AiFeature::Summary,
        system: &system,
        prompt: &prompt,
        max_tokens: 900,
        timeout: ai::REQUEST_TIMEOUT,
    })
    .await
    {
        Ok(text) => json!({"success":true,"text":text}),
        Err(error) => failure(error),
    }
}

#[cfg(test)]
mod crosshair_tests {
    use super::*;

    #[test]
    fn finds_the_json_object_inside_a_fenced_reply() {
        let reply = "Sure!\n```json\n{ \"color\": \"cyan\", \"centerDot\": true }\n```";
        assert_eq!(json_object(reply).unwrap()["color"], "cyan");
        assert!(json_object("no json here").is_none());
    }
}
