use core_github::{HttpClient, HttpRequest, HttpResponse, TransportError};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Request, RequestCache, RequestCredentials, RequestInit, RequestMode, RequestRedirect, Response,
};

/// Sends requests to the current origin with its session cookie, from a window or worker.
#[derive(Clone, Debug, Default)]
pub struct SameOriginFetchHttp;

impl HttpClient for SameOriginFetchHttp {
    async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let init = RequestInit::new();
        init.set_method(request.method.as_str());
        init.set_mode(RequestMode::SameOrigin);
        init.set_credentials(RequestCredentials::Include);
        init.set_redirect(RequestRedirect::Error);
        init.set_cache(RequestCache::NoStore);

        let headers = web_sys::Headers::new().map_err(|_| failed())?;
        for (name, value) in &request.headers {
            if !name.eq_ignore_ascii_case("Authorization") {
                headers.append(name, value).map_err(|_| failed())?;
            }
        }
        init.set_headers(&headers);
        if let Some(body) = &request.body {
            init.set_body(&js_sys::Uint8Array::from(body.as_slice()));
        }
        let input = Request::new_with_str_and_init(&request.url, &init).map_err(|_| failed())?;
        let promise = if let Some(window) = web_sys::window() {
            window.fetch_with_request(&input)
        } else {
            js_sys::global()
                .dyn_into::<web_sys::WorkerGlobalScope>()
                .map_err(|_| failed())?
                .fetch_with_request(&input)
        };
        let response: Response = JsFuture::from(promise)
            .await
            .map_err(|_| failed())?
            .dyn_into()
            .map_err(|_| failed())?;
        let headers = response.headers().entries();
        let mut pairs = Vec::new();
        for entry in headers {
            let pair = js_sys::Array::from(&entry.map_err(|_| failed())?);
            if let (Some(name), Some(value)) = (pair.get(0).as_string(), pair.get(1).as_string()) {
                pairs.push((name, value));
            }
        }
        let buffer = response.array_buffer().map_err(|_| failed())?;
        let buffer = JsFuture::from(buffer).await.map_err(|_| failed())?;
        Ok(HttpResponse {
            status: response.status(),
            headers: pairs,
            body: js_sys::Uint8Array::new(&buffer).to_vec(),
        })
    }
}

fn failed() -> TransportError {
    TransportError::new("the browser could not complete the same-origin request")
}
