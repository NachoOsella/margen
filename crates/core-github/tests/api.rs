mod support;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use core_github::{
    Batch, BlobWrite, FileChange, GithubClient, GithubError, InitialCommit, Method, Permissions,
    RateLimit, Repo, Token, User,
};
use serde_json::json;
use support::{MockHttp, body, header, json, json_with_headers, text};

const BASE: &str = "https://api.test";
const TOKEN: &str = "ghp_test_secret";

fn repo() -> Repo {
    Repo::parse("margen/vault").expect("a valid repository")
}

fn client(http: &MockHttp) -> GithubClient<MockHttp> {
    GithubClient::with_base_url(http.clone(), Token::new(TOKEN), BASE)
}

fn ref_answer(sha: &str) -> serde_json::Value {
    json!({
        "ref": "refs/heads/main",
        "object": { "sha": sha, "type": "commit" },
    })
}

#[test]
fn a_batch_commit_writes_blobs_a_tree_a_commit_and_the_ref() {
    let http = MockHttp::new();
    http.push(json(
        200,
        json!({
            "sha": "parent-sha",
            "message": "earlier",
            "tree": { "sha": "base-tree", "type": "tree" },
            "parents": [],
        }),
    ));
    http.push(json(201, json!({ "sha": "blob-one" })));
    http.push(json(201, json!({ "sha": "blob-two" })));
    http.push(json(201, json!({ "sha": "tree-new", "truncated": false })));
    http.push(json(201, json!({ "sha": "commit-new" })));
    http.push(json(200, ref_answer("commit-new")));

    let batch = Batch::new(
        "main",
        "parent-sha",
        "sync: 2 notes",
        vec![
            FileChange::write("Notes/One.md", "# One\n".as_bytes().to_vec()),
            FileChange::delete("Notes/Old.md"),
            FileChange::write("Notes/Two.md", "Nota: ñ\n".as_bytes().to_vec()),
        ],
    );

    let outcome =
        pollster::block_on(client(&http).commit_batch(&repo(), &batch)).expect("the batch commits");

    assert_eq!(outcome.commit, "commit-new");
    assert_eq!(outcome.tree, "tree-new");
    assert_eq!(
        outcome.blobs,
        [
            BlobWrite {
                path: "Notes/One.md".to_owned(),
                sha: "blob-one".to_owned()
            },
            BlobWrite {
                path: "Notes/Two.md".to_owned(),
                sha: "blob-two".to_owned()
            },
        ]
    );
    assert_eq!(outcome.git_ref.name, "refs/heads/main");
    assert_eq!(outcome.git_ref.commit_sha(), "commit-new");

    let calls = http.calls();
    assert_eq!(calls.len(), 6);
    let urls: Vec<&str> = calls.iter().map(|call| call.url.as_str()).collect();
    assert_eq!(
        urls,
        [
            format!("{BASE}/repos/margen/vault/git/commits/parent-sha"),
            format!("{BASE}/repos/margen/vault/git/blobs"),
            format!("{BASE}/repos/margen/vault/git/blobs"),
            format!("{BASE}/repos/margen/vault/git/trees"),
            format!("{BASE}/repos/margen/vault/git/commits"),
            format!("{BASE}/repos/margen/vault/git/refs/heads/main"),
        ]
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
    );
    assert_eq!(
        calls.iter().map(|call| call.method).collect::<Vec<_>>(),
        [
            Method::Get,
            Method::Post,
            Method::Post,
            Method::Post,
            Method::Post,
            Method::Patch
        ]
    );
    for call in &calls {
        assert_eq!(
            header(call, "authorization"),
            Some("Bearer ghp_test_secret"),
            "the token travels in a header"
        );
        assert_eq!(header(call, "accept"), Some("application/vnd.github+json"));
        assert!(!call.url.contains(TOKEN), "the token never reaches a URL");
    }

    let first_blob = body(&calls[1]);
    assert_eq!(first_blob["encoding"], "base64");
    assert_eq!(first_blob["content"], STANDARD.encode("# One\n"));
    let second_blob = body(&calls[2]);
    assert_eq!(second_blob["content"], STANDARD.encode("Nota: ñ\n"));

    let tree = body(&calls[3]);
    assert_eq!(tree["base_tree"], "base-tree");
    assert_eq!(
        tree["tree"],
        json!([
            { "path": "Notes/One.md", "mode": "100644", "type": "blob", "sha": "blob-one" },
            { "path": "Notes/Old.md", "mode": "100644", "type": "blob", "sha": null },
            { "path": "Notes/Two.md", "mode": "100644", "type": "blob", "sha": "blob-two" },
        ])
    );

    let commit = body(&calls[4]);
    assert_eq!(commit["message"], "sync: 2 notes");
    assert_eq!(commit["tree"], "tree-new");
    assert_eq!(commit["parents"], json!(["parent-sha"]));

    let update = body(&calls[5]);
    assert_eq!(update["sha"], "commit-new");
    assert_eq!(update["force"], false, "the ref update never forces");
}

