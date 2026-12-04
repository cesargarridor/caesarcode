//! Proveedores por HTTP (BYOK y local). La red la hace Rust; el frontend nunca.

use std::time::Duration;

use serde_json::{json, Value};

use super::prompt::{clamp_prefix, clamp_suffix, clean_completion, user_prompt, SYSTEM_PROMPT};
use super::{Provider, ProviderStatus};

pub const GEMINI_MODEL: &str = "gemini-2.5-flash";
pub const OLLAMA_MODEL: &str = "qwen2.5-coder:1.5b";
pub const OPENAI_MODEL: &str = "gpt-4.1-mini";
pub const CLAUDE_MODEL: &str = "claude-haiku-4-5";
pub const OLLAMA_URL: &str = "http://localhost:11434/api/generate";
const MAX_TOKENS: u32 = 256;

/// Petición HTTP lista para enviar (sin I/O: se puede probar).
#[derive(Debug, Clone, PartialEq)]
pub struct HttpSpec {
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Value,
}

pub fn build(provider: Provider, key: Option<&str>, path: &str, language: &str, prefix: &str, suffix: &str) -> Option<HttpSpec> {
    let key = key.unwrap_or("");
    let user = user_prompt(path, language, prefix, suffix);
    match provider {
        Provider::Gemini => Some(HttpSpec {
            url: format!("https://generativelanguage.googleapis.com/v1beta/models/{GEMINI_MODEL}:generateContent"),
            headers: vec![("x-goog-api-key", key.to_string())],
            body: json!({
                "systemInstruction": { "parts": [{ "text": SYSTEM_PROMPT }] },
                "contents": [{ "role": "user", "parts": [{ "text": user }] }],
                "generationConfig": { "temperature": 0, "maxOutputTokens": MAX_TOKENS, "thinkingConfig": { "thinkingBudget": 0 } },
            }),
        }),
        Provider::Openai => Some(HttpSpec {
            url: "https://api.openai.com/v1/chat/completions".into(),
            headers: vec![("authorization", format!("Bearer {key}"))],
            body: json!({
                "model": OPENAI_MODEL,
                "temperature": 0,
                "max_tokens": MAX_TOKENS,
                "messages": [
                    { "role": "system", "content": SYSTEM_PROMPT },
                    { "role": "user", "content": user },
                ],
            }),
        }),
        Provider::Claude => Some(HttpSpec {
            url: "https://api.anthropic.com/v1/messages".into(),
            headers: vec![("x-api-key", key.to_string()), ("anthropic-version", "2023-06-01".into())],
            body: json!({
                "model": CLAUDE_MODEL,
                "max_tokens": MAX_TOKENS,
                "temperature": 0,
                "system": SYSTEM_PROMPT,
                "messages": [{ "role": "user", "content": user }],
            }),
        }),
        // Ollama usa FIM nativo: `prompt` + `suffix` (modelos qwen2.5-coder lo soportan).
        Provider::Ollama => Some(HttpSpec {
            url: OLLAMA_URL.into(),
            headers: vec![],
            body: json!({
                "model": OLLAMA_MODEL,
                "prompt": clamp_prefix(prefix),
                "suffix": clamp_suffix(suffix),
                "stream": false,
                "options": { "temperature": 0, "num_predict": 128 },
            }),
        }),
        Provider::Off | Provider::Copilot => None,
    }
}

/// Extrae el texto de la respuesta según el proveedor.
pub fn parse_text(provider: Provider, v: &Value) -> Option<String> {
    let raw = match provider {
        Provider::Gemini => v.pointer("/candidates/0/content/parts/0/text")?.as_str()?,
        Provider::Openai => v.pointer("/choices/0/message/content")?.as_str()?,
        Provider::Claude => v.pointer("/content/0/text")?.as_str()?,
        Provider::Ollama => v.get("response")?.as_str()?,
        Provider::Off | Provider::Copilot => return None,
    };
    clean_completion(raw)
}

/// Estado tipado para un código HTTP de error.
pub fn status_for_http(code: u16, body: &str) -> ProviderStatus {
    match code {
        401 | 403 => ProviderStatus::NotSignedIn,
        429 => ProviderStatus::QuotaExceeded,
        // Algunos proveedores devuelven 400/402 con "quota" / "billing" / "credit".
        402 => ProviderStatus::QuotaExceeded,
        _ => {
            let low = body.to_lowercase();
            if low.contains("quota") || low.contains("insufficient_quota") || low.contains("credit balance") {
                ProviderStatus::QuotaExceeded
            } else if code == 400 && (low.contains("api key") || low.contains("api_key")) {
                ProviderStatus::NotSignedIn
            } else {
                let snippet: String = body.chars().take(160).collect();
                ProviderStatus::Error(format!("HTTP {code}: {snippet}"))
            }
        }
    }
}

pub fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(20))
        .user_agent("CaesarCode")
        .build()
        .map_err(|e| e.to_string())
}

