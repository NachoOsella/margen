use std::cell::RefCell;
use std::collections::VecDeque;

use core_github::{HttpClient, HttpRequest, HttpResponse, Method, Repo, TransportError};
use core_web::{ServiceHttp, WebAuthClient, WebAuthError};
use serde_json::{Value, json};

#[derive(Default)]
struct Mock {
    requests: RefCell<Vec<HttpRequest>>,
    responses: RefCell<VecDeque<HttpResponse>>,
}

impl HttpClient for &Mock {
    async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        self.requests.borrow_mut().push(request);
        self.responses
            .borrow_mut()
            .pop_front()
            .ok_or_else(|| TransportError::new("untrusted network detail"))
    }
}

fn response(status: u16, body: Value) -> HttpResponse {
    HttpResponse {
        status,
        headers: Vec::new(),
        body: body.to_string().into_bytes(),
    }
}

#[test]
fn service_transport_rewrites_and_preserves_http_semantics() {
    pollster::block_on(async {
        let mock = Mock::default();
        let service = ServiceHttp::new(&mock, "https://margen.example/");
        let request = HttpRequest {
            method: Method::Get,
            url: "https://api.github.com/repos/owner/vault/git/trees/t1?recursive=1".into(),
            headers: [
                ("aUtHoRiZaTiOn", "Bearer credential"),
                ("If-None-Match", "\"ref\""),
                ("Accept", "application/vnd.github+json"),
                ("Content-Type", "application/json"),
                ("x-margen-request", "not-a-marker"),
            ]
            .into_iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect(),
            body: None,
        };
        let cached = HttpResponse {
            status: 304,
            headers: [
                ("ETag", "\"ref\""),
                ("X-RateLimit-Remaining", "1"),
                ("Retry-After", "60"),
            ]
            .into_iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect(),
            body: Vec::new(),
        };
        mock.responses.borrow_mut().push_back(cached.clone());
        assert_eq!(service.request(request.clone()).await.unwrap(), cached);
        let sent = &mock.requests.borrow()[0];
        assert_eq!(
            sent.url,
            "https://margen.example/api/github/vault/repos/owner/vault/git/trees/t1?recursive=1"
        );
        assert_eq!(sent.headers, request.headers[1..4]);
    });

    pollster::block_on(async {
        let mock = Mock::default();
        let service = ServiceHttp::new(&mock, "");
        for (method, status) in [
            (Method::Post, 401),
            (Method::Put, 403),
            (Method::Patch, 422),
        ] {
            let rejected = response(status, json!({"error":"rejected"}));
            mock.responses.borrow_mut().push_back(rejected.clone());
            let body = Some(b"{}".to_vec());
            assert_eq!(
                service
                    .request(HttpRequest {
                        method,
                        url: "https://api.github.com/repos/owner/vault/git/refs".into(),
                        headers: vec![("Authorization".into(), "Bearer credential".into())],
                        body: body.clone(),
                    })
                    .await
                    .unwrap(),
                rejected
            );
            let requests = mock.requests.borrow();
            let sent = requests.last().unwrap();
            assert_eq!(sent.url, "/api/github/vault/repos/owner/vault/git/refs");
            assert_eq!(sent.method, method);
            assert_eq!(sent.body, body);
            assert_eq!(sent.headers, [("X-Margen-Request".into(), "1".into())]);
        }
    });
}

#[test]
fn service_transport_rejects_non_repo_and_normalized_paths_before_fetch() {
    pollster::block_on(async {
        let mock = Mock::default();
        let service = ServiceHttp::new(&mock, "");
        for url in [
            "https://api.github.com/user",
            "https://api.github.com/repos/owner",
            "https://api.github.com/repos/owner/",
            "https://api.github.com.example/repos/owner/vault",
            "https://api.github.com/repos/owner/vault/%2E%2e/other",
        ] {
            let error = service
                .request(HttpRequest {
                    method: Method::Get,
                    url: url.into(),
                    headers: Vec::new(),
                    body: None,
                })
                .await
                .unwrap_err();
            assert!(!error.to_string().contains(url));
        }
        assert!(mock.requests.borrow().is_empty());
    });
}

fn repo_item(name: &str, private: bool, archived: bool, disabled: bool) -> Value {
    json!({
        "name": name, "full_name": format!("owner/{name}"), "private": private,
        "archived": archived, "disabled": disabled, "default_branch": "main", "can_push": true,
    })
}

