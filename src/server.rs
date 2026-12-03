//! Local HTTP server: the JSON API plus the embedded web UI.
//!
//! Security model (everything stays on this machine):
//! - Binds to `127.0.0.1` only.
//! - Every `/api` request must carry the per-run token from the URL the CLI
//!   prints, in the `x-rustoscope-token` header. Other local users and web
//!   pages can't read the PR without it.
//! - Requests whose `Host` is not `127.0.0.1:<port>` or `localhost:<port>`
//!   are refused, which blocks DNS-rebinding attacks.

use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use rust_embed::RustEmbed;
use serde::Deserialize;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::interdiff;
use crate::model::{ChangedSince, OpenRequest, OpenResult, ReviewUpdate, Side};
use crate::pipeline::LoadedPr;
use crate::review::ReviewStore;

pub const TOKEN_HEADER: &str = "x-rustoscope-token";

/// The built frontend (`web/dist`, produced by `mise run web`). Missing in
/// a Rust-only build; the server then explains how to build it.
#[derive(RustEmbed)]
#[folder = "web/dist"]
#[allow_missing = true]
struct Assets;

struct AppState {
    loaded: LoadedPr,
    /// `/api/graph` serialized once; it never changes while serving.
    graph_json: Vec<u8>,
    token: String,
    port: u16,
    editor: Option<String>,
    review: Mutex<ReviewStore>,
    /// `/api/since` results by commit; the head never changes while serving.
    since: Mutex<HashMap<String, ChangedSince>>,
}

/// How to serve.
#[derive(Debug, Clone, Default)]
pub struct ServeOptions {
    /// Port on 127.0.0.1; 0 picks a free one.
    pub port: u16,
    /// Editor command template for "open in editor" (see `editor`).
    pub editor: Option<String>,
    /// Where review marks are saved; `None` keeps them in memory only.
    pub data_dir: Option<PathBuf>,
}

/// A running server.
pub struct Running {
    pub addr: SocketAddr,
    pub token: String,
    pub handle: JoinHandle<std::io::Result<()>>,
}

impl Running {
    /// URL to open in the browser; carries the token.
    pub fn url(&self) -> String {
        format!("http://{}/?token={}", self.addr, self.token)
    }
}

/// 128 random bits as hex. `RandomState` is seeded from the OS per
/// instance, so no extra dependency is needed for a session token.
fn new_token() -> String {
    let a = RandomState::new().hash_one(std::process::id());
    let b = RandomState::new().hash_one(std::time::SystemTime::now());
    format!("{a:016x}{b:016x}")
}

/// Binds `127.0.0.1:port` (0 picks a free port) and serves in the
/// background.
pub async fn start(loaded: LoadedPr, opts: ServeOptions) -> Result<Running> {
    let port = opts.port;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .with_context(|| format!("binding 127.0.0.1:{port}"))?;
    let addr = listener.local_addr()?;
    let token = new_token();
    let graph_json = serde_json::to_vec(&loaded.snapshot).context("serializing the PR graph")?;
    let review = match &opts.data_dir {
        Some(dir) => ReviewStore::open(dir, &loaded.snapshot.pr).context("loading review marks")?,
        None => ReviewStore::in_memory(),
    };
    let state = Arc::new(AppState {
        loaded,
        graph_json,
        token: token.clone(),
        port: addr.port(),
        editor: opts.editor,
        review: Mutex::new(review),
        since: Mutex::new(HashMap::new()),
    });
    let app = router(state);
    let handle = tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = tokio::signal::ctrl_c().await;
            })
            .await
    });
    Ok(Running {
        addr,
        token,
        handle,
    })
}

fn router(state: Arc<AppState>) -> Router {
    let api = Router::new()
        .route("/graph", get(graph))
        .route("/source", get(source))
        .route("/diff", get(diff))
        .route("/open", post(open_in_editor))
        .route("/review", get(review_state).post(update_review))
        .route("/since", get(since))
        .layer(middleware::from_fn_with_state(state.clone(), require_token));
    Router::new()
        .nest("/api", api)
        .fallback(get(asset))
        .layer(middleware::from_fn_with_state(state.clone(), check_host))
        .with_state(state)
}

async fn check_host(State(state): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let port = state.port;
    if host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}") {
        next.run(req).await
    } else {
        (StatusCode::FORBIDDEN, "unexpected Host header").into_response()
    }
}

async fn require_token(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    req: Request,
    next: Next,
) -> Response {
    let ok = headers
        .get(TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == state.token);
    if ok {
        next.run(req).await
    } else {
        (StatusCode::UNAUTHORIZED, "missing or wrong session token").into_response()
    }
}

fn json(body: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response()
}

async fn graph(State(state): State<Arc<AppState>>) -> Response {
    json(state.graph_json.clone())
}

#[derive(Deserialize)]
struct SourceQuery {
    path: String,
    side: Side,
}

async fn source(State(state): State<Arc<AppState>>, Query(q): Query<SourceQuery>) -> Response {
    match state.loaded.source(&q.path, q.side) {
        Some(text) => json(serde_json::to_vec(&text).unwrap_or_default()),
        None => (StatusCode::NOT_FOUND, "no such file on that side").into_response(),
    }
}

#[derive(Deserialize)]
struct DiffQuery {
    path: String,
}

async fn diff(State(state): State<Arc<AppState>>, Query(q): Query<DiffQuery>) -> Response {
    match state.loaded.diff(&q.path) {
        Some(diff) => json(serde_json::to_vec(&diff).unwrap_or_default()),
        None => (StatusCode::NOT_FOUND, "not a changed file").into_response(),
    }
}

