mod support;

use core_github::{
    AuthServiceClient, DEFAULT_AUTH_SERVICE_URL, DesktopPickupPoll, GithubError, Method, Token,
    s256_challenge, validate_service_url,
};
use pollster::block_on;
use serde_json::json;
use support::{MockHttp, body, header, json, text};

const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

#[test]
fn service_url_validation_and_rfc_7636_challenge() {
    assert_eq!(s256_challenge(VERIFIER), CHALLENGE);
    for url in [
        DEFAULT_AUTH_SERVICE_URL,
        "https://auth.test:8443/staging",
        "http://localhost:8787",
        "http://127.0.0.1:8787",
    ] {
        assert!(validate_service_url(url).is_ok(), "{url}");
    }
    for url in [
        "https://",
        "http://auth.test",
        "http://localhost.evil.test",
        "http://127.0.0.1:65536",
        "http://[::1]",
        "http://localhost\\@evil.test",
        "https://user:password@auth.test",
        "https://auth.test?query=1",
        "https://auth.test/#fragment",
    ] {
        assert!(validate_service_url(url).is_err(), "{url}");
    }
}

#[test]
fn desktop_handoff_sends_only_the_challenge_then_polls_and_collects_tokens() {
    let http = MockHttp::new();
    http.push(json(
        200,
        json!({
            "handoff_id": "test-handoff",
            "authorize_url": "https://github.com/login/oauth/authorize?state=test-state",
            "expires_in": 180,
        }),
    ));
    http.push(text(202, ""));
    http.push(json(
        200,
        json!({
            "access_token": "example-access-secret",
            "refresh_token": "example-refresh-secret",
            "expires_in": 60,
            "refresh_token_expires_in": 180,
            "scopes": ["repo"],
            "user": { "login": "octocat", "id": 42 },
        }),
    ));
    http.push(text(403, ""));
    http.push(text(410, ""));
    let client = AuthServiceClient::new(http.clone(), "https://auth.test/").unwrap();
    let handoff = block_on(client.start_desktop_login(VERIFIER.to_owned())).unwrap();
    assert_eq!(handoff.expires_in, 180);
    let debug = format!("{handoff:?}");
    assert!(!debug.contains(VERIFIER));
    assert!(!debug.contains("test-state"));
    assert_eq!(
        block_on(client.poll_desktop_pickup(&handoff)).unwrap(),
        DesktopPickupPoll::Pending
    );
    let DesktopPickupPoll::Ready(bundle) = block_on(client.poll_desktop_pickup(&handoff)).unwrap()
    else {
        panic!("expected OAuth credentials");
    };
    assert_eq!(bundle.access_token.expose(), "example-access-secret");
    assert_eq!(
        bundle.refresh_token.as_ref().unwrap().expose(),
        "example-refresh-secret"
    );
    assert_eq!(bundle.expires_in, Some(60));
    assert_eq!(bundle.refresh_token_expires_in, Some(180));
    assert_eq!(bundle.scopes, ["repo"]);
    assert_eq!(bundle.user.as_ref().unwrap().id, 42);
    assert!(!format!("{bundle:?}").contains("-secret"));
    assert_eq!(
        block_on(client.poll_desktop_pickup(&handoff)).unwrap(),
        DesktopPickupPoll::Declined
    );
    assert_eq!(
        block_on(client.poll_desktop_pickup(&handoff)).unwrap(),
        DesktopPickupPoll::Expired
    );

    let calls = http.calls();
    assert_eq!(calls[0].url, "https://auth.test/api/auth/start");
    assert_eq!(
        body(&calls[0]),
        json!({ "client": "desktop", "handoff_challenge": CHALLENGE })
    );
    for call in &calls[1..] {
        assert_eq!(call.method, Method::Post);
        assert_eq!(call.url, "https://auth.test/api/auth/desktop/pickup");
        assert_eq!(
            body(call),
            json!({ "handoff_id": "test-handoff", "handoff_verifier": VERIFIER })
        );
        assert!(!format!("{call:?}").contains(VERIFIER));
    }
}

#[test]
fn refresh_revoke_and_service_errors_keep_credentials_out_of_diagnostics() {
    let http = MockHttp::new();
    http.push(json(
        200,
        json!({ "access_token": "updated-access", "scope": "repo, offline_access" }),
    ));
    http.push(text(204, ""));
    http.push(json(401, json!({ "error": "test-secret" })));
    http.push(json(200, json!({ "access_token": ["test-secret"] })));
    let client = AuthServiceClient::new(http.clone(), "https://auth.test").unwrap();
    let token = Token::new("test-secret");
    let bundle = block_on(client.refresh_desktop_tokens(&token)).unwrap();
    assert_eq!(bundle.access_token.expose(), "updated-access");
    assert!(bundle.refresh_token.is_none());
    assert_eq!(bundle.scopes, ["repo", "offline_access"]);
    block_on(client.revoke_desktop_grant(&token)).unwrap();

    let error = block_on(client.refresh_desktop_tokens(&token)).unwrap_err();
    assert!(matches!(error, GithubError::Unauthorized { .. }));
    assert!(!format!("{error} {error:?}").contains(token.expose()));
    let error = block_on(client.refresh_desktop_tokens(&token)).unwrap_err();
    assert!(matches!(error, GithubError::AuthService(_)));
    assert!(!format!("{error} {error:?}").contains(token.expose()));

    let calls = http.calls();
    assert_eq!(calls[0].url, "https://auth.test/api/auth/desktop/refresh");
    assert_eq!(body(&calls[0]), json!({ "refresh_token": "test-secret" }));
    assert_eq!(calls[1].url, "https://auth.test/api/auth/desktop/revoke");
    assert_eq!(
        header(&calls[1], "Authorization"),
        Some("Bearer test-secret")
    );
    assert!(!format!("{calls:?}").contains(token.expose()));
}
