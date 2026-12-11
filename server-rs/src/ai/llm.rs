//! Unified BYOK LLM HTTP caller for OpenAI, Anthropic (Claude), and Google Gemini (MT-42).
//! Never logs or returns user API keys in error messages.

use once_cell::sync::Lazy;
use reqwest::Client;
use serde_json::{json, Value};
use std::time::Duration;

use crate::users::credentials::{LlmProvider, LlmRuntimeCreds};

static HTTP: Lazy<Client> = Lazy::new(|| {
    Client::builder()
        .timeout(Duration::from_secs(24))
        .build()
        .expect("llm http client")
});

/// Strips any accidentally echoed API key substring from upstream error messages.
fn sanitize_err(raw: &str, secret: &str) -> String {
    let cleaned = if !secret.is_empty() {
        raw.replace(secret, "[REDACTED]")
    } else {
        raw.to_string()
    };
    cleaned.chars().take(240).collect()
}

/// Calls the user's configured BYOK LLM provider and returns the assistant text content.
pub async fn call_text(
    creds: &LlmRuntimeCreds,
    system_prompt: &str,
    user_prompt: &str,
    max_tokens: u32,
) -> Result<String, String> {
    match creds.provider {
        LlmProvider::OpenAi => call_openai(creds, system_prompt, user_prompt, max_tokens).await,
        LlmProvider::Anthropic => call_anthropic(creds, system_prompt, user_prompt, max_tokens).await,
        LlmProvider::Gemini => call_gemini(creds, system_prompt, user_prompt, max_tokens).await,
    }
}

async fn call_openai(
    creds: &LlmRuntimeCreds,
    system_prompt: &str,
    user_prompt: &str,
    max_tokens: u32,
) -> Result<String, String> {
    let payload = json!({
        "model": creds.model,
        "temperature": 0.25,
        "max_tokens": max_tokens,
        "response_format": { "type": "json_object" },
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_prompt }
        ]
    });
    let resp = HTTP
        .post("https://api.openai.com/v1/chat/completions")
        .bearer_auth(&creds.api_key)
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("OpenAI 연결 실패: {}", sanitize_err(&e.to_string(), &creds.api_key)))?;
    let status = resp.status();
    let txt = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!(
            "OpenAI HTTP {}: {}",
            status.as_u16(),
            sanitize_err(&txt, &creds.api_key)
        ));
    }
    let val: Value = serde_json::from_str(&txt)
        .map_err(|e| format!("OpenAI 응답 JSON 파싱 실패: {e}"))?;
    val.get("choices")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|s| s.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| "OpenAI 응답에 본문이 비어 있습니다".to_string())
}

async fn call_anthropic(
    creds: &LlmRuntimeCreds,
    system_prompt: &str,
    user_prompt: &str,
    max_tokens: u32,
) -> Result<String, String> {
    let payload = json!({
        "model": creds.model,
        "max_tokens": max_tokens,
        "temperature": 0.25,
        "system": system_prompt,
        "messages": [
            { "role": "user", "content": user_prompt }
        ]
    });
    let resp = HTTP
        .post("https://api.anthropic.com/v1/messages")
        .header("x-api-key", &creds.api_key)
        .header("anthropic-version", "2023-06-01")
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("Anthropic 연결 실패: {}", sanitize_err(&e.to_string(), &creds.api_key)))?;
    let status = resp.status();
    let txt = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!(
            "Anthropic HTTP {}: {}",
            status.as_u16(),
            sanitize_err(&txt, &creds.api_key)
        ));
    }
    let val: Value = serde_json::from_str(&txt)
        .map_err(|e| format!("Anthropic 응답 JSON 파싱 실패: {e}"))?;
    val.get("content")
        .and_then(|v| v.as_array())
        .and_then(|a| a.iter().find_map(|c| c.get("text").and_then(|t| t.as_str())))
        .map(|s| s.to_string())
        .ok_or_else(|| "Anthropic 응답에 텍스트가 비어 있습니다".to_string())
}

async fn call_gemini(
    creds: &LlmRuntimeCreds,
    system_prompt: &str,
    user_prompt: &str,
    max_tokens: u32,
) -> Result<String, String> {
    let model = urlencoding::encode(&creds.model);
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent"
    );
    let payload = json!({
        "system_instruction": {
            "parts": [{ "text": system_prompt }]
        },
        "contents": [{
            "role": "user",
            "parts": [{ "text": user_prompt }]
        }],
        "generationConfig": {
            "temperature": 0.25,
            "maxOutputTokens": max_tokens,
            "responseMimeType": "application/json"
        }
    });
    let resp = HTTP
        .post(&url)
        .header("x-goog-api-key", &creds.api_key)
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("Gemini 연결 실패: {}", sanitize_err(&e.to_string(), &creds.api_key)))?;
    let status = resp.status();
    let txt = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!(
            "Gemini HTTP {}: {}",
            status.as_u16(),
            sanitize_err(&txt, &creds.api_key)
        ));
    }
    let val: Value = serde_json::from_str(&txt)
        .map_err(|e| format!("Gemini 응답 JSON 파싱 실패: {e}"))?;
    val.get("candidates")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .and_then(|c| c.get("content"))
        .and_then(|c| c.get("parts"))
        .and_then(|p| p.as_array())
        .and_then(|a| a.iter().find_map(|x| x.get("text").and_then(|t| t.as_str())))
        .map(|s| s.to_string())
        .ok_or_else(|| "Gemini 응답에 본문이 비어 있습니다".to_string())
}

/// Extracts the first valid JSON object from an LLM response (tolerating ```json fences).
pub fn extract_json_object(raw: &str) -> Option<Value> {
    let trimmed = raw.trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        if v.is_object() {
            return Some(v);
        }
    }
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end <= start {
        return None;
    }
    serde_json::from_str::<Value>(&trimmed[start..=end])
        .ok()
        .filter(|v| v.is_object())
}
