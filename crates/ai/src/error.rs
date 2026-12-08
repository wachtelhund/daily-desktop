//! Typed errors for the AI layer.

use std::time::Duration;

/// Everything an AI job can fail with. `Clone` so it can travel in job events.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AiError {
    /// The `claude` CLI is missing or not logged in. The agent has to set it up
    /// (`daily sources enable ai` after installing/logging in); Daily never asks
    /// for API keys itself.
    #[error("setup needed: {tool}")]
    SetupNeeded { tool: &'static str },
    #[error("timed out after {0:?}")]
    Timeout(Duration),
    #[error("cancelled")]
    Cancelled,
    /// The CLI ran but reported an error (rate limit, overload, bad flag, ...).
    #[error("claude failed: {0}")]
    Command(String),
    /// The model answered, but not in the shape the job needs (even after repair).
    #[error("could not parse AI output: {0}")]
    Parse(String),
    #[error("io error: {0}")]
    Io(String),
    /// The feature runs through the user's own agent (signed webhook), never a
    /// local model: "Let AI fix it", free questions, AI-sheet assist.
    #[error("{0} runs through your agent: connect it in ~/.daily/agent.json")]
    AgentOnly(&'static str),
    /// A caller-supplied value was rejected (e.g. an unsafe model alias).
    #[error("invalid input: {0}")]
    Invalid(String),
}

impl AiError {
    pub(crate) const CLAUDE: AiError = AiError::SetupNeeded { tool: "claude" };

    /// True when retrying later cannot help until someone sets the tool up.
    pub fn is_setup_needed(&self) -> bool {
        matches!(self, AiError::SetupNeeded { .. })
    }
}

impl From<serde_json::Error> for AiError {
    fn from(e: serde_json::Error) -> Self {
        AiError::Parse(e.to_string())
    }
}

impl From<std::io::Error> for AiError {
    fn from(e: std::io::Error) -> Self {
        AiError::Io(e.to_string())
    }
}

/// Crossing into the shared `AiEngine` trait: a missing/unauthenticated CLI is
/// reported as "AI source not configured" so the runtime shows the setup state.
impl From<AiError> for daily_core::Error {
    fn from(e: AiError) -> Self {
        use daily_core::Error as E;
        match e {
            AiError::SetupNeeded { tool } => E::SetupNeeded {
                tool: tool.into(),
                hint: "the claude CLI is missing or signed out: install Claude Code and sign in"
                    .into(),
            },
            AiError::Timeout(d) => E::Timeout(d),
            AiError::Cancelled => E::Command("cancelled".into()),
            AiError::Command(m) | AiError::Invalid(m) => E::Command(m),
            e @ AiError::AgentOnly(_) => E::Command(e.to_string()),
            AiError::Parse(m) => E::Parse(m),
            AiError::Io(m) => E::Io(std::io::Error::other(m)),
        }
    }
}

pub type AiResult<T> = std::result::Result<T, AiError>;