#[test]
fn an_empty_repository_is_initialized_through_the_contents_api() {
    let http = MockHttp::new();
    http.push(json(
        201,
        json!({
            "content": { "name": ".keep", "path": ".app/.keep", "sha": "file-sha", "size": 0 },
            "commit": {
                "sha": "seed-commit",
                "message": "sync: initialize vault",
                "tree": { "sha": "seed-tree", "type": "tree" },
                "parents": [],
            },
        }),
    ));

    let initial = pollster::block_on(client(&http).initialize_empty_repo(
        &repo(),
        ".app/.keep",
        "sync: initialize vault",
    ))
    .expect("the file seeds the default branch");
    assert_eq!(
        initial,
        InitialCommit {
            commit: "seed-commit".to_owned(),
            tree: "seed-tree".to_owned(),
        }
    );

    let calls = http.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, Method::Put);
    assert_eq!(
        calls[0].url,
        format!("{BASE}/repos/margen/vault/contents/.app/.keep")
    );
    assert_eq!(
        body(&calls[0]),
        json!({ "message": "sync: initialize vault", "content": "" }),
        "no branch field: GitHub writes the first commit on the default branch"
    );
}

#[test]
fn a_batch_on_an_empty_repository_reports_the_state() {
    let http = MockHttp::new();
    http.push(json(409, json!({ "message": "Git Repository is empty." })));

    let batch = Batch::new(
        "main",
        "parent-sha",
        "sync: first batch",
        vec![FileChange::write(
            "Notes/One.md",
            "# One\n".as_bytes().to_vec(),
        )],
    );
    let error = pollster::block_on(client(&http).commit_batch(&repo(), &batch))
        .expect_err("an empty repository has no commit to build on");
    assert!(matches!(error, GithubError::EmptyRepository { .. }));
    assert_eq!(error.status(), Some(409));
    assert_eq!(http.len(), 1, "the batch stops at the parent read");
}

#[test]
fn reserved_characters_in_branch_and_contents_paths_are_encoded() {
    let http = MockHttp::new();
    http.push(json(200, ref_answer("head-sha")));
    http.push(json(200, ref_answer("moved-sha")));
    http.push(json(
        201,
        json!({ "commit": { "sha": "seed-commit", "tree": { "sha": "seed-tree" } } }),
    ));
    let client = client(&http);

    pollster::block_on(client.get_ref(&repo(), "notes#draft", None)).expect("the ref reads");
    pollster::block_on(client.update_ref(&repo(), "notes#draft", "moved-sha"))
        .expect("the ref moves");
    pollster::block_on(client.initialize_empty_repo(&repo(), ".app/keep#1", "seed"))
        .expect("the file seeds the branch");

    let calls = http.calls();
    assert_eq!(
        calls[0].url,
        format!("{BASE}/repos/margen/vault/git/ref/heads/notes%23draft"),
        "a raw # would poll the branch notes instead"
    );
    assert_eq!(
        calls[1].url,
        format!("{BASE}/repos/margen/vault/git/refs/heads/notes%23draft"),
        "a raw # would move the branch notes instead"
    );
    assert_eq!(
        calls[2].url,
        format!("{BASE}/repos/margen/vault/contents/.app/keep%231")
    );
    assert_eq!(body(&calls[1])["sha"], "moved-sha");
}

