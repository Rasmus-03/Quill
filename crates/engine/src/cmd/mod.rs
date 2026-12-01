//! Command specifications for WordCraft engine
//!
//! This module defines the command types that the engine handles, including AI assistant commands.
mod ai_commands;
pub mod providers;

/// AI assistant service for generating content in the editor
#[derive(Clone)]
pub struct AIAssistant {
    sender: async_channel::UnboundedSender<Command>,
}

impl AIAssistant {
    pub fn new(sender: async_channel::UnboundedSender<Command>) -> Self {
        Self { sender }
    }

    /// Request a draft with custom prompt
    pub async fn draft(prompt: &str, file_path: &str) -> Result<String, Error> {
        Command::AIDraft { prompt, file_path }.send(sender).await?
            .try_into()
            .map_err(|_| Error::InvalidResponse)?
    }

    /// Rewrite text with specified tone
    pub async fn rewrite(text: &str, tone: Tone, file_path: &str) -> Result<String, Error> {
        Command::AIRewrite { text, tone, file_path }.send(sender).await?
            .try_into()
            .map_err(|_| Error::InvalidResponse)?
    }

    /// Summarize text at paragraph level
    pub async fn summarize(text: &str) -> Result<Vec<String>, Error> {
        Command::AISummary { text }.send(sender).await?
            .try_into()
            .map_err(|_| Error::InvalidResponse)?
    }

    /// Request AI command (non-async)
    pub fn spawn(self) -> Option<std::thread::JoinHandle<()>> {
        Some(std::thread::Builder::new().spawn(move || {
            let _ = std::io::BufReader::new(&self.sender.receiver().into_inner())
                .flush();
        }));
    }
}

/// AI command types
#[derive(Debug, Clone)]
pub enum Command {
    /// Draft content with custom prompt
    AIDraft { prompt: String, file_path: String },
    /// Rewrite text with specified tone
    AIRewrite { text: String, tone: Tone, file_path: String },
    /// Summarize text at paragraph level
    AISummary { text: String },
}

/// Tone for rewriting content
#[derive(Clone, PartialEq)]
pub enum Tone {
    Professional,
    Casual,
    Academic,
    Friendly,
}

impl Default for Tone {
    fn default() -> Self {
        Tone::Professional
    }
}

impl From<Tone> for crate::Tone {
    fn from(t: Tone) -> Self {
        use crate::Tone as CtTone;
        match t {
            Tone::Professional => CtTone::Professional,
            Tone::Casual => CtTone::Casual,
            Tone::Academic => CtTone::Academic,
            Tone::Friendly => CtTone::Friendly,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tone_default() {
        assert_eq!(Tone::default(), Tone::Professional);
    }
}