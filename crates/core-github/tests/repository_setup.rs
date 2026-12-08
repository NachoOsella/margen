mod support;

use core_github::{CreateRepoRequest, GithubClient, GithubError, Method, Repo, Token};
use pollster::block_on;
use serde_json::{Value, json};
use support::{MockHttp, body, json, json_with_headers};

const BASE: &str = "https://api.test";

fn client(http: &MockHttp) -> GithubClient<MockHttp> {
    GithubClient::with_base_url(http.clone(), Token::new("test-token"), BASE)
}

fn repo_info(name: &str, private: bool, archived: bool, disabled: bool) -> Value {
    json!({
        "name": name,
        "full_name": format!("owner/{name}"),
        "private": private,
        "default_branch": "notes",
        "archived": archived,
        "disabled": disabled,
    })
}

#[test]
fn lists_active_private_repos_and_keeps_partial_results_for_restricted_orgs() {
    let http = MockHttp::new();
    let mut writable = repo_info("notes", true, false, false);
    writable["owner"] = json!({ "login": "Owner" });
    writable["permissions"] = json!({ "admin": true, "push": false, "pull": true });
    http.push(json_with_headers(200, json!([
        writable,
        repo_info("public", false, false, false),
        repo_info("archived", true, true, false),
        repo_info("disabled", true, false, true),
    ]), &[("LiNk", r#"<https://api.test/user/repos?page=2&affiliation=owner,collaborator>; title="page, two"; rel="next", <https://api.test/user/repos?page=3>; rel="last""#)]));
    http.push(json_with_headers(
        200,
        json!([repo_info("read-only", true, false, false)]),
        &[
            ("X-GitHub-SSO", "partial-results; organizations=42"),
            ("Link", r#"</user/repos?page=3>; rel=next"#),
        ],
    ));
    http.push(json(
        403,
        json!({ "message": "The organization has enabled OAuth App access restrictions" }),
    ));

    let list = block_on(client(&http).list_private_repos(3)).unwrap();
    assert_eq!(list.repos.len(), 2);
    assert_eq!(list.repos[0].owner_name(), "Owner");
    assert!(list.repos[0].can_push());
    assert_eq!(list.repos[1].owner_name(), "owner");
    assert!(!list.repos[1].can_push());
    assert_eq!(list.skipped_public, 1);
    assert_eq!(list.skipped_archived, 2);
    assert!(list.org_restricted);
    let calls = http.calls();
    assert_eq!(
        calls[0].url,
        format!(
            "{BASE}/user/repos?affiliation=owner,collaborator,organization_member&sort=updated&per_page=100"
        )
    );
    assert_eq!(
        calls[1].url,
        format!("{BASE}/user/repos?page=2&affiliation=owner,collaborator")
    );
    assert_eq!(calls[2].url, format!("{BASE}/user/repos?page=3"));
}

#[test]
fn pagination_never_sends_the_token_to_another_origin_and_is_capped() {
    for next in [
        "https://evil.test/user/repos",
        "https://api.test:8443/user/repos",
        "https://api.test@evil.test/user/repos",
        "//evil.test/user/repos",
        "https://api.test\\@evil.test/user/repos",
        "http://api.test/user/repos",
    ] {
        let http = MockHttp::new();
        let link = format!(r#"<{next}>; rel="next""#);
        http.push(json_with_headers(200, json!([]), &[("Link", &link)]));
        assert!(block_on(client(&http).list_private_repos(2)).is_err());
        assert_eq!(http.len(), 1);
    }

    let http = MockHttp::new();
    for _ in 0..20 {
        http.push(json_with_headers(
            200,
            json!([]),
            &[("Link", r#"<?page=2>; rel="next""#)],
        ));
    }
    assert!(block_on(client(&http).list_private_repos(100)).is_ok());
    assert_eq!(http.len(), 20);
}

#[test]
fn creates_only_empty_private_repos_and_classifies_name_conflicts() {
    let http = MockHttp::new();
    http.push(json(201, repo_info("notes", true, false, false)));
    http.push(json(422, json!({ "message": "Validation Failed", "errors": [
        { "resource": "Repository", "field": "name", "code": "custom", "message": "name already exists on this account" }
    ] })));
    http.push(json(
        422,
        json!({ "message": "Validation Failed", "errors": [
        { "resource": "Repository", "field": "description", "code": "invalid" }
    ] }),
    ));
    let client = client(&http);
    let request = CreateRepoRequest {
        name: "notes".into(),
        description: Some("Vault".into()),
    };
    assert!(
        block_on(client.create_private_repo(&request))
            .unwrap()
            .is_selectable_private()
    );
    assert!(
        matches!(block_on(client.create_private_repo(&request)), Err(GithubError::RepoAlreadyExists(name)) if name == "notes")
    );
    assert!(matches!(
        block_on(client.create_private_repo(&request)),
        Err(GithubError::Unprocessable { .. })
    ));
    let invalid = CreateRepoRequest {
        name: "owner/notes".into(),
        description: None,
    };
    assert!(matches!(
        block_on(client.create_private_repo(&invalid)),
        Err(GithubError::InvalidRepoSlug(_))
    ));
    assert_eq!(http.len(), 3);
    let calls = http.calls();
    assert_eq!(calls[0].method, Method::Post);
    assert_eq!(calls[0].url, format!("{BASE}/user/repos"));
    assert_eq!(
        body(&calls[0]),
        json!({ "name": "notes", "description": "Vault", "private": true, "auto_init": false })
    );
}

#[test]
fn explicit_repo_checks_and_ref_updates_distinguish_policy_failures() {
    let http = MockHttp::new();
    http.push(json_with_headers(
        403,
        json!({"message": "Forbidden"}),
        &[("X-GitHub-SSO", "required; url=https://github.com")],
    ));
    http.push(json(
        422,
        json!({"message": "GH013: Repository rule violations found"}),
    ));
    http.push(json(
        403,
        json!({"message": "GH006: Protected branch update failed"}),
    ));
    http.push(json(
        422,
        json!({"message": "Update is not a fast forward"}),
    ));
    http.push(json(403, json!({"message": "Forbidden"})));
    let client = client(&http);
    let repo = Repo::parse("owner/notes").unwrap();
    assert!(matches!(
        block_on(client.repo(&repo)),
        Err(GithubError::OrgOAuthRestricted)
    ));
    for _ in 0..2 {
        assert!(matches!(
            block_on(client.update_ref(&repo, "notes", "next")),
            Err(GithubError::RulesetBlocked)
        ));
    }
    assert!(matches!(
        block_on(client.update_ref(&repo, "notes", "next")),
        Err(GithubError::NotFastForward { .. })
    ));
    assert!(matches!(
        block_on(client.update_ref(&repo, "notes", "next")),
        Err(GithubError::Forbidden { .. })
    ));
    for call in &http.calls()[1..] {
        assert_eq!(call.method, Method::Patch);
        assert_eq!(body(call)["force"], false);
    }
}
