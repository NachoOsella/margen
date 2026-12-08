//! The browser [`HttpClient`] built on `fetch`.
//!
//! Margen Web sends its GitHub calls through the page's own `fetch`, so the browser attaches the
//! cookie and CORS rules and no second TLS stack is compiled to wasm. Requests are the same
//! transport-agnostic [`HttpRequest`] the native client sends, including the `Authorization`
//! header; no error here repeats a header or a URL, because a message can reach a log.

use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Request, RequestInit, RequestMode, RequestRedirect, Response};

use crate::error::TransportError;
use crate::http::{HttpClient, HttpRequest, HttpResponse};

/// Sends requests with `window.fetch` or a worker's `fetch`.
#[derive(Clone, Debug, Default)]
pub struct FetchHttp;

impl HttpClient for FetchHttp {
    async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let init = RequestInit::new();
        init.set_method(request.method.as_str());
        init.set_mode(RequestMode::Cors);

        let headers = web_sys::Headers::new().map_err(|_| failed())?;
        for (name, value) in &request.headers {
            headers.append(name, value).map_err(|_| failed())?;
        }
        init.set_headers(&headers);

        if let Some(body) = &request.body {
            init.set_redirect(RequestRedirect::Error);
            let bytes = js_sys::Uint8Array::from(body.as_slice());
            init.set_body(&bytes);
        }

        let input = Request::new_with_str_and_init(&request.url, &init)
            .map_err(|_| TransportError::new("the browser refused to build the request"))?;
        let promise = fetch(&input)?;
        let value = JsFuture::from(promise).await.map_err(|_| failed())?;
        let response: Response = value
            .dyn_into()
            .map_err(|_| TransportError::new("the browser answered with no response"))?;

        let status = response.status();
        let headers = response_headers(&response);
        let buffer = response.array_buffer().map_err(|_| failed())?;
        let buffer = JsFuture::from(buffer).await.map_err(|_| failed())?;
        let body = js_sys::Uint8Array::new(&buffer).to_vec();

        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}

/// The page or worker `fetch`, whichever this global scope provides.
fn fetch(input: &Request) -> Result<js_sys::Promise, TransportError> {
    if let Some(window) = web_sys::window() {
        return Ok(window.fetch_with_request(input));
    }
    if let Ok(scope) = js_sys::global().dyn_into::<web_sys::WorkerGlobalScope>() {
        return Ok(scope.fetch_with_request(input));
    }
    Err(TransportError::new(
        "this page has no fetch, so GitHub cannot be reached",
    ))
}

/// The response headers as name and value pairs, skipping anything the browser will not expose.
fn response_headers(response: &Response) -> Vec<(String, String)> {
    let headers = response.headers();
    let Ok(Some(entries)) = js_sys::try_iter(headers.unchecked_ref()) else {
        return Vec::new();
    };
    let mut pairs = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else {
            continue;
        };
        let pair = js_sys::Array::from(&entry);
        if let (Some(name), Some(value)) = (pair.get(0).as_string(), pair.get(1).as_string()) {
            pairs.push((name, value));
        }
    }
    pairs
}

/// A fixed message: a browser exception can quote a header value, and the `Authorization` header
/// carries the credential.
fn failed() -> TransportError {
    TransportError::new("the browser could not complete the GitHub request")
}
