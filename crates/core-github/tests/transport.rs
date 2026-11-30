//! The native transport builds a rustls client and fits the shared interfaces. No test opens a
//! connection: the API tests use the scripted [`HttpClient`].

#![cfg(all(feature = "reqwest", not(target_arch = "wasm32")))]

use core_github::{GithubClient, HttpClient, ReqwestHttp, Token};

#[test]
fn the_native_client_builds_and_can_be_shared() {
    fn assert_shareable<T: HttpClient + Send + Sync + Clone + 'static>(_: &T) {}

    let http = ReqwestHttp::new().expect("rustls initializes without OpenSSL");
    assert_shareable(&http);

    let _client = GithubClient::new(http.clone(), Token::new("ghp_test_secret"));
    let _flow = core_github::DeviceFlow::new(http, "client-abc");
}
