//! Call edges and review signals on fixture PRs.

mod common;

use std::collections::HashMap;

use common::PrFixture;
use rustoscope::fetch::gh::PrRef;
use rustoscope::filter::PathFilter;
use rustoscope::model::{Confidence, Node, Severity, SignalKind};
use rustoscope::pipeline::{LoadOptions, LoadedPr, load_pr};

fn load(fixture: &PrFixture) -> LoadedPr {
    load_pr(&LoadOptions {
        repo: fixture.clone.clone(),
        pr: PrRef::Number(fixture.number),
        remote: "origin".into(),
        gh: fixture.fake_gh(None),
        exclude: PathFilter::default(),
        skip_test_code: false,
    })
    .unwrap()
}

/// Edges and signals as stable, readable text: nodes by qualified name
/// (context nodes marked `ctx:`), call sites as `side path:line` with `*`
/// when the PR changed that line.
fn render(loaded: &LoadedPr) -> String {
    let s = &loaded.snapshot;
    let nodes: HashMap<&str, &Node> = s.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let name = |id: &str| {
        let n = nodes[id];
        let ctx = if n.context { "ctx:" } else { "" };
        format!("{ctx}{}", n.qualified_name)
    };
    let mut edges: Vec<String> = s
        .edges
        .iter()
        .map(|e| {
            let sites: Vec<String> = e
                .call_sites
                .iter()
                .map(|c| {
                    let changed = if c.line_changed { "*" } else { "" };
                    format!("{:?} {}:{}{changed}", c.side, c.path, c.line)
                })
                .collect();
            format!(
                "{} -> {} [{:?}, {:?}] {}",
                name(&e.from),
                name(&e.to),
                e.state,
                e.confidence,
                sites.join(", ")
            )
        })
        .collect();
    edges.sort();
    let signals: Vec<String> = s
        .signals
        .iter()
        .map(|g| format!("{:?} {:?}: {}", g.severity, g.kind, g.message))
        .collect();
    format!(
        "edges:\n{}\nsignals:\n{}\n",
        edges.join("\n"),
        signals.join("\n")
    )
}

const STORE: &str = r#"package store

type Store struct{ name string }

func New(name string) *Store { return &Store{name: name} }

func (s *Store) Get(id string) string { return s.lookup(id) }

func (s *Store) lookup(id string) string { return s.name + id }

func Legacy() string { return "legacy value" }

func OldName(a, b int) int {
	total := a + b
	return total * 2
}
"#;

fn caller(file: &str, func: &str, arg: &str) -> String {
    format!(
        "package api\n\nimport \"example.com/app/pkg/store\"\n\n\
         // {file}\nfunc {func}(s *store.Store) string {{\n\treturn s.Get({arg})\n}}\n"
    )
}

/// A store package whose PR changes `Get`'s signature (five callers, two in
/// files the PR touches, one of those actually updated), removes `Legacy`,
/// renames `OldName`, and adds used and unused declarations.
fn go_fixture() -> PrFixture {
    let callers = [
        ("pkg/api/a.go", "One", "\"1\""),
        ("pkg/api/b.go", "Two", "\"2\""),
        ("pkg/api/c.go", "Three", "\"3\""),
        ("pkg/api/d.go", "Four", "\"4\""),
        ("pkg/api/e.go", "Five", "\"5\""),
    ];
    let mut base: Vec<(String, String)> = callers
        .iter()
        .map(|(file, func, arg)| (file.to_string(), caller(file, func, arg)))
        .collect();
    base.push(("pkg/store/store.go".into(), STORE.into()));
    base.push((
        "cmd/main.go".into(),
        "package main\n\nimport \"example.com/app/pkg/store\"\n\n\
         func main() {\n\tprintln(store.Legacy())\n\tprintln(store.OldName(1, 2))\n}\n"
            .into(),
    ));
    base.push((
        "pkg/other/other.go".into(),
        "package other\n\nfunc Unrelated() {}\n".into(),
    ));
    let base: Vec<(&str, &[u8])> = base
        .iter()
        .map(|(p, c)| (p.as_str(), c.as_bytes()))
        .collect();

    PrFixture::new(21, &base, |work| {
        let store = STORE
            .replace("Get(id string) string", "Get(ctx string, id string) string")
            .replace("func Legacy() string { return \"legacy value\" }\n\n", "")
            .replace("OldName", "NewName")
            .replace(
                "return &Store{name: name}",
                "return &Store{name: helper(name)}",
            )
            + "\nfunc helper(s string) string { return s }\n\
               \nfunc Unused() int { return 42 }\n\
               \nfunc (s *Store) Orphan() string { return s.name }\n";
        common::write(work, "pkg/store/store.go", store);
        // b.go updates its call; c.go changes another line but not the call.
        common::write(
            work,
            "pkg/api/b.go",
            caller("pkg/api/b.go", "Two", "\"ctx\", \"2\""),
        );
        common::write(
            work,
            "pkg/api/c.go",
            caller("pkg/api/c.go (edited)", "Three", "\"3\""),
        );
    })
}

