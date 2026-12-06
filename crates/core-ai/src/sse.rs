use std::ops::ControlFlow;

use crate::AiError;

const MAX_EVENT_BYTES: usize = 1024 * 1024;

#[derive(PartialEq, Eq)]
pub enum SseEvent {
    Message { event: Option<String>, data: String },
    Done,
}

#[derive(Default)]
pub struct SseDecoder {
    line: Vec<u8>,
    event: Option<String>,
    data: Option<String>,
    seen_line: bool,
    skip_lf: bool,
    stopped: bool,
}

impl SseDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Dispatches events only after the blank line ending a frame. A partial frame at EOF
    /// is not a valid event and cannot mark a response as completed.
    pub fn push(
        &mut self,
        bytes: &[u8],
        mut on_event: impl FnMut(SseEvent) -> ControlFlow<()>,
    ) -> Result<ControlFlow<()>, AiError> {
        if self.stopped {
            return Ok(ControlFlow::Break(()));
        }
        for &byte in bytes {
            if std::mem::take(&mut self.skip_lf) && byte == b'\n' {
                continue;
            }
            if matches!(byte, b'\r' | b'\n') {
                self.skip_lf = byte == b'\r';
                if let Some(event) = self.end_line()? {
                    let done = event == SseEvent::Done;
                    if on_event(event).is_break() || done {
                        self.stopped = true;
                        return Ok(ControlFlow::Break(()));
                    }
                }
            } else {
                if self.line.len() == MAX_EVENT_BYTES {
                    return Err(AiError::Parse("SSE line exceeds limit".into()));
                }
                self.line.push(byte);
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    fn end_line(&mut self) -> Result<Option<SseEvent>, AiError> {
        let line = std::str::from_utf8(&self.line)
            .map_err(|_| AiError::Parse("invalid SSE UTF-8".into()))?;
        let line = if !std::mem::replace(&mut self.seen_line, true) {
            line.strip_prefix('\u{feff}').unwrap_or(line)
        } else {
            line
        };
        let message = if line.is_empty() {
            let event = self.event.take().filter(|name| !name.is_empty());
            self.data.take().map(|data| {
                if data == "[DONE]" {
                    SseEvent::Done
                } else {
                    SseEvent::Message { event, data }
                }
            })
        } else {
            let (field, value) = line.split_once(':').unwrap_or((line, ""));
            let value = value.strip_prefix(' ').unwrap_or(value);
            match field {
                "event" => self.event = Some(value.into()),
                "data" => {
                    if let Some(data) = &mut self.data {
                        if data.len() + 1 + value.len() > MAX_EVENT_BYTES {
                            return Err(AiError::Parse("SSE frame exceeds limit".into()));
                        }
                        data.push('\n');
                        data.push_str(value);
                    } else {
                        self.data = Some(value.into());
                    }
                }
                _ => {}
            }
            None
        };
        self.line.clear();
        Ok(message)
    }
}
