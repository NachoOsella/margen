use std::fmt;

use crate::error::TransportError;

/// The HTTP method of a request this crate sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// Reads a resource.
    Get,
    /// Creates a resource.
    Post,
    /// Creates or replaces a resource.
    Put,
    /// Changes a resource.
    Patch,
}

impl Method {
    /// The method as the wire spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
        }
    }
}

impl fmt::Display for Method {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One transport-agnostic request.
///
/// [`Debug`] redacts the `Authorization` header and reports the body length instead of its
/// contents, because request bodies carry notes.
#[derive(Clone, PartialEq, Eq)]
pub struct HttpRequest {
    /// The method.
    pub method: Method,
    /// The absolute URL.
    pub url: String,
    /// Header name and value pairs, in the order they are sent.
    pub headers: Vec<(String, String)>,
    /// The raw body, if any.
    pub body: Option<Vec<u8>>,
}

impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("headers", &RedactedHeaders(&self.headers))
            .field("body_len", &self.body.as_ref().map(Vec::len))
            .finish()
    }
}

/// Header pairs as `Debug` sees them: the credential header is redacted, everything else is
/// printed as reported.
struct RedactedHeaders<'a>(&'a [(String, String)]);

impl fmt::Debug for RedactedHeaders<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut map = f.debug_map();
        for (name, value) in self.0 {
            if name.eq_ignore_ascii_case("authorization") {
                map.entry(name, &"<redacted>");
            } else {
                map.entry(name, value);
            }
        }
        map.finish()
    }
}

/// One transport-agnostic response.
///
/// [`Debug`] prints the body length instead of its contents: a response body can carry a token
/// or a note.
#[derive(Clone, PartialEq, Eq)]
pub struct HttpResponse {
    /// The HTTP status code.
    pub status: u16,
    /// Response headers, in the order the transport reported them.
    pub headers: Vec<(String, String)>,
    /// The raw body.
    pub body: Vec<u8>,
}

impl fmt::Debug for HttpResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpResponse")
            .field("status", &self.status)
            .field("headers", &RedactedHeaders(&self.headers))
            .field("body_len", &self.body.len())
            .finish()
    }
}

impl HttpResponse {
    /// The first value of a header, compared case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        header(&self.headers, name)
    }
}

/// The first value of a header, compared case-insensitively.
pub(crate) fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// Sends [`HttpRequest`]s and returns [`HttpResponse`]s.
///
/// The crate ships `ReqwestHttp` for native builds behind the `reqwest` feature. Margen Web
/// implements the trait over the browser's `fetch`, and tests implement it over a scripted
/// response queue, so nothing else in the crate knows which transport runs.
///
/// A non-success status is a response, not an error: the client maps it to a typed
/// [`GithubError`](crate::GithubError). `request` only fails when no response arrives.
///
/// The futures are not declared `Send`, so a caller that spawns them on a multithreaded runtime
/// adds its own bounds.
#[allow(async_fn_in_trait)]
pub trait HttpClient {
    /// Performs one request.
    async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError>;
}