#[test]
fn auth_checks_session_and_selects_only_active_private_repos() {
    pollster::block_on(async {
        let mock = Mock::default();
        let client = WebAuthClient::new(&mock, "");
        let private = repo_item("private", true, false, false);
        let mut first_page = response(
            200,
            json!([
                private,
                repo_item("public", false, false, false),
                repo_item("archived", true, true, false),
            ]),
        );
        first_page.headers.push((
            "Link".into(),
            "<https://untrusted.example/page2>; rel=\"next\", </last>; rel=\"last\"".into(),
        ));
        mock.responses.borrow_mut().extend([
            response(200, json!({"authenticated": true, "user": {"id": 42, "login": "owner"}, "repo": "owner/private", "branch": "main"})),
            first_page,
            response(200, json!({"repos":[repo_item("disabled", true, false, true), repo_item("second", true, false, false)], "skipped_public": 2, "org_restricted": true})),
        ]);
        let status = client.get_session().await.unwrap();
        assert!(status.authenticated);
        assert_eq!(status.user.unwrap().id, 42);
        assert_eq!(status.repo.as_deref(), Some("owner/private"));
        let list = client.list_private_repos(2).await.unwrap();
        assert_eq!(
            list.repos
                .iter()
                .map(|repo| repo.name.as_str())
                .collect::<Vec<_>>(),
            ["private", "second"]
        );
        assert_eq!(list.skipped_public, 3);
        assert_eq!(list.skipped_archived, 2);
        assert!(list.org_restricted);
        let requests = mock.requests.borrow();
        assert_eq!(
            requests
                .iter()
                .map(|request| request.url.as_str())
                .collect::<Vec<_>>(),
            [
                "/api/session",
                "/api/github/repos?page=1&per_page=100",
                "/api/github/repos?page=2&per_page=100",
            ]
        );
        assert!(
            requests
                .iter()
                .all(|request| request.method == Method::Get && request.headers.len() == 1)
        );
    });
}

#[test]
fn auth_writes_send_the_marker_and_only_the_expected_json() {
    pollster::block_on(async {
        let mock = Mock::default();
        let client = WebAuthClient::new(&mock, "https://margen.example");
        mock.responses.borrow_mut().extend([
            response(200, json!({"authorize_url": "https://github.com/login/oauth/authorize?state=private-state"})),
            response(201, repo_item("vault", true, false, false)),
            response(204, Value::Null),
            response(204, Value::Null),
            response(204, Value::Null),
        ]);
        let login = client.start_login("/vault/").await.unwrap();
        assert!(login.authorize_url.starts_with("https://github.com/"));
        assert!(!format!("{login:?}").contains("private-state"));
        assert!(
            client
                .create_private_repo("vault", Some("Notes"))
                .await
                .unwrap()
                .private
        );
        client
            .bind_target(&Repo::parse("owner/vault").unwrap(), "review")
            .await
            .unwrap();
        client.logout(false).await.unwrap();
        client.logout(true).await.unwrap();
        let expected = [
            (
                "/api/auth/start",
                json!({"client": "web", "return_to": "/vault/"}),
            ),
            (
                "/api/github/repos",
                json!({"name": "vault", "description": "Notes"}),
            ),
            (
                "/api/session/target",
                json!({"repo": "owner/vault", "branch": "review"}),
            ),
            ("/api/session/logout", json!({"revoke_github": false})),
            ("/api/session/logout", json!({"revoke_github": true})),
        ];
        let requests = mock.requests.borrow();
        assert_eq!(requests.len(), expected.len());
        for (request, (path, body)) in requests.iter().zip(expected) {
            assert_eq!(request.method, Method::Post);
            assert_eq!(request.url, format!("https://margen.example{path}"));
            assert!(
                request
                    .headers
                    .contains(&("X-Margen-Request".into(), "1".into()))
            );
            assert!(
                request
                    .headers
                    .contains(&("Content-Type".into(), "application/json".into()))
            );
            assert_eq!(
                serde_json::from_slice::<Value>(request.body.as_deref().unwrap()).unwrap(),
                body
            );
        }
    });
}

#[test]
fn auth_errors_classify_failures_without_including_untrusted_details() {
    pollster::block_on(async {
        let mock = Mock::default();
        let client = WebAuthClient::new(&mock, "");
        for (status, code, expected) in [
            (401, "expired_session", WebAuthError::SessionExpired),
            (403, "org_restricted", WebAuthError::OrgRestricted),
            (403, "unknown_secret", WebAuthError::Forbidden),
            (422, "repo_already_exists", WebAuthError::RepoAlreadyExists),
            (422, "unknown_secret", WebAuthError::Protocol),
        ] {
            mock.responses.borrow_mut().push_back(response(
                status,
                json!({"error": code, "message": "untrusted detail"}),
            ));
            let error = client.create_private_repo("vault", None).await.unwrap_err();
            assert_eq!(error, expected);
            assert!(!error.to_string().contains("untrusted detail"));
        }
        assert_eq!(
            client.get_session().await.unwrap_err(),
            WebAuthError::Network
        );
    });
}
