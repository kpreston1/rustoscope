//! Small wrapper for running external commands (`git`, `gh`) with errors that
//! name the command and include its stderr.

use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, ExitStatus};

#[derive(Debug, thiserror::Error)]
pub enum CmdError {
    #[error("could not run `{cmd}`: {source}")]
    Spawn {
        cmd: String,
        #[source]
        source: std::io::Error,
    },
    #[error("`{cmd}` failed ({status}): {stderr}")]
    Failed {
        cmd: String,
        status: ExitStatus,
        stderr: String,
    },
}

/// Renders a command line for error messages.
pub fn describe<S: AsRef<OsStr>>(program: &OsStr, args: &[S]) -> String {
    let mut out = program.to_string_lossy().into_owned();
    for arg in args {
        out.push(' ');
        out.push_str(&arg.as_ref().to_string_lossy());
    }
    out
}

/// Runs `program args...` in `cwd` and returns stdout, or an error carrying
/// the command line and trimmed stderr when it exits non-zero.
pub fn run<S: AsRef<OsStr>>(
    program: impl AsRef<OsStr>,
    args: &[S],
    cwd: &Path,
) -> Result<Vec<u8>, CmdError> {
    let program = program.as_ref();
    let output = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .output()
        .map_err(|source| CmdError::Spawn {
            cmd: describe(program, args),
            source,
        })?;
    if !output.status.success() {
        return Err(CmdError::Failed {
            cmd: describe(program, args),
            status: output.status,
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_includes_command_and_stderr() {
        let err = run("git", &["definitely-not-a-git-command"], Path::new("."))
            .expect_err("unknown git subcommand should fail");
        let msg = err.to_string();
        assert!(msg.contains("git definitely-not-a-git-command"), "{msg}");
        assert!(msg.contains("not a git command"), "{msg}");
    }

    #[test]
    fn missing_program_is_a_spawn_error() {
        let err = run("rustoscope-no-such-program", &["x"], Path::new("."))
            .expect_err("missing program should fail");
        assert!(matches!(err, CmdError::Spawn { .. }));
    }
}
