//! The native [`HttpClient`] built on `reqwest`.
//!
//! The crate enables it with the `reqwest` feature. It uses rustls, so the build needs no
//! OpenSSL, and any async runtime works because `reqwest`'s client does not bind to one until a
//! request awaits.

use crate::error::TransportError;
use crate::http::{HttpClient, HttpRequest, HttpResponse, Method};

/// Sends requests with `reqwest`.
#[derive(Clone, Debug)]
pub struct ReqwestHttp {
    client: reqwest::Client,
}

impl ReqwestHttp {
    /// Builds a client with rustls and no OpenSSL.
    ///
    /// The client has no timeout of its own, so the sync caller decides how long a poll or a
    /// push may take. Use [`ReqwestHttp::with_client`] for a configured client.
    pub fn new() -> Result<Self, TransportError> {
        let client = reqwest::Client::builder()
            .build()
            .map_err(transport_error)?;
        Ok(Self { client })
    }

    /// Wraps a client the caller configured, for a proxy, timeouts or a custom TLS setup.
    pub fn with_client(client: reqwest::Client) -> Self {
        Self { client }
    }
}

impl HttpClient for ReqwestHttp {
    async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let method = match request.method {
            Method::Get => reqwest::Method::GET,
            Method::Post => reqwest::Method::POST,
            Method::Put => reqwest::Method::PUT,
            Method::Patch => reqwest::Method::PATCH,
        };
        let mut builder = self.client.request(method, &request.url);
        for (name, value) in &request.headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        if let Some(body) = request.body {
            builder = builder.body(body);
        }

        let response = builder.send().await.map_err(transport_error)?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|value| (name.as_str().to_owned(), value.to_owned()))
            })
            .collect();
        let body = response.bytes().await.map_err(transport_error)?.to_vec();
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}

fn transport_error(error: reqwest::Error) -> TransportError {
    TransportError::new(error.to_string())
}