fn error(status: StatusCode, message: impl Into<String>) -> Response {
    (status, message.into()).into_response()
}

/// Opens a head-side file in the reviewer's editor. Only files in the
/// review (changed or context) can be opened, and only inside the checkout.
async fn open_in_editor(
    State(state): State<Arc<AppState>>,
    Json(req): Json<OpenRequest>,
) -> Response {
    if !state.loaded.is_head_path(&req.path) {
        return error(StatusCode::NOT_FOUND, "not a file in this review");
    }
    let root = &state.loaded.root;
    let file = root.join(&req.path);
    // Paths come from git, but refuse anything that escapes the checkout
    // (e.g. through a symlinked directory).
    let inside = match (file.canonicalize(), root.canonicalize()) {
        (Ok(f), Ok(r)) => f.starts_with(r),
        _ => false,
    };
    if !inside {
        return error(
            StatusCode::NOT_FOUND,
            format!("{} is not in the working tree", req.path),
        );
    }
    let pr_head = state.loaded.snapshot.pr.head_sha.clone();
    let root_for_git = root.clone();
    let checkout = tokio::task::spawn_blocking(move || {
        crate::process::run("git", &["rev-parse", "HEAD"], &root_for_git)
            .ok()
            .map(|out| String::from_utf8_lossy(&out).trim().to_owned())
    })
    .await
    .ok()
    .flatten();
    let warning = match checkout {
        Some(sha) if sha == pr_head => None,
        Some(sha) => Some(format!(
            "Your checkout is at {}, not the PR head {}; the file on disk may differ.",
            &sha[..sha.len().min(10)],
            &pr_head[..pr_head.len().min(10)]
        )),
        None => Some("Could not read the checkout's HEAD.".to_owned()),
    };
    match crate::editor::open(state.editor.as_deref(), &file, req.line.max(1)) {
        Ok(command) => {
            json(serde_json::to_vec(&OpenResult { command, warning }).unwrap_or_default())
        }
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

fn review_json(state: &AppState, store: &ReviewStore) -> Response {
    json(serde_json::to_vec(&store.state(&state.loaded.snapshot.nodes)).unwrap_or_default())
}

async fn review_state(State(state): State<Arc<AppState>>) -> Response {
    match state.review.lock() {
        Ok(store) => review_json(&state, &store),
        Err(_) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "review store unavailable",
        ),
    }
}

/// Marks or unmarks nodes. Unknown ids are rejected so a stale page can't
/// write marks for nodes that don't exist.
async fn update_review(
    State(state): State<Arc<AppState>>,
    Json(update): Json<ReviewUpdate>,
) -> Response {
    let nodes = &state.loaded.snapshot.nodes;
    let mut picked = Vec::with_capacity(update.nodes.len());
    for id in &update.nodes {
        match nodes.iter().find(|n| &n.id == id) {
            Some(n) => picked.push(n),
            None => return error(StatusCode::NOT_FOUND, format!("unknown node {id}")),
        }
    }
    let Ok(mut store) = state.review.lock() else {
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "review store unavailable",
        );
    };
    let head = &state.loaded.snapshot.pr.head_sha;
    match store.set(&picked, update.reviewed, head) {
        Ok(()) => review_json(&state, &store),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct SinceQuery {
    sha: String,
}

/// Nodes changed between an earlier commit and the head. Parsing runs on a
/// blocking thread; results are cached per commit.
async fn since(State(state): State<Arc<AppState>>, Query(q): Query<SinceQuery>) -> Response {
    if !interdiff::is_commit_id(&q.sha) {
        return error(StatusCode::BAD_REQUEST, "sha must be a hex commit id");
    }
    if let Some(hit) = state.since.lock().ok().and_then(|c| c.get(&q.sha).cloned()) {
        return json(serde_json::to_vec(&hit).unwrap_or_default());
    }
    let worker = Arc::clone(&state);
    let sha = q.sha.clone();
    let result =
        tokio::task::spawn_blocking(move || interdiff::changed_since(&worker.loaded, &sha)).await;
    match result {
        Ok(Ok(changed)) => {
            // A missing commit may be fetched later, so only cache hits.
            if changed.available
                && let Ok(mut cache) = state.since.lock()
            {
                cache.insert(q.sha, changed.clone());
            }
            json(serde_json::to_vec(&changed).unwrap_or_default())
        }
        Ok(Err(e)) => error(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

const NOT_BUILT: &str = "<!doctype html><meta charset=utf-8><title>Rustoscope</title>\
<body style=\"font:15px system-ui;max-width:40em;margin:3em auto\">\
<h1>The web UI is not built</h1>\
<p>This binary was built without <code>web/dist</code>. Run <code>mise run web</code> \
(or <code>mise run release</code>) and start <code>rustoscope serve</code> again.</p>\
<p>The JSON API is running: <code>/api/graph</code> with the \
<code>x-rustoscope-token</code> header.</p></body>";

/// Serves the embedded frontend; unknown paths get `index.html` so
/// client-side routes work.
async fn asset(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let (file, name) = match Assets::get(path) {
        Some(file) => (file, path),
        None => match Assets::get("index.html") {
            Some(file) => (file, "index.html"),
            None => {
                return (
                    [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                    NOT_BUILT,
                )
                    .into_response();
            }
        },
    };
    let mime = mime_guess::from_path(name).first_or_octet_stream();
    // Vite fingerprints everything under assets/; index.html must revalidate.
    let cache = if name.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let mut response = Response::new(Body::from(file.data.into_owned()));
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(mime.as_ref()) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    response
}
