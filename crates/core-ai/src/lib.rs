//! Provider-independent AI requests and the desktop ChatGPT OAuth protocol.

pub mod context;
pub mod error;
pub mod http;
pub mod oauth;
pub mod openai;
pub mod provider;
#[cfg(all(not(target_arch = "wasm32"), feature = "reqwest"))]
pub mod reqwest_http;
pub mod sse;
pub mod tasks;

mod sha256;

pub use context::*;
pub use error::{AiError, TransportError};
pub use openai::OpenAiSiwcClient;
pub use provider::*;
pub use tasks::*;

#[cfg(test)]
mod tests;
