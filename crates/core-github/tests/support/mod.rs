//! A scripted [`HttpClient`] for the integration tests: every request is recorded and answered
//! from a queue, so no test touches the network.

#![allow(dead_code)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use core_github::{HttpClient, HttpRequest, HttpResponse, TransportError};

#[derive(Clone, Default)]
pub struct MockHttp {
    inner: Arc<Inner>,
}

#[derive(Default)]
struct Inner {
    calls: Mutex<Vec<HttpRequest>>,
    responses: Mutex<VecDeque<HttpResponse>>,
}

impl MockHttp {
    /// A mock with no queued answers.
    pub fn new() -> Self {
        Self::default()
    }

    /// Queues one answer.
    pub fn push(&self, response: HttpResponse) -> &Self {
        self.inner
            .responses
            .lock()
            .expect("the response queue is not poisoned")
            .push_back(response);
        self
    }

    /// Every request the client sent, in order.
    pub fn calls(&self) -> Vec<HttpRequest> {
        self.inner
            .calls
            .lock()
            .expect("the request log is not poisoned")
            .clone()
    }

    /// The number of requests the client sent.
    pub fn len(&self) -> usize {
        self.inner.calls.lock().expect("the request log").len()
    }
}

impl HttpClient for MockHttp {
    async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        self.inner
            .calls
            .lock()
            .expect("the request log is not poisoned")
            .push(request);
        self.inner
            .responses
            .lock()
            .expect("the response queue is not poisoned")
            .pop_front()
            .ok_or_else(|| TransportError::new("the mock has no answer queued"))
    }
}

/// A JSON answer with no extra headers.
pub fn json(status: u16, body: serde_json::Value) -> HttpResponse {
    HttpResponse {
        status,
        headers: Vec::new(),
        body: serde_json::to_vec(&body).expect("a JSON answer"),
    }
}

/// A JSON answer with headers.
pub fn json_with_headers(
    status: u16,
    body: serde_json::Value,
    headers: &[(&str, &str)],
) -> HttpResponse {
    let mut response = json(status, body);
    response.headers = headers
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    response
}

/// A plain-text answer, for proxy and gateway failures.
pub fn text(status: u16, body: &str) -> HttpResponse {
    HttpResponse {
        status,
        headers: Vec::new(),
        body: body.as_bytes().to_vec(),
    }
}

/// The JSON body of a recorded request.
pub fn body(request: &HttpRequest) -> serde_json::Value {
    let bytes = request.body.as_deref().expect("a request body");
    serde_json::from_slice(bytes).expect("a JSON request body")
}

/// The first value of a header on a recorded request, compared case-insensitively.
pub fn header<'a>(request: &'a HttpRequest, name: &str) -> Option<&'a str> {
    request
        .headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}
