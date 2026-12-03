//! The local server: token and Host checks, and the JSON endpoints.

mod common;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};

use common::PrFixture;
use rustoscope::fetch::gh::PrRef;
use rustoscope::filter::PathFilter;
use rustoscope::model::{ChangedSince, OpenResult, ReviewState};
use rustoscope::model::{FileDiff, PrSnapshot, Side, SourceText};
use rustoscope::pipeline::{LoadOptions, load_pr};
use rustoscope::server::{self, ServeOptions, TOKEN_HEADER};

struct Reply {
    status: u16,
    body: String,
}

/// Minimal HTTP/1.1 GET, so tests need no HTTP client dependency.
fn get(addr: SocketAddr, path: &str, host: Option<&str>, token: Option<&str>) -> Reply {
    request(addr, "GET", path, host, token, None)
}

fn post_json(addr: SocketAddr, path: &str, token: &str, body: &str) -> Reply {
    request(addr, "POST", path, None, Some(token), Some(body))
}

fn request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    host: Option<&str>,
    token: Option<&str>,
    body: Option<&str>,
) -> Reply {
    let mut stream = TcpStream::connect(addr).unwrap();
    let host = host.map_or_else(|| addr.to_string(), str::to_owned);
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
    if let Some(token) = token {
        req.push_str(&format!("{TOKEN_HEADER}: {token}\r\n"));
    }
    if let Some(body) = body {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        ));
    }
    req.push_str("\r\n");
    if let Some(body) = body {
        req.push_str(body);
    }
    stream.write_all(req.as_bytes()).unwrap();
    let mut raw = String::new();
    stream.read_to_string(&mut raw).unwrap();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    // Small bodies come back in one chunk or with Content-Length; strip
    // chunked framing if present.
    let body = if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        let mut out = String::new();
        let mut rest = body;
        while let Some((size, tail)) = rest.split_once("\r\n") {
            let n = usize::from_str_radix(size.trim(), 16).unwrap();
            if n == 0 {
                break;
            }
            out.push_str(&tail[..n]);
            rest = &tail[n + 2..];
        }
        out
    } else {
        body.to_owned()
    };
    Reply { status, body }
}

#[test]
fn api_requires_token_and_serves_graph_source_and_diff() {
    let fixture = PrFixture::new(
        31,
        &[
            ("pkg/a.go", b"package pkg\n\nfunc A() int { return 1 }\n"),
            ("pkg/b.go", b"package pkg\n\nfunc B() int { return A() }\n"),
        ],
        |work| {
            common::write(
                work,
                "pkg/a.go",
                "package pkg\n\nfunc A(x int) int { return x }\n",
            )
        },
    );
    let loaded = load_pr(&LoadOptions {
        repo: fixture.clone.clone(),
        pr: PrRef::Number(fixture.number),
        remote: "origin".into(),
        gh: fixture.fake_gh(None),
        exclude: PathFilter::default(),
        skip_test_code: false,
    })
    .unwrap();

    let runtime = tokio::runtime::Runtime::new().unwrap();
    let running = runtime
        .block_on(server::start(loaded, ServeOptions::default()))
        .unwrap();
    let addr = running.addr;
    assert!(addr.ip().is_loopback());
    let token = running.token.clone();
    assert_eq!(token.len(), 32);
    assert!(running.url().ends_with(&format!("/?token={token}")));

    // No token, wrong token, foreign Host.
    assert_eq!(get(addr, "/api/graph", None, None).status, 401);
    assert_eq!(get(addr, "/api/graph", None, Some("nope")).status, 401);
    let rebinding = get(addr, "/api/graph", Some("evil.example:80"), Some(&token));
    assert_eq!(rebinding.status, 403);
    let localhost = format!("localhost:{}", addr.port());
    assert_eq!(
        get(addr, "/api/graph", Some(&localhost), Some(&token)).status,
        200
    );

    let graph = get(addr, "/api/graph", None, Some(&token));
    assert_eq!(graph.status, 200);
    let snapshot: PrSnapshot = serde_json::from_str(&graph.body).unwrap();
    assert_eq!(snapshot.pr.number, 31);
    assert_eq!(snapshot.signals.len(), 1, "A's contract change");

    let head = get(
        addr,
        "/api/source?path=pkg/a.go&side=Head",
        None,
        Some(&token),
    );
    let head: SourceText = serde_json::from_str(&head.body).unwrap();
    assert_eq!(head.side, Side::Head);
    assert!(head.text.contains("func A(x int)"));
    let base = get(
        addr,
        "/api/source?path=pkg/a.go&side=Base",
        None,
        Some(&token),
    );
    let base: SourceText = serde_json::from_str(&base.body).unwrap();
    assert!(base.text.contains("func A() int"));
    // Context files (unchanged callers) are served too.
    let context = get(
        addr,
        "/api/source?path=pkg/b.go&side=Head",
        None,
        Some(&token),
    );
    assert_eq!(context.status, 200);
    let missing = get(
        addr,
        "/api/source?path=nope.go&side=Head",
        None,
        Some(&token),
    );
    assert_eq!(missing.status, 404);

    let diff = get(addr, "/api/diff?path=pkg/a.go", None, Some(&token));
    let diff: FileDiff = serde_json::from_str(&diff.body).unwrap();
    assert_eq!(diff.hunks.len(), 1);

    // The UI (or the "not built" page) needs no token.
    let page = get(addr, "/", None, None);
    assert_eq!(page.status, 200);
    assert!(page.body.contains("<title>Rustoscope"), "{}", page.body);

    running.handle.abort();
}

