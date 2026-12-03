//! The local server: token and Host checks, and the JSON endpoints.

mod common;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};

use common::PrFixture;
use rustoscope::fetch::gh::PrRef;
use rustoscope::filter::PathFilter;
use rustoscope::model::{FileDiff, PrSnapshot, Side, SourceText};
use rustoscope::pipeline::{LoadOptions, load_pr};
use rustoscope::server::{self, TOKEN_HEADER};

struct Reply {
    status: u16,
    body: String,
}

/// Minimal HTTP/1.1 GET, so tests need no HTTP client dependency.
fn get(addr: SocketAddr, path: &str, host: Option<&str>, token: Option<&str>) -> Reply {
    let mut stream = TcpStream::connect(addr).unwrap();
    let host = host.map_or_else(|| addr.to_string(), str::to_owned);
    let mut req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
    if let Some(token) = token {
        req.push_str(&format!("{TOKEN_HEADER}: {token}\r\n"));
    }
    req.push_str("\r\n");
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
    let running = runtime.block_on(server::start(loaded, 0)).unwrap();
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
