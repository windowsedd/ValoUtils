use serde::Deserialize;
use serde_json::Value;
use std::sync::OnceLock;

#[derive(Debug, Deserialize)]
struct LanguageEntry {
    provider: String,
    #[serde(rename = "canonicalId")]
    canonical_id: String,
    code: String,
    #[serde(rename = "englishName")]
    english_name: String,
    source: bool,
    target: bool,
}

pub struct TranslationResult {
    pub text: String,
    pub source_language: String,
    pub target_language: String,
}

fn language_catalog() -> &'static Vec<LanguageEntry> {
    static CATALOG: OnceLock<Vec<LanguageEntry>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("../../src/data/translation-languages.json"))
            .expect("translation language catalog must be valid JSON")
    })
}

fn catalog_provider(provider: &str) -> &str {
    if provider == "ai" {
        "google"
    } else {
        provider
    }
}

fn normalize_language(provider: &str, role: &str, code: &str) -> Result<String, String> {
    if role == "source" && code.eq_ignore_ascii_case("auto") {
        return Ok("auto".into());
    }
    language_catalog()
        .iter()
        .find(|entry| {
            entry.provider == catalog_provider(provider)
                && entry.code.eq_ignore_ascii_case(code)
                && match role {
                    "source" => entry.source,
                    "target" => entry.target,
                    _ => false,
                }
        })
        .map(|entry| entry.code.clone())
        .ok_or_else(|| format!("Unsupported {role} language '{code}' for {provider}."))
}

/// Resolves a human-typed target language to a provider code.
///
/// The `.send {channel} {language} {message}` command is typed by a player
/// mid-match, so it accepts the English name (`german`, `Brazilian Portuguese`)
/// as well as the code (`de`, `pt-BR`, `ko-KR`). Matching is case- and
/// separator-insensitive because nobody types `pt-BR` correctly under fire.
/// Regioned BCP-47 tags fall back to the primary subtag when the catalog
/// only lists the language (`ko-KR` → `ko`); exact codes still win (`zh-TW`).
pub fn resolve_target_language(provider: &str, input: &str) -> Option<String> {
    let wanted = fold_language_key(input);
    if wanted.is_empty() {
        return None;
    }
    if let Some(code) = match_provider_target(provider, &wanted) {
        return Some(code);
    }
    // Valorant shards and ISO country codes (`kr`, `jp`) are not ISO 639.
    // Players type those mid-match; without this they fall through to the
    // Settings language and the token stays in the message.
    if let Some(alias) = language_alias(&wanted) {
        if alias != wanted {
            if let Some(code) = resolve_target_language(provider, alias) {
                return Some(code);
            }
        }
    }
    // `zh_tw` is Google's `zh-TW` and DeepL's `zh-HANT`. If the typed token
    // only exists on the other provider, map through the shared canonical id.
    if let Some(matched) = language_catalog().iter().find(|entry| {
        fold_language_key(&entry.code) == wanted || fold_language_key(&entry.english_name) == wanted
    }) {
        if let Some(code) = match_provider_canonical(provider, &matched.canonical_id) {
            return Some(code);
        }
    }
    let primary = fold_language_key(primary_language_subtag(input)?);
    if primary.is_empty() || primary == wanted {
        return None;
    }
    match_provider_target(provider, &primary).or_else(|| {
        language_catalog()
            .iter()
            .find(|entry| {
                fold_language_key(&entry.code) == primary
                    || fold_language_key(&entry.english_name) == primary
            })
            .and_then(|matched| match_provider_canonical(provider, &matched.canonical_id))
    })
}

/// Country / shard spellings that are not a catalog language code.
///
/// Catalog codes win first (`uk` is Ukrainian, `br` is Breton, `ar` is Arabic).
/// This only runs after that miss, so country letters that collide with a
/// language stay as the language.
fn language_alias(wanted: &str) -> Option<&'static str> {
    Some(match wanted {
        "kr" | "kor" => "ko",
        "jp" | "jpn" => "ja",
        "tw" | "twn" | "hk" | "mo" => "zh-TW",
        "cn" | "chn" => "zh-CN",
        "us" | "usa" | "gb" | "au" | "nz" | "ph" | "ng" | "ke" | "za" | "gh" | "jm" | "tt"
        | "bz" | "gy" | "na" | "zm" | "zw" | "ug" | "bw" | "lr" | "sl" | "gm" | "mw" | "sz"
        | "fj" | "pg" | "sb" | "to" | "ws" => "en",
        "mx" | "cl" | "pe" | "ec" | "gt" | "hn" | "ni" | "cr" | "pa" | "do" | "cu" | "uy"
        | "ve" | "bo" | "py" => "es",
        "at" | "ch" => "de",
        "vn" => "vi",
        "ua" => "uk",
        "gr" | "cy" => "el",
        "cz" => "cs",
        "se" => "sv",
        "dk" => "da",
        "il" => "he",
        "ir" => "fa",
        "pk" => "ur",
        "bd" => "bn",
        "in" => "hi",
        "kh" => "km",
        "mm" => "my",
        "ae" | "eg" | "iq" | "jo" | "kw" | "lb" | "ly" | "ma" | "om" | "qa" | "sy" | "ye"
        | "bh" | "dz" | "tn" | "sd" => "ar",
        "ao" | "mz" | "tl" | "gw" => "pt",
        "be" => "nl",
        "al" => "sq",
        "am" => "hy",
        "az" => "az",
        "ba" => "bs",
        "ge" => "ka",
        "is" => "is",
        "kz" => "kk",
        "lk" => "si",
        "lt" => "lt",
        "lv" => "lv",
        "mk" => "mk",
        "rs" | "me" => "sr",
        "si" => "sl",
        "ee" => "et",
        "ie" => "ga",
        "np" => "ne",
        "af" => "ps",
        "et" => "am",
        "er" => "ti",
        "kg" => "ky",
        "tj" => "tg",
        "tm" => "tk",
        "uz" => "uz",
        "mn" => "mn",
        "cd" | "ci" | "cm" | "ga" | "gn" | "ml" | "ne" | "sn" | "tg" | "bj" | "bf" | "td"
        | "cg" | "re" | "mc" | "lu" => "fr",
        _ => return None,
    })
}

/// First subtag of a BCP-47-shaped token (`ko-KR`, `zh_Hant_TW`).
///
/// Rejects hyphenated English (`in-game`, `no-scope`) so those stay message
/// text instead of becoming a language.
fn primary_language_subtag(input: &str) -> Option<&str> {
    let input = input.trim();
    let mut parts = input.split(['-', '_', '/']);
    let primary = parts.next()?;
    if !is_ascii_alpha_len(primary, 2, 3) {
        return None;
    }
    let rest: Vec<&str> = parts.filter(|part| !part.is_empty()).collect();
    if rest.is_empty() {
        return None;
    }
    if !rest
        .iter()
        .all(|part| is_script_subtag(part) || is_region_subtag(part))
    {
        return None;
    }
    Some(primary)
}

fn is_ascii_alpha_len(value: &str, min: usize, max: usize) -> bool {
    let len = value.len();
    (min..=max).contains(&len) && value.bytes().all(|b| b.is_ascii_alphabetic())
}

fn is_script_subtag(value: &str) -> bool {
    is_ascii_alpha_len(value, 4, 4)
}

fn is_region_subtag(value: &str) -> bool {
    let len = value.len();
    (len == 2 && value.bytes().all(|b| b.is_ascii_alphabetic()))
        || (len == 3 && value.bytes().all(|b| b.is_ascii_digit()))
}

fn match_provider_target(provider: &str, wanted: &str) -> Option<String> {
    language_catalog()
        .iter()
        .find(|entry| {
            entry.provider == catalog_provider(provider)
                && entry.target
                && (fold_language_key(&entry.code) == wanted
                    || fold_language_key(&entry.english_name) == wanted)
        })
        .map(|entry| entry.code.clone())
}

fn match_provider_canonical(provider: &str, canonical_id: &str) -> Option<String> {
    language_catalog()
        .iter()
        .find(|entry| {
            entry.provider == catalog_provider(provider)
                && entry.target
                && entry.canonical_id.eq_ignore_ascii_case(canonical_id)
        })
        .map(|entry| entry.code.clone())
}

