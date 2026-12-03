//! Reads many blobs through one long-lived `git cat-file --batch` process,
//! which is far cheaper than spawning `git show` per file.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use anyhow::{Context, Result, bail};

pub struct BlobReader {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl BlobReader {
    pub fn open(repo: &Path) -> Result<Self> {
        let mut child = Command::new("git")
            .args(["cat-file", "--batch"])
            .current_dir(repo)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("starting `git cat-file --batch`")?;
        let stdin = child.stdin.take().context("cat-file stdin unavailable")?;
        let stdout = child.stdout.take().context("cat-file stdout unavailable")?;
        Ok(Self {
            child,
            stdin: Some(stdin),
            stdout: BufReader::new(stdout),
        })
    }

    /// Returns the blob's bytes, or `None` if the object does not exist.
    pub fn read(&mut self, sha: &str) -> Result<Option<Vec<u8>>> {
        if sha.contains(['\n', ' ']) {
            bail!("invalid object id {sha:?}");
        }
        let stdin = self.stdin.as_mut().context("cat-file already closed")?;
        writeln!(stdin, "{sha}").context("writing to git cat-file")?;
        stdin.flush().context("writing to git cat-file")?;

        let mut header = String::new();
        if self.stdout.read_line(&mut header)? == 0 {
            bail!("git cat-file exited unexpectedly");
        }
        let header = header.trim_end();
        if header.ends_with(" missing") || header.ends_with(" ambiguous") {
            return Ok(None);
        }
        let mut parts = header.split(' ');
        let (_oid, kind, size) = (parts.next(), parts.next(), parts.next());
        let size: usize = size
            .and_then(|s| s.parse().ok())
            .with_context(|| format!("unexpected git cat-file header: {header}"))?;

        let mut buf = vec![0; size];
        self.stdout.read_exact(&mut buf)?;
        let mut newline = [0u8; 1];
        self.stdout.read_exact(&mut newline)?;

        if kind != Some("blob") {
            bail!("{sha} is a {}, not a blob", kind.unwrap_or("?"));
        }
        Ok(Some(buf))
    }
}

impl Drop for BlobReader {
    fn drop(&mut self) {
        // Closing stdin makes cat-file exit; reap it so no zombie is left.
        self.stdin.take();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process;

    #[test]
    fn reads_blobs_and_reports_missing() {
        let dir = tempfile::tempdir().unwrap();
        process::run("git", &["init", "-q"], dir.path()).unwrap();
        std::fs::write(dir.path().join("a.txt"), "hello\nworld\n").unwrap();
        std::fs::write(dir.path().join("b.bin"), [0u8, 1, 2, b'\n', 3]).unwrap();
        let hash = |name: &str| {
            let out = process::run("git", &["hash-object", "-w", name], dir.path()).unwrap();
            String::from_utf8(out).unwrap().trim().to_owned()
        };
        let (a, b) = (hash("a.txt"), hash("b.bin"));

        let mut reader = BlobReader::open(dir.path()).unwrap();
        assert_eq!(reader.read(&a).unwrap().unwrap(), b"hello\nworld\n");
        assert_eq!(reader.read(&b).unwrap().unwrap(), [0u8, 1, 2, b'\n', 3]);
        assert_eq!(
            reader
                .read("0123456789abcdef0123456789abcdef01234567")
                .unwrap(),
            None
        );
        // Still usable after a miss.
        assert_eq!(reader.read(&a).unwrap().unwrap(), b"hello\nworld\n");
    }
}
