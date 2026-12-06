use std::{ops::ControlFlow, time::Duration};

use crate::TransportError;
use crate::http::{Headers, HttpClient, HttpRequest, HttpResponse, Method, StreamHead, success};

const MAX_BUFFERED_BODY: usize = 4 * 1024 * 1024;

pub struct ReqwestHttp(reqwest::Client);

impl ReqwestHttp {
    pub fn new() -> Result<Self, TransportError> {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(60))
            .build()
            .map(Self)
            .map_err(|_| TransportError)
    }

    async fn send(
        &self,
        request: HttpRequest,
        buffered: bool,
    ) -> Result<reqwest::Response, TransportError> {
        let method = match request.method {
            Method::Get => reqwest::Method::GET,
            Method::Post => reqwest::Method::POST,
        };
        let mut builder = self.0.request(method, request.url);
        if buffered {
            builder = builder.timeout(Duration::from_secs(60));
        }
        for (name, value) in request.headers {
            let mut value =
                reqwest::header::HeaderValue::from_str(&value).map_err(|_| TransportError)?;
            if name.eq_ignore_ascii_case("authorization") {
                value.set_sensitive(true);
            }
            builder = builder.header(name, value);
        }
        builder
            .body(request.body)
            .send()
            .await
            .map_err(|_| TransportError)
    }
}

fn headers(response: &reqwest::Response) -> Headers {
    response
        .headers()
        .iter()
        .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.into())))
        .collect()
}

async fn buffered(mut response: reqwest::Response) -> Result<Vec<u8>, TransportError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| TransportError)? {
        if chunk.len() > MAX_BUFFERED_BODY - body.len() {
            return Err(TransportError);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

impl HttpClient for ReqwestHttp {
    async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let response = self.send(request, true).await?;
        Ok(HttpResponse {
            status: response.status().as_u16(),
            headers: headers(&response),
            body: buffered(response).await?,
        })
    }

    async fn request_stream(
        &self,
        request: HttpRequest,
        on_chunk: &mut dyn FnMut(&[u8]) -> ControlFlow<()>,
    ) -> Result<StreamHead, TransportError> {
        let mut response = self.send(request, false).await?;
        let mut head = StreamHead {
            status: response.status().as_u16(),
            headers: headers(&response),
            error_body: Vec::new(),
        };
        if success(head.status) {
            while let Some(chunk) = response.chunk().await.map_err(|_| TransportError)? {
                if on_chunk(&chunk).is_break() {
                    break;
                }
            }
        } else {
            head.error_body = buffered(response).await?;
        }
        Ok(head)
    }
}
