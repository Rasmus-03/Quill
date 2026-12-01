mod openrouter;
mod huggingface;
pub use self::{openrouter::OpenRouterProvider, huggingface::HuggingFaceProvider};

/// Available AI providers for WordCraft
#[derive(Clone)]
pub enum Provider {
    OpenRouter(OpenRouterProvider),
    HuggingFace(HuggingFaceProvider),
}

impl Provider {
    pub async fn send_prompt(&self, prompt: &str) -> Result<String, crate::Error> {
        match self {
            Self::OpenRouter(provider) => provider.send(prompt).await,
            Self::HuggingFace(provider) => provider.send(prompt).await,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::OpenRouter(_) => "OpenRouter",
            Self::HuggingFace(_) => "Hugging Face Hub",
        }
    }
}