/// Lowercases and drops separators so `pt-BR`, `pt br` and `ptbr` all agree,
/// as do `Chinese (Traditional)` and `chinese traditional`.
fn fold_language_key(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn google_query(text: &str, source: &str, target: &str) -> Vec<(&'static str, String)> {
    vec![
        ("client", "gtx".into()),
        ("sl", source.into()),
        ("tl", target.into()),
        ("dt", "t".into()),
        ("q", text.into()),
    ]
}

fn deepl_form(text: &str, source: &str, target: &str) -> Vec<(&'static str, String)> {
    let mut form = vec![("text", text.into()), ("target_lang", target.into())];
    if source != "auto" {
        form.push(("source_lang", source.into()));
    }
    form
}

/// Mirrors electron/util/translate.ts, minus the unofficial
/// `google-translate-api` npm path — standardized on the raw Google web
/// endpoint it already used as its fallback (per migration decision).
pub async fn translate_text(
    text: &str,
    provider: &str,
    source_language: &str,
    target_language: &str,
    deepl_api_key: &str,
) -> Result<TranslationResult, String> {
    if provider != "google" && provider != "deepl" && provider != "ai" {
        return Err(format!("Unsupported translation provider '{provider}'."));
    }
    let source = if source_language.trim().is_empty() {
        "auto"
    } else {
        source_language.trim()
    };
    let target = if target_language.trim().is_empty() {
        if provider == "deepl" {
            "en-US"
        } else {
            "en"
        }
    } else {
        target_language.trim()
    };
    let source = normalize_language(provider, "source", source)?;
    let target = normalize_language(provider, "target", target)?;
    if text.trim().is_empty() {
        return Ok(TranslationResult {
            text: String::new(),
            source_language: source,
            target_language: target,
        });
    }

    let (translated_text, detected_source) = if provider == "ai" {
        if !crate::ai::is_configured() {
            return Err(crate::ai::AiError::NotConfigured.to_string());
        }
        let prompt = crate::ai::prompts::translate_request(
            google_language_name(&target).unwrap_or(target.as_str()),
            google_language_name(&source).filter(|_| source != "auto"),
            text,
        );
        let translated = crate::ai::complete(crate::ai::AiRequest {
            feature: crate::ai::AiFeature::Translation,
            system: crate::ai::prompts::TRANSLATE,
            prompt: &prompt,
            max_tokens: (text.len().saturating_mul(2).saturating_add(64)).min(1024) as u32,
            timeout: crate::ai::REQUEST_TIMEOUT,
        })
        .await
        .map_err(|e| e.to_string())?;
        (translated, source.clone())
    } else if provider == "deepl" {
        if deepl_api_key.trim().is_empty() {
            return Err("DeepL API key is required.".into());
        }
        let body = deepl_request(&deepl_form(text, &source, &target), deepl_api_key).await?;
        let (text, detected) = deepl_translation_from_body(&body)?;
        (
            text,
            detected
                .map(|code| normalize_detected_language(&code))
                .filter(|code| !code.is_empty())
                .unwrap_or(source),
        )
    } else {
        let (text, detected) = translate_with_google_web(text, &source, &target).await?;
        (
            text,
            detected
                .map(|code| normalize_detected_language(&code))
                .filter(|code| !code.is_empty())
                .unwrap_or(source),
        )
    };

    Ok(TranslationResult {
        text: translated_text,
        source_language: detected_source,
        target_language: target,
    })
}

/// Most lines one [`translate_lines`] call takes; DeepL allows 50 texts per request.
pub const MAX_LINES: usize = 40;
/// Keeps a group's text well inside the length of a request address.
const GOOGLE_GROUP_CHARS: usize = 1_200;

/// Translates several chat lines, each in its own detected language. A line that
/// couldn't be translated is `None`; an error means none could.
pub async fn translate_lines(
    lines: &[String],
    provider: &str,
    source_language: &str,
    target_language: &str,
    deepl_api_key: &str,
) -> Result<Vec<Option<String>>, String> {
    if lines.is_empty() {
        return Ok(Vec::new());
    }
    if lines.len() > MAX_LINES {
        return Err(format!("At most {MAX_LINES} lines can be translated at once."));
    }
    let language = |role: &str, value: &str, fallback: &str| {
        let value = value.trim();
        normalize_language(provider, role, if value.is_empty() { fallback } else { value })
    };
    match provider {
        "google" => {
            // Checked once here rather than failing line by line.
            language("source", source_language, "auto")?;
            language("target", target_language, "en")?;
            translate_lines_with_google(lines, source_language, target_language).await
        }
        "deepl" => {
            if deepl_api_key.trim().is_empty() {
                return Err("DeepL API key is required.".into());
            }
            let source = language("source", source_language, "auto")?;
            let target = language("target", target_language, "en-US")?;
            let mut form: Vec<(&str, String)> = lines.iter().map(|line| ("text", line.clone())).collect();
            form.extend(deepl_form("", &source, &target).into_iter().filter(|(key, _)| *key != "text"));
            let body = deepl_request(&form, deepl_api_key).await?;
            deepl_lines_from_body(&body, lines.len())
        }
        "ai" => {
            let source = language("source", source_language, "auto")?;
            let target = language("target", target_language, "en")?;
            let prompt = crate::ai::prompts::translate_lines_request(
                google_language_name(&target).unwrap_or(target.as_str()),
                google_language_name(&source).filter(|_| source != "auto"),
                lines,
            );
            let size: usize = lines.iter().map(|line| line.len() + 16).sum();
            let reply = crate::ai::complete(crate::ai::AiRequest {
                feature: crate::ai::AiFeature::Translation,
                system: crate::ai::prompts::TRANSLATE_LINES,
                prompt: &prompt,
                max_tokens: size.saturating_mul(2).clamp(256, 8_000) as u32,
                timeout: crate::ai::REQUEST_TIMEOUT * 2,
            })
            .await
            .map_err(|error| error.to_string())?;
            numbered_lines_from_reply(&reply, lines.len())
        }
        _ => Err(format!("Unsupported translation provider '{provider}'.")),
    }
}

/// The writing system a line is mostly in, by its first telling letter.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Script {
    Han,
    Kana,
    Hangul,
    Latin,
    Other,
}

fn script_of(line: &str) -> Script {
    let script = |c: char| match c {
        '\u{3040}'..='\u{30ff}' => Script::Kana,
        '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}' | '\u{ac00}'..='\u{d7af}' => Script::Hangul,
        '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' => Script::Han,
        c if (c as u32) < 0x250 => Script::Latin,
        _ => Script::Other,
    };
    let scripts: Vec<Script> = line.chars().filter(|c| c.is_alphabetic()).map(script).collect();
    // Kana marks Japanese even among kanji, and Chinese or Korean lines often mix in English.
    [Script::Kana, Script::Hangul, Script::Han, Script::Other]
        .into_iter()
        .find(|script| scripts.contains(script))
        .unwrap_or(Script::Latin)
}

/// Line numbers grouped so each group fits one Google request. Google detects one
/// language per request, so scripts are kept apart.
fn google_groups(lines: &[String]) -> Vec<Vec<usize>> {
    let mut groups: Vec<(Script, usize, Vec<usize>)> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let (script, size) = (script_of(line), line.chars().count() + 1);
        match groups.iter_mut().rev().find(|(kind, ..)| *kind == script) {
            Some((_, total, group)) if *total + size <= GOOGLE_GROUP_CHARS => {
                *total += size;
                group.push(index);
            }
            _ => groups.push((script, size, vec![index])),
        }
    }
    groups.into_iter().map(|(.., group)| group).collect()
}

/// Google's web endpoint limits how often it may be asked, so lines are sent
/// together, one request at a time, and the first refusal ends the batch.
async fn translate_lines_with_google(lines: &[String], source: &str, target: &str) -> Result<Vec<Option<String>>, String> {
    let mut translated = vec![None; lines.len()];
    let mut groups = google_groups(lines);
    groups.reverse();
    while let Some(group) = groups.pop() {
        // A line break inside a message would shift every line after it.
        let text = group
            .iter()
            .map(|&index| lines[index].split_whitespace().collect::<Vec<_>>().join(" "))
            .collect::<Vec<_>>()
            .join("\n");
        let reply = match translate_text(&text, "google", source, target, "").await {
            Ok(result) => result.text,
            Err(error) if translated.iter().all(Option::is_none) => return Err(error),
            Err(_) => break,
        };
        let parts: Vec<&str> = reply.split('\n').collect();
        if parts.len() == group.len() {
            for (index, part) in group.into_iter().zip(parts) {
                translated[index] = Some(part.trim().to_string()).filter(|part| !part.is_empty());
            }
        } else if group.len() > 1 {
            // Google merged or split lines: ask again in halves.
            let (first, second) = group.split_at(group.len() / 2);
            groups.push(second.to_vec());
            groups.push(first.to_vec());
        } else {
            translated[group[0]] = Some(parts.join(" "));
        }
    }
    Ok(translated)
}

fn deepl_lines_from_body(body: &Value, count: usize) -> Result<Vec<Option<String>>, String> {
    let translations = body
        .get("translations")
        .and_then(Value::as_array)
        .filter(|translations| translations.len() == count)
        .ok_or("DeepL translation returned no text.")?;
    Ok(translations
        .iter()
        .map(|entry| entry.get("text").and_then(Value::as_str).filter(|text| !text.is_empty()).map(str::to_string))
        .collect())
}

/// Reads the numbered JSON object an AI replied with, tolerating a code fence and
/// lines it left out.
fn numbered_lines_from_reply(reply: &str, count: usize) -> Result<Vec<Option<String>>, String> {
    const UNREADABLE: &str = "The AI provider didn't return a usable translation. Try again.";
    let object: Value = reply
        .find('{')
        .zip(reply.rfind('}'))
        .and_then(|(start, end)| reply.get(start..=end))
        .and_then(|object| serde_json::from_str(object).ok())
        .ok_or(UNREADABLE)?;
    let lines: Vec<Option<String>> = (1..=count)
        .map(|number| {
            object
                .get(number.to_string())
                .and_then(Value::as_str)
                .map(|line| line.trim().to_string())
                .filter(|line| !line.is_empty())
        })
        .collect();
    if lines.iter().all(Option::is_none) {
        return Err(UNREADABLE.into());
    }
    Ok(lines)
}

/// English name of a Google language code, as the AI prompts name languages.
fn google_language_name(code: &str) -> Option<&'static str> {
    language_catalog()
        .iter()
        .find(|entry| entry.provider == "google" && entry.code == code)
        .map(|entry| entry.english_name.as_str())
}

async fn deepl_request(form: &[(&str, String)], api_key: &str) -> Result<Value, String> {
    let endpoint = if api_key.ends_with(":fx") {
        "https://api-free.deepl.com/v2/translate"
    } else {
        "https://api.deepl.com/v2/translate"
    };
    let response = reqwest::Client::new()
        .post(endpoint)
        .header("Authorization", format!("DeepL-Auth-Key {api_key}"))
        .form(form)
        .send()
        .await
        .map_err(|_| translation_failed())?;
    json_from_response(response).await
}

fn google_translation_from_body(body: &Value) -> Result<(String, Option<String>), String> {
    let translated: String = body
        .get(0)
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|part| part.get(0).and_then(|v| v.as_str()))
        .collect();
    if translated.is_empty() {
        return Err("Google translation returned no text.".into());
    }
    let detected = body
        .get(2)
        .and_then(Value::as_str)
        .filter(|code| !code.is_empty())
        .map(str::to_string);
    Ok((translated, detected))
}

fn deepl_translation_from_body(body: &Value) -> Result<(String, Option<String>), String> {
    let translated = body
        .pointer("/translations/0/text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if translated.is_empty() {
        return Err("DeepL translation returned no text.".into());
    }
    let detected = body
        .pointer("/translations/0/detected_source_language")
        .and_then(Value::as_str)
        .filter(|code| !code.is_empty())
        .map(str::to_string);
    Ok((translated, detected))
}

fn normalize_detected_language(code: &str) -> String {
    let code = code.trim();
    if code.is_empty() {
        return String::new();
    }
    let mut parts = code.split(['-', '_']);
    let primary = parts.next().unwrap_or("").to_ascii_lowercase();
    match parts.next() {
        Some(region) if !region.is_empty() => {
            format!("{primary}-{}", region.to_ascii_uppercase())
        }
        _ => primary,
    }
}

const TRANSLATION_FAILED: &str = "Translation failed.";
const TRANSLATOR_BUSY: &str =
    "The translator is refusing requests for now. Try again later or pick another one in Settings.";

fn translation_failed() -> String {
    TRANSLATION_FAILED.into()
}

fn json_from_http_body(status: reqwest::StatusCode, raw: &str) -> Result<Value, String> {
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(TRANSLATOR_BUSY.into());
    }
    if !status.is_success() {
        return Err(translation_failed());
    }
    serde_json::from_str(raw).map_err(|_| translation_failed())
}

