use anyhow::{Context, Result, bail};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::time::Duration;

const GEMINI_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta/models";

#[derive(Clone)]
pub struct GeminiClient {
    http: Client,
    api_key: String,
    model: String,
}

#[derive(Serialize)]
struct GenerateRequest<'a> {
    contents: Vec<Content<'a>>,
}

#[derive(Serialize)]
struct Content<'a> {
    parts: Vec<Part<'a>>,
}

#[derive(Serialize)]
struct Part<'a> {
    text: &'a str,
}

#[derive(Deserialize)]
struct GenerateResponse {
    candidates: Option<Vec<Candidate>>,
    error: Option<ApiError>,
}

#[derive(Deserialize)]
struct Candidate {
    content: Option<CandidateContent>,
}

#[derive(Deserialize)]
struct CandidateContent {
    parts: Option<Vec<CandidatePart>>,
}

#[derive(Deserialize)]
struct CandidatePart {
    text: Option<String>,
}

#[derive(Deserialize)]
struct ApiError {
    message: String,
}

impl GeminiClient {
    pub fn new(api_key: String, model: String, timeout_secs: u64) -> Result<Self> {
        let http = Client::builder()
            .timeout(Duration::from_secs(timeout_secs.max(5)))
            .user_agent(concat!("monsieur-self/", env!("CARGO_PKG_VERSION")))
            .build()
            .context("failed to build HTTP client for Gemini")?;

        Ok(Self {
            http,
            api_key,
            model,
        })
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub async fn generate(&self, prompt: &str) -> Result<String> {
        let trimmed = prompt.trim();
        if trimmed.is_empty() {
            bail!("prompt cannot be empty");
        }

        let url = format!(
            "{}/{}:generateContent",
            GEMINI_BASE_URL,
            urlencoding::encode(&self.model)
        );
        let body = GenerateRequest {
            contents: vec![Content {
                parts: vec![Part { text: trimmed }],
            }],
        };

        // Pass the API key via header instead of query string to keep URLs clean in logs.
        let resp = self
            .http
            .post(&url)
            .header("x-goog-api-key", &self.api_key)
            .json(&body)
            .send()
            .await
            .context("failed to call Gemini API")?;

        let status = resp.status();
        let parsed: GenerateResponse = resp
            .json()
            .await
            .context("failed to decode Gemini API response")?;

        if !status.is_success() {
            let msg = parsed
                .error
                .map(|e| e.message)
                .unwrap_or_else(|| format!("HTTP {status}"));
            bail!("Gemini API error: {msg}");
        }

        let text = parsed
            .candidates
            .unwrap_or_default()
            .into_iter()
            .filter_map(|c| c.content)
            .flat_map(|c| c.parts.unwrap_or_default())
            .filter_map(|p| p.text)
            .collect::<Vec<_>>()
            .join("\n");

        let text = text.trim().to_string();
        if text.is_empty() {
            bail!("Gemini returned an empty response");
        }
        Ok(text)
    }

    pub async fn translate(&self, text: &str, target_lang: &str) -> Result<String> {
        let prompt = format!(
            "Translate the following text into language code/name '{target_lang}'. \
             Output ONLY the translated text with no commentary or quotes:\n\n{text}"
        );
        self.generate(&prompt).await
    }
}
