//! Small, testable platform adapters shared by the terminal, command runners
//! and the workspace layer.
//!
//! The desktop app runs on Linux, Windows and macOS. Shells and path spellings
//! differ enough that each caller used to repeat its own `cfg!` branch, which
//! is how an interactive terminal ended up defaulting to Bash on macOS and how
//! a Windows drive root could be trimmed to a bare `C:`. This module is the
//! single place for those decisions; it deliberately has no dependency on the
//! HTTP state or on the Android companion, which is a separate client.

use std::env;
use std::path::{Path, PathBuf};

/// The command interpreter used for a complete command line (`sh -c`,
/// `cmd /C`). Users type a command line, not an argv, in saved commands,
/// agent shell steps and extension commands.
pub(crate) fn shell_program() -> &'static str {
    if cfg!(windows) {
        "cmd"
    } else {
        "sh"
    }
}

/// The flag that turns [`shell_program`] into a one-shot command interpreter.
pub(crate) fn shell_flag() -> &'static str {
    if cfg!(windows) {
        "/C"
    } else {
        "-c"
    }
}

/// The interactive shell for a PTY session.
///
/// Unix honours `$SHELL` only when it names an executable; otherwise it falls
/// back to the platform's login shell family (Zsh on macOS, Bash then Zsh on
/// Linux) and finally `/bin/sh`. Windows uses PowerShell when it is on `PATH`,
/// then `%COMSPEC%` (normally `cmd.exe`). The returned program is never a
/// command line, so spaces and Unicode in a path are passed through untouched.
pub(crate) fn interactive_shell() -> String {
    #[cfg(windows)]
    {
        let mut candidates = Vec::new();
        if let Ok(shell) = env::var("SHELL") {
            candidates.push(shell);
        }
        candidates.push("powershell.exe".to_string());
        if let Ok(comspec) = env::var("COMSPEC") {
            candidates.push(comspec);
        }
        candidates.push("cmd.exe".to_string());
        select_existing(candidates, command_exists).unwrap_or_else(|| "cmd.exe".to_string())
    }
    #[cfg(not(windows))]
    {
        let mut candidates = Vec::new();
        if let Ok(shell) = env::var("SHELL") {
            candidates.push(shell);
        }
        #[cfg(target_os = "macos")]
        {
            candidates.push("/bin/zsh".to_string());
            candidates.push("/bin/bash".to_string());
        }
        #[cfg(not(target_os = "macos"))]
        {
            candidates.push("/bin/bash".to_string());
            candidates.push("/bin/zsh".to_string());
        }
        candidates.push("/bin/sh".to_string());
        select_existing(candidates, command_exists).unwrap_or_else(|| "/bin/sh".to_string())
    }
}

/// Return the first non-empty candidate that exists. Split out so the
/// selection rule is testable on every host without changing the process
/// environment.
fn select_existing(
    candidates: impl IntoIterator<Item = String>,
    exists: impl Fn(&str) -> bool,
) -> Option<String> {
    candidates
        .into_iter()
        .map(|candidate| candidate.trim().to_string())
        .find(|candidate| !candidate.is_empty() && exists(candidate))
}

