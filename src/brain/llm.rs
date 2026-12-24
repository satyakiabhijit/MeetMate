use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::config::AnswerProvider;

const GEMINI_MODELS_URL: &str = "https://generativelanguage.googleapis.com/v1beta/models";
const GEMINI_GENERATE_BASE: &str = "https://generativelanguage.googleapis.com/v1beta/models";
const GROQ_MODELS_URL: &str = "https://api.groq.com/openai/v1/models";
const GROQ_CHAT_URL: &str = "https://api.groq.com/openai/v1/chat/completions";

pub const FIRST_WORD_TIMEOUT: Duration = Duration::from_secs(3);

/// Model descriptor for either Google Gemini (free tier) or Groq (free tier).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatMessage {
    pub role: &'static str,
    pub content: String,
}

#[derive(Debug, Deserialize)]
struct GeminiModelsEnvelope {
    models: Option<Vec<GeminiRawModel>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiRawModel {
    name: String,
    display_name: Option<String>,
    supported_generation_methods: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
struct GeminiSseEnvelope {
    candidates: Option<Vec<GeminiCandidate>>,
    error: Option<GeminiErrorBody>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiCandidate {
    content: Option<GeminiContent>,
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GeminiContent {
    parts: Option<Vec<GeminiPart>>,
}

#[derive(Debug, Deserialize)]
struct GeminiPart {
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GeminiErrorBody {
    code: Option<u16>,
    message: Option<String>,
    status: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GroqModelsEnvelope {
    data: Vec<GroqRawModel>,
}

#[derive(Debug, Deserialize)]
struct GroqRawModel {
    id: String,
    active: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct OpenAiStreamChunkEnvelope {
    choices: Option<Vec<OpenAiStreamChoice>>,
    error: Option<OpenAiErrorBody>,
}

#[derive(Debug, Deserialize)]
struct OpenAiStreamChoice {
    delta: Option<OpenAiStreamDelta>,
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OpenAiStreamDelta {
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OpenAiErrorBody {
    code: Option<Value>,
    message: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SseParsedEvent {
    Content(String),
    Done,
    Error { message: String, is_rate_limit: bool, is_auth: bool },
    Ignore,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamFailure {
    AuthError(String),
    RateLimited(String),
    FirstWordTimeout,
    Failed(String),
}

impl StreamFailure {
    pub fn display(&self) -> String {
        match self {
            Self::AuthError(e) => format!("Invalid API key: {e}"),
            Self::RateLimited(e) => format!("Rate limited: {e}"),
            Self::FirstWordTimeout => "No first word within 3s".to_string(),
            Self::Failed(e) => e.clone(),
        }
    }
}

/// Curated fallback models when the models list hasn't been fetched yet.
pub fn default_models(provider: AnswerProvider) -> Vec<ModelInfo> {
    match provider {
        AnswerProvider::Google => vec![
            ModelInfo {
                id: "gemini-3.5-flash-lite".to_string(),
                name: "Gemini 3.5 Flash-Lite".to_string(),
            },
            ModelInfo {
                id: "gemini-3.5-flash".to_string(),
                name: "Gemini 3.5 Flash".to_string(),
            },
            ModelInfo {
                id: "gemini-3.8-flash".to_string(),
                name: "Gemini 3.8 Flash".to_string(),
            },
        ],
        AnswerProvider::Groq => vec![
            ModelInfo {
                id: "llama-3.1-8b-instant".to_string(),
                name: "Llama 3.1 8B Instant".to_string(),
            },
            ModelInfo {
                id: "llama-3.3-70b-versatile".to_string(),
                name: "Llama 3.3 70B Versatile".to_string(),
            },
            ModelInfo {
                id: "meta-llama/llama-4-scout-17b-16e-instruct".to_string(),
                name: "Llama 4 Scout 17B".to_string(),
            },
        ],
    }
}

fn is_supported_google_answer_model(id: &str, methods: &[String]) -> bool {
    if !methods.iter().any(|m| m == "generateContent") {
        return false;
    }
    let lower = id.to_ascii_lowercase();
    if !lower.starts_with("gemini-") {
        return false;
    }
    let is_fast_tier = lower.contains("flash") || lower.contains("lite");
    let excluded = lower.contains("image")
        || lower.contains("tts")
        || lower.contains("embedding")
        || lower.contains("audio")
        || lower.contains("robotics")
        || lower.contains("customtools")
        || lower.contains("computer-use")
        || lower.contains("deep-research");
    is_fast_tier && !excluded
}

fn google_priority_key(id: &str) -> (u8, i32, u8, String) {
    let lower = id.to_ascii_lowercase();
    let is_deprecated = lower.starts_with("gemini-1.")
        || lower.starts_with("gemini-2.0")
        || lower.starts_with("gemini-2.5");
    let preview_penalty = u8::from(lower.contains("preview") || lower.contains("exp"));
    let version_score: i32 = if lower.starts_with("gemini-3.8") {
        38
    } else if lower.starts_with("gemini-3.5") {
        35
    } else if lower.starts_with("gemini-3.") || lower.starts_with("gemini-3-") {
        30
    } else if lower.starts_with("gemini-2.5") {
        25
    } else if lower.starts_with("gemini-2.0") {
        20
    } else {
        10
    };
    let speed_tier = if lower.contains("flash-lite") {
        0
    } else if lower.contains("flash") {
        1
    } else {
        2
    };
    (u8::from(is_deprecated), -(version_score * 10 - preview_penalty as i32), speed_tier, lower)
}

fn is_supported_groq_chat_model(id: &str, active: Option<bool>) -> bool {
    if active == Some(false) {
        return false;
    }
    let lower = id.to_ascii_lowercase();
    !lower.contains("whisper")
        && !lower.contains("playai")
        && !lower.contains("tts")
        && !lower.contains("guard")
        && !lower.contains("safeguard")
        && !lower.contains("distil-whisper")
        && !lower.contains("orpheus")
}

fn groq_priority_key(id: &str) -> (u8, String) {
    let lower = id.to_ascii_lowercase();
    let tier = match lower.as_str() {
        "llama-3.1-8b-instant" => 0,
        "llama-3.3-70b-versatile" => 1,
        "meta-llama/llama-4-scout-17b-16e-instruct" => 2,
        _ if lower.contains("instant") => 3,
        _ if lower.contains("llama") => 4,
        _ if lower.contains("qwen") => 5,
        _ => 6,
    };
    (tier, lower)
}

pub fn parse_google_models_json(raw_json: &str) -> Result<Vec<ModelInfo>, String> {
    let env: GeminiModelsEnvelope = serde_json::from_str(raw_json)
        .map_err(|e| format!("Failed parsing Gemini models JSON: {e}"))?;
    let mut out: Vec<ModelInfo> = env
        .models
        .unwrap_or_default()
        .into_iter()
        .filter_map(|m| {
            let id = m.name.strip_prefix("models/").unwrap_or(&m.name).to_string();
            let methods = m.supported_generation_methods.unwrap_or_default();
            if is_supported_google_answer_model(&id, &methods) {
                Some(ModelInfo {
                    name: m.display_name.unwrap_or_else(|| id.clone()),
                    id,
                })
            } else {
                None
            }
        })
        .collect();

    out.sort_by(|a, b| google_priority_key(&a.id).cmp(&google_priority_key(&b.id)));
    out.dedup_by(|a, b| a.id == b.id);
    if out.is_empty() {
        Ok(default_models(AnswerProvider::Google))
    } else {
        Ok(out)
    }
}

pub fn parse_groq_models_json(raw_json: &str) -> Result<Vec<ModelInfo>, String> {
    let env: GroqModelsEnvelope = serde_json::from_str(raw_json)
        .map_err(|e| format!("Failed parsing Groq models JSON: {e}"))?;
    let mut out: Vec<ModelInfo> = env
        .data
        .into_iter()
        .filter(|m| is_supported_groq_chat_model(&m.id, m.active))
        .map(|m| ModelInfo {
            name: m.id.clone(),
            id: m.id,
        })
        .collect();

    out.sort_by(|a, b| groq_priority_key(&a.id).cmp(&groq_priority_key(&b.id)));
    out.dedup_by(|a, b| a.id == b.id);
    if out.is_empty() {
        Ok(default_models(AnswerProvider::Groq))
    } else {
        Ok(out)
    }
}

fn extract_error_message(body: &str) -> String {
    let trimmed = body.trim();
    if let Ok(val) = serde_json::from_str::<Value>(trimmed)
        && let Some(msg) = val
            .get("error")
            .and_then(|e| e.get("message"))
            .or_else(|| val.get("message"))
            .and_then(|m| m.as_str())
    {
        return msg.trim().to_string();
    }
    trimmed.chars().take(160).collect()
}

/// Fetch available models for Google Gemini or Groq. Falls back to curated defaults if key is empty.
pub async fn fetch_models(
    client: &Client,
    provider: AnswerProvider,
    api_key: &str,
) -> Result<Vec<ModelInfo>, String> {
    let trimmed = api_key.trim();
    if trimmed.is_empty() {
        return Ok(default_models(provider));
    }

    let resp = match provider {
        AnswerProvider::Google => {
            client
                .get(GEMINI_MODELS_URL)
                .header("x-goog-api-key", trimmed)
                .send()
                .await
                .map_err(|e| format!("Failed fetching Gemini models: {e}"))?
        }
        AnswerProvider::Groq => {
            client
                .get(GROQ_MODELS_URL)
                .bearer_auth(trimmed)
                .send()
                .await
                .map_err(|e| format!("Failed fetching Groq models: {e}"))?
        }
    };

    if !resp.status().is_success() {
        let code = resp.status().as_u16();
        let body = resp.text().await.unwrap_or_default();
        let detail = extract_error_message(&body);
        return Err(format!("{} models HTTP {code}: {detail}", provider.label()));
    }

    let text = resp
        .text()
        .await
        .map_err(|e| format!("Failed reading {} models response: {e}", provider.label()))?;

    match provider {
        AnswerProvider::Google => parse_google_models_json(&text),
        AnswerProvider::Groq => parse_groq_models_json(&text),
    }
}

pub fn parse_google_sse_data_line(line: &str) -> SseParsedEvent {
    let trimmed = line.trim();
    let Some(payload) = trimmed.strip_prefix("data:") else {
        return SseParsedEvent::Ignore;
    };
    let payload = payload.trim();
    if payload.is_empty() {
        return SseParsedEvent::Ignore;
    }

    let Ok(env) = serde_json::from_str::<GeminiSseEnvelope>(payload) else {
        return SseParsedEvent::Ignore;
    };

    if let Some(err) = env.error {
        let msg = err
            .message
            .unwrap_or_else(|| "Gemini API error".to_string());
        let status_upper = err.status.unwrap_or_default().to_ascii_uppercase();
        let code = err.code.unwrap_or(500);
        let is_auth = code == 401
            || code == 403
            || status_upper == "UNAUTHENTICATED"
            || status_upper == "PERMISSION_DENIED"
            || msg.to_ascii_lowercase().contains("api key");
        let is_rate_limit = code == 429 || status_upper == "RESOURCE_EXHAUSTED";
        return SseParsedEvent::Error {
            message: msg,
            is_rate_limit,
            is_auth,
        };
    }

    if let Some(candidates) = env.candidates
        && let Some(first) = candidates.into_iter().next()
    {
        let mut combined = String::new();
        if let Some(content) = first.content
            && let Some(parts) = content.parts
        {
            for p in parts {
                if let Some(t) = p.text {
                    combined.push_str(&t);
                }
            }
        }
        if !combined.is_empty() {
            return SseParsedEvent::Content(combined);
        }
        if first.finish_reason.is_some() {
            return SseParsedEvent::Done;
        }
    }

    SseParsedEvent::Ignore
}

pub fn parse_groq_sse_data_line(line: &str) -> SseParsedEvent {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with(':') {
        return SseParsedEvent::Ignore;
    }
    let Some(payload) = trimmed.strip_prefix("data:") else {
        return SseParsedEvent::Ignore;
    };
    let payload = payload.trim();
    if payload.is_empty() {
        return SseParsedEvent::Ignore;
    }
    if payload == "[DONE]" {
        return SseParsedEvent::Done;
    }

    let Ok(env) = serde_json::from_str::<OpenAiStreamChunkEnvelope>(payload) else {
        return SseParsedEvent::Ignore;
    };

    if let Some(err) = env.error {
        let msg = err
            .message
            .unwrap_or_else(|| "Groq stream error".to_string());
        let code_u64 = err.code.as_ref().and_then(|c| c.as_u64());
        let is_rate_limit = code_u64 == Some(429)
            || msg.to_ascii_lowercase().contains("rate limit")
            || msg.contains("429");
        let is_auth = code_u64 == Some(401) || code_u64 == Some(403);
        return SseParsedEvent::Error {
            message: msg,
            is_rate_limit,
            is_auth,
        };
    }

    if let Some(choices) = env.choices
        && let Some(first) = choices.into_iter().next()
    {
        if first.finish_reason.as_deref() == Some("error") {
            return SseParsedEvent::Error {
                message: "Model stream terminated with error".to_string(),
                is_rate_limit: false,
                is_auth: false,
            };
        }
        if let Some(delta) = first.delta
            && let Some(content) = delta.content
            && !content.is_empty()
        {
            return SseParsedEvent::Content(content);
        }
    }

    SseParsedEvent::Ignore
}

fn classify_http_failure(provider: AnswerProvider, code: u16, body: &str) -> StreamFailure {
    let detail = extract_error_message(body);
    let lower = detail.to_ascii_lowercase();
    let body_lower = body.to_ascii_lowercase();

    let is_gemini_bad_key = provider == AnswerProvider::Google
        && code == 400
        && (body_lower.contains("api_key_invalid")
            || lower.contains("api key not valid")
            || lower.contains("api key expired"));

    if code == 401 || code == 403 || is_gemini_bad_key {
        StreamFailure::AuthError(if detail.is_empty() {
            format!("HTTP {code}")
        } else {
            format!("HTTP {code}: {detail}")
        })
    } else if code == 429 {
        StreamFailure::RateLimited(if detail.is_empty() {
            "HTTP 429".to_string()
        } else {
            format!("HTTP 429: {detail}")
        })
    } else {
        StreamFailure::Failed(if detail.is_empty() {
            format!("HTTP {code}")
        } else {
            format!("HTTP {code}: {detail}")
        })
    }
}

/// Stream chat completion from Google Gemini (`streamGenerateContent?alt=sse`) or Groq (`chat/completions`),
/// enforcing the 3-second first-word timeout for text queries.
pub async fn stream_answer(
    client: &Client,
    provider: AnswerProvider,
    api_key: &str,
    model_id: &str,
    messages: &[ChatMessage],
    token_tx: &mpsc::Sender<StreamToken>,
    request_id: u64,
) -> Result<u64, StreamFailure> {
    stream_answer_with_image(
        client,
        provider,
        api_key,
        model_id,
        messages,
        None,
        token_tx,
        request_id,
    )
    .await
}

/// Stream multimodal (text + optional JPEG display capture) completion from Gemini or Groq.
pub async fn stream_answer_with_image(
    client: &Client,
    provider: AnswerProvider,
    api_key: &str,
    model_id: &str,
    messages: &[ChatMessage],
    image_jpeg_b64: Option<&str>,
    token_tx: &mpsc::Sender<StreamToken>,
    request_id: u64,
) -> Result<u64, StreamFailure> {
    let trimmed_key = api_key.trim();
    if trimmed_key.is_empty() {
        return Err(StreamFailure::AuthError("Missing API key".to_string()));
    }

    let started_at = Instant::now();
    let max_tokens = if image_jpeg_b64.is_some() { 1200 } else { 700 };
    let first_word_timeout = if image_jpeg_b64.is_some() {
        Duration::from_secs(7)
    } else {
        FIRST_WORD_TIMEOUT
    };

    let req_fut = match provider {
        AnswerProvider::Google => {
            let system_text: String = messages
                .iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n\n");
            let user_text: String = messages
                .iter()
                .filter(|m| m.role != "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n\n");

            let clean_model = model_id.trim().strip_prefix("models/").unwrap_or(model_id.trim());
            let url = format!("{GEMINI_GENERATE_BASE}/{clean_model}:streamGenerateContent?alt=sse");

            let mut parts = vec![serde_json::json!({ "text": user_text })];
            if let Some(b64) = image_jpeg_b64 {
                parts.push(serde_json::json!({
                    "inline_data": {
                        "mime_type": "image/jpeg",
                        "data": b64
                    }
                }));
            }

            let mut body = serde_json::json!({
                "contents": [{
                    "role": "user",
                    "parts": parts
                }],
                "generationConfig": {
                    "temperature": 0.3,
                    "maxOutputTokens": max_tokens
                }
            });
            if !system_text.is_empty() {
                body["systemInstruction"] = serde_json::json!({
                    "parts": [{ "text": system_text }]
                });
            }

            client
                .post(url)
                .header("x-goog-api-key", trimmed_key)
                .json(&body)
                .send()
        }
        AnswerProvider::Groq => {
            let groq_messages: Vec<serde_json::Value> = if let Some(b64) = image_jpeg_b64 {
                let last_user_idx = messages.iter().rposition(|m| m.role == "user");
                messages
                    .iter()
                    .enumerate()
                    .map(|(i, m)| {
                        if Some(i) == last_user_idx {
                            serde_json::json!({
                                "role": m.role,
                                "content": [
                                    { "type": "text", "text": m.content },
                                    {
                                        "type": "image_url",
                                        "image_url": {
                                            "url": format!("data:image/jpeg;base64,{b64}")
                                        }
                                    }
                                ]
                            })
                        } else {
                            serde_json::json!({
                                "role": m.role,
                                "content": m.content
                            })
                        }
                    })
                    .collect()
            } else {
                messages
                    .iter()
                    .map(|m| serde_json::json!({ "role": m.role, "content": m.content }))
                    .collect()
            };

            let body = serde_json::json!({
                "model": model_id.trim(),
                "stream": true,
                "temperature": 0.3,
                "max_tokens": max_tokens,
                "messages": groq_messages,
            });

            client
                .post(GROQ_CHAT_URL)
                .bearer_auth(trimmed_key)
                .json(&body)
                .send()
        }
    };

    let resp = tokio::time::timeout(first_word_timeout, req_fut)
        .await
        .map_err(|_| StreamFailure::FirstWordTimeout)?
        .map_err(|e| StreamFailure::Failed(format!("Network error: {e}")))?;

    let status = resp.status();
    if !status.is_success() {
        let code = status.as_u16();
        let err_body = resp.text().await.unwrap_or_default();
        return Err(classify_http_failure(provider, code, &err_body));
    }

    let mut byte_stream = resp.bytes_stream();
    let mut line_buf = String::new();
    let mut first_word_ms: Option<u64> = None;

    loop {
        let next_item = if first_word_ms.is_none() {
            let remaining = first_word_timeout.saturating_sub(started_at.elapsed());
            if remaining.is_zero() {
                return Err(StreamFailure::FirstWordTimeout);
            }
            tokio::time::timeout(remaining, byte_stream.next())
                .await
                .map_err(|_| StreamFailure::FirstWordTimeout)?
        } else {
            byte_stream.next().await
        };

        let Some(chunk_res) = next_item else {
            break;
        };

        let bytes =
            chunk_res.map_err(|e| StreamFailure::Failed(format!("Stream read error: {e}")))?;
        let text_chunk = String::from_utf8_lossy(&bytes);
        line_buf.push_str(&text_chunk);

        while let Some(newline_idx) = line_buf.find('\n') {
            let line = line_buf[..newline_idx].to_string();
            line_buf.drain(..=newline_idx);

            let parsed = match provider {
                AnswerProvider::Google => parse_google_sse_data_line(&line),
                AnswerProvider::Groq => parse_groq_sse_data_line(&line),
            };

            match parsed {
                SseParsedEvent::Content(delta) => {
                    let fw_ms = match first_word_ms {
                        Some(ms) => ms,
                        None => {
                            let ms = started_at.elapsed().as_millis() as u64;
                            first_word_ms = Some(ms);
                            ms
                        }
                    };
                    let _ = token_tx
                        .send(StreamToken {
                            request_id,
                            model: model_id.to_string(),
                            first_word_ms: fw_ms,
                            delta,
                        })
                        .await;
                }
                SseParsedEvent::Done => {
                    if let Some(ms) = first_word_ms {
                        return Ok(ms);
                    }
                }
                SseParsedEvent::Error {
                    message,
                    is_rate_limit,
                    is_auth,
                } => {
                    return Err(if is_auth {
                        StreamFailure::AuthError(message)
                    } else if is_rate_limit {
                        StreamFailure::RateLimited(message)
                    } else {
                        StreamFailure::Failed(message)
                    });
                }
                SseParsedEvent::Ignore => {}
            }
        }
    }

    first_word_ms.ok_or_else(|| {
        StreamFailure::Failed("Stream ended before producing content".to_string())
    })
}

#[derive(Debug, Clone)]
pub struct StreamToken {
    pub request_id: u64,
    pub model: String,
    pub first_word_ms: u64,
    pub delta: String,
}

/// Test Google Gemini or Groq API key + candidate models with a live streaming ping.
pub async fn test_connection(
    client: &Client,
    provider: AnswerProvider,
    api_key: &str,
    candidates: &[String],
) -> Result<(String, u64), String> {
    let trimmed_key = api_key.trim();
    if trimmed_key.is_empty() {
        return Err(match provider {
            AnswerProvider::Google => "Enter your Gemini API key first.".to_string(),
            AnswerProvider::Groq => "Enter your Groq API key first (console.groq.com).".to_string(),
        });
    }

    if candidates.is_empty() {
        return Err(format!("No {} model selected to test.", provider.label()));
    }

    let messages = vec![ChatMessage {
        role: "user",
        content: "Reply with OK.".to_string(),
    }];

    let max_probes = candidates.len().min(6);
    let mut first_failure: Option<String> = None;
    let mut last_err = String::new();

    for (idx, model_id) in candidates.iter().take(max_probes).enumerate() {
        let (tx, mut rx) = mpsc::channel::<StreamToken>(8);
        let drain = tokio::spawn(async move {
            while rx.recv().await.is_some() {}
        });

        let res = stream_answer(client, provider, trimmed_key, model_id, &messages, &tx, 0).await;
        drop(tx);
        let _ = drain.await;

        match res {
            Ok(ms) => {
                if idx == 0 {
                    return Ok((format!("Key OK • {model_id}"), ms));
                }
                return Ok((
                    format!("Key OK • {model_id} (fallback; primary busy)"),
                    ms,
                ));
            }
            Err(StreamFailure::AuthError(e)) => {
                return Err(format!("{} key rejected ({e}).", provider.label()));
            }
            Err(err) => {
                let msg = err.display();
                if first_failure.is_none() {
                    first_failure = Some(format!("{model_id}: {msg}"));
                }
                last_err = msg;
            }
        }
    }

    Err(format!(
        "Tested {max_probes} {} models, all busy/error ({})",
        provider.label(),
        first_failure.unwrap_or(last_err)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_filters_google_models_json() {
        let sample = r#"{
            "models": [
                {
                    "name": "models/gemini-2.5-flash-lite",
                    "displayName": "Gemini 2.5 Flash-Lite",
                    "supportedGenerationMethods": ["generateContent", "countTokens"]
                },
                {
                    "name": "models/gemini-3.5-flash",
                    "displayName": "Gemini 3.5 Flash",
                    "supportedGenerationMethods": ["generateContent", "countTokens"]
                },
                {
                    "name": "models/gemini-3.5-flash-lite",
                    "displayName": "Gemini 3.5 Flash-Lite",
                    "supportedGenerationMethods": ["generateContent"]
                },
                {
                    "name": "models/gemini-embedding-001",
                    "displayName": "Gemini Embedding",
                    "supportedGenerationMethods": ["embedContent"]
                },
                {
                    "name": "models/gemini-3.5-flash-preview-tts",
                    "displayName": "Gemini TTS",
                    "supportedGenerationMethods": ["generateContent"]
                }
            ]
        }"#;

        let models = parse_google_models_json(sample).expect("parse google models");
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "gemini-3.5-flash-lite",
                "gemini-3.5-flash",
                "gemini-2.5-flash-lite"
            ]
        );
    }

    #[test]
    fn parses_and_filters_groq_models_json() {
        let sample = r#"{
            "data": [
                { "id": "whisper-large-v3-turbo", "active": true },
                { "id": "llama-3.3-70b-versatile", "active": true },
                { "id": "llama-3.1-8b-instant", "active": true },
                { "id": "old-inactive-model", "active": false }
            ]
        }"#;

        let models = parse_groq_models_json(sample).expect("parse groq models");
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["llama-3.1-8b-instant", "llama-3.3-70b-versatile"]);
    }

    #[test]
    fn parses_google_and_groq_sse_lines() {
        let google_line = r#"data: {"candidates":[{"content":{"parts":[{"text":"- Bullet 1"}]}}]}"#;
        assert_eq!(
            parse_google_sse_data_line(google_line),
            SseParsedEvent::Content("- Bullet 1".to_string())
        );

        let groq_line = r#"data: {"choices":[{"delta":{"content":"- Bullet 1"}}]}"#;
        assert_eq!(
            parse_groq_sse_data_line(groq_line),
            SseParsedEvent::Content("- Bullet 1".to_string())
        );
        assert_eq!(parse_groq_sse_data_line("data: [DONE]"), SseParsedEvent::Done);
    }
}