async fn json_from_response(response: reqwest::Response) -> Result<Value, String> {
    let status = response.status();
    let raw = response.text().await.map_err(|_| translation_failed())?;
    json_from_http_body(status, &raw)
}

async fn translate_with_google_web(
    text: &str,
    source_language: &str,
    target_language: &str,
) -> Result<(String, Option<String>), String> {
    let client = reqwest::Client::new();
    let response = client
        .get("https://translate.googleapis.com/translate_a/single")
        .header(
            "User-Agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36",
        )
        .query(&google_query(text, source_language, target_language))
        .send()
        .await
        .map_err(|_| translation_failed())?;
    let body = json_from_response(response).await?;
    google_translation_from_body(&body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_lines_are_matched_by_number_and_missing_ones_stay_empty() {
        let reply = "```json\n{\"2\": \"gg\", \"1\": \" hello \", \"3\": \"\"}\n```";
        assert_eq!(
            numbered_lines_from_reply(reply, 4).unwrap(),
            vec![Some("hello".into()), Some("gg".into()), None, None]
        );
        assert!(numbered_lines_from_reply("Sorry, I can't.", 2).is_err());
        assert!(numbered_lines_from_reply("{\"9\": \"x\"}", 2).is_err());
        assert!(numbered_lines_from_reply("} {", 1).is_err());
    }

    #[tokio::test]
    #[ignore = "calls Google's live translation endpoint"]
    async fn google_translates_mixed_languages_line_by_line_in_order() {
        // "Good morning", "nice shot", "good morning" and "thank you" in Chinese, English and Korean.
        let lines = ["\u{65e9}\u{5b89}", "nice shot", "\u{c88b}\u{c740} \u{c544}\u{ce68}", "\u{8b1d}\u{8b1d}\u{4f60}"].map(String::from);
        let translated = translate_lines(&lines, "google", "auto", "en", "").await.unwrap();
        let translated: Vec<String> = translated.into_iter().flatten().map(|line| line.to_lowercase()).collect();
        assert_eq!(translated.len(), 4, "{translated:?}");
        assert!(translated[0].contains("morning") && translated[2].contains("morning"), "{translated:?}");
        assert!(translated[1].contains("shot") && translated[3].contains("thank"), "{translated:?}");
    }

    #[test]
    fn google_lines_are_grouped_by_script_in_few_requests() {
        let han = "\u{592a}\u{626f}\u{4e86}";
        let lines = [han, "gg", "\u{c548}\u{b155}", "lol ok", "ff \u{5427}", "\u{304b}\u{3063}\u{3053}\u{3044}\u{4e00}"].map(String::from);
        assert_eq!(google_groups(&lines), vec![vec![0, 4], vec![1, 3], vec![2], vec![5]]);
        let long = vec!["x".repeat(700); 3];
        assert_eq!(google_groups(&long), vec![vec![0], vec![1], vec![2]]);
        assert_eq!(google_groups(&vec!["gg wp all".to_string(); MAX_LINES]).len(), 1);
    }

    #[test]
    fn a_rate_limit_says_so_instead_of_a_plain_failure() {
        let error = json_from_http_body(reqwest::StatusCode::TOO_MANY_REQUESTS, "<html>").unwrap_err();
        assert_eq!(error, TRANSLATOR_BUSY);
    }

    #[test]
    fn deepl_lines_keep_their_order_and_must_match_the_request() {
        let body = serde_json::json!({"translations":[{"text":"a"},{"text":""}]});
        assert_eq!(deepl_lines_from_body(&body, 2).unwrap(), vec![Some("a".into()), None]);
        assert!(deepl_lines_from_body(&body, 3).is_err());
    }

    #[tokio::test]
    async fn line_batches_check_their_size_and_provider_before_any_request() {
        assert_eq!(translate_lines(&[], "google", "auto", "en", "").await.unwrap(), Vec::<Option<String>>::new());
        let many = vec!["x".to_string(); MAX_LINES + 1];
        assert!(translate_lines(&many, "google", "auto", "en", "").await.is_err());
        let one = ["x".to_string()];
        assert!(translate_lines(&one, "deepl", "auto", "en-US", " ").await.is_err());
        assert!(translate_lines(&one, "nope", "auto", "en", "").await.is_err());
    }

    #[test]
    fn validates_roles_from_shared_catalog() {
        assert_eq!(
            normalize_language("google", "source", "ZH-tw").unwrap(),
            "zh-TW"
        );
        assert_eq!(
            normalize_language("google", "source", "auto").unwrap(),
            "auto"
        );
        assert!(normalize_language("deepl", "source", "en-US").is_err());
        assert_eq!(
            normalize_language("deepl", "target", "EN-us").unwrap(),
            "en-US"
        );
        assert!(normalize_language("google", "target", "auto").is_err());
        assert!(normalize_language("google", "target", "not-real").is_err());
        assert!(normalize_language("unknown", "target", "en").is_err());
    }

    #[test]
    fn target_language_accepts_english_names_and_codes_alike() {
        assert_eq!(resolve_target_language("google", "german").unwrap(), "de");
        assert_eq!(resolve_target_language("google", "German").unwrap(), "de");
        assert_eq!(resolve_target_language("google", "de").unwrap(), "de");
        assert_eq!(resolve_target_language("google", "french").unwrap(), "fr");
        assert_eq!(resolve_target_language("google", "japanese").unwrap(), "ja");
        // Separator-insensitive, so a hyphen typed as a space still resolves.
        assert_eq!(
            resolve_target_language("google", "zh tw"),
            resolve_target_language("google", "zh-TW")
        );
        assert_eq!(resolve_target_language("google", "zh_tw").unwrap(), "zh-TW");
        assert_eq!(resolve_target_language("google", "zh_cn").unwrap(), "zh-CN");
        assert_eq!(resolve_target_language("google", "zhtw").unwrap(), "zh-TW");
        assert_eq!(resolve_target_language("google", "zhcn").unwrap(), "zh-CN");
        assert_eq!(resolve_target_language("google", "zh/tw").unwrap(), "zh-TW");
        assert_eq!(resolve_target_language("google", "zh/cn").unwrap(), "zh-CN");
        // DeepL uses a different code for the same Chinese variants.
        assert_eq!(
            resolve_target_language("deepl", "zh_tw").unwrap(),
            "zh-HANT"
        );
        assert_eq!(
            resolve_target_language("deepl", "zh_cn").unwrap(),
            "zh-HANS"
        );
        assert_eq!(
            resolve_target_language("deepl", "zh-TW").unwrap(),
            "zh-HANT"
        );
    }

    #[test]
    fn target_language_accepts_regioned_bcp47_codes() {
        // Google's catalog is `ko` / `ja` / `en`, not `ko-KR`. Players still
        // type the locale they see in Windows or Valorant.
        assert_eq!(resolve_target_language("google", "ko-KR").unwrap(), "ko");
        assert_eq!(resolve_target_language("google", "ko_KR").unwrap(), "ko");
        assert_eq!(resolve_target_language("google", "ko/KR").unwrap(), "ko");
        // Valorant/Windows region codes (`KR`) are not ISO 639 (`ko`).
        assert_eq!(resolve_target_language("google", "kr").unwrap(), "ko");
        assert_eq!(resolve_target_language("google", "KR").unwrap(), "ko");
        assert_eq!(resolve_target_language("deepl", "kr").unwrap(), "ko");
        assert_eq!(resolve_target_language("google", "kor").unwrap(), "ko");
        assert_eq!(resolve_target_language("google", "jp").unwrap(), "ja");
        assert_eq!(resolve_target_language("google", "us").unwrap(), "en");
        assert_eq!(resolve_target_language("google", "gb").unwrap(), "en");
        assert_eq!(resolve_target_language("google", "mx").unwrap(), "es");
        assert_eq!(resolve_target_language("google", "vn").unwrap(), "vi");
        assert_eq!(resolve_target_language("google", "tw").unwrap(), "zh-TW");
        assert_eq!(resolve_target_language("deepl", "tw").unwrap(), "zh-HANT");
        assert_eq!(resolve_target_language("google", "cn").unwrap(), "zh-CN");
        // Catalog language codes still win over the same letters as a country.
        assert_eq!(resolve_target_language("google", "uk").unwrap(), "uk");
        assert_eq!(resolve_target_language("google", "th").unwrap(), "th");
        assert_eq!(resolve_target_language("google", "br").unwrap(), "br");
        assert_eq!(resolve_target_language("google", "ja-JP").unwrap(), "ja");
        assert_eq!(resolve_target_language("google", "en-US").unwrap(), "en");
        assert_eq!(resolve_target_language("deepl", "ko-KR").unwrap(), "ko");
        // Exact regioned codes still win over the primary subtag.
        assert_eq!(resolve_target_language("google", "zh-TW").unwrap(), "zh-TW");
        assert_eq!(resolve_target_language("deepl", "en-US").unwrap(), "en-US");
        // Hyphenated English is not a language tag.
        assert!(resolve_target_language("google", "in-game").is_none());
        assert!(resolve_target_language("google", "no-scope").is_none());
    }

    #[test]
    fn target_language_rejects_unknown_and_source_only_values() {
        assert!(resolve_target_language("google", "klingon").is_none());
        assert!(resolve_target_language("google", "").is_none());
        // `auto` is a source-side concept only; it must never be a target.
        assert!(resolve_target_language("google", "auto").is_none());
    }

    #[test]
    fn google_body_reads_text_and_detected_language() {
        let body = serde_json::json!([[["안녕", "hello", null, null, 10]], null, "en"]);
        let (text, detected) = google_translation_from_body(&body).unwrap();
        assert_eq!(text, "안녕");
        assert_eq!(detected.as_deref(), Some("en"));
    }

    #[test]
    fn deepl_body_reads_text_and_detected_language() {
        let body = serde_json::json!({
            "translations": [{
                "detected_source_language": "KO",
                "text": "hello"
            }]
        });
        let (text, detected) = deepl_translation_from_body(&body).unwrap();
        assert_eq!(text, "hello");
        assert_eq!(detected.as_deref(), Some("KO"));
    }

    #[test]
    fn detected_language_codes_are_normalized_for_display() {
        assert_eq!(normalize_detected_language("KO"), "ko");
        assert_eq!(normalize_detected_language("zh-tw"), "zh-TW");
        assert_eq!(normalize_detected_language("EN_US"), "en-US");
        assert_eq!(normalize_detected_language(""), "");
    }

    #[test]
    fn http_bodies_that_are_not_json_fail_with_a_stable_whisper() {
        assert_eq!(
            json_from_http_body(reqwest::StatusCode::OK, "<!DOCTYPE html>").unwrap_err(),
            "Translation failed."
        );
        assert_eq!(
            json_from_http_body(reqwest::StatusCode::BAD_GATEWAY, "bad gateway")
                .unwrap_err(),
            "Translation failed."
        );
        assert_eq!(
            json_from_http_body(reqwest::StatusCode::OK, "error decoding response body")
                .unwrap_err(),
            "Translation failed."
        );
        let parsed = json_from_http_body(
            reqwest::StatusCode::OK,
            r#"[[["안녕","LOL",null,null,0]],null,"en"]"#,
        )
        .unwrap();
        let (text, detected) = google_translation_from_body(&parsed).unwrap();
        assert_eq!(text, "안녕");
        assert_eq!(detected.as_deref(), Some("en"));
    }

    #[test]
    fn google_query_contains_explicit_or_auto_source() {
        let explicit = google_query("hello", "en", "zh-TW");
        assert!(explicit.contains(&("sl", "en".to_string())));
        assert!(explicit.contains(&("tl", "zh-TW".to_string())));
        let automatic = google_query("hello", "auto", "zh-TW");
        assert!(automatic.contains(&("sl", "auto".to_string())));
    }

    #[test]
    fn deepl_form_omits_auto_and_includes_explicit_source() {
        let automatic = deepl_form("hello", "auto", "en-US");
        assert!(!automatic.iter().any(|(key, _)| *key == "source_lang"));
        assert!(automatic.contains(&("target_lang", "en-US".to_string())));
        let explicit = deepl_form("hello", "ja", "en-US");
        assert!(explicit.contains(&("source_lang", "ja".to_string())));
    }
}

#[cfg(test)]
mod ai_language_tests {
    use super::*;
    #[test]
    fn ai_catalog_resolves_languages() {
        assert_eq!(resolve_target_language("ai", "kr"), Some("ko".into()));
        assert_eq!(normalize_language("ai", "target", "en"), Ok("en".into()));
    }
}
