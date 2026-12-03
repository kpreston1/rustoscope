//! Fixture helpers: build a tiny "GitHub" (a bare origin with a
//! `refs/pull/N/head` ref), a fresh clone that lacks the PR commits, and a
//! fake `gh` that prints canned `gh pr view` JSON. Tests never use the network.

#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

/// Runs git with an isolated config and a fixed identity.
pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.com")
        .env("GIT_COMMITTER_NAME", "Fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.com")
        .output()
        .expect("git should run");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

pub fn write(root: &Path, path: &str, contents: impl AsRef<[u8]>) {
    let path = root.join(path);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, contents).unwrap();
}

pub struct PrFixture {
    pub dir: TempDir,
    /// Clone of origin that has the base branch but not the PR commits.
    pub clone: PathBuf,
    pub number: u32,
    pub base_sha: String,
    pub head_sha: String,
}

impl PrFixture {
    /// `base` lists files on main; `head` edits the work tree for the PR.
    pub fn new(number: u32, base: &[(&str, &[u8])], head: impl FnOnce(&Path)) -> Self {
        let dir = TempDir::new().unwrap();
        let root = dir.path();
        let work = root.join("work");
        fs::create_dir(&work).unwrap();

        git(&work, &["init", "-q", "-b", "main"]);
        for (path, contents) in base {
            write(&work, path, contents);
        }
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-q", "--allow-empty", "-m", "base"]);
        let base_sha = git(&work, &["rev-parse", "HEAD"]);

        git(&work, &["checkout", "-q", "-b", "feature"]);
        head(&work);
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-q", "--allow-empty", "-m", "head"]);
        let head_sha = git(&work, &["rev-parse", "HEAD"]);

        git(root, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
        let origin = root.join("origin.git");
        let origin = origin.to_str().unwrap();
        git(
            &work,
            &[
                "push",
                "-q",
                origin,
                "main",
                &format!("feature:refs/pull/{number}/head"),
            ],
        );
        // --no-local: a plain local clone copies the whole object store,
        // including the PR commits, which would hide the fetch path.
        git(root, &["clone", "-q", "--no-local", origin, "clone"]);

        Self {
            clone: root.join("clone"),
            dir,
            number,
            base_sha,
            head_sha,
        }
    }

    /// Writes a fake `gh` that prints PR JSON for this fixture, with the head
    /// SHA overridable to simulate a force-push.
    pub fn fake_gh(&self, head_sha: Option<&str>) -> PathBuf {
        let json = serde_json::json!({
            "number": self.number,
            "title": "Fixture PR",
            "url": format!("https://github.com/acme/fixture/pull/{}", self.number),
            "author": {"login": "octo"},
            "baseRefName": "main",
            "headRefName": "feature",
            "baseRefOid": self.base_sha,
            "headRefOid": head_sha.unwrap_or(&self.head_sha),
            "commits": [{
                "oid": self.head_sha,
                "messageHeadline": "head",
                "committedDate": "2026-01-01T00:00:00Z"
            }]
        });
        let json_path = self.dir.path().join("gh.json");
        fs::write(&json_path, json.to_string()).unwrap();
        script(
            self.dir.path(),
            "gh",
            &format!("cat '{}'\n", json_path.display()),
        )
    }

    /// A fake older `gh` (like 2.30): rejects the `baseRefOid` field, prints
    /// PR JSON without it, and answers `gh api ... --jq .base.sha`.
    pub fn old_gh(&self) -> PathBuf {
        let json = serde_json::json!({
            "number": self.number,
            "title": "Fixture PR",
            "url": format!("https://github.com/acme/fixture/pull/{}", self.number),
            "author": {"login": "octo"},
            "baseRefName": "main",
            "headRefName": "feature",
            "headRefOid": self.head_sha,
            "commits": []
        });
        let json_path = self.dir.path().join("gh-old.json");
        fs::write(&json_path, json.to_string()).unwrap();
        script(
            self.dir.path(),
            "gh-old",
            &format!(
                "case \"$*\" in\n  \
                 *baseRefOid*) echo 'Unknown JSON field: \"baseRefOid\"' >&2; exit 1;;\n  \
                 'api --hostname github.com repos/acme/fixture/pulls/{n} --jq .base.sha') echo {base}; exit 0;;\n\
                 esac\ncat '{json}'\n",
                n = self.number,
                base = self.base_sha,
                json = json_path.display()
            ),
        )
    }

    /// A fake `gh` that fails like `gh` does for an unknown PR.
    pub fn failing_gh(&self) -> PathBuf {
        script(
            self.dir.path(),
            "gh-failing",
            "echo 'no pull requests found for branch' >&2\nexit 1\n",
        )
    }
}

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}
