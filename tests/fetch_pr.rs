mod common;

use std::fs;
use std::path::PathBuf;

use common::PrFixture;
use rustoscope::fetch::gh::PrRef;
use rustoscope::filter::{PathFilter, TEST_PATTERNS};
use rustoscope::model::{ChangedFile, DiffOp, FileStatus};
use rustoscope::pipeline::{LoadOptions, LoadedPr, load_pr};

fn options(fixture: &PrFixture, gh: PathBuf) -> LoadOptions {
    LoadOptions {
        repo: fixture.clone.clone(),
        pr: PrRef::Number(fixture.number),
        remote: "origin".into(),
        gh,
        exclude: PathFilter::default(),
        skip_test_code: false,
    }
}

fn file<'a>(loaded: &'a LoadedPr, path: &str) -> (usize, &'a ChangedFile) {
    loaded
        .snapshot
        .files
        .iter()
        .enumerate()
        .find(|(_, f)| f.path == path)
        .unwrap_or_else(|| panic!("{path} not in changed files"))
}

const TS_LINES: &str = "export function one() {}\nexport function two() {}\nexport function three() {}\nexport function four() {}\nexport function five() {}\nexport function six() {}\nexport function seven() {}\nexport function eight() {}\nexport function nine() {}\nexport function ten() {}\n";

fn mixed_fixture() -> PrFixture {
    PrFixture::new(
        7,
        &[
            ("keep.txt", b"unchanged\n"),
            ("src/modify.rs", b"fn a() {}\nfn b() {}\n"),
            ("pkg/remove.go", b"package pkg\n\nfunc Gone() {}\n"),
            ("web/old_name.ts", TS_LINES.as_bytes()),
            ("logo.png", b"\x89PNG\0\x01\x02"),
        ],
        |work| {
            common::write(
                work,
                "src/modify.rs",
                "fn a() {}\nfn b() { 1 }\nfn c() {}\n",
            );
            fs::remove_file(work.join("pkg/remove.go")).unwrap();
            fs::remove_file(work.join("web/old_name.ts")).unwrap();
            common::write(
                work,
                "web/new_name.ts",
                TS_LINES.replace("ten() {}", "ten() { return 10; }"),
            );
            common::write(work, "web/added.ts", "export const x = 1;\n");
            common::write(work, "logo.png", b"\x89PNG\0\x03\x04");
        },
    )
}

#[test]
fn loads_pr_metadata_and_changed_files() {
    let fixture = mixed_fixture();
    let gh = fixture.fake_gh(None);
    let loaded = load_pr(&options(&fixture, gh)).unwrap();
    let snap = &loaded.snapshot;

    assert_eq!(snap.pr.number, 7);
    assert_eq!(snap.pr.author, "octo");
    assert_eq!(snap.pr.head_sha, fixture.head_sha);
    assert_eq!(snap.pr.merge_base_sha, fixture.base_sha);
    assert_eq!(snap.pr.commits.len(), 1);
    assert!(
        snap.stats.fetched,
        "clone lacks the PR head, so it must fetch"
    );

    let mut paths: Vec<_> = snap.files.iter().map(|f| f.path.as_str()).collect();
    paths.sort_unstable();
    assert_eq!(
        paths,
        [
            "logo.png",
            "pkg/remove.go",
            "src/modify.rs",
            "web/added.ts",
            "web/new_name.ts"
        ]
    );
    assert_eq!(loaded.files.len(), snap.files.len());

    let (i, modified) = file(&loaded, "src/modify.rs");
    assert_eq!(modified.status, FileStatus::Modified);
    assert_eq!((modified.additions, modified.deletions), (2, 1));
    let hunks = &loaded.files[i].hunks;
    assert_eq!(hunks.len(), 1);
    let added: Vec<_> = hunks[0]
        .lines
        .iter()
        .filter(|l| l.op == DiffOp::Add)
        .map(|l| (l.new_line, l.text.as_str()))
        .collect();
    assert_eq!(added, [(Some(2), "fn b() { 1 }"), (Some(3), "fn c() {}")]);
    assert_eq!(
        loaded.files[i].old.as_deref(),
        Some("fn a() {}\nfn b() {}\n")
    );

    let (_, removed) = file(&loaded, "pkg/remove.go");
    assert_eq!(removed.status, FileStatus::Removed);
    assert_eq!((removed.additions, removed.deletions), (0, 3));
    assert_eq!(removed.new_blob, None);

    let (i, renamed) = file(&loaded, "web/new_name.ts");
    assert_eq!(renamed.status, FileStatus::Renamed);
    assert_eq!(renamed.old_path.as_deref(), Some("web/old_name.ts"));
    assert_eq!((renamed.additions, renamed.deletions), (1, 1));
    assert!(
        loaded.files[i]
            .new
            .as_deref()
            .unwrap()
            .contains("return 10")
    );

    let (_, added) = file(&loaded, "web/added.ts");
    assert_eq!(added.status, FileStatus::Added);
    assert_eq!((added.additions, added.deletions), (1, 0));

    let (i, binary) = file(&loaded, "logo.png");
    assert!(binary.binary);
    assert_eq!((binary.additions, binary.deletions), (0, 0));
    assert!(loaded.files[i].old.is_none() && loaded.files[i].hunks.is_empty());
}

