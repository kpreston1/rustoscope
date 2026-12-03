//! Declaration extraction and node states on fixture PRs, one per language.

mod common;

use common::PrFixture;
use rustoscope::fetch::gh::PrRef;
use rustoscope::filter::PathFilter;
use rustoscope::model::{ChangeReason, DeclKind, LangId, Node, NodeState};
use rustoscope::pipeline::{LoadOptions, LoadedPr, load_pr};

fn load(fixture: &PrFixture, skip_test_code: bool) -> LoadedPr {
    load_pr(&LoadOptions {
        repo: fixture.clone.clone(),
        pr: PrRef::Number(fixture.number),
        remote: "origin".into(),
        gh: fixture.fake_gh(None),
        exclude: PathFilter::default(),
        skip_test_code,
    })
    .unwrap()
}

fn node<'a>(loaded: &'a LoadedPr, qualified: &str) -> &'a Node {
    let matches: Vec<_> = loaded
        .snapshot
        .nodes
        .iter()
        .filter(|n| n.qualified_name == qualified)
        .collect();
    assert_eq!(matches.len(), 1, "expected one node named {qualified}");
    matches[0]
}

fn state(loaded: &LoadedPr, qualified: &str) -> (NodeState, Vec<ChangeReason>) {
    let n = node(loaded, qualified);
    (n.state, n.reasons.clone())
}

const GO_STORE: &str = r#"package store

type Store struct {
	Name string
	Size int
}

func New(name string) *Store {
	return &Store{Name: name}
}

func (s *Store) Get(id string) (string, error) {
	return s.Name + id, nil
}

func (s *Store) Len() int {
	return len(s.Name)
}

func helperOldName(a, b int) int {
	total := a + b
	return total * 2
}

func Unused() {}

func Format(s *Store) string {
	return s.Name
}
"#;

const GO_UTIL: &str = r#"package store

func Trim(s string) string {
	return strings.TrimSpace(s)
}
"#;

fn go_fixture() -> PrFixture {
    PrFixture::new(
        11,
        &[
            ("pkg/store/store.go", GO_STORE.as_bytes()),
            ("pkg/store/util.go", GO_UTIL.as_bytes()),
        ],
        |work| {
            let head = GO_STORE
                .replace("Size int\n", "Size int64\n")
                .replace(
                    "return &Store{Name: name}",
                    "return &Store{Name: strings.ToLower(name)}",
                )
                .replace(
                    "Get(id string) (string, error)",
                    "Get(ctx context.Context, id string) (string, error)",
                )
                .replace("Len() int {", "Len() int64 {")
                .replace("helperOldName", "helperNewName")
                .replace("func Unused() {}\n\n", "")
                .replace(
                    "func Format(s *Store) string {\n\treturn s.Name\n}",
                    "func Format(s *Store)   string {\n\n\treturn   s.Name\n}",
                )
                + "\nfunc Count() int { return 0 }\n"
                + "\nfunc Trim(s string) string {\n\treturn strings.TrimSpace(s)\n}\n";
            common::write(work, "pkg/store/store.go", head);
            common::write(
                work,
                "pkg/store/util.go",
                "package store\n\nfunc Other() {}\n",
            );
        },
    )
}

#[test]
fn go_node_states_and_reasons() {
    use ChangeReason::*;
    let fixture = go_fixture();
    let loaded = load(&fixture, false);

    assert_eq!(
        state(&loaded, "Store.Size"),
        (NodeState::Modified, vec![TypeChanged])
    );
    assert_eq!(
        state(&loaded, "New"),
        (NodeState::Modified, vec![BodyChanged])
    );
    assert_eq!(
        state(&loaded, "Store.Get"),
        (NodeState::Modified, vec![SignatureChanged])
    );
    assert_eq!(
        state(&loaded, "Store.Len"),
        (
            NodeState::Modified,
            vec![SignatureChanged, ReturnTypeChanged]
        )
    );
    assert_eq!(
        state(&loaded, "helperNewName"),
        (
            NodeState::Modified,
            vec![Renamed {
                from: "helperOldName".into()
            }]
        )
    );
    assert_eq!(
        state(&loaded, "Trim"),
        (
            NodeState::Modified,
            vec![Moved {
                from: "pkg/store/util.go".into()
            }]
        )
    );
    assert_eq!(state(&loaded, "Format"), (NodeState::Unchanged, vec![]));
    assert_eq!(state(&loaded, "Store"), (NodeState::Unchanged, vec![]));
    assert_eq!(state(&loaded, "Unused").0, NodeState::Removed);
    assert_eq!(state(&loaded, "Count").0, NodeState::Added);
    assert_eq!(state(&loaded, "Other").0, NodeState::Added);
    assert!(
        loaded
            .snapshot
            .nodes
            .iter()
            .all(|n| n.qualified_name != "helperOldName"),
        "rename should not leave a removed node behind"
    );
}

#[test]
fn go_spans_parents_and_line_counts() {
    let fixture = go_fixture();
    let loaded = load(&fixture, false);

    let store = node(&loaded, "Store");
    assert_eq!(store.kind, DeclKind::Struct);
    for member in ["Store.Size", "Store.Name", "Store.Get", "Store.Len"] {
        assert_eq!(
            node(&loaded, member).parent.as_deref(),
            Some(store.id.as_str()),
            "{member} should belong to Store"
        );
    }
    assert_eq!(node(&loaded, "New").parent, None);

    let new = node(&loaded, "New");
    assert_eq!((new.lines_added, new.lines_removed), (1, 1));
    assert_eq!(new.lang, LangId::Go);
    let head = new.head.as_ref().unwrap();
    let base = new.base.as_ref().unwrap();
    assert_eq!(head.path, "pkg/store/store.go");
    assert_eq!(head.signature, "func New(name string) *Store");
    assert_ne!(head.body_hash, base.body_hash);

    let trim = node(&loaded, "Trim");
    assert_eq!(trim.file, "pkg/store/store.go");
    assert_eq!(trim.base.as_ref().unwrap().path, "pkg/store/util.go");

    let removed = node(&loaded, "Unused");
    assert!(removed.head.is_none() && removed.base.is_some());

    // Node ids are stable across loads.
    let again = load(&fixture, false);
    assert_eq!(node(&again, "Store.Get").id, node(&loaded, "Store.Get").id);

    let files = &loaded.snapshot.files;
    assert!(files.iter().all(|f| f.lang == Some(LangId::Go)));
}

const TS_API: &str = r#"export interface User {
  id: string;
  name: string;
}

export class Client {
  constructor(private base: string) {}

  get(path: string): Promise<User> {
    return fetch(this.base + path).then((r) => r.json());
  }
}

export const greet = (u: User): string => `hi ${u.name}`;
"#;

const TS_FMT: &str = r#"export function pad(s: string, n: number): string {
  return s.padStart(n, " ");
}

export function trim(s: string): string {
  return s.trim();
}

export function upper(s: string): string {
  return s.toUpperCase();
}
"#;

#[test]
fn typescript_node_states_and_renamed_files() {
    use ChangeReason::*;
    let fixture = PrFixture::new(
        12,
        &[
            ("web/api.ts", TS_API.as_bytes()),
            ("web/fmt.ts", TS_FMT.as_bytes()),
        ],
        |work| {
            let api = TS_API
                .replace("name: string;", "name: string | null;")
                .replace("Promise<User>", "Promise<User | null>")
                .replace("`hi ${u.name}`", "`hello ${u.name}`")
                + "\nexport function bye(): void {}\n";
            common::write(work, "web/api.ts", api);
            std::fs::remove_file(work.join("web/fmt.ts")).unwrap();
            common::write(
                work,
                "web/format.ts",
                TS_FMT.replace("toUpperCase()", "toLocaleUpperCase()"),
            );
        },
    );
    let loaded = load(&fixture, false);

    assert_eq!(
        state(&loaded, "User.name"),
        (NodeState::Modified, vec![TypeChanged])
    );
    assert_eq!(state(&loaded, "User.id"), (NodeState::Unchanged, vec![]));
    assert_eq!(
        state(&loaded, "Client.get"),
        (
            NodeState::Modified,
            vec![SignatureChanged, ReturnTypeChanged]
        )
    );
    assert_eq!(
        state(&loaded, "greet"),
        (NodeState::Modified, vec![BodyChanged])
    );
    assert_eq!(state(&loaded, "bye").0, NodeState::Added);
    assert_eq!(state(&loaded, "Client.constructor").0, NodeState::Unchanged);
    assert_eq!(
        node(&loaded, "Client.get").parent.as_deref(),
        Some(node(&loaded, "Client").id.as_str())
    );

    // A git-renamed file is not a "move" for its declarations.
    assert_eq!(state(&loaded, "pad"), (NodeState::Unchanged, vec![]));
    assert_eq!(
        state(&loaded, "upper"),
        (NodeState::Modified, vec![BodyChanged])
    );
    let pad = node(&loaded, "pad");
    assert_eq!(pad.file, "web/format.ts");
    assert_eq!(pad.base.as_ref().unwrap().path, "web/fmt.ts");
}

const RS_LIB: &str = r#"pub struct Config {
    pub port: u16,
}

impl Config {
    pub fn new() -> Self {
        Config { port: 80 }
    }
}

pub fn run(c: &Config) -> u16 {
    c.port
}

#[cfg(test)]
mod tests {
    #[test]
    fn it_runs() {
        assert_eq!(1, 1);
    }
}
"#;

fn rust_fixture() -> PrFixture {
    PrFixture::new(13, &[("src/lib.rs", RS_LIB.as_bytes())], |work| {
        let head = RS_LIB
            .replace("port: 80", "port: 8080")
            .replace("run(c: &Config)", "run(c: &Config, verbose: bool)")
            .replace("assert_eq!(1, 1)", "assert_eq!(2, 2)");
        common::write(work, "src/lib.rs", head);
    })
}

#[test]
fn rust_node_states_and_test_modules() {
    use ChangeReason::*;
    let fixture = rust_fixture();
    let loaded = load(&fixture, false);
    assert_eq!(
        state(&loaded, "Config::new"),
        (NodeState::Modified, vec![BodyChanged])
    );
    assert_eq!(node(&loaded, "Config::new").kind, DeclKind::Method);
    assert_eq!(
        node(&loaded, "Config::new").parent.as_deref(),
        Some(node(&loaded, "Config").id.as_str())
    );
    assert_eq!(
        state(&loaded, "run"),
        (NodeState::Modified, vec![SignatureChanged])
    );
    assert_eq!(
        state(&loaded, "Config::port"),
        (NodeState::Unchanged, vec![])
    );
    assert_eq!(
        state(&loaded, "tests::it_runs"),
        (NodeState::Modified, vec![BodyChanged])
    );

    let without_tests = load(&fixture, true);
    assert!(
        without_tests
            .snapshot
            .nodes
            .iter()
            .all(|n| !n.qualified_name.starts_with("tests::")),
        "--no-tests should drop #[cfg(test)] modules"
    );
    assert_eq!(state(&without_tests, "run").0, NodeState::Modified);
}

#[test]
fn unsupported_and_binary_files_have_no_nodes() {
    let fixture = PrFixture::new(
        14,
        &[("README.md", b"# hi\n"), ("logo.png", b"\x89PNG\0\x01")],
        |work| {
            common::write(work, "README.md", "# hello\n");
            common::write(work, "logo.png", b"\x89PNG\0\x02");
        },
    );
    let loaded = load(&fixture, false);
    assert!(loaded.snapshot.nodes.is_empty());
    assert!(loaded.snapshot.files.iter().all(|f| f.lang.is_none()));
}
