mod support;

use core_github::{DeviceCode, DeviceFlow, DeviceFlowError, GithubError, Method, TokenPoll};
use serde_json::json;
use support::{MockHttp, header, json, text};

const BASE: &str = "https://github.test";
const CLIENT_ID: &str = "client-abc";

fn flow(http: &MockHttp) -> DeviceFlow<MockHttp> {
    DeviceFlow::with_base_url(http.clone(), CLIENT_ID, BASE)
}

fn device_code() -> DeviceCode {
    DeviceCode {
        device_code: "device-123".to_owned(),
        user_code: "ABCD-1234".to_owned(),
        verification_uri: "https://github.com/login/device".to_owned(),
        expires_in: 900,
        interval: 5,
    }
}

#[test]
fn a_device_code_request_sends_the_client_id_and_scopes() {
    let http = MockHttp::new();
    http.push(json(
        200,
        json!({
            "device_code": "device-123",
            "user_code": "ABCD-1234",
            "verification_uri": "https://github.com/login/device",
            "expires_in": 900,
            "interval": 5,
        }),
    ));

    let code = pollster::block_on(flow(&http).request_code(&["repo", "gist"]))
        .expect("GitHub issues a code");
    assert_eq!(code, device_code());

    let calls = http.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, Method::Post);
    assert_eq!(calls[0].url, format!("{BASE}/login/device/code"));
    assert_eq!(
        String::from_utf8(calls[0].body.clone().expect("a form body")).unwrap(),
        "client_id=client-abc&scope=repo%20gist"
    );
    assert_eq!(
        header(&calls[0], "content-type"),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(header(&calls[0], "accept"), Some("application/json"));
    assert_eq!(header(&calls[0], "user-agent"), Some("margen"));
}

#[test]
fn polling_reports_each_device_flow_state() {
    let http = MockHttp::new();
    http.push(json(200, json!({ "error": "authorization_pending" })));
    http.push(json(200, json!({ "error": "slow_down", "interval": 30 })));
    http.push(json(200, json!({ "error": "expired_token" })));
    http.push(json(200, json!({ "error": "access_denied" })));
    http.push(json(
        200,
        json!({ "access_token": "gho_secret", "token_type": "bearer", "scope": "repo" }),
    ));

    let flow = flow(&http);
    let code = device_code();
    let poll = || pollster::block_on(flow.poll(&code));

    assert_eq!(poll().expect("pending"), TokenPoll::Pending);
    let slow_down = poll().expect("slow down");
    assert_eq!(slow_down, TokenPoll::SlowDown { interval: Some(30) });
    assert_eq!(slow_down.next_interval(5), 30);
    assert_eq!(poll().expect("expired"), TokenPoll::Expired);
    assert_eq!(poll().expect("denied"), TokenPoll::Denied);
    let authorized = poll().expect("authorized");
    let TokenPoll::Authorized {
        token,
        scope,
        token_type,
    } = authorized
    else {
        panic!("the token arrives");
    };
    assert_eq!(token.expose(), "gho_secret");
    assert_eq!(token.to_string(), "Token(<redacted>)");
    assert_eq!(scope, "repo");
    assert_eq!(token_type, "bearer");

    let calls = http.calls();
    assert_eq!(calls.len(), 5);
    assert_eq!(calls[0].url, format!("{BASE}/login/oauth/access_token"));
    assert_eq!(
        String::from_utf8(calls[0].body.clone().expect("a form body")).unwrap(),
        "client_id=client-abc&device_code=device-123&grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code"
    );
}

#[test]
fn a_slow_down_without_an_interval_adds_five_seconds() {
    let http = MockHttp::new();
    http.push(json(200, json!({ "error": "slow_down" })));
    let poll = pollster::block_on(flow(&http).poll(&device_code())).expect("slow down");
    assert_eq!(poll, TokenPoll::SlowDown { interval: None });
    assert_eq!(poll.next_interval(5), 10);
}

#[test]
fn device_code_failures_github_will_not_resolve_are_errors() {
    let http = MockHttp::new();
    http.push(json(
        200,
        json!({ "error": "incorrect_device_code", "error_description": "The device code is invalid" }),
    ));
    http.push(json(200, json!({ "error": "unsupported_grant_type" })));

    let flow = flow(&http);
    let code = device_code();
    let error = pollster::block_on(flow.poll(&code)).expect_err("GitHub rejects the code");
    assert!(matches!(
        error,
        GithubError::DeviceFlow(DeviceFlowError::IncorrectDeviceCode)
    ));
    let error = pollster::block_on(flow.poll(&code)).expect_err("GitHub rejects the grant");
    assert!(matches!(
        error,
        GithubError::DeviceFlow(DeviceFlowError::UnsupportedGrantType)
    ));
}

