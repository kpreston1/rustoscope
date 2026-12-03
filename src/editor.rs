//! Opening a file at a line in the reviewer's editor.
//!
//! `RUSTOSCOPE_EDITOR` (or `serve --editor`) is a command template with
//! `{file}` and `{line}` placeholders, split on whitespace, e.g.
//! `zed {file}:{line}` or `idea --line {line} {file}`. Without
//! placeholders, `{file}:{line}` is appended. When unset, VS Code's `code -g`
//! is used if it is on `PATH`; otherwise the file is handed to the OS opener
//! (no line). `$EDITOR` is ignored on purpose: it is usually a terminal
//! editor, which can't run from a background server.

use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum OpenError {
    #[error("the editor command is empty")]
    EmptyTemplate,
    #[error("could not start `{cmd}`: {source}")]
    Spawn { cmd: String, source: std::io::Error },
}

/// Program and arguments for `template` applied to `file` and `line`.
pub fn expand(template: &str, file: &Path, line: u32) -> Result<Vec<OsString>, OpenError> {
    let file = file.as_os_str();
    let line = line.to_string();
    let placeholders = template.contains("{file}") || template.contains("{line}");
    let mut parts: Vec<OsString> = template
        .split_whitespace()
        .map(|word| {
            // Rebuild the word around `{file}` so non-UTF-8 paths survive.
            let word = word.replace("{line}", &line);
            let mut out = OsString::new();
            let mut pieces = word.split("{file}");
            if let Some(first) = pieces.next() {
                out.push(first);
            }
            for piece in pieces {
                out.push(file);
                out.push(piece);
            }
            out
        })
        .collect();
    if parts.is_empty() {
        return Err(OpenError::EmptyTemplate);
    }
    if !placeholders {
        let mut target = file.to_owned();
        target.push(format!(":{line}"));
        parts.push(target);
    }
    Ok(parts)
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
}

/// Starts the editor without waiting for it; returns the command line.
pub fn open(template: Option<&str>, file: &Path, line: u32) -> Result<String, OpenError> {
    let argv = match template {
        Some(t) => expand(t, file, line)?,
        None if on_path("code") => expand("code -g {file}:{line}", file, line)?,
        None => {
            let cmd = format!("open {}", file.display());
            open::that_detached(file).map_err(|source| OpenError::Spawn {
                cmd: cmd.clone(),
                source,
            })?;
            return Ok(cmd);
        }
    };
    let cmd = crate::process::describe(&argv[0], &argv[1..]);
    let mut child = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|source| OpenError::Spawn {
            cmd: cmd.clone(),
            source,
        })?;
    // Reap it in the background so it doesn't linger as a zombie.
    std::thread::spawn(move || child.wait());
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(v: Vec<OsString>) -> Vec<String> {
        v.into_iter().map(|s| s.into_string().unwrap()).collect()
    }

    #[test]
    fn placeholders_are_substituted() {
        let argv = expand("idea --line {line} {file}", Path::new("/r/a.go"), 12).unwrap();
        assert_eq!(strings(argv), ["idea", "--line", "12", "/r/a.go"]);
        let argv = expand("zed {file}:{line}", Path::new("/r/a.go"), 3).unwrap();
        assert_eq!(strings(argv), ["zed", "/r/a.go:3"]);
    }

    #[test]
    fn bare_command_gets_file_and_line() {
        let argv = expand("subl -n", Path::new("/r/a.go"), 7).unwrap();
        assert_eq!(strings(argv), ["subl", "-n", "/r/a.go:7"]);
    }

    #[test]
    fn empty_template_is_an_error() {
        assert!(matches!(
            expand("  ", Path::new("a"), 1),
            Err(OpenError::EmptyTemplate)
        ));
    }
}
