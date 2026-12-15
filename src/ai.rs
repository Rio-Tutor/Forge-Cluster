//! OpenAI-compatible inference client for local llama.cpp servers.
//!
//! FORGE owns orchestration; the model runtime owns tokenization and inference.

use std::error::Error;
use reqwest::Client;
use serde::{Deserialize, Serialize};

const DEFAULT_MAX_TOKENS: u32 = 512;
const MAX_ALLOWED_TOKENS: u32 = 8192;

#[derive(Debug, Clone)]
pub struct AiClient {
    endpoint: String,
    api_key: Option<String>,
    http: Client,
}

#[derive(Debug, Clone, Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: [ChatMessage<'a>; 1],
    max_tokens: u32,
    temperature: f32,
    stream: bool,
}

#[derive(Debug, Clone, Serialize)]
struct ChatMessage<'a> {
    role: &'static str,
    content: &'a str,
}

#[derive(Debug, Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
    usage: Option<ChatUsage>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatResponseMessage,
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ChatResponseMessage {
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ChatUsage {
    prompt_tokens: Option<u32>,
    completion_tokens: Option<u32>,
    total_tokens: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct AiGeneration {
    pub text: String,
    pub prompt_tokens: Option<u32>,
    pub completion_tokens: Option<u32>,
    pub total_tokens: Option<u32>,
    pub finish_reason: Option<String>,
}

impl AiClient {
    /// Create a client for a llama.cpp server or another compatible endpoint.
    /// The endpoint is the server base URL, e.g. http://127.0.0.1:8080.
    pub fn new(
        endpoint: impl Into<String>,
        api_key: Option<String>,
    ) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let endpoint = endpoint.into().trim_end_matches('/').to_string();
        let parsed = reqwest::Url::parse(&endpoint)?;
        if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
            return Err("AI endpoint must be an http:// or https:// URL with a host".into());
        }
        if parsed.username() != "" || parsed.password().is_some() {
            return Err("Do not place credentials in the AI endpoint URL; use FORGE_AI_API_KEY".into());
        }
        let http = Client::builder()
            .connect_timeout(std::time::Duration::from_secs(5))
            .timeout(std::time::Duration::from_secs(300))
            .build()?;
        Ok(Self { endpoint, api_key, http })
    }

    pub async fn generate(
        &self,
        model: &str,
        prompt: &str,
        max_tokens: u32,
        temperature: f32,
    ) -> Result<AiGeneration, Box<dyn Error + Send + Sync>> {
        let model = model.trim();
        if model.is_empty() { return Err("Model ID cannot be empty".into()); }
        if prompt.trim().is_empty() { return Err("Prompt cannot be empty".into()); }
        if !(1..=MAX_ALLOWED_TOKENS).contains(&max_tokens) {
            return Err(format!("max_tokens must be between 1 and {MAX_ALLOWED_TOKENS}").into());
        }
        if !temperature.is_finite() || !(0.0..=2.0).contains(&temperature) {
            return Err("temperature must be between 0.0 and 2.0".into());
        }
        let request = ChatRequest {
            model,
            messages: [ChatMessage { role: "user", content: prompt }],
            max_tokens,
            temperature,
            stream: false,
        };
        let mut builder = self.http
            .post(format!("{}/v1/chat/completions", self.endpoint))
            .json(&request);
        if let Some(key) = self.api_key.as_deref() { builder = builder.bearer_auth(key); }
        let response = builder.send().await?.error_for_status()?;
        let decoded: ChatResponse = response.json().await?;
        let choice = decoded.choices.into_iter().next()
            .ok_or("AI runtime returned no completion choices")?;
        let text = choice.message.content.ok_or("AI runtime returned a non-text response")?;
        let usage = decoded.usage;
        Ok(AiGeneration {
            text,
            prompt_tokens: usage.as_ref().and_then(|value| value.prompt_tokens),
            completion_tokens: usage.as_ref().and_then(|value| value.completion_tokens),
            total_tokens: usage.as_ref().and_then(|value| value.total_tokens),
            finish_reason: choice.finish_reason,
        })
    }
}

impl Default for AiClient {
    fn default() -> Self {
        Self::new("http://127.0.0.1:8080", None)
            .expect("the built-in local inference URL is valid")
    }
}

pub fn default_max_tokens() -> u32 { DEFAULT_MAX_TOKENS }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_local_http_and_https_endpoints() {
        assert!(AiClient::new("http://127.0.0.1:8080", None).is_ok());
        assert!(AiClient::new("https://example.test", None).is_ok());
    }

    #[test]
    fn rejects_non_http_endpoints_and_embedded_credentials() {
        assert!(AiClient::new("ftp://localhost/model", None).is_err());
        assert!(AiClient::new("http://user:secret@localhost:8080", None).is_err());
    }

    #[test]
    fn parses_openai_compatible_chat_response() {
        let json = r#"{"choices":[{"message":{"content":"Hello from FORGE"},"finish_reason":"stop"}],"usage":{"prompt_tokens":5,"completion_tokens":4,"total_tokens":9}}"#;
        let response: ChatResponse = serde_json::from_str(json).unwrap();
        assert_eq!(response.choices[0].message.content.as_deref(), Some("Hello from FORGE"));
        assert_eq!(response.usage.unwrap().total_tokens, Some(9));
    }
}