#[test]
fn open_runs_the_editor_only_for_review_files() {
    let fixture = PrFixture::new(
        32,
        &[("pkg/a.go", b"package pkg\n\nfunc A() int { return 1 }\n")],
        |work| {
            common::write(
                work,
                "pkg/a.go",
                "package pkg\n\nfunc A() int { return 2 }\n",
            )
        },
    );
    let loaded = load_pr(&LoadOptions {
        repo: fixture.clone.clone(),
        pr: PrRef::Number(fixture.number),
        remote: "origin".into(),
        gh: fixture.fake_gh(None),
        exclude: PathFilter::default(),
        skip_test_code: false,
    })
    .unwrap();

    // A fake editor that records its arguments.
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("args.txt");
    let script = dir.path().join("fake-editor");
    std::fs::write(
        &script,
        format!("#!/bin/sh\necho \"$@\" > '{}'\n", log.display()),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let runtime = tokio::runtime::Runtime::new().unwrap();
    let options = ServeOptions {
        port: 0,
        editor: Some(format!("{} --goto {{file}}:{{line}}", script.display())),
        data_dir: None,
    };
    let running = runtime.block_on(server::start(loaded, options)).unwrap();
    let (addr, token) = (running.addr, running.token.clone());

    // Not in the review, or trying to escape the checkout.
    let outside = post_json(
        addr,
        "/api/open",
        &token,
        r#"{"path":"../etc/passwd","line":1}"#,
    );
    assert_eq!(outside.status, 404);
    let unknown = post_json(addr, "/api/open", &token, r#"{"path":"nope.go","line":1}"#);
    assert_eq!(unknown.status, 404);
    // POST needs the token like every other API call.
    let anonymous = request(addr, "POST", "/api/open", None, None, Some("{}"));
    assert_eq!(anonymous.status, 401);

    let ok = post_json(addr, "/api/open", &token, r#"{"path":"pkg/a.go","line":3}"#);
    assert_eq!(ok.status, 200, "{}", ok.body);
    let result: OpenResult = serde_json::from_str(&ok.body).unwrap();
    assert!(result.command.contains("--goto"), "{}", result.command);
    // The fixture clone is on main, not the PR head.
    assert!(result.warning.is_some());

    let mut args = String::new();
    for _ in 0..50 {
        if let Ok(text) = std::fs::read_to_string(&log) {
            args = text;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(args.starts_with("--goto "), "{args}");
    assert!(args.trim_end().ends_with("pkg/a.go:3"), "{args}");

    running.handle.abort();
}

#[test]
fn review_marks_survive_a_restart() {
    let fixture = PrFixture::new(
        33,
        &[("pkg/a.go", b"package pkg\n\nfunc A() int { return 1 }\n")],
        |work| {
            common::write(
                work,
                "pkg/a.go",
                "package pkg\n\nfunc A() int { return 2 }\n\nfunc B() int { return A() }\n",
            )
        },
    );
    let load = || {
        load_pr(&LoadOptions {
            repo: fixture.clone.clone(),
            pr: PrRef::Number(fixture.number),
            remote: "origin".into(),
            gh: fixture.fake_gh(None),
            exclude: PathFilter::default(),
            skip_test_code: false,
        })
        .unwrap()
    };
    let data = tempfile::tempdir().unwrap();
    let options = || ServeOptions {
        data_dir: Some(data.path().to_path_buf()),
        ..ServeOptions::default()
    };
    let runtime = tokio::runtime::Runtime::new().unwrap();

    let loaded = load();
    let ids: Vec<String> = loaded.snapshot.nodes.iter().map(|n| n.id.clone()).collect();
    assert_eq!(ids.len(), 2, "A and B");
    let running = runtime.block_on(server::start(loaded, options())).unwrap();
    let (addr, token) = (running.addr, running.token.clone());

    let empty: ReviewState =
        serde_json::from_str(&get(addr, "/api/review", None, Some(&token)).body).unwrap();
    assert!(empty.marks.is_empty());
    assert!(empty.saved_to.is_some());

    let unknown = post_json(
        addr,
        "/api/review",
        &token,
        r#"{"nodes":["nope"],"reviewed":true}"#,
    );
    assert_eq!(unknown.status, 404);

    let body = format!(r#"{{"nodes":["{}","{}"],"reviewed":true}}"#, ids[0], ids[1]);
    let marked = post_json(addr, "/api/review", &token, &body);
    assert_eq!(marked.status, 200, "{}", marked.body);
    let unmark = format!(r#"{{"nodes":["{}"],"reviewed":false}}"#, ids[1]);
    post_json(addr, "/api/review", &token, &unmark);
    running.handle.abort();

    // A new server for the same PR sees the remaining mark, not stale.
    let running = runtime.block_on(server::start(load(), options())).unwrap();
    let reply = get(running.addr, "/api/review", None, Some(&running.token));
    let state: ReviewState = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(state.marks.len(), 1);
    assert_eq!(state.marks[0].node, ids[0]);
    assert!(!state.marks[0].stale);
    running.handle.abort();
}

#[test]
fn since_lists_nodes_changed_after_an_earlier_push() {
    let mut first_push = String::new();
    let fixture = PrFixture::new(
        34,
        &[(
            "pkg/a.go",
            b"package pkg\n\nfunc A() int { return 1 }\n\nfunc B() int { return 1 }\n",
        )],
        |work| {
            // First push: A changes and C is added.
            common::write(
                work,
                "pkg/a.go",
                "package pkg\n\nfunc A() int { return 2 }\n\nfunc B() int { return 1 }\n\nfunc C() int { return 3 }\n",
            );
            common::git(work, &["add", "-A"]);
            common::git(work, &["commit", "-q", "-m", "first push"]);
            first_push = common::git(work, &["rev-parse", "HEAD"]);
            // Second push: B changes and D is added; A and C stay as they were.
            common::write(
                work,
                "pkg/a.go",
                "package pkg\n\nfunc A() int { return 2 }\n\nfunc B() int { return 2 }\n\nfunc C() int { return 3 }\n\nfunc D() int { return 4 }\n",
            );
        },
    );
    let loaded = load_pr(&LoadOptions {
        repo: fixture.clone.clone(),
        pr: PrRef::Number(fixture.number),
        remote: "origin".into(),
        gh: fixture.fake_gh(None),
        exclude: PathFilter::default(),
        skip_test_code: false,
    })
    .unwrap();
    let id = |name: &str| {
        loaded
            .snapshot
            .nodes
            .iter()
            .find(|n| n.name == name)
            .unwrap()
            .id
            .clone()
    };
    let mut expected = vec![id("B"), id("D")];
    expected.sort();

    let runtime = tokio::runtime::Runtime::new().unwrap();
    let running = runtime
        .block_on(server::start(loaded, ServeOptions::default()))
        .unwrap();
    let (addr, token) = (running.addr, running.token.clone());

    let reply = get(
        addr,
        &format!("/api/since?sha={first_push}"),
        None,
        Some(&token),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    let since: ChangedSince = serde_json::from_str(&reply.body).unwrap();
    assert!(since.available);
    assert_eq!(
        since.nodes, expected,
        "only B and D changed after the first push"
    );

    // Cached second answer is the same.
    let again = get(
        addr,
        &format!("/api/since?sha={first_push}"),
        None,
        Some(&token),
    );
    assert_eq!(again.body, reply.body);

    let missing = get(addr, "/api/since?sha=deadbeef", None, Some(&token));
    let missing: ChangedSince = serde_json::from_str(&missing.body).unwrap();
    assert!(!missing.available);
    assert!(missing.nodes.is_empty());

    let bad = get(addr, "/api/since?sha=HEAD~1", None, Some(&token));
    assert_eq!(bad.status, 400);
}
