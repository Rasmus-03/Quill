/// OpenRouter provider for AI text generation
use reqwest::Client;
use crate::cmd::{CommandSpec, Error, Provider};
use serde_json::json;

const OPENROUTER_API_URL: &str = "https://openrouter.ai/api/v1";
const MAX_RETRIES: usize = 3;

pub struct OpenRouterProvider {
    client: Client,
}

impl OpenRouterProvider {
    pub fn new() -> Self {
        Self {
            client: Client::builder()
                .timeout(std::time::Duration::from_secs(60))
                .build()
                .unwrap(),
        }
    }

    pub async fn send(&self, prompt: &str) -> Result<String, Error> {
        let body = json!({
            "model": "meta-llama/llama-3-70b-instruct",
            "messages": [
                {"role": "user", "content": prompt}
            ]
        });

        loop {
            let response = self.client
                .post(OPENROUTER_API_URL)
                .header("Authorization", std::env::var("OPENROUTER_API_KEY").unwrap_or_default())
                .header("Content-Type", "application/json")
                .json(&body)
                .send()
                .await?;

            match response.status().as_u16() {
                200..=299 => {
                    let json: serde_json::Value = response.json().await?;
                    Ok(format!("{}", json["output"]["text"]))
                }
                _ => return Err(Error::ApiCallFailed),
            }
        }
    }

    pub fn name(&self) -> &'static str {
        "OpenRouter"
    }
}

impl CommandSpec for OpenRouterProvider {
    fn command_name(&self) -> &'static str {
        self.name()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_provider_name() {
        let provider = OpenRouterProvider::new();
        assert_eq!(provider.name(), "OpenRouter");
    }
}