#[test]
fn a_poll_with_an_etag_returns_not_modified_and_keeps_the_new_tag() {
    let http = MockHttp::new();
    http.push(json_with_headers(
        304,
        json!(null),
        &[
            ("ETag", "W/\"new\""),
            ("x-ratelimit-limit", "5000"),
            ("x-ratelimit-remaining", "4999"),
            ("x-ratelimit-used", "1"),
            ("x-ratelimit-reset", "1700000000"),
        ],
    ));
    let client = client(&http);

    let poll = pollster::block_on(client.get_ref(&repo(), "main", Some("W/\"old\"")))
        .expect("a 304 is an answer, not an error");

    assert!(poll.not_modified());
    assert!(poll.git_ref.is_none());
    assert_eq!(poll.etag.as_deref(), Some("W/\"new\""));

    let calls = http.calls();
    assert_eq!(
        calls[0].url,
        format!("{BASE}/repos/margen/vault/git/ref/heads/main")
    );
    assert_eq!(header(&calls[0], "if-none-match"), Some("W/\"old\""));

    let rate_limit = client.last_rate_limit().expect("the 304 reports the limit");
    assert_eq!(
        rate_limit,
        RateLimit {
            limit: Some(5000),
            remaining: Some(4999),
            used: Some(1),
            reset: Some(1700000000),
        }
    );
    assert!(!rate_limit.exhausted());
}

#[test]
fn a_200_without_an_etag_clears_the_previous_one() {
    let http = MockHttp::new();
    http.push(json(200, ref_answer("head-sha")));
    let poll = pollster::block_on(client(&http).get_ref(&repo(), "main", Some("W/\"old\"")))
        .expect("the ref reads");

    assert!(poll.git_ref.is_some());
    assert_eq!(
        poll.etag, None,
        "a 200 without a tag means the next poll sends none"
    );
    assert_eq!(header(&http.calls()[0], "if-none-match"), Some("W/\"old\""));
}

#[test]
fn a_304_without_an_etag_keeps_the_tag_that_was_sent() {
    let http = MockHttp::new();
    http.push(json(304, json!(null)));
    let poll = pollster::block_on(client(&http).get_ref(&repo(), "main", Some("W/\"old\"")))
        .expect("a 304 is an answer, not an error");

    assert!(poll.not_modified());
    assert_eq!(poll.etag.as_deref(), Some("W/\"old\""));
}

#[test]
fn a_ref_read_returns_the_commit_and_a_branch_prefix_is_accepted() {
    let http = MockHttp::new();
    http.push(json_with_headers(
        200,
        ref_answer("head-sha"),
        &[("etag", "W/\"head\"")],
    ));
    let poll = pollster::block_on(client(&http).get_ref(&repo(), "refs/heads/feat/x", None))
        .expect("the ref reads");

    let git_ref = poll.git_ref.expect("a 200 carries the ref");
    assert_eq!(git_ref.name, "refs/heads/main");
    assert_eq!(git_ref.commit_sha(), "head-sha");
    assert_eq!(poll.etag.as_deref(), Some("W/\"head\""));
    assert_eq!(
        http.calls()[0].url,
        format!("{BASE}/repos/margen/vault/git/ref/heads/feat/x")
    );
}

#[test]
fn a_ref_update_that_is_not_a_fast_forward_is_typed() {
    let http = MockHttp::new();
    http.push(json(
        422,
        json!({ "message": "Update is not a fast forward" }),
    ));
    let error = pollster::block_on(client(&http).update_ref(&repo(), "main", "new-commit"))
        .expect_err("the branch moved");

    assert!(matches!(error, GithubError::NotFastForward { .. }));
    assert_eq!(error.status(), Some(422));
    assert_eq!(error.message(), Some("Update is not a fast forward"));

    let calls = http.calls();
    assert_eq!(calls[0].method, Method::Patch);
    assert_eq!(
        calls[0].url,
        format!("{BASE}/repos/margen/vault/git/refs/heads/main")
    );
    assert_eq!(
        body(&calls[0]),
        json!({ "sha": "new-commit", "force": false })
    );
}

