//! PR metadata via an already-authenticated `gh` CLI.

use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::process::{self, CmdError};

/// A PR given on the command line: a number (`123`, `#123`) or a URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrRef {
    Number(u32),
    /// Normalised to `https://host/owner/repo/pull/N`.
    Url(String),
}

impl PrRef {
    fn as_gh_arg(&self) -> String {
        match self {
            PrRef::Number(n) => n.to_string(),
            PrRef::Url(url) => url.clone(),
        }
    }
}

impl FromStr for PrRef {
    type Err = anyhow::Error;

    fn from_str(input: &str) -> Result<Self> {
        let s = input.trim();
        if let Ok(n) = s.strip_prefix('#').unwrap_or(s).parse::<u32>() {
            return Ok(PrRef::Number(n));
        }
        if s.starts_with("https://") || s.starts_with("http://") {
            let path = s.split(['?', '#']).next().unwrap_or(s);
            let segments: Vec<&str> = path.split('/').collect();
            if let Some(i) = segments.iter().position(|seg| *seg == "pull")
                && let Some(n) = segments.get(i + 1).and_then(|n| n.parse::<u32>().ok())
            {
                return Ok(PrRef::Url(format!("{}/pull/{n}", segments[..i].join("/"))));
            }
        }
        bail!(
            "expected a PR number (123) or URL (https://github.com/owner/repo/pull/123), got `{input}`"
        )
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GhPr {
    pub number: u32,
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub author: Option<GhAuthor>,
    pub base_ref_name: String,
    pub head_ref_name: String,
    /// Absent from `gh pr view` on older `gh` releases (e.g. 2.30);
    /// `pr_view` then fills it from `gh api`, so after `pr_view` it is set.
    #[serde(default)]
    pub base_ref_oid: Option<String>,
    pub head_ref_oid: String,
    #[serde(default)]
    pub commits: Vec<GhCommit>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GhAuthor {
    pub login: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GhCommit {
    pub oid: String,
    #[serde(default)]
    pub message_headline: String,
    #[serde(default)]
    pub committed_date: Option<String>,
}

const PR_FIELDS: &str =
    "number,title,url,author,baseRefName,headRefName,baseRefOid,headRefOid,commits";
/// Fields understood by older `gh` versions that predate `baseRefOid`.
const PR_FIELDS_COMPAT: &str = "number,title,url,author,baseRefName,headRefName,headRefOid,commits";

/// Runs `gh`. The executable is configurable so tests can use a fake.
#[derive(Debug, Clone)]
pub struct Gh {
    program: PathBuf,
}

impl Gh {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
        }
    }

    /// `gh pr view <pr> --json ...`, run inside `repo` so `gh` picks the
    /// repository from its remotes.
    pub fn pr_view(&self, repo: &Path, pr: &PrRef) -> Result<GhPr> {
        let arg = pr.as_gh_arg();
        let view = |fields: &str| {
            process::run(
                &self.program,
                &["pr", "view", arg.as_str(), "--json", fields],
                repo,
            )
        };
        let out = match view(PR_FIELDS) {
            Err(CmdError::Failed { stderr, .. }) if stderr.contains("Unknown JSON field") => {
                view(PR_FIELDS_COMPAT)
            }
            other => other,
        }
        .context(
            "reading PR metadata with `gh` (is it installed and logged in? try `gh auth status`)",
        )?;
        let mut pr: GhPr = serde_json::from_slice(&out).context("parsing `gh pr view` JSON")?;
        if pr.base_ref_oid.is_none() {
            pr.base_ref_oid = Some(self.base_sha_via_api(repo, &pr.url, pr.number)?);
        }
        let shas = [
            ("base", pr.base_ref_oid.as_deref()),
            ("head", Some(&pr.head_ref_oid)),
        ];
        for (what, sha) in shas {
            if let Some(sha) = sha
                && !super::is_full_sha(sha)
            {
                bail!("`gh` returned an invalid {what} SHA: `{sha}`");
            }
        }
        Ok(pr)
    }

    /// Older `gh` lacks `baseRefOid`; the REST API's `base.sha` is the same
    /// value and is still correct for merged PRs (unlike the branch tip).
    fn base_sha_via_api(&self, repo: &Path, pr_url: &str, number: u32) -> Result<String> {
        let (host, owner, name) = repo_from_pr_url(pr_url)
            .with_context(|| format!("cannot find owner/repo in PR URL `{pr_url}`"))?;
        let endpoint = format!("repos/{owner}/{name}/pulls/{number}");
        let out = process::run(
            &self.program,
            &[
                "api",
                "--hostname",
                host,
                endpoint.as_str(),
                "--jq",
                ".base.sha",
            ],
            repo,
        )
        .context("reading the PR base SHA with `gh api`")?;
        Ok(String::from_utf8_lossy(&out).trim().to_owned())
    }
}

/// Splits `https://host/owner/repo/pull/N` into `(host, owner, repo)`.
fn repo_from_pr_url(url: &str) -> Option<(&str, &str, &str)> {
    let rest = url.split_once("://")?.1;
    let mut parts = rest.split('/');
    let (host, owner, name, pull) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    (pull == "pull" && !owner.is_empty() && !name.is_empty()).then_some((host, owner, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_numbers() {
        assert_eq!("42".parse::<PrRef>().unwrap(), PrRef::Number(42));
        assert_eq!("#42".parse::<PrRef>().unwrap(), PrRef::Number(42));
    }

    #[test]
    fn parses_and_normalises_urls() {
        for input in [
            "https://github.com/acme/widgets/pull/7",
            "https://github.com/acme/widgets/pull/7/files",
            "https://github.com/acme/widgets/pull/7#discussion_r1",
            "https://github.com/acme/widgets/pull/7?w=1",
        ] {
            assert_eq!(
                input.parse::<PrRef>().unwrap(),
                PrRef::Url("https://github.com/acme/widgets/pull/7".into()),
                "{input}"
            );
        }
    }

    #[test]
    fn repo_from_url() {
        assert_eq!(
            repo_from_pr_url("https://github.com/acme/widgets/pull/7"),
            Some(("github.com", "acme", "widgets"))
        );
        assert_eq!(repo_from_pr_url("https://github.com/acme"), None);
    }

    #[test]
    fn rejects_garbage() {
        assert!("abc".parse::<PrRef>().is_err());
        assert!(
            "https://github.com/acme/widgets/issues/7"
                .parse::<PrRef>()
                .is_err()
        );
    }
}
