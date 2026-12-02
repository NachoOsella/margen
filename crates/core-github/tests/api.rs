mod support;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use core_github::{
    Batch, BlobWrite, FileChange, GithubClient, GithubError, HttpResponse, InitialCommit, Method,
    PairingScopeReport, PathCommit, Permissions, RateLimit, Repo, Token, User,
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

#[test]
fn a_path_history_lists_typed_commits_newest_first() {
    let http = MockHttp::new();
    http.push(json(
        200,
        json!([
            {
                "sha": "commit-two",
                "commit": {
                    "message": "edit the note",
                    "author": {
                        "name": "Nacho",
                        "email": "nacho@example.com",
                        "date": "2026-11-29T10:00:00Z",
                    },
                    "committer": {
                        "name": "GitHub",
                        "date": "2026-11-29T10:00:01Z",
                    },
                },
                "parents": [{ "sha": "commit-one" }],
            },
            {
                "sha": "commit-one",
                "commit": {
                    "message": "write the note",
                    "author": { "name": "Nacho", "date": "2026-11-28T09:00:00Z" },
                },
            },
        ]),
    ));

    let commits =
        pollster::block_on(client(&http).list_path_commits(&repo(), "main", "Notes/One.md", 30))
            .expect("the history reads");

    assert_eq!(
        commits,
        [
            PathCommit {
                sha: "commit-two".to_owned(),
                message: "edit the note".to_owned(),
                author_name: Some("Nacho".to_owned()),
                date: Some("2026-11-29T10:00:00Z".to_owned()),
            },
            PathCommit {
                sha: "commit-one".to_owned(),
                message: "write the note".to_owned(),
                author_name: Some("Nacho".to_owned()),
                date: Some("2026-11-28T09:00:00Z".to_owned()),
            },
        ]
    );

    let calls = http.calls();
    assert_eq!(calls[0].method, Method::Get);
    assert_eq!(
        calls[0].url,
        format!("{BASE}/repos/margen/vault/commits?sha=main&path=Notes%2FOne.md&per_page=30")
    );
}

#[test]
fn a_path_history_encodes_its_query_and_clamps_the_page_size() {
    let http = MockHttp::new();
    for _ in 0..3 {
        http.push(json(200, json!([])));
    }
    let client = client(&http);

    pollster::block_on(client.list_path_commits(
        &repo(),
        "notes#draft",
        "Notes/Two words#1.md",
        500,
    ))
    .expect("the page size is capped, not rejected");
    pollster::block_on(client.list_path_commits(&repo(), "main", "Notes/One.md", 0))
        .expect("a zero page size asks for at least one");
    pollster::block_on(client.list_path_commits(&repo(), "main", "Notes/One.md", 7))
        .expect("an ordinary page size is kept");

    let urls: Vec<String> = http.calls().into_iter().map(|call| call.url).collect();
    assert_eq!(
        urls,
        [
            format!(
                "{BASE}/repos/margen/vault/commits?sha=notes%23draft&path=Notes%2FTwo%20words%231.md&per_page=100"
            ),
            format!("{BASE}/repos/margen/vault/commits?sha=main&path=Notes%2FOne.md&per_page=1"),
            format!("{BASE}/repos/margen/vault/commits?sha=main&path=Notes%2FOne.md&per_page=7"),
        ]
    );
}

#[test]
fn a_path_history_without_a_match_is_empty() {
    let http = MockHttp::new();
    http.push(json(200, json!([])));

    let commits =
        pollster::block_on(client(&http).list_path_commits(&repo(), "main", "Notes/Never.md", 30))
            .expect("an empty history is an answer");
    assert!(commits.is_empty());
}

#[test]
fn a_path_history_for_an_unknown_repository_is_not_found() {
    let http = MockHttp::new();
    http.push(json(404, json!({ "message": "Not Found" })));

    let error =
        pollster::block_on(client(&http).list_path_commits(&repo(), "main", "Notes/One.md", 30))
            .expect_err("the repository is invisible to this token");
    assert!(matches!(error, GithubError::NotFound { .. }));
    assert_eq!(error.status(), Some(404));
    assert_eq!(error.message(), Some("Not Found"));
}

#[test]
fn a_path_history_on_an_empty_repository_reports_the_state() {
    let http = MockHttp::new();
    http.push(json(409, json!({ "message": "Git Repository is empty." })));

    let error =
        pollster::block_on(client(&http).list_path_commits(&repo(), "main", "Notes/One.md", 30))
            .expect_err("an empty repository has no commits");
    assert!(matches!(error, GithubError::EmptyRepository { .. }));
    assert_eq!(error.status(), Some(409));
}

#[test]
fn invalid_history_arguments_never_reach_the_transport() {
    let http = MockHttp::new();
    let client = client(&http);

    assert!(matches!(
        pollster::block_on(client.list_path_commits(&repo(), "a..b", "Notes/One.md", 30)),
        Err(GithubError::InvalidBranch(_))
    ));
    assert!(matches!(
        pollster::block_on(client.list_path_commits(&repo(), "main", "", 30)),
        Err(GithubError::InvalidPath(_))
    ));
    assert!(matches!(
        pollster::block_on(client.get_file_at_ref(&repo(), "Notes/One.md", "")),
        Err(GithubError::InvalidBranch(_))
    ));
    assert!(matches!(
        pollster::block_on(client.get_file_at_ref(&repo(), "", "commit-one")),
        Err(GithubError::InvalidPath(_))
    ));
    assert!(matches!(
        pollster::block_on(client.create_branch(&repo(), "a b", "base-sha")),
        Err(GithubError::InvalidBranch(_))
    ));
    assert_eq!(http.len(), 0, "no rejected argument becomes a request");
}

#[test]
fn a_file_at_a_ref_returns_the_raw_bytes() {
    let content = "# Nota histórica\n\nTexto con ñ.\n";
    let http = MockHttp::new();
    http.push(HttpResponse {
        status: 200,
        headers: vec![("Content-Type".to_owned(), "text/plain".to_owned())],
        body: content.as_bytes().to_vec(),
    });

    let bytes = pollster::block_on(client(&http).get_file_at_ref(
        &repo(),
        "Notes/One two#3.md",
        "feature/history#1",
    ))
    .expect("the note reads at that ref");

    assert_eq!(bytes, content.as_bytes());
    let call = &http.calls()[0];
    assert_eq!(call.method, Method::Get);
    assert_eq!(
        call.url,
        format!(
            "{BASE}/repos/margen/vault/contents/Notes/One%20two%233.md?ref=feature%2Fhistory%231"
        )
    );
    assert_eq!(
        header(call, "accept"),
        Some("application/vnd.github.raw+json"),
        "the raw media type returns the file itself, not base64 JSON"
    );
}

#[test]
fn a_file_missing_at_a_ref_is_not_found() {
    let http = MockHttp::new();
    http.push(json(404, json!({ "message": "Not Found" })));

    let error =
        pollster::block_on(client(&http).get_file_at_ref(&repo(), "Notes/Gone.md", "commit-one"))
            .expect_err("the note is absent at that commit");
    assert!(matches!(error, GithubError::NotFound { .. }));
    assert_eq!(error.status(), Some(404));
    assert_eq!(
        http.calls()[0].url,
        format!("{BASE}/repos/margen/vault/contents/Notes/Gone.md?ref=commit-one"),
        "the default branch is never substituted for the requested ref"
    );
}

#[test]
fn a_branch_is_created_at_a_commit() {
    let http = MockHttp::new();
    http.push(json(
        201,
        json!({
            "ref": "refs/heads/history",
            "object": { "sha": "base-sha", "type": "commit" },
        }),
    ));

    let git_ref =
        pollster::block_on(client(&http).create_branch(&repo(), "refs/heads/history", "base-sha"))
            .expect("the branch is created");

    assert_eq!(git_ref.name, "refs/heads/history");
    assert_eq!(git_ref.commit_sha(), "base-sha");
    let call = &http.calls()[0];
    assert_eq!(call.method, Method::Post);
    assert_eq!(call.url, format!("{BASE}/repos/margen/vault/git/refs"));
    assert_eq!(
        body(call),
        json!({ "ref": "refs/heads/history", "sha": "base-sha" })
    );
}

#[test]
fn an_existing_branch_and_an_invalid_ref_are_typed() {
    let http = MockHttp::new();
    http.push(json(422, json!({ "message": "Reference already exists" })));
    let error = pollster::block_on(client(&http).create_branch(&repo(), "history", "base-sha"))
        .expect_err("the branch exists");
    assert!(matches!(error, GithubError::ReferenceExists { .. }));
    assert_eq!(error.status(), Some(422));
    assert_eq!(error.message(), Some("Reference already exists"));

    let http = MockHttp::new();
    http.push(json(422, json!({ "message": "Invalid ref name" })));
    let error = pollster::block_on(client(&http).create_branch(&repo(), "history", "base-sha"))
        .expect_err("GitHub refuses the ref name");
    assert!(matches!(error, GithubError::Unprocessable { .. }));
    assert_eq!(error.status(), Some(422));
    assert_eq!(error.message(), Some("Invalid ref name"));
}

fn repository_json(private: bool, push: bool) -> serde_json::Value {
    json!({
        "name": "vault",
        "full_name": "margen/vault",
        "private": private,
        "default_branch": "main",
        "permissions": { "admin": false, "push": push, "pull": true },
    })
}

#[test]
fn a_fine_grained_token_with_write_access_is_safe_to_pair() {
    let http = MockHttp::new();
    http.push(json_with_headers(
        200,
        repository_json(true, true),
        &[("X-OAuth-Scopes", "")],
    ));

    let report =
        pollster::block_on(client(&http).check_pairing_scope(&repo())).expect("the scope reads");

    assert_eq!(report, PairingScopeReport::SafeSingleRepo);
    assert!(report.is_safe());
    let call = &http.calls()[0];
    assert_eq!(call.method, Method::Get);
    assert_eq!(call.url, format!("{BASE}/repos/margen/vault"));
    assert!(!call.url.contains(TOKEN), "the token never reaches a URL");
}

#[test]
fn a_missing_scope_header_is_a_fine_grained_token() {
    let http = MockHttp::new();
    http.push(json(200, repository_json(true, true)));

    let report =
        pollster::block_on(client(&http).check_pairing_scope(&repo())).expect("the scope reads");
    assert_eq!(report, PairingScopeReport::SafeSingleRepo);
}

#[test]
fn a_classic_token_is_broad_even_when_it_can_push() {
    for (header_value, expected) in [
        ("repo", vec!["repo".to_owned()]),
        (
            "repo, workflow",
            vec!["repo".to_owned(), "workflow".to_owned()],
        ),
        (
            "repo, , read:org ",
            vec!["repo".to_owned(), "read:org".to_owned()],
        ),
    ] {
        let http = MockHttp::new();
        http.push(json_with_headers(
            200,
            repository_json(true, true),
            &[("X-OAuth-Scopes", header_value)],
        ));

        let report = pollster::block_on(client(&http).check_pairing_scope(&repo()))
            .expect("the scope reads");
        assert_eq!(report, PairingScopeReport::BroadClassicScopes(expected));
        assert!(!report.is_safe(), "{header_value:?} must not pair");
    }
}

#[test]
fn a_read_only_token_cannot_pair() {
    let http = MockHttp::new();
    http.push(json_with_headers(
        200,
        repository_json(true, false),
        &[("X-OAuth-Scopes", "")],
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

    let read_only =
        pollster::block_on(client.check_pairing_scope(&repo())).expect("the scope reads");
    assert_eq!(read_only, PairingScopeReport::MissingWritePermission);
    assert!(!read_only.is_safe());

    let unknown = pollster::block_on(client.check_pairing_scope(&repo())).expect("the scope reads");
    assert_eq!(
        unknown,
        PairingScopeReport::MissingWritePermission,
        "missing permissions prove nothing, so they cannot allow pairing"
    );
}

#[test]
fn a_public_repository_cannot_pair() {
    let http = MockHttp::new();
    http.push(json_with_headers(
        200,
        repository_json(false, true),
        &[("X-OAuth-Scopes", "repo")],
    ));
    http.push(json_with_headers(
        200,
        repository_json(false, false),
        &[("X-OAuth-Scopes", "")],
    ));
    let client = client(&http);

    for _ in 0..2 {
        let report =
            pollster::block_on(client.check_pairing_scope(&repo())).expect("the scope reads");
        assert_eq!(
            report,
            PairingScopeReport::PublicRepository,
            "a public repository is refused whatever the token can do"
        );
        assert!(!report.is_safe());
    }
}

#[test]
fn a_pairing_scope_failure_keeps_the_token_out_of_the_error() {
    let http = MockHttp::new();
    http.push(text(401, "Bad credentials"));
    let client = client(&http);

    let error =
        pollster::block_on(client.check_pairing_scope(&repo())).expect_err("the token is rejected");
    assert!(matches!(error, GithubError::Unauthorized { .. }));

    let rendered = format!("{error}\n{error:?}\n{client:?}");
    assert!(!rendered.contains(TOKEN), "no rendering may leak the token");
}

#[test]
fn a_failed_history_read_never_echoes_the_token() {
    let http = MockHttp::new();
    http.push(text(502, "bad gateway"));
    let client = client(&http);

    let error = pollster::block_on(client.list_path_commits(&repo(), "main", "Notes/One.md", 30))
        .expect_err("the gateway fails");
    assert!(matches!(error, GithubError::Api { status: 502, .. }));

    let rendered = format!("{error}\n{error:?}\n{client:?}");
    assert!(!rendered.contains(TOKEN), "no rendering may leak the token");
}
