//! A provider-independent agent loop: stream, run requested tools, feed results back.

use std::ops::ControlFlow;

use crate::{
    AiClient, AiError, ChatMessage, ChatRequest, InputItem, StreamEvent, TokenUsage, ToolCall,
    ToolResult,
};

pub const DEFAULT_MAX_AGENT_STEPS: u8 = 8;
pub const MAX_AGENT_STEPS: u8 = 16;

/// Clamps a configured step limit to `1..=MAX_AGENT_STEPS`.
pub fn clamp_agent_steps(steps: u8) -> u8 {
    steps.clamp(1, MAX_AGENT_STEPS)
}

/// Runs the tools the model requests. Implementations decide permissions and must never
/// write to the vault: proposal tools only record a proposal for the user.
#[allow(async_fn_in_trait)]
pub trait ToolExecutor {
    async fn execute(&mut self, call: &ToolCall) -> ToolResult;

    fn is_cancelled(&self) -> bool {
        false
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentEvent {
    /// A new model request; `step` starts at 1.
    StepStarted {
        step: u8,
    },
    TextDelta(String),
    ReasoningDelta(String),
    ToolCallStarted {
        call_id: String,
        name: String,
    },
    ToolCallFinished {
        call: ToolCall,
        result: ToolResult,
    },
    /// Usage of one step.
    Usage(TokenUsage),
    /// The final answer of the turn.
    Completed {
        full_text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentOutcome {
    pub full_text: String,
    pub steps: u8,
    /// Usage summed over all steps.
    pub usage: TokenUsage,
    /// Intermediate assistant text, tool calls and tool outputs, in order.
    pub items: Vec<InputItem>,
}

/// Runs one user turn for at most `max_steps` model requests (clamped to `1..=16`).
///
/// Each step streams a response. Tool calls are executed in order and appended to
/// `request.extra_items` as `FunctionCall` + `FunctionCallOutput`; the loop stops when a
/// response has no tool calls. Returns `ToolLoopLimit` when the last step still asks for
/// tools, and `Cancelled` when `on_event` breaks or the executor reports cancellation.
pub async fn run_agent_turn<C: AiClient, E: ToolExecutor>(
    client: &C,
    mut request: ChatRequest,
    executor: &mut E,
    max_steps: u8,
    on_event: &mut dyn FnMut(AgentEvent) -> ControlFlow<()>,
) -> Result<AgentOutcome, AiError> {
    let max_steps = clamp_agent_steps(max_steps);
    let first_item = request.extra_items.len();
    let mut usage = TokenUsage::default();
    for step in 1..=max_steps {
        if executor.is_cancelled() {
            return Err(AiError::Cancelled);
        }
        emit(on_event, AgentEvent::StepStarted { step })?;
        let mut calls = Vec::new();
        let mut full_text = None;
        let mut cancelled = false;
        client
            .stream_response(&request, &mut |event| {
                let forwarded = match event {
                    StreamEvent::Delta(delta) => Some(AgentEvent::TextDelta(delta)),
                    StreamEvent::ReasoningDelta(delta) => Some(AgentEvent::ReasoningDelta(delta)),
                    StreamEvent::ToolCallStarted { call_id, name } => {
                        Some(AgentEvent::ToolCallStarted { call_id, name })
                    }
                    StreamEvent::ToolCallDelta { .. } => None,
                    StreamEvent::ToolCallReady(call) => {
                        calls.push(call);
                        None
                    }
                    StreamEvent::Usage(step_usage) => {
                        usage.input_tokens += step_usage.input_tokens;
                        usage.output_tokens += step_usage.output_tokens;
                        Some(AgentEvent::Usage(step_usage))
                    }
                    StreamEvent::Completed { full_text: text } => {
                        full_text = Some(text);
                        None
                    }
                };
                let flow = forwarded.map_or(ControlFlow::Continue(()), &mut *on_event);
                if flow.is_break() || executor.is_cancelled() {
                    cancelled = true;
                    return ControlFlow::Break(());
                }
                ControlFlow::Continue(())
            })
            .await?;
        if cancelled {
            return Err(AiError::Cancelled);
        }
        let full_text = full_text.ok_or_else(|| AiError::Parse("missing completion".into()))?;
        if calls.is_empty() {
            emit(
                on_event,
                AgentEvent::Completed {
                    full_text: full_text.clone(),
                },
            )?;
            return Ok(AgentOutcome {
                full_text,
                steps: step,
                usage,
                items: request.extra_items.split_off(first_item),
            });
        }
        if step == max_steps {
            return Err(AiError::ToolLoopLimit);
        }
        if !full_text.trim().is_empty() {
            request
                .extra_items
                .push(InputItem::Message(ChatMessage::assistant(full_text)));
        }
        for call in calls {
            if executor.is_cancelled() {
                return Err(AiError::Cancelled);
            }
            let mut result = executor.execute(&call).await;
            // Keep the pairing intact even if an executor forgets the id.
            result.call_id = call.call_id.clone();
            emit(
                on_event,
                AgentEvent::ToolCallFinished {
                    call: call.clone(),
                    result: result.clone(),
                },
            )?;
            request.extra_items.push(InputItem::FunctionCall(call));
            request
                .extra_items
                .push(InputItem::FunctionCallOutput(result));
        }
    }
    Err(AiError::ToolLoopLimit)
}

fn emit(
    on_event: &mut dyn FnMut(AgentEvent) -> ControlFlow<()>,
    event: AgentEvent,
) -> Result<(), AiError> {
    match on_event(event) {
        ControlFlow::Continue(()) => Ok(()),
        ControlFlow::Break(()) => Err(AiError::Cancelled),
    }
}