/// Ejecuta la petición. `Ok(None)` = sin sugerencia. La cancelación la aplica el llamador abortando el future.
pub async fn complete(client: &reqwest::Client, spec: &HttpSpec, provider: Provider) -> Result<Option<String>, ProviderStatus> {
    let mut req = client
        .post(&spec.url)
        .header("content-type", "application/json")
        .body(spec.body.to_string());
    for (k, v) in &spec.headers {
        req = req.header(*k, v);
    }
    let resp = req.send().await.map_err(|e| {
        if provider == Provider::Ollama && (e.is_connect() || e.is_timeout()) {
            ProviderStatus::Error("Ollama no responde en localhost:11434. ¿Está en ejecución con qwen2.5-coder:1.5b descargado?".into())
        } else if e.is_timeout() {
            ProviderStatus::Error("tiempo de espera agotado".into())
        } else {
            ProviderStatus::Error(format!("error de red: {}", e.without_url()))
        }
    })?;
    let code = resp.status().as_u16();
    let text = resp.text().await.map_err(|e| ProviderStatus::Error(e.without_url().to_string()))?;
    if !(200..300).contains(&code) {
        // Ollama: 404 = modelo no descargado.
        if provider == Provider::Ollama && code == 404 {
            return Err(ProviderStatus::Error(format!("Falta el modelo: ejecuta `ollama pull {OLLAMA_MODEL}`")));
        }
        return Err(status_for_http(code, &text));
    }
    let v: Value = serde_json::from_str(&text).map_err(|e| ProviderStatus::Error(format!("respuesta no válida: {e}")))?;
    Ok(parse_text(provider, &v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_provider_specific_requests() {
        let g = build(Provider::Gemini, Some("K"), "a/b.rs", "rust", "fn a(", ")").unwrap();
        assert!(g.url.contains("gemini-2.5-flash:generateContent") && g.headers[0] == ("x-goog-api-key", "K".to_string()));
        assert!(g.body["contents"][0]["parts"][0]["text"].as_str().unwrap().contains("fn a(<CURSOR>)"));
        // La clave va en cabecera, nunca en la URL.
        assert!(!g.url.contains('K'));
        let o = build(Provider::Openai, Some("sk"), "x.py", "python", "a", "b").unwrap();
        assert_eq!(o.body["model"], "gpt-4.1-mini");
        assert_eq!(o.headers[0].1, "Bearer sk");
        let c = build(Provider::Claude, Some("ak"), "x.py", "python", "a", "b").unwrap();
        assert_eq!(c.body["model"], "claude-haiku-4-5");
        assert!(c.headers.iter().any(|h| h.0 == "anthropic-version"));
        let l = build(Provider::Ollama, None, "x.py", "python", "pre", "suf").unwrap();
        assert_eq!(l.url, "http://localhost:11434/api/generate");
        assert_eq!(l.body["prompt"], "pre");
        assert_eq!(l.body["suffix"], "suf");
        assert!(build(Provider::Off, None, "", "", "", "").is_none());
        assert!(build(Provider::Copilot, None, "", "", "", "").is_none());
    }

    #[test]
    fn parses_each_response_shape() {
        let g = json!({"candidates":[{"content":{"parts":[{"text":"```js\nx()\n```"}]}}]});
        assert_eq!(parse_text(Provider::Gemini, &g).as_deref(), Some("x()"));
        let o = json!({"choices":[{"message":{"content":"y"}}]});
        assert_eq!(parse_text(Provider::Openai, &o).as_deref(), Some("y"));
        let c = json!({"content":[{"type":"text","text":"z"}]});
        assert_eq!(parse_text(Provider::Claude, &c).as_deref(), Some("z"));
        let l = json!({"response":"w","done":true});
        assert_eq!(parse_text(Provider::Ollama, &l).as_deref(), Some("w"));
        assert_eq!(parse_text(Provider::Ollama, &json!({"response":""})), None);
        assert_eq!(parse_text(Provider::Openai, &json!({})), None);
    }

    #[test]
    fn maps_http_errors_to_typed_status() {
        assert_eq!(status_for_http(401, ""), ProviderStatus::NotSignedIn);
        assert_eq!(status_for_http(429, ""), ProviderStatus::QuotaExceeded);
        assert_eq!(status_for_http(400, "You exceeded your current quota"), ProviderStatus::QuotaExceeded);
        assert_eq!(status_for_http(400, "API key not valid"), ProviderStatus::NotSignedIn);
        assert!(matches!(status_for_http(500, "boom"), ProviderStatus::Error(m) if m.contains("500")));
    }

    #[tokio::test]
    async fn aborting_cancels_a_hanging_request() {
        // Servidor que acepta y no responde nunca: la petición debe poder cancelarse.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (_s, _) = listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(30)).await;
        });
        let spec = HttpSpec { url: format!("http://127.0.0.1:{port}/x"), headers: vec![], body: json!({}) };
        let c = client().unwrap();
        let (fut, handle) = futures_util::future::abortable(async move { complete(&c, &spec, Provider::Openai).await });
        let t = tokio::spawn(fut);
        tokio::time::sleep(Duration::from_millis(100)).await;
        handle.abort();
        let r = tokio::time::timeout(Duration::from_secs(2), t).await.expect("debe terminar rápido").unwrap();
        assert!(r.is_err(), "abortada");
    }
}
