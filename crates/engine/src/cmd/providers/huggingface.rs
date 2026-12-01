/// Hugging Face Hub provider for AI text generation
use reqwest::Client;
use crate::cmd::{CommandSpec, Error};

const HF_API_URL: &str = "https://api.huggingface.co";
const MAX_RETRIES: usize = 3;

pub struct HuggingFaceProvider {
    client: Client,
}

impl HuggingFaceProvider {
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
            "inputs": prompt,
            "parameters": {
                "max_new_tokens": 500,
                "return_full_text": true
            }
        });

        loop {
            let response = self.client
                .post("https://api-inference.huggingface.co/v1/task/text-generation")
                .header("Authorization", std::env::var("HF_TOKEN").unwrap_or_default())
                .header("Content-Type", "application/json")
                .json(&body)
                .send()
                .await?;

            match response.status().as_u16() {
                200..=299 => {
                    let json: serde_json::Value = response.json().await?;
                    Ok(format!("{}", json["generated_output"]["token_sequence"]))
                }
                _ => return Err(Error::ApiCallFailed),
            }
        }
    }

    pub fn name(&self) -> &'static str {
        "Hugging Face Hub"
    }
}

impl CommandSpec for HuggingFaceProvider {
    fn command_name(&self) -> &'static str {
        self.name()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_provider_name() {
        let provider = HuggingFaceProvider::new();
        assert_eq!(provider.name(), "Hugging Face Hub");
    }
}