#[test]
fn second_load_skips_fetch() {
    let fixture = mixed_fixture();
    let gh = fixture.fake_gh(None);
    let first = load_pr(&options(&fixture, gh.clone())).unwrap();
    let second = load_pr(&options(&fixture, gh)).unwrap();
    assert!(first.snapshot.stats.fetched);
    assert!(!second.snapshot.stats.fetched);
    assert_eq!(first.snapshot.files, second.snapshot.files);
}

#[test]
fn older_gh_without_base_ref_oid_gets_base_from_api() {
    let fixture = mixed_fixture();
    let gh = fixture.old_gh();
    let first = load_pr(&options(&fixture, gh.clone())).unwrap();
    assert_eq!(first.snapshot.pr.base_sha, fixture.base_sha);
    assert_eq!(first.snapshot.pr.merge_base_sha, fixture.base_sha);
    assert_eq!(first.snapshot.files.len(), 5);
    let second = load_pr(&options(&fixture, gh)).unwrap();
    assert!(!second.snapshot.stats.fetched);
}

#[test]
fn works_from_a_subdirectory_of_the_repo() {
    let fixture = mixed_fixture();
    let gh = fixture.fake_gh(None);
    let mut opts = options(&fixture, gh);
    opts.repo = fixture.clone.join("src");
    let loaded = load_pr(&opts).unwrap();
    assert_eq!(loaded.snapshot.files.len(), 5);
}

#[test]
fn gh_failure_is_reported_with_context() {
    let fixture = mixed_fixture();
    let gh = fixture.failing_gh();
    let err = load_pr(&options(&fixture, gh)).unwrap_err();
    let msg = format!("{err:#}");
    assert!(msg.contains("gh auth status"), "{msg}");
    assert!(msg.contains("no pull requests found"), "{msg}");
}

#[test]
fn missing_head_after_fetch_suggests_force_push() {
    let fixture = mixed_fixture();
    let gh = fixture.fake_gh(Some("0123456789abcdef0123456789abcdef01234567"));
    let err = load_pr(&options(&fixture, gh)).unwrap_err();
    let msg = format!("{err:#}");
    assert!(msg.contains("force-pushed"), "{msg}");
}

fn go_fixture() -> PrFixture {
    PrFixture::new(
        9,
        &[
            (
                "app/handler/handler.go",
                b"package handler\n\nfunc A() {}\n",
            ),
            (
                "app/handler/handler_test.go",
                b"package handler\n\nfunc TestA(t *testing.T) {}\n",
            ),
            ("app/latest.go", b"package app\n"),
        ],
        |work| {
            common::write(
                work,
                "app/handler/handler.go",
                "package handler\n\nfunc A() { B() }\n\nfunc B() {}\n",
            );
            common::write(
                work,
                "app/handler/handler_test.go",
                "package handler\n\nfunc TestA(t *testing.T) { A() }\n",
            );
            common::write(work, "app/handler/new_test.go", "package handler\n");
            common::write(work, "app/handler/testdata/golden.json", "{}\n");
            common::write(work, "app/latest.go", "package app\n\nvar V = 1\n");
        },
    )
}

#[test]
fn exclude_pattern_hides_go_test_files() {
    let fixture = go_fixture();
    let mut opts = options(&fixture, fixture.fake_gh(None));
    opts.exclude = PathFilter::new(&["*_test.go"]).unwrap();
    let loaded = load_pr(&opts).unwrap();
    let snap = &loaded.snapshot;

    let kept: Vec<_> = snap.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        kept,
        [
            "app/handler/handler.go",
            "app/handler/testdata/golden.json",
            "app/latest.go"
        ]
    );
    assert_eq!(loaded.files.len(), kept.len());

    let hidden: Vec<_> = snap
        .excluded
        .iter()
        .map(|f| (f.path.as_str(), f.status))
        .collect();
    assert_eq!(
        hidden,
        [
            ("app/handler/handler_test.go", FileStatus::Modified),
            ("app/handler/new_test.go", FileStatus::Added),
        ]
    );
    assert_eq!(snap.exclude_patterns, ["*_test.go"]);
}

#[test]
fn test_presets_also_hide_testdata() {
    let fixture = go_fixture();
    let mut opts = options(&fixture, fixture.fake_gh(None));
    opts.exclude = PathFilter::new(TEST_PATTERNS).unwrap();
    let loaded = load_pr(&opts).unwrap();
    let kept: Vec<_> = loaded
        .snapshot
        .files
        .iter()
        .map(|f| f.path.as_str())
        .collect();
    assert_eq!(kept, ["app/handler/handler.go", "app/latest.go"]);
    assert_eq!(loaded.snapshot.excluded.len(), 3);
}

#[test]
fn not_a_git_repo_is_a_clear_error() {
    let dir = tempfile::tempdir().unwrap();
    let err = load_pr(&LoadOptions {
        repo: dir.path().to_path_buf(),
        pr: PrRef::Number(1),
        remote: "origin".into(),
        gh: "gh".into(),
        exclude: PathFilter::default(),
        skip_test_code: false,
    })
    .unwrap_err();
    assert!(format!("{err:#}").contains("not inside a git repository"));
}