#[test]
fn a_blob_decodes_base64_wrapped_every_sixty_characters() {
    let content = "# Nota\n\nTexto con ñ.\n".as_bytes();
    let encoded = STANDARD.encode(content);
    let wrapped = encoded
        .as_bytes()
        .chunks(60)
        .map(|chunk| std::str::from_utf8(chunk).expect("base64 is ASCII"))
        .collect::<Vec<_>>()
        .join("\n");
    let http = MockHttp::new();
    http.push(json(
        200,
        json!({ "sha": "blob-sha", "content": wrapped, "encoding": "base64" }),
    ));

    let blob =
        pollster::block_on(client(&http).get_blob(&repo(), "blob-sha")).expect("the blob decodes");
    assert_eq!(blob.sha, "blob-sha");
    assert_eq!(blob.content, content);
    assert_eq!(
        http.calls()[0].url,
        format!("{BASE}/repos/margen/vault/git/blobs/blob-sha")
    );
}

#[test]
fn blob_content_that_is_not_base64_is_an_error() {
    let http = MockHttp::new();
    http.push(json(
        200,
        json!({ "sha": "blob-sha", "content": "no es base64!", "encoding": "base64" }),
    ));
    let error = pollster::block_on(client(&http).get_blob(&repo(), "blob-sha"))
        .expect_err("invalid base64 must not decode");
    assert!(matches!(error, GithubError::Base64(_)));
}

#[test]
fn a_recursive_tree_lists_entries_and_the_truncation_flag() {
    let http = MockHttp::new();
    http.push(json(
        200,
        json!({
            "sha": "tree-sha",
            "truncated": true,
            "tree": [
                { "path": "Notes", "mode": "040000", "type": "tree", "sha": "sub-tree" },
                { "path": "Notes/One.md", "mode": "100644", "type": "blob", "sha": "blob-one", "size": 6 },
                { "path": "vendor", "mode": "160000", "type": "commit", "sha": "submodule" },
            ],
        }),
    ));
    let tree =
        pollster::block_on(client(&http).get_tree(&repo(), "tree-sha")).expect("the tree lists");

    assert_eq!(tree.entries.len(), 3);
    assert!(tree.truncated);
    assert!(tree.entries[1].is_blob());
    assert_eq!(tree.entries[1].size, Some(6));
    assert!(tree.entries[2].is_submodule());
    assert_eq!(
        http.calls()[0].url,
        format!("{BASE}/repos/margen/vault/git/trees/tree-sha?recursive=1")
    );
}

#[test]
fn a_shallow_tree_read_has_no_recursive_parameter() {
    let http = MockHttp::new();
    http.push(json(
        200,
        json!({
            "sha": "tree-sha",
            "tree": [
                { "path": "Notes", "mode": "040000", "type": "tree", "sha": "sub-tree" },
            ],
        }),
    ));
    let tree = pollster::block_on(client(&http).get_tree_shallow(&repo(), "tree-sha"))
        .expect("the tree lists");

    assert_eq!(tree.entries.len(), 1);
    assert!(!tree.truncated);
    assert_eq!(
        http.calls()[0].url,
        format!("{BASE}/repos/margen/vault/git/trees/tree-sha")
    );
}

