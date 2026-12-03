//! Performance budget: cold load of a 30-file, ~2,000-changed-line PR must
//! take under 2 seconds. Ignored by default (it builds a large fixture and
//! only means something in a release build); run it with `mise run perf`.
//!
//! Set `RUSTOSCOPE_PERF_KEEP=1` to keep the fixture repo and print a
//! `rustoscope serve` command for checking the UI with a 500+ node graph.

mod common;

use std::fmt::Write as _;
use std::path::Path;
use std::time::Instant;

use common::PrFixture;
use rustoscope::fetch::gh::PrRef;
use rustoscope::filter::PathFilter;
use rustoscope::pipeline::{LoadOptions, load_pr};

const PACKAGES: usize = 6;
const FILES_PER_PACKAGE: usize = 5;
const FUNCS_PER_FILE: usize = 40;
/// Unchanged files that call into the changed ones (found by the name scan).
const CALLER_FILES: usize = 120;

fn func(pkg: usize, file: usize, i: usize, edited: bool) -> String {
    let name = format!("F{file}x{i}");
    let next = format!("F{file}x{}", (i + 1) % FUNCS_PER_FILE);
    let sig = if edited && i.is_multiple_of(7) {
        format!("func {name}(x int, scale int) int")
    } else {
        format!("func {name}(x int) int")
    };
    let mut body = format!(
        "{sig} {{\n\ty := x + {i}\n\ty = y * {pkg}\n\tif y > 100 {{\n\t\ty = y - {file}\n\t}}\n"
    );
    if edited && i.is_multiple_of(3) {
        body.push_str("\ty = y + 1\n\ty = y * 3\n");
    }
    // Calls the next function in the file, so the graph has edges.
    if edited && i % 7 == 6 {
        let _ = writeln!(body, "\treturn y + {next}(y, 1)");
    } else {
        let _ = writeln!(body, "\treturn y + {next}(y)");
    }
    body.push_str("}\n\n");
    body
}

fn source(pkg: usize, file: usize, edited: bool) -> String {
    let mut out = format!("package pkg{pkg}\n\n");
    for i in 0..FUNCS_PER_FILE {
        if edited && i % 11 == 5 {
            continue; // removed in the PR
        }
        out.push_str(&func(pkg, file, i, edited));
    }
    if edited {
        for i in 0..4 {
            let _ = write!(
                out,
                "func New{file}x{i}(x int) int {{\n\tz := x * {i}\n\tz = z + F{file}x1(z)\n\treturn z\n}}\n\n"
            );
        }
    }
    out
}

fn caller(n: usize) -> String {
    let pkg = n % PACKAGES;
    let file = n % FILES_PER_PACKAGE;
    format!(
        "package callers{pkg}\n\nimport \"example.com/app/pkg{pkg}\"\n\nfunc Use{n}() int {{\n\treturn pkg{pkg}.F{file}x{}(1) + pkg{pkg}.F{file}x2(2)\n}}\n",
        n % FUNCS_PER_FILE
    )
}

fn write_tree(root: &Path, edited: bool) {
    for pkg in 0..PACKAGES {
        for file in 0..FILES_PER_PACKAGE {
            common::write(
                root,
                &format!("pkg{pkg}/file{file}.go"),
                source(pkg, file, edited),
            );
        }
    }
}

#[test]
#[ignore = "perf budget; run with `mise run perf` (release build)"]
fn cold_load_fits_the_budget() {
    let mut base: Vec<(String, Vec<u8>)> = Vec::new();
    for pkg in 0..PACKAGES {
        for file in 0..FILES_PER_PACKAGE {
            base.push((
                format!("pkg{pkg}/file{file}.go"),
                source(pkg, file, false).into_bytes(),
            ));
        }
    }
    for n in 0..CALLER_FILES {
        base.push((format!("callers/c{n}.go"), caller(n).into_bytes()));
    }
    let base_refs: Vec<(&str, &[u8])> = base
        .iter()
        .map(|(p, b)| (p.as_str(), b.as_slice()))
        .collect();
    let fixture = PrFixture::new(90, &base_refs, |work| write_tree(work, true));

    let started = Instant::now();
    let loaded = load_pr(&LoadOptions {
        repo: fixture.clone.clone(),
        pr: PrRef::Number(fixture.number),
        remote: "origin".into(),
        gh: fixture.fake_gh(None),
        exclude: PathFilter::default(),
        skip_test_code: false,
    })
    .unwrap();
    let elapsed = started.elapsed();

    let s = &loaded.snapshot;
    let (added, deleted) = s
        .files
        .iter()
        .fold((0, 0), |(a, d), f| (a + f.additions, d + f.deletions));
    let st = &s.stats;
    eprintln!(
        "perf: {} files, +{added} -{deleted}, {} nodes, {} edges, {} context files\n\
         perf: total {} ms (metadata {}, fetch {}, diff {}, parse {}, scan {}, resolve {}); wall {} ms",
        s.files.len(),
        s.nodes.len(),
        s.edges.len(),
        st.context_files,
        st.total_ms,
        st.metadata_ms,
        st.fetch_ms,
        st.diff_ms,
        st.parse_ms,
        st.scan_ms,
        st.resolve_ms,
        elapsed.as_millis(),
    );

    assert_eq!(s.files.len(), PACKAGES * FILES_PER_PACKAGE);
    assert!(
        added + deleted >= 2_000,
        "fixture should change ~2,000 lines"
    );
    assert!(
        s.nodes.len() >= 500,
        "fixture should give a 500+ node graph"
    );
    if std::env::var_os("RUSTOSCOPE_PERF_KEEP").is_some() {
        let gh = fixture.fake_gh(None);
        let clone = fixture.clone.clone();
        let kept = fixture.dir.keep();
        eprintln!(
            "perf: kept {}\nperf: rustoscope serve {} --repo {} --gh {}",
            kept.display(),
            fixture.number,
            clone.display(),
            gh.display()
        );
    }
    if cfg!(debug_assertions) {
        eprintln!("perf: debug build, budget not enforced (run `mise run perf`)");
    } else {
        assert!(
            elapsed.as_millis() < 2_000,
            "cold load took {elapsed:?}, budget is 2 s"
        );
    }
}