#[test]
fn go_graph_snapshot() {
    let fixture = go_fixture();
    insta::assert_snapshot!(render(&load(&fixture)));
}

#[test]
fn go_signals() {
    let fixture = go_fixture();
    let loaded = load(&fixture);
    let s = &loaded.snapshot;
    let by_node: HashMap<&str, &Node> = s.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let signal = |kind: SignalKind, name: &str| {
        s.signals
            .iter()
            .find(|g| g.kind == kind && by_node[g.node.as_str()].qualified_name == name)
            .unwrap_or_else(|| panic!("no {kind:?} signal for {name}: {:#?}", s.signals))
    };

    let get = signal(SignalKind::ContractChange, "Store.Get");
    assert_eq!(get.severity, Severity::High);
    assert_eq!(get.edges.len(), 5, "five callers");
    assert!(get.message.contains("4 of 5 call sites"), "{}", get.message);

    let legacy = signal(SignalKind::RemovedButCalled, "Legacy");
    assert!(
        legacy.message.contains("cmd/main.go:6"),
        "{}",
        legacy.message
    );
    let renamed = signal(SignalKind::RemovedButCalled, "NewName");
    assert!(renamed.message.contains("`OldName`"), "{}", renamed.message);

    assert_eq!(
        signal(SignalKind::AddedButUnused, "Unused").severity,
        Severity::Medium
    );
    assert_eq!(
        signal(SignalKind::AddedButUnused, "Store.Orphan").severity,
        Severity::Low
    );
    // `helper` is new but called by `New`.
    assert!(
        !s.signals
            .iter()
            .any(|g| by_node[g.node.as_str()].qualified_name == "helper")
    );
    // Most severe first.
    assert!(s.signals.windows(2).all(|w| w[0].severity <= w[1].severity));

    // Callers in unchanged files are context nodes; the unrelated package
    // was never parsed.
    let context: Vec<&str> = s
        .nodes
        .iter()
        .filter(|n| n.context)
        .map(|n| n.qualified_name.as_str())
        .collect();
    assert_eq!(context, ["main", "One", "Four", "Five"]);
    assert_eq!(s.stats.context_files, 4);

    // `s.Get(...)` on a parameter is a guess; `store.Legacy()` is not.
    let edge_to = |name: &str| {
        s.edges
            .iter()
            .find(|e| by_node[e.to.as_str()].qualified_name == name)
            .unwrap()
    };
    assert_eq!(edge_to("Store.Get").confidence, Confidence::Inferred);
    assert_eq!(edge_to("Legacy").confidence, Confidence::Resolved);
}

#[test]
fn typescript_imports_and_jsx() {
    let fixture = PrFixture::new(
        22,
        &[
            (
                "web/util.ts",
                b"export function formatDate(d: Date): string {\n  return d.toISOString();\n}\n\nexport function oldHelper(): number {\n  return 1;\n}\n",
            ),
            (
                "web/page.tsx",
                b"import { formatDate, oldHelper } from './util';\n\nexport function Page() {\n  return <div>{formatDate(new Date())}{oldHelper()}</div>;\n}\n",
            ),
        ],
        |work| {
            common::write(
                work,
                "web/util.ts",
                "export function formatDate(d: Date, tz: string): string {\n  return d.toLocaleString('en', { timeZone: tz });\n}\n\n\
                 export function Badge(): string {\n  return 'b';\n}\n\n\
                 export function lonely(): void {}\n",
            );
            common::write(
                work,
                "web/app.tsx",
                "import { Badge } from './util';\n\nexport function App() {\n  return <Badge />;\n}\n",
            );
        },
    );
    let loaded = load(&fixture);
    insta::assert_snapshot!(render(&loaded));
}

#[test]
fn rust_paths_and_imports() {
    let fixture = PrFixture::new(
        23,
        &[
            (
                "src/config.rs",
                b"pub struct Config {\n    pub port: u16,\n}\n\nimpl Config {\n    pub fn new(port: u16) -> Self {\n        Config { port }\n    }\n\n    pub fn addr(&self) -> String {\n        format!(\":{}\", self.port)\n    }\n}\n",
            ),
            (
                "src/main.rs",
                b"mod config;\nuse config::Config;\n\nfn main() {\n    let c = Config::new(80);\n    println!(\"{}\", c.addr());\n}\n",
            ),
        ],
        |work| {
            common::write(
                work,
                "src/config.rs",
                "pub struct Config {\n    pub port: u16,\n}\n\nimpl Config {\n    pub fn new(port: u16, verbose: bool) -> Self {\n        let _ = verbose;\n        Self::default_port(port)\n    }\n\n    fn default_port(port: u16) -> Self {\n        Config { port }\n    }\n\n    pub fn addr(&self) -> String {\n        format!(\":{}\", self.port)\n    }\n}\n",
            );
        },
    );
    let loaded = load(&fixture);
    insta::assert_snapshot!(render(&loaded));
}
