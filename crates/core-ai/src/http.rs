use std::{fmt, ops::ControlFlow};

use crate::TransportError;

pub type Headers = Vec<(String, String)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

pub struct HttpRequest {
    pub method: Method,
    pub url: String,
    pub headers: Headers,
    pub body: Vec<u8>,
}

impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .finish_non_exhaustive()
    }
}

pub struct HttpResponse {
    pub status: u16,
    pub headers: Headers,
    pub body: Vec<u8>,
}

impl fmt::Debug for HttpResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpResponse")
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

pub struct StreamHead {
    pub status: u16,
    pub headers: Headers,
    /// Buffered for non-success status codes only.
    pub error_body: Vec<u8>,
}

impl fmt::Debug for StreamHead {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamHead")
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

pub(crate) fn success(status: u16) -> bool {
    (200..300).contains(&status)
}

/// Futures need not be Send: a desktop task runs them on its own thread and browser
/// transports can await browser APIs directly.
#[allow(async_fn_in_trait)]
pub trait HttpClient {
    async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError>;

    /// Calls on_chunk only on success. Stops reading when the callback returns Break.
    async fn request_stream(
        &self,
        request: HttpRequest,
        on_chunk: &mut dyn FnMut(&[u8]) -> ControlFlow<()>,
    ) -> Result<StreamHead, TransportError>;
}

impl<T: HttpClient + ?Sized> HttpClient for &T {
    async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        (**self).request(request).await
    }

    async fn request_stream(
        &self,
        request: HttpRequest,
        on_chunk: &mut dyn FnMut(&[u8]) -> ControlFlow<()>,
    ) -> Result<StreamHead, TransportError> {
        (**self).request_stream(request, on_chunk).await
    }
}