/// Whether a path or bare program name names an executable. A bare name is
/// looked up on `PATH`; an absolute or relative path is checked directly.
fn command_exists(program: &str) -> bool {
    let path = Path::new(program);
    if path.components().count() > 1 {
        return is_executable(path);
    }
    env::var_os("PATH")
        .map(|paths| env::split_paths(&paths).any(|dir| is_executable(&dir.join(program))))
        .unwrap_or(false)
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .map(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// Expand the one home-directory spelling a user can type in a folder field.
/// On Windows `~\project` is accepted as well as `~/project`; on Unix a
/// backslash is a legal filename character and is left alone.
pub(crate) fn expand_tilde(value: &str, home: &Path, windows: bool) -> PathBuf {
    let trimmed = value.trim();
    if trimmed == "~" {
        return home.to_path_buf();
    }
    let separator = if windows { '\\' } else { '/' };
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return home.join(rest);
    }
    if windows {
        if let Some(rest) = trimmed.strip_prefix("~\\") {
            return home.join(rest.replace(separator, "/"));
        }
    }
    PathBuf::from(trimmed)
}

/// Trim separator noise from a folder submitted by the UI without destroying
/// a root path. `C:\` must stay `C:\` (not `C:`), `/` must stay `/`, and an
/// UNC root (`\\server\share\`) keeps its form. A relative path is returned
/// as-is; the workspace layer rejects it later.
pub(crate) fn trim_requested_path(value: &str, windows: bool) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let (separators, root_len): (&[char], usize) = if windows {
        (&['/', '\\'], 3)
    } else {
        (&['/'], 1)
    };
    let without = trimmed.trim_end_matches(separators);
    if without.is_empty() {
        // `/`, `\` or a sequence of separators: preserve the root spelling.
        return trimmed.to_string();
    }
    if windows {
        // `C:\` trims to `C:`, which Windows reads as "current directory on
        // drive C". Keep the separator so the path still means the root.
        let bytes = without.as_bytes();
        if bytes.len() == 2 && bytes[1] == b':' && trimmed.len() > without.len() {
            return trimmed[..root_len].to_string();
        }
    }
    without.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_interpreter_matches_the_host() {
        if cfg!(windows) {
            assert_eq!(shell_program(), "cmd");
            assert_eq!(shell_flag(), "/C");
        } else {
            assert_eq!(shell_program(), "sh");
            assert_eq!(shell_flag(), "-c");
        }
    }

    #[test]
    fn shell_selection_skips_blank_and_missing_candidates() {
        let chosen = select_existing(
            ["", "missing-shell", "/bin/present"].map(str::to_string),
            |candidate| candidate == "/bin/present",
        );
        assert_eq!(chosen.as_deref(), Some("/bin/present"));
        assert_eq!(select_existing(Vec::new(), |_| true), None);
    }

    #[test]
    fn the_interactive_shell_is_an_absolute_path_on_unix() {
        #[cfg(unix)]
        assert!(
            interactive_shell().starts_with('/'),
            "a PTY shell must be resolved, not guessed from PATH"
        );
    }

    #[test]
    fn tilde_expansion_respects_the_platform_separator() {
        let home = Path::new("/home/sarthi");
        assert_eq!(expand_tilde("~", home, false), home);
        assert_eq!(
            expand_tilde("~/projects/demo", home, false),
            home.join("projects/demo")
        );
        // A backslash is a filename character on Unix, not a separator.
        assert_eq!(
            expand_tilde("~\\projects\\demo", home, false),
            PathBuf::from("~\\projects\\demo")
        );
        assert_eq!(
            expand_tilde("~\\projects\\demo", home, true),
            home.join("projects/demo")
        );
        assert_eq!(
            expand_tilde("C:\\work\\demo", home, true),
            PathBuf::from("C:\\work\\demo")
        );
    }

    #[test]
    fn trimming_a_path_keeps_roots_and_removes_trailing_noise() {
        assert_eq!(
            trim_requested_path("  /home/sarthi/demo/  ", false),
            "/home/sarthi/demo"
        );
        assert_eq!(trim_requested_path("/", false), "/");
        assert_eq!(trim_requested_path("///", false), "///");
        assert_eq!(
            trim_requested_path("C:\\Users\\Sarthi\\demo\\", true),
            "C:\\Users\\Sarthi\\demo"
        );
        assert_eq!(trim_requested_path("C:\\", true), "C:\\");
        assert_eq!(trim_requested_path("C:/", true), "C:/");
        assert_eq!(
            trim_requested_path("\\\\server\\share\\", true),
            "\\\\server\\share"
        );
        assert_eq!(trim_requested_path("", true), "");
    }
}
