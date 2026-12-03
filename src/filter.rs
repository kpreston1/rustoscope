//! Excluding changed files from review by glob pattern (e.g. `*_test.go`).
//!
//! Pattern rules, close to `.gitignore`:
//! - A pattern without `/` matches the file name in any directory
//!   (`*_test.go` matches `pkg/a/b_test.go`).
//! - A pattern with `/` matches the whole repo-relative path
//!   (`app/gen/*.go`, `**/testdata/**`).
//! - `*` matches within one path segment, `?` matches one character,
//!   `**` matches across directories (`**/` may match zero directories).

use anyhow::{Result, bail};

/// File patterns for test code in the languages Rustoscope supports, used by
/// `--no-tests`. Inline Rust `#[cfg(test)]` modules live inside normal files
/// and are not excluded by these.
pub const TEST_PATTERNS: &[&str] = &[
    // Go
    "*_test.go",
    "**/testdata/**",
    // TypeScript / JavaScript
    "*.test.ts",
    "*.test.tsx",
    "*.test.js",
    "*.test.jsx",
    "*.spec.ts",
    "*.spec.tsx",
    "*.spec.js",
    "*.spec.jsx",
    "**/__tests__/**",
    // Rust integration tests and fixtures
    "**/tests/**",
];

#[derive(Debug, Clone, Default)]
pub struct PathFilter {
    patterns: Vec<String>,
}

impl PathFilter {
    pub fn new<S: AsRef<str>>(patterns: &[S]) -> Result<Self> {
        let mut filter = Self::default();
        for p in patterns {
            filter.add(p.as_ref())?;
        }
        Ok(filter)
    }

    pub fn add(&mut self, pattern: &str) -> Result<()> {
        let pattern = pattern.trim().trim_start_matches("./");
        if pattern.is_empty() {
            bail!("empty exclude pattern");
        }
        if !self.patterns.iter().any(|p| p == pattern) {
            self.patterns.push(pattern.to_owned());
        }
        Ok(())
    }

    pub fn patterns(&self) -> &[String] {
        &self.patterns
    }

    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    /// True if `path` (repo-relative, `/`-separated) matches any pattern.
    pub fn is_excluded(&self, path: &str) -> bool {
        let file_name = path.rsplit('/').next().unwrap_or(path);
        self.patterns.iter().any(|p| {
            let target = if p.contains('/') { path } else { file_name };
            glob_match(p.as_bytes(), target.as_bytes())
        })
    }
}

fn glob_match(p: &[u8], s: &[u8]) -> bool {
    match p {
        [] => s.is_empty(),
        // `**/` matches zero or more whole directories.
        [b'*', b'*', b'/', rest @ ..] => {
            (0..=s.len()).any(|i| (i == 0 || s[i - 1] == b'/') && glob_match(rest, &s[i..]))
        }
        // `**` anywhere else matches anything, slashes included.
        [b'*', b'*', rest @ ..] => (0..=s.len()).any(|i| glob_match(rest, &s[i..])),
        // `*` matches within a single path segment.
        [b'*', rest @ ..] => {
            let segment_end = s.iter().position(|c| *c == b'/').unwrap_or(s.len());
            (0..=segment_end).any(|i| glob_match(rest, &s[i..]))
        }
        [b'?', rest @ ..] => matches!(s, [c, tail @ ..] if *c != b'/' && glob_match(rest, tail)),
        [c, rest @ ..] => matches!(s, [d, tail @ ..] if c == d && glob_match(rest, tail)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn excluded(patterns: &[&str], path: &str) -> bool {
        PathFilter::new(patterns).unwrap().is_excluded(path)
    }

    #[test]
    fn name_patterns_match_in_any_directory() {
        assert!(excluded(&["*_test.go"], "foo_test.go"));
        assert!(excluded(&["*_test.go"], "app/cmd/api/handler_test.go"));
        assert!(!excluded(&["*_test.go"], "app/cmd/api/handler.go"));
        assert!(!excluded(&["*_test.go"], "app/latest.go"));
        assert!(!excluded(&["*_test.go"], "app/x_test.go/real.go"));
    }

    #[test]
    fn path_patterns_are_anchored_to_the_repo_root() {
        assert!(excluded(&["app/gen/*.go"], "app/gen/models.go"));
        assert!(!excluded(&["app/gen/*.go"], "app/gen/sub/models.go"));
        assert!(!excluded(&["app/gen/*.go"], "other/app/gen/models.go"));
    }

    #[test]
    fn double_star_crosses_directories() {
        assert!(excluded(&["**/testdata/**"], "testdata/a.json"));
        assert!(excluded(&["**/testdata/**"], "pkg/x/testdata/deep/a.json"));
        assert!(!excluded(&["**/testdata/**"], "pkg/testdatax/a.json"));
        assert!(excluded(&["app/**/*.sql"], "app/db/migrations/001.sql"));
        assert!(excluded(&["app/**/*.sql"], "app/001.sql"));
    }

    #[test]
    fn question_mark_and_literals() {
        assert!(excluded(&["v?.go"], "v1.go"));
        assert!(!excluded(&["v?.go"], "v10.go"));
        assert!(excluded(&["./Cargo.lock"], "Cargo.lock"));
    }

    #[test]
    fn test_presets_cover_each_language() {
        let f = PathFilter::new(TEST_PATTERNS).unwrap();
        for path in [
            "app/handler/handler_test.go",
            "pkg/testdata/golden.json",
            "web/src/graph.test.ts",
            "web/src/Panel.spec.tsx",
            "web/src/__tests__/layout.ts",
            "tests/fetch_pr.rs",
            "crates/core/tests/graph.rs",
        ] {
            assert!(f.is_excluded(path), "{path} should be excluded");
        }
        for path in ["app/handler/handler.go", "web/src/graph.ts", "src/diff.rs"] {
            assert!(!f.is_excluded(path), "{path} should be kept");
        }
    }

    #[test]
    fn rejects_empty_patterns_and_dedupes() {
        assert!(PathFilter::new(&[" "]).is_err());
        let f = PathFilter::new(&["*.go", "*.go"]).unwrap();
        assert_eq!(f.patterns().len(), 1);
    }
}