#[test]
fn the_authenticated_user_and_the_repository_permissions_are_typed() {
    let http = MockHttp::new();
    http.push(json(
        200,
        json!({ "login": "nacho", "id": 42, "name": "Nacho" }),
    ));
    http.push(json(
        200,
        json!({
            "name": "vault",
            "full_name": "margen/vault",
            "private": true,
            "default_branch": "main",
            "permissions": { "admin": false, "push": true, "pull": true },
        }),
    ));
    http.push(json(
        200,
        json!({
            "name": "vault",
            "full_name": "margen/vault",
            "private": true,
            "default_branch": "main",
        }),
    ));
    let client = client(&http);

    let user = pollster::block_on(client.user()).expect("the user reads");
    assert_eq!(
        user,
        User {
            login: "nacho".to_owned(),
            id: 42,
            name: Some("Nacho".to_owned()),
        }
    );

    let info = pollster::block_on(client.repo(&repo())).expect("the repository reads");
    assert!(info.private);
    assert_eq!(info.default_branch, "main");
    assert_eq!(
        info.permissions,
        Some(Permissions {
            admin: false,
            push: true,
            pull: true,
        })
    );

    let no_permissions = pollster::block_on(client.repo(&repo())).expect("the repository reads");
    assert_eq!(
        no_permissions.permissions, None,
        "missing permissions are unknown, not a guarantee"
    );

    let calls = http.calls();
    assert_eq!(calls[0].url, format!("{BASE}/user"));
    assert_eq!(calls[1].url, format!("{BASE}/repos/margen/vault"));
}

#[test]
fn a_failed_response_keeps_gits_message_and_status() {
    let http = MockHttp::new();
    http.push(text(403, "rate limit exceeded"));
    let error = pollster::block_on(client(&http).user()).expect_err("the request fails");
    assert!(matches!(error, GithubError::Forbidden { .. }));
    assert_eq!(error.status(), Some(403));
    assert_eq!(error.message(), Some("rate limit exceeded"));

    let http = MockHttp::new();
    let error = pollster::block_on(client(&http).user()).expect_err("the mock has no answer");
    assert!(matches!(error, GithubError::Transport(_)));
    assert!(!error.to_string().contains(TOKEN));
}

#[test]
fn debug_output_hides_the_token_and_the_request_body() {
    let http = MockHttp::new();
    http.push(json(201, json!({ "sha": "blob-one" })));
    let client = client(&http);

    let debug = format!("{client:?}");
    assert!(debug.contains("<redacted>"));
    assert!(!debug.contains(TOKEN));

    pollster::block_on(client.create_blob(&repo(), b"# Private note\n")).expect("the blob creates");
    let request = http.calls().remove(0);
    let debug = format!("{request:?}");
    assert!(debug.contains("<redacted>"));
    assert!(!debug.contains(TOKEN));
    assert!(
        !debug.contains("Private note"),
        "the body is only reported by length"
    );
    assert!(debug.contains("body_len"));
}

#[test]
fn invalid_repository_and_branch_names_never_reach_the_transport() {
    for slug in [
        "margen",
        "a/b/c",
        "",
        "margen/vault name",
        "margen/../vault",
    ] {
        assert!(
            Repo::parse(slug).is_err(),
            "{slug:?} must not be a repository"
        );
    }
    let http = MockHttp::new();
    let client = client(&http);
    for branch in [
        "",
        "a b",
        "a..b",
        "refs/heads/",
        "topic.lock",
        "a%2Fb",
        "a?b",
        "a~b",
        "@",
    ] {
        assert!(
            pollster::block_on(client.get_ref(&repo(), branch, None)).is_err(),
            "{branch:?} must not be a branch"
        );
    }
    assert_eq!(http.len(), 0);
}

#[test]
fn rate_limit_headers_are_parsed_case_insensitively() {
    let headers = vec![
        ("X-RateLimit-Limit".to_owned(), "60".to_owned()),
        ("x-ratelimit-remaining".to_owned(), "0".to_owned()),
        ("x-ratelimit-used".to_owned(), "60".to_owned()),
        ("x-ratelimit-reset".to_owned(), "1700000000".to_owned()),
    ];
    let rate_limit = RateLimit::from_headers(&headers).expect("the headers are present");
    assert!(rate_limit.exhausted());
    assert_eq!(rate_limit.limit, Some(60));

    assert_eq!(RateLimit::from_headers(&[]), None);
    let malformed = vec![("x-ratelimit-remaining".to_owned(), "soon".to_owned())];
    assert_eq!(
        RateLimit::from_headers(&malformed)
            .expect("one header is enough")
            .remaining,
        None
    );
}