#[test]
fn an_unknown_oauth_error_is_fixed_and_hides_remote_text() {
    let http = MockHttp::new();
    http.push(json(
        200,
        json!({ "error": "secret-device-code", "error_description": "remote detail that may leak" }),
    ));
    let error = pollster::block_on(flow(&http).request_code(&["repo"]))
        .expect_err("an unknown client fails");
    assert!(matches!(
        error,
        GithubError::DeviceFlow(DeviceFlowError::Unknown)
    ));

    let displayed = error.to_string();
    let debugged = format!("{error:?}");
    for rendered in [&displayed, &debugged] {
        assert!(
            !rendered.contains("secret-device-code"),
            "the remote error code is untrusted and never reaches an error"
        );
        assert!(!rendered.contains("remote detail"));
    }
}

#[test]
fn invalid_device_flow_json_is_fixed_and_hides_echoed_values() {
    let http = MockHttp::new();
    http.push(json(
        200,
        json!({ "access_token": "gho_x", "interval": "gho_x" }),
    ));
    let error = pollster::block_on(flow(&http).poll(&device_code()))
        .expect_err("the token cannot deserialize into an interval");

    assert!(matches!(
        error,
        GithubError::DeviceFlow(DeviceFlowError::InvalidResponse)
    ));
    let displayed = error.to_string();
    let debugged = format!("{error:?}");
    for rendered in [&displayed, &debugged] {
        assert!(
            !rendered.contains("gho_x"),
            "serde echoes the offending value, so its message is dropped"
        );
        assert!(!rendered.contains("expected u64"));
    }
}

#[test]
fn a_non_json_oauth_failure_never_echoes_the_body() {
    let http = MockHttp::new();
    http.push(text(500, "upstream said: gho_leaked_token\n"));
    let error =
        pollster::block_on(flow(&http).request_code(&["repo"])).expect_err("the endpoint fails");

    assert_eq!(error.status(), Some(500));
    assert!(!error.to_string().contains("gho_leaked_token"));
    assert!(!error.to_string().contains("upstream said"));
    assert!(!format!("{error:?}").contains("gho_leaked_token"));
}

#[test]
fn debug_output_hides_device_codes_and_tokens() {
    let code = device_code();
    let debug = format!("{code:?}");
    assert!(!debug.contains("device-123"), "the polling code is secret");
    assert!(
        debug.contains("ABCD-1234"),
        "the person still needs the code"
    );
    assert!(debug.contains("login/device"));
    assert!(debug.contains("<redacted>"));

    let http = MockHttp::new();
    http.push(json(
        200,
        json!({ "access_token": "gho_secret", "token_type": "bearer", "scope": "repo" }),
    ));
    let poll = pollster::block_on(flow(&http).poll(&code)).expect("authorized");
    let debug = format!("{poll:?}");
    assert!(!debug.contains("gho_secret"));
    assert!(debug.contains("<redacted>"));
}

#[test]
fn a_non_json_status_answer_is_not_kept_as_a_body() {
    let http = MockHttp::new();
    http.push(json(200, json!({ "device_code": "device-123" })));
    assert!(matches!(
        pollster::block_on(flow(&http).request_code(&["repo"])),
        Err(GithubError::MissingField("user_code"))
    ));

    let http = MockHttp::new();
    http.push(text(502, "<html>proxy error</html>"));
    let error =
        pollster::block_on(flow(&http).request_code(&["repo"])).expect_err("the endpoint fails");
    assert_eq!(error.status(), Some(502));
    assert!(error.message().is_some());
    assert!(!format!("{error:?}").contains("proxy error"));
}

#[test]
fn a_device_code_request_without_scopes_omits_scope_for_github_apps() {
    let http = MockHttp::new();
    http.push(json(
        200,
        json!({
            "device_code": "device-123",
            "user_code": "ABCD-1234",
            "verification_uri": "https://github.com/login/device",
            "expires_in": 900,
            "interval": 5,
        }),
    ));

    let code = pollster::block_on(flow(&http).request_code(&[])).expect("GitHub App issues a code");
    assert_eq!(code, device_code());

    let calls = http.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        String::from_utf8(calls[0].body.clone().expect("a form body")).unwrap(),
        "client_id=client-abc"
    );
}

#[test]
fn a_response_without_the_token_fields_is_an_error() {
    let http = MockHttp::new();
    http.push(json(200, json!({})));
    let error = pollster::block_on(flow(&http).poll(&device_code()))
        .expect_err("a poll needs a token or an error");
    assert!(matches!(error, GithubError::MissingField("access_token")));

    let http = MockHttp::new();
    http.push(json(200, json!({ "device_code": "device-123" })));
    let error = pollster::block_on(flow(&http).request_code(&["repo"]))
        .expect_err("a device code needs the user instructions");
    assert!(matches!(error, GithubError::MissingField("user_code")));
}
