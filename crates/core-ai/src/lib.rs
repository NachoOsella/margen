//! Provider-independent AI requests, the agent loop and tool catalog, the study pedagogy, and
//! the ChatGPT (OAuth), OpenAI API key and Ollama clients.

pub mod agent;
pub mod client;
pub mod context;
pub mod error;
pub mod http;
pub mod oauth;
pub mod ollama;
pub mod openai;
pub mod pedagogy;
pub mod provider;
#[cfg(all(not(target_arch = "wasm32"), feature = "reqwest"))]
pub mod reqwest_http;
pub mod sse;
pub mod tasks;
pub mod tools;

mod sha256;

pub use context::*;
pub use error::{AiError, TransportError};
pub use agent::*;
pub use client::*;
pub use ollama::{OLLAMA_DEFAULT_BASE, OllamaClient};
pub use openai::{OPENAI_API_BASE, OpenAiApiKeyClient, OpenAiSiwcClient, SiwcSession, rank_models};
pub use pedagogy::*;
pub use provider::*;
pub use tasks::*;
pub use tools::*;

#[cfg(test)]
mod tests;
