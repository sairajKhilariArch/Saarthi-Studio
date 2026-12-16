//! Skills: prompt-level capabilities discovered from folders containing a
//! `SKILL.md` manifest.
//!
//! A skill is never executed — its instructions are text the user reads and
//! that (once picked) rides along with the next chat request. Roots are
//! scanned in precedence order:
//!
//! 1. `FREE_AI_STUDIO_SKILLS_DIR` (tests and packagers), when set,
//! 2. the app's bundled `static/skills/`, next to the UI it already serves,
//! 3. `skills/` inside the folder the user opened (project skills),
//! 4. `~/.config/free-ai-studio/skills/` (user skills),
//! 5. `~/.agents/skills/` (the agent skill packs installed on this machine).
//!
//! Front matter is a small `key: value` block between `---` fences:
//!
//! ```text
//! ---
//! name: code-review
//! description: Review a file for bugs, security problems and readability.
//! version: 1.2.0
//! requires: 3.40.0
//! ---
//! Instructions go here, in plain prose...
//! ```
//!
//! Enable/disable state lives in `config.json`, so it survives restarts and is
//! shared by the desktop app and the VS Code extension. Install metadata lives in
//! `skills.json` beside it: the version that was installed, when it was installed
//! and updated, and a fingerprint of what was written. Usage history is rows in
//! `skill_usage`, because "used 4 times, last Tuesday" is history, not state.
//!
//! `requires:` is the minimum Saarthi-Studio version the skill was written for.
//! It is optional; when present it must be a numeric `X.Y.Z`. An older build
//! still lists the skill (so the user can read it and see why) but never
//! attaches it: automatic selection skips it, the composer hides it, and a
//! direct pick answers 422 naming both versions. That is a compatibility fact,
//! not a malformed manifest — only a `requires` that is not a version is an
//! error.
//!
//! Only the user root is written to. A project, built-in or `~/.agents` skill is
//! reported as not writable rather than edited behind the repository's back, and
//! removal moves a folder into `<root>/.removed/` instead of deleting it.

use crate::{home_dir, load_config, open_db, AppState};
use axum::{
    body::Body,
    extract::{Path as AxumPath, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Read;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path as FsPath, PathBuf},
};

const MANIFEST: &str = "SKILL.md";
/// Instructions beyond this many tokens are truncated: the composer meter must
/// stay honest, and no single skill may eat the whole context budget.
const MAX_BODY_TOKENS: usize = 900;
/// A skill installed without a stated version still gets one, so the record can
/// show that it predates the first explicit update.
const DEFAULT_VERSION: &str = "0.1.0";
/// A message must share at least this much with a skill before the skill is
/// attached automatically (see [`select_for`]).
const AUTO_MIN_SCORE: usize = 2;
/// Ceiling on automatically attached skills: two related ones can help, five
/// bury the message under instructions.
const AUTO_MAX_SKILLS: usize = 2;
/// Ceiling on the instructions automatic selection may add to one turn.
const AUTO_MAX_TOKENS: usize = 1200;
/// The capabilities a skill may declare. This is the extension permission
/// vocabulary, so the same names mean the same things in both places.
const SKILL_PERMISSIONS: [&str; 5] = [
    "workspace.read",
    "workspace.write",
    "terminal.run",
    "network",
    "mcp.call",
];

/// `[a, b]`, `a, b` and a single name all describe the same declaration.
fn permission_list(value: &str) -> Vec<String> {
    value
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .map(|item| item.trim().trim_matches('"').to_string())
        .filter(|item| !item.is_empty())
        .collect()
}

#[derive(Clone, Debug)]
pub(crate) struct Skill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    /// Minimum Studio version from the manifest, empty when unstated.
    pub requires: String,
    /// Capabilities the instructions expect, declared in the manifest. A skill
    /// is prompt text, not code, so this is a declaration the UI shows and the
    /// prompt repeats; it does not grant anything.
    pub permissions: Vec<String>,
    pub body: String,
    pub path: String,
    pub source: &'static str,
    /// Fingerprint of the manifest as it is now, so a hand edit is visible
    /// against what was installed.
    pub fingerprint: String,
    pub error: Option<String>,
}

/// What `skills.json` remembers about a skill this app installed or updated.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Installed {
    id: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    installed_at: f64,
    #[serde(default)]
    updated_at: f64,
    /// Fingerprint of the manifest written at install/update time. A mismatch
    /// means someone edited the file since; the app reports that instead of
    /// silently overwriting their words on the next update.
    #[serde(default)]
    fingerprint: String,
    /// Where a Git import came from and at which ref, so it can be refreshed
    /// later. Empty for skills typed in here or installed before 3.37.0.
    #[serde(default)]
    origin: String,
    #[serde(default)]
    git_ref: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Registry {
    #[serde(default)]
    skills: Vec<Installed>,
}

/// Search roots in precedence order: the first root that claims a skill name
/// wins, so a project skill can shadow a built-in one.
pub(crate) fn roots(
    static_dir: &FsPath,
    workspace_root: Option<&FsPath>,
) -> Vec<(String, PathBuf)> {
    if let Some(dir) = std::env::var_os("FREE_AI_STUDIO_SKILLS_DIR") {
        return vec![("built-in".to_string(), PathBuf::from(dir))];
    }
    let mut roots = vec![("built-in".to_string(), static_dir.join("skills"))];
    if let Some(root) = workspace_root {
        roots.push(("project".to_string(), root.join("skills")));
    }
    // A test or sandboxed run must not read or write the real user's skills:
    // FREE_AI_STUDIO_HOME already relocates config and data, so both skill
    // folders follow it too.
    let home = std::env::var_os("FREE_AI_STUDIO_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(home_dir);
    roots.push((
        "user".to_string(),
        home.join(".config/free-ai-studio/skills"),
    ));
    roots.push(("agents".to_string(), home.join(".agents/skills")));
    roots
}

pub(crate) fn discover(roots: &[(String, PathBuf)]) -> Vec<Skill> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for (source, root) in roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let manifest = dir.join(MANIFEST);
            if !manifest.is_file() {
                continue;
            }
            let skill = parse_manifest(&manifest, source.as_str());
            if !seen.insert(skill.id.clone()) {
                continue; // an earlier root already provides this skill
            }
            found.push(skill);
        }
    }
    found.sort_by_key(|a| a.name.to_lowercase());
    found
}

fn parse_manifest(manifest: &FsPath, source: &str) -> Skill {
    let folder = manifest
        .parent()
        .and_then(FsPath::file_name)
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "skill".to_string());
    match fs::read_to_string(manifest) {
        Ok(text) => {
            let mut skill = parse_text(&folder, &text, source);
            skill.path = manifest.display().to_string();
            skill
        }
        Err(error) => Skill {
            id: folder.clone(),
            name: folder.replace(['_', '-'], " "),
            description: String::new(),
            version: String::new(),
            requires: String::new(),
            permissions: Vec::new(),
            body: String::new(),
            path: manifest.display().to_string(),
            source: label(source),
            fingerprint: String::new(),
            error: Some(format!("SKILL.md could not be read: {error}")),
        },
    }
}

fn label(source: &str) -> &'static str {
    match source {
        "project" => "project",
        "user" => "user",
        "agents" => "agents",
        _ => "built-in",
    }
}

/// Parse a manifest from text — the same parser the installer validates with, so
/// something that can be installed is exactly something that can be listed.
fn parse_text(folder: &str, text: &str, source: &str) -> Skill {
    let mut skill = Skill {
        id: folder.to_string(),
        name: folder.replace(['_', '-'], " "),
        description: String::new(),
        version: String::new(),
        requires: String::new(),
        permissions: Vec::new(),
        body: String::new(),
        path: String::new(),
        source: label(source),
        fingerprint: fingerprint(text),
        error: None,
    };

    let (front, body) = split_front_matter(text);
    skill.body = body.trim().to_string();

    let mut lines = front.lines().peekable();
    while let Some(line) = lines.next() {
        let Some((key, raw)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let mut value = raw.trim().trim_matches('"').trim().to_string();

        // `description: >` / `|` (folded or literal block): the value is the
        // indented lines that follow, not the indicator itself.
        if matches!(value.as_str(), ">" | ">-" | ">+" | "|" | "|-" | "|+") {
            let mut block = Vec::new();
            while let Some(next) = lines.peek() {
                if next.trim().is_empty() {
                    block.push(String::new());
                    lines.next();
                    continue;
                }
                if next.starts_with(' ') || next.starts_with('\t') {
                    block.push(lines.next().unwrap().trim().to_string());
                } else {
                    break;
                }
            }
            while block.last().is_some_and(|line| line.is_empty()) {
                block.pop();
            }
            value = block.join(" ");
        }

        match key {
            "name" if !value.is_empty() => {
                skill.id = value.clone();
                skill.name = value;
            }
            "description" if !value.is_empty() => skill.description = value,
            "version" if !value.is_empty() => skill.version = value,
            "permissions" => {
                let mut declared = permission_list(&value);
                // YAML list form: the entries are indented `- name` lines
                // after an empty `permissions:` key.
                while let Some(next) = lines.peek() {
                    let trimmed = next.trim();
                    let Some(item) = trimmed.strip_prefix('-') else {
                        break;
                    };
                    declared.push(item.trim().trim_matches('"').to_string());
                    lines.next();
                }
                for permission in declared {
                    let permission = permission.trim().to_ascii_lowercase();
                    if permission.is_empty() {
                        continue;
                    }
                    if !SKILL_PERMISSIONS.contains(&permission.as_str()) {
                        skill.error = Some(format!(
                            "permissions: \"{permission}\" is not a known permission (use {}).",
                            SKILL_PERMISSIONS.join(", ")
                        ));
                        break;
                    }
                    if !skill.permissions.contains(&permission) {
                        skill.permissions.push(permission);
                    }
                }
            }
            "requires" if !value.is_empty() => {
                if is_version(&value) {
                    skill.requires = value;
                } else {
                    skill.error = Some(format!(
                        "SKILL.md requires: {value} is not a version like 3.40.0."
                    ));
                }
            }
            _ => {}
        }
    }

    if skill.description.is_empty() {
        // Fall back to a plain first line so a manifest without front matter
        // still reads sensibly instead of being skipped silently.
        let summary = skill
            .body
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("")
            .trim()
            .to_string();
        if summary.is_empty() {
            skill.error = Some("SKILL.md has no description and no instructions.".into());
        } else {
            skill.description = crate::context::crop(&summary, 40);
        }
    }
    if skill.body.is_empty() && skill.error.is_none() {
        skill.error = Some("SKILL.md contains no instructions.".into());
    }
    skill
}

/// A plain numeric triple. `requires: 3.40` and `requires: latest` are refused
/// instead of being compared as if they meant something.
fn is_version(value: &str) -> bool {
    let parts: Vec<&str> = value.split('.').collect();
    parts.len() == 3 && parts.iter().all(|part| part.parse::<u64>().is_ok())
}

impl Skill {
    /// Empty `requires` means no claim, so any build may use the skill.
    pub(crate) fn compatible(&self) -> bool {
        self.requires.is_empty()
            || crate::extensions::version_at_least(env!("CARGO_PKG_VERSION"), &self.requires)
    }
}

fn split_front_matter(text: &str) -> (String, String) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split_inclusive('\n');
    let first = lines.next().unwrap_or("");
    if first.trim_end() != "---" {
        return (String::new(), text.to_string());
    }
    let mut front = String::new();
    let mut consumed = first.len();
    for line in lines {
        if line.trim_end() == "---" {
            return (front, text[consumed + line.len()..].to_string());
        }
        front.push_str(line);
        consumed += line.len();
    }
    (String::new(), text.to_string())
}

/// One line per enabled skill for the system prompt: cheap context that tells
/// the model what exists without sending any instructions.
pub(crate) fn index_text(disabled: &[String], all: &[Skill]) -> Option<String> {
    let lines: Vec<String> = all
        .iter()
        .filter(|skill| {
            skill.error.is_none() && skill.compatible() && !disabled.contains(&skill.id)
        })
        .map(|skill| format!("- {}: {}", skill.id, skill.description))
        .collect();
    if lines.is_empty() {
        return None;
    }
    Some(format!(
        "Available skills (the user can attach one to a message):\n{}",
        lines.join("\n")
    ))
}

/// Validate a skill the user or a workflow attached to one task. Returning the
/// reason instead of dropping the attachment keeps a broken pick visible: the
/// caller refuses the work rather than running without the requested rules.
pub(crate) fn select_attached<'a>(
    id: &str,
    all: &'a [Skill],
    disabled: &[String],
) -> Result<Option<&'a Skill>, String> {
    let id = id.trim();
    if id.is_empty() {
        return Ok(None);
    }
    let Some(skill) = all.iter().find(|skill| skill.id == id) else {
        return Err(format!(
            "No skill with the id \"{id}\" is installed, so this task cannot follow it."
        ));
    };
    if let Some(error) = skill.error.as_deref() {
        return Err(format!(
            "The skill \"{}\" cannot be loaded: {error}",
            skill.name
        ));
    }
    if !skill.compatible() {
        return Err(format!(
            "The skill \"{}\" needs Sarthi Studio {} or newer; this build is {}.",
            skill.name,
            skill.requires,
            env!("CARGO_PKG_VERSION")
        ));
    }
    if disabled.iter().any(|disabled| disabled == id) {
        return Err(format!(
            "The skill \"{}\" is switched off in Settings, so it cannot be attached to this task.",
            skill.name
        ));
    }
    Ok(Some(skill))
}

/// Resolve an attached skill against the same catalogue the skills page shows.
/// Instructions are bounded here, before any prompt is built.
pub(crate) fn resolve_attached(state: &crate::AppState, id: &str) -> Result<Option<Skill>, String> {
    if id.trim().is_empty() {
        return Ok(None);
    }
    let root = state.workspace.current_root();
    let all = discover(&roots(&state.static_dir, root.as_deref()));
    let config = crate::load_config(state);
    Ok(select_attached(id, &all, &config.disabled_skills)?.cloned())
}

/// Put a skill's instructions in front of one task, in the same shape the chat
/// uses. The task stays whole at the end; only the skill body is trimmed to the
/// caller's ceiling.
pub(crate) fn with_instructions(skill: Option<&Skill>, goal: &str, max_chars: usize) -> String {
    let Some(skill) = skill else {
        return goal.to_string();
    };
    let header = format!("Follow the skill \"{}\" for this task:\n\n", skill.name);
    let tail = format!("\n\n---\n\n{goal}");
    let room = max_chars.saturating_sub(header.chars().count() + tail.chars().count());
    let body: String = skill.body.chars().take(room).collect();
    format!("{header}{body}{tail}")
}

/// Full instructions for one skill, cropped to a sane size.
pub(crate) fn instructions_for(id: &str, all: &[Skill]) -> Option<Skill> {
    all.iter().find(|skill| skill.id == id).map(|skill| {
        let mut skill = skill.clone();
        skill.body = crate::context::crop(&skill.body, MAX_BODY_TOKENS);
        skill
    })
}

/// Words that say nothing about which skill a message needs. They are dropped
/// before scoring so a sentence like "please review this for me" matches a
/// review skill on "review" and not on "this".
const NOISE: &[&str] = &[
    "the", "and", "for", "this", "that", "with", "from", "into", "about", "when", "then", "you",
    "your", "are", "was", "were", "have", "has", "had", "not", "but", "all", "any", "can", "how",
    "what", "why", "who", "its", "its", "use", "using", "please", "make", "need", "want", "let",
    "get", "one", "two", "also", "just", "like", "should", "would", "could", "will", "shall",
    "may", "might", "must", "here", "there", "some", "more", "very", "much", "them", "they",
    "than", "out", "off", "our", "his", "her", "they",
];

/// A word the message and a skill can agree on: lowercase alphanumeric runs of
/// three or more characters, minus the noise list. Numbers are dropped, so a
/// version or an issue id never selects a skill on its own.
pub(crate) fn keywords(text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut word = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            word.extend(ch.to_lowercase());
        } else {
            if word.len() >= 3
                && !NOISE.contains(&word.as_str())
                && !word.chars().all(char::is_numeric)
            {
                out.insert(std::mem::take(&mut word));
            } else {
                word.clear();
            }
        }
    }
    if word.len() >= 3 && !NOISE.contains(&word.as_str()) && !word.chars().all(char::is_numeric) {
        out.insert(word);
    }
    out
}

/// Skills a message should carry when the user picked none.
///
/// A skill scores 4 for each word its id or name shares with the message and 2
/// for each word of its one-line description: the name is what the skill is
/// called, the description is what it is for, and both are short. The message
/// must reach [`AUTO_MIN_SCORE`] to select anything, so a single incidental
/// word in a long description is not enough. Ties break on id, and the result
/// is capped by [`AUTO_MAX_SKILLS`] and [`AUTO_MAX_TOKENS`], so the same message
/// always selects the same skills and never blows the context budget.
pub(crate) fn select_for(text: &str, disabled: &[String], all: &[Skill]) -> Vec<Skill> {
    let wanted = keywords(text);
    if wanted.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(usize, &Skill)> = all
        .iter()
        .filter(|skill| {
            skill.error.is_none() && skill.compatible() && !disabled.contains(&skill.id)
        })
        .filter_map(|skill| {
            let title = keywords(&format!(
                "{} {}",
                skill.id.replace(['-', '_'], " "),
                skill.name
            ));
            let about = keywords(&skill.description);
            let score =
                title.intersection(&wanted).count() * 4 + about.intersection(&wanted).count() * 2;
            (score >= AUTO_MIN_SCORE).then_some((score, skill))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
    let mut chosen: Vec<Skill> = Vec::new();
    let mut tokens = 0usize;
    for (_, skill) in scored {
        let mut skill = skill.clone();
        skill.body = crate::context::crop(&skill.body, MAX_BODY_TOKENS);
        let cost = crate::context::estimate_tokens(&skill.body);
        if tokens + cost > AUTO_MAX_TOKENS {
            continue;
        }
        tokens += cost;
        chosen.push(skill);
        if chosen.len() == AUTO_MAX_SKILLS {
            break;
        }
    }
    chosen
}

/* ---------------------------------------------------------------- */
/* install / update / remove                                         */
/* ---------------------------------------------------------------- */

/// A stable, dependency-free content fingerprint (FNV-1a 64). It exists to spot
/// a hand edit, not to prove integrity, so it is called a fingerprint and never
/// presented as a checksum.
fn fingerprint(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Turn a user-supplied name into a folder name. Anything that could escape the
/// root (`/`, `\`, `..`) simply is not accepted as a character.
fn slugify(name: &str) -> String {
    let mut out = String::new();
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            // Every non-alphanumeric becomes one separator, so a path-like name
            // reads as words instead of running together.
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

/// Build a manifest from the fields the installer collects. `description` and
/// `version` are optional; a description is never invented from the
/// instructions, because the list would then show words the user did not write.
fn manifest_text(
    name: &str,
    description: &str,
    version: &str,
    requires: &str,
    instructions: &str,
) -> String {
    let description = description.replace(['\n', '\r'], " ");
    let version = version.trim();
    let requires = requires.trim();
    let mut out = String::from("---\n");
    out.push_str(&format!("name: {}\n", name.trim()));
    if !description.trim().is_empty() {
        out.push_str(&format!("description: {}\n", description.trim()));
    }
    if !version.is_empty() {
        out.push_str(&format!("version: {version}\n"));
    }
    if !requires.is_empty() {
        out.push_str(&format!("requires: {requires}\n"));
    }
    out.push_str("---\n\n");
    out.push_str(instructions.trim());
    out.push('\n');
    out
}

fn registry_path(state: &AppState) -> PathBuf {
    state.config_path.with_file_name("skills.json")
}

fn load_registry_at(path: &FsPath) -> Registry {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_registry_at(path: &FsPath, registry: &Registry) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(registry).map_err(|e| e.to_string())?;
    fs::write(path, text).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

/// Record an install/update, keeping the original `installed_at`.
fn remember_at(
    path: &FsPath,
    id: &str,
    version: &str,
    fingerprint: &str,
    origin: Option<&str>,
    git_ref: Option<&str>,
) -> Result<(), String> {
    let mut registry = load_registry_at(path);
    let now = crate::now_seconds();
    match registry.skills.iter_mut().find(|entry| entry.id == id) {
        Some(entry) => {
            entry.version = version.to_string();
            entry.updated_at = now;
            entry.fingerprint = fingerprint.to_string();
            // A manual edit must not erase where the skill came from, so only
            // a known origin replaces it.
            if let Some(origin) = origin {
                entry.origin = origin.to_string();
            }
            if let Some(git_ref) = git_ref {
                entry.git_ref = git_ref.to_string();
            }
        }
        None => registry.skills.push(Installed {
            id: id.to_string(),
            version: version.to_string(),
            installed_at: now,
            updated_at: now,
            fingerprint: fingerprint.to_string(),
            origin: origin.unwrap_or_default().to_string(),
            git_ref: git_ref.unwrap_or_default().to_string(),
        }),
    }
    save_registry_at(path, &registry)
}

fn forget_at(path: &FsPath, id: &str) -> Result<(), String> {
    let mut registry = load_registry_at(path);
    registry.skills.retain(|entry| entry.id != id);
    save_registry_at(path, &registry)
}

fn installed_record(path: &FsPath, id: &str) -> Option<Installed> {
    load_registry_at(path)
        .skills
        .into_iter()
        .find(|entry| entry.id == id)
}

/// Write `document` as `<dir>/SKILL.md`. Validation happens before the disk is
/// touched, and the write goes through a temp file in the same folder so an
/// interrupted install cannot leave a half manifest behind.
fn write_manifest(dir: &FsPath, document: &str, replace: bool) -> Result<PathBuf, String> {
    let parsed = parse_text(
        dir.file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default()
            .as_str(),
        document,
        "user",
    );
    if let Some(error) = parsed.error {
        return Err(error);
    }
    let manifest = dir.join(MANIFEST);
    if manifest.is_file() && !replace {
        return Err(format!("A skill named \"{}\" already exists.", parsed.id));
    }
    fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let temp = dir.join(format!("{MANIFEST}.tmp"));
    fs::write(&temp, document).map_err(|e| format!("Could not write {}: {e}", temp.display()))?;
    // Windows will not rename onto an existing file, so the replace path removes
    // the old manifest first; the temp file is already complete at this point.
    if manifest.exists() {
        fs::remove_file(&manifest)
            .map_err(|e| format!("Could not replace {}: {e}", manifest.display()))?;
    }
    fs::rename(&temp, &manifest).map_err(|e| {
        let _ = fs::remove_file(&temp);
        format!("Could not install {}: {e}", manifest.display())
    })?;
    Ok(manifest)
}

/// Caps for a cloned skill: a skill is prompt text plus a few small assets,
/// not a checkout. Anything larger is refused, never truncated.
const IMPORT_MAX_FILES: usize = 200;
const IMPORT_MAX_BYTES: u64 = 2 * 1024 * 1024;
const IMPORT_MAX_MANIFEST: usize = 256 * 1024;
const IMPORT_MAX_STDERR: u64 = 8 * 1024;
const IMPORT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);

#[derive(Debug)]
struct Imported {
    id: String,
    version: String,
    path: PathBuf,
    files: usize,
    bytes: u64,
}

/// Import a skill from a Git repository. The clone lands in a temporary folder
/// beside the skills root, its root `SKILL.md` is validated, and only regular
/// files are copied into `<root>/<id>`; the clone is removed either way. Remote
/// sources must be `https`, because a credential prompt on a process with no
/// terminal would hang and plain http would send it in the clear.
fn import_clone(root: &FsPath, source: &str, git_ref: Option<&str>) -> Result<Imported, String> {
    let temp = stage_clone(root, source, git_ref)?;
    let result = install_clone(root, &temp);
    let _ = fs::remove_dir_all(&temp);
    result
}

/// Validate a source and clone it beside the skills root. The caller owns the
/// temporary folder and removes it.
fn stage_clone(root: &FsPath, source: &str, git_ref: Option<&str>) -> Result<PathBuf, String> {
    let source = source.trim();
    if source.is_empty() {
        return Err("Give a Git URL or a folder holding a clone.".to_string());
    }
    let remote = source.starts_with("https://") || source.starts_with("http://");
    if remote && !source.starts_with("https://") {
        return Err("Use an https:// URL; plain http is refused.".to_string());
    }
    if !remote {
        if source.starts_with("file://") {
            return Err("Give the folder path itself, not a file:// URL.".to_string());
        }
        if !FsPath::new(source).is_dir() {
            return Err(format!("{source} is not a folder on this machine."));
        }
    }
    let branch = git_ref.map(str::trim).filter(|name| !name.is_empty());
    if let Some(name) = branch {
        if name.starts_with('-') || name.contains("..") || name.chars().any(char::is_control) {
            return Err("That branch or tag name is not usable.".to_string());
        }
    }
    fs::create_dir_all(root)
        .map_err(|error| format!("Could not create {}: {error}", root.display()))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let temp = root.join(format!(".import-{}-{stamp}", std::process::id()));
    if let Err(error) = clone_into(source, branch, &temp) {
        let _ = fs::remove_dir_all(&temp);
        return Err(error);
    }
    Ok(temp)
}

/// A local folder the user named that is not a Git clone. It is copied, not
/// cloned; a folder holding `.git` still goes through the clone path so the
/// install keeps a refreshable origin.
fn local_skill_folder(source: &str) -> Option<PathBuf> {
    let path = FsPath::new(source.trim());
    (path.is_dir() && !path.join(".git").exists()).then(|| path.to_path_buf())
}

fn stage_folder(root: &FsPath, source: &FsPath) -> Result<PathBuf, String> {
    fs::create_dir_all(root)
        .map_err(|error| format!("Could not create {}: {error}", root.display()))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let temp = root.join(format!(".import-{}-{stamp}", std::process::id()));
    let mut files = 0usize;
    let mut bytes = 0u64;
    if let Err(error) = copy_tree(source, &temp, &mut files, &mut bytes) {
        let _ = fs::remove_dir_all(&temp);
        return Err(error);
    }
    Ok(temp)
}

fn import_folder(root: &FsPath, source: &FsPath) -> Result<Imported, String> {
    let temp = stage_folder(root, source)?;
    let result = install_clone(root, &temp);
    let _ = fs::remove_dir_all(&temp);
    result
}

fn clone_into(source: &str, branch: Option<&str>, temp: &FsPath) -> Result<(), String> {
    let mut command = std::process::Command::new("git");
    command.arg("clone").arg("--depth").arg("1").arg("--quiet");
    if let Some(name) = branch {
        command.arg("--branch").arg(name);
    }
    command
        .arg("--")
        .arg(source)
        .arg(temp)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "echo")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|_| "Git is not installed, or not on PATH.".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or("Git did not give us its output.")?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.take(IMPORT_MAX_STDERR).read_to_string(&mut text);
        text
    });
    let started = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < IMPORT_TIMEOUT => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err(format!(
                    "The clone did not finish within {} seconds.",
                    IMPORT_TIMEOUT.as_secs()
                ));
            }
            Err(error) => return Err(format!("Could not wait for git: {error}")),
        }
    };
    let text = reader.join().unwrap_or_default();
    if status.success() {
        Ok(())
    } else {
        Err(format!("Could not clone {source}: {}", text.trim()))
    }
}

struct Staged {
    id: String,
    version: String,
    document: String,
}

/// Read and validate a clone's `SKILL.md` without touching the skills root.
fn inspect_clone(temp: &FsPath) -> Result<Staged, String> {
    let manifest = temp.join(MANIFEST);
    let text = fs::read_to_string(&manifest).map_err(|_| {
        format!("That repository has no {MANIFEST} at its root, so it is not a skill.")
    })?;
    if text.len() > IMPORT_MAX_MANIFEST {
        return Err(format!("{MANIFEST} is larger than 256 KiB."));
    }
    let folder = temp
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let parsed = parse_text(&folder, &text, "user");
    if let Some(error) = &parsed.error {
        return Err(error.clone());
    }
    if !parsed.compatible() {
        return Err(format!(
            "This skill needs Saarthi-Studio {} or newer; this build is {}.",
            parsed.requires,
            env!("CARGO_PKG_VERSION")
        ));
    }
    if parsed.body.trim().is_empty() {
        return Err(format!(
            "{MANIFEST} has no instructions below its front matter."
        ));
    }
    let id = slugify(&parsed.name);
    if id.is_empty() {
        return Err("The skill's name has no letter or digit to build a folder from.".to_string());
    }
    let version = if parsed.version.is_empty() {
        DEFAULT_VERSION.to_string()
    } else {
        parsed.version
    };
    // Discovery keys a skill's id on the manifest's `name`, not the folder, so
    // the installed copy must name the folder it now lives in — the same rule
    // Install follows. Extra front-matter keys this app does not read are not
    // carried over; the instructions, description and version are.
    let document = manifest_text(
        &id,
        &parsed.description,
        &version,
        &parsed.requires,
        &parsed.body,
    );
    Ok(Staged {
        id,
        version,
        document,
    })
}

fn install_clone(root: &FsPath, temp: &FsPath) -> Result<Imported, String> {
    let staged = inspect_clone(temp)?;
    let target = root.join(&staged.id);
    if target.exists() {
        return Err(format!(
            "A skill named \"{}\" is already installed; remove it first.",
            staged.id
        ));
    }
    copy_staged(root, temp, &staged)
}

fn copy_staged(root: &FsPath, temp: &FsPath, staged: &Staged) -> Result<Imported, String> {
    let target = root.join(&staged.id);
    let mut files = 0usize;
    let mut bytes = 0u64;
    if let Err(error) = copy_tree(temp, &target, &mut files, &mut bytes) {
        let _ = fs::remove_dir_all(&target);
        return Err(error);
    }
    let manifest = target.join(MANIFEST);
    if let Err(error) = fs::write(&manifest, &staged.document) {
        let _ = fs::remove_dir_all(&target);
        return Err(format!("Could not write {}: {error}", manifest.display()));
    }
    Ok(Imported {
        id: staged.id.clone(),
        version: staged.version.clone(),
        path: target,
        files,
        bytes,
    })
}

/// Replace an installed skill with a fresh clone of its repository. The old
/// copy is moved into `.removed/` first; if the new one cannot be written, it is
/// moved back, so a failed refresh never leaves the skill missing. A repository
/// that now declares another name is refused rather than silently renaming the
/// skill the user has enabled, disabled and used.
fn refresh_clone(
    root: &FsPath,
    expected: &str,
    source: &str,
    git_ref: Option<&str>,
) -> Result<Imported, String> {
    let temp = stage_clone(root, source, git_ref)?;
    let result = (|| {
        let staged = inspect_clone(&temp)?;
        if staged.id != expected {
            return Err(format!(
                "The repository now names this skill \"{}\"; remove \"{expected}\" and import it again.",
                staged.id
            ));
        }
        let target = root.join(expected);
        if !target.is_dir() {
            return Err(format!(
                "\"{expected}\" is not in the skills folder any more."
            ));
        }
        let trash = move_out_of_the_way(root, &target)?;
        match copy_staged(root, &temp, &staged) {
            Ok(imported) => Ok(imported),
            Err(error) => {
                let _ = fs::rename(&trash, &target);
                Err(error)
            }
        }
    })();
    let _ = fs::remove_dir_all(&temp);
    result
}

/// Copy a clone without its `.git`, refusing anything but regular files. A
/// symlink could point anywhere on the machine, so it is an error, not a skip.
fn copy_tree(from: &FsPath, to: &FsPath, files: &mut usize, bytes: &mut u64) -> Result<(), String> {
    fs::create_dir_all(to)
        .map_err(|error| format!("Could not create {}: {error}", to.display()))?;
    let entries = fs::read_dir(from)
        .map_err(|error| format!("Could not read {}: {error}", from.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let source = entry.path();
        let dest = to.join(&name);
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        if kind.is_symlink() {
            return Err(format!(
                "That skill contains a symlink ({}), which is refused.",
                source.display()
            ));
        }
        if kind.is_dir() {
            copy_tree(&source, &dest, files, bytes)?;
            continue;
        }
        if !kind.is_file() {
            continue;
        }
        *files += 1;
        *bytes += entry.metadata().map(|meta| meta.len()).unwrap_or(0);
        if *files > IMPORT_MAX_FILES || *bytes > IMPORT_MAX_BYTES {
            return Err(format!(
                "That skill is larger than {IMPORT_MAX_FILES} files or {} MiB.",
                IMPORT_MAX_BYTES / (1024 * 1024)
            ));
        }
        fs::copy(&source, &dest)
            .map_err(|error| format!("Could not copy {}: {error}", source.display()))?;
    }
    Ok(())
}

/// The one root this app may write to: the user's own skills folder.
fn writable_root(state: &AppState) -> Option<PathBuf> {
    let workspace_root = state.workspace.current_root();
    roots(&state.static_dir, workspace_root.as_deref())
        .into_iter()
        .find(|(source, _)| source == "user")
        .map(|(_, path)| path)
}

/// Marketplace bridge: validate a skill folder before copying it. The same
/// parser that discovers installed skills is used, so a marketplace listing
/// cannot describe a malformed `SKILL.md` as installable.
pub(crate) fn marketplace_validate(source: &FsPath) -> Result<Value, String> {
    let folder = source
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    if folder.trim().is_empty() {
        return Err("The skill folder has no name.".to_string());
    }
    let text = fs::read_to_string(source.join(MANIFEST))
        .map_err(|_| "The folder has no readable SKILL.md.".to_string())?;
    let skill = parse_text(&folder, &text, "user");
    if let Some(error) = skill.error {
        return Err(error);
    }
    Ok(json!({
        "id": skill.id,
        "name": skill.name,
        "version": skill.version,
        "description": skill.description,
        "permissions": skill.permissions,
        "requiresStudio": skill.requires,
    }))
}

/// The only skill root Studio may write to.
pub(crate) fn marketplace_user_root(state: &AppState) -> Option<PathBuf> {
    writable_root(state)
}

fn folder_of(skill: &Skill) -> Option<PathBuf> {
    PathBuf::from(&skill.path).parent().map(FsPath::to_path_buf)
}

/// Is `dir` strictly inside `root`? Canonical paths, so `..` or a symlink cannot
/// talk the app into rewriting a skill that is not in the writable root.
fn inside(root: &FsPath, dir: &FsPath) -> bool {
    match (root.canonicalize(), dir.canonicalize()) {
        (Ok(root), Ok(dir)) => dir != root && dir.starts_with(&root),
        _ => false,
    }
}

/// Remove a skill by moving its folder into `<root>/.removed/`, which is
/// reversible; deleting a user's own files is not something a Remove button
/// should do.
fn move_out_of_the_way(root: &FsPath, dir: &FsPath) -> Result<PathBuf, String> {
    let trash = root.join(".removed");
    fs::create_dir_all(&trash).map_err(|e| format!("Could not create {}: {e}", trash.display()))?;
    let folder = dir
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "skill".to_string());
    let stamp = crate::now_seconds() as i64;
    let target = trash.join(format!("{folder}-{stamp}"));
    fs::rename(dir, &target).map_err(|e| format!("Could not move {} aside: {e}", dir.display()))?;
    Ok(target)
}

fn disabled_list(state: &AppState) -> Vec<String> {
    load_config(state).disabled_skills
}

fn set_enabled(state: &AppState, id: &str, enabled: bool) -> Result<(), String> {
    let mut cfg = load_config(state);
    let before = cfg.disabled_skills.len();
    cfg.disabled_skills.retain(|entry| entry != id);
    if !enabled && cfg.disabled_skills.len() == before {
        cfg.disabled_skills.push(id.to_string());
    }
    crate::save_config_file(&state.config_path, &cfg).map_err(|e| e.to_string())
}

fn all_skills(state: &AppState) -> Vec<Skill> {
    let workspace_root = state.workspace.current_root();
    discover(&roots(&state.static_dir, workspace_root.as_deref()))
}

/* ---------------------------------------------------------------- */
/* usage history                                                     */
/* ---------------------------------------------------------------- */

/// `skill_usage` is created here as well as at boot so a database made by an
/// older build grows the table on first use instead of failing the insert.
pub(crate) fn initialize(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS skill_usage (
            id INTEGER PRIMARY KEY AUTOINCREMENT, skill_id TEXT NOT NULL,
            used_at REAL NOT NULL, conversation_id TEXT NOT NULL DEFAULT '',
            tokens INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS skill_usage_skill ON skill_usage(skill_id, used_at DESC);",
    )
}

/// Record that a skill rode along with a message. Fire-and-forget: a lost usage
/// row must never fail the turn it describes.
pub(crate) fn record_use(db: &FsPath, id: &str, conversation: &str, tokens: usize) {
    let _ = open_db(db).and_then(|conn| {
        initialize(&conn)?;
        conn.execute(
            "INSERT INTO skill_usage(skill_id, used_at, conversation_id, tokens) VALUES(?1,?2,?3,?4)",
            rusqlite::params![id, crate::now_seconds(), conversation, tokens as i64],
        )?;
        Ok(())
    });
}

/// Record a pick from a chat request, sizing the instruction text the same way
/// the request itself does.
pub(crate) fn record_pick(state: &AppState, id: &str, conversation: &str) {
    let tokens = instructions_for(id, &all_skills(state))
        .map(|skill| crate::context::estimate_tokens(&skill.body))
        .unwrap_or(0);
    record_use(&state.database_path, id, conversation, tokens);
}

/// Uses, last use and instruction tokens per skill, for the list route.
fn usage_summary(db: &FsPath) -> HashMap<String, (i64, f64, i64)> {
    let mut summary = HashMap::new();
    let Ok(conn) = open_db(db) else {
        return summary;
    };
    let _ = initialize(&conn);
    let Ok(mut stmt) = conn.prepare(
        "SELECT skill_id, COUNT(*), MAX(used_at), COALESCE(SUM(tokens),0) FROM skill_usage GROUP BY skill_id",
    ) else {
        return summary;
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            (
                row.get::<_, i64>(1)?,
                row.get::<_, Option<f64>>(2)?.unwrap_or(0.0),
                row.get::<_, i64>(3)?,
            ),
        ))
    }) else {
        return summary;
    };
    for row in rows.flatten() {
        summary.insert(row.0, row.1);
    }
    summary
}

fn usage_detail(db: &FsPath, id: &str, limit: usize) -> Value {
    let mut recent = Vec::new();
    let mut uses = 0i64;
    let mut last_used_at = 0.0f64;
    let mut tokens = 0i64;
    if let Ok(conn) = open_db(db) {
        let _ = initialize(&conn);
        if let Ok((count, last, total)) = conn.query_row(
            "SELECT COUNT(*), COALESCE(MAX(used_at),0), COALESCE(SUM(tokens),0) FROM skill_usage WHERE skill_id=?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, f64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            },
        ) {
            uses = count;
            last_used_at = last;
            tokens = total;
        }
        if let Ok(mut stmt) = conn.prepare(
            "SELECT used_at, conversation_id, tokens FROM skill_usage WHERE skill_id=?1 ORDER BY used_at DESC LIMIT ?2",
        ) {
            if let Ok(rows) = stmt.query_map(rusqlite::params![id, limit as i64], |row| {
                Ok(json!({
                    "used_at": row.get::<_, f64>(0)?,
                    "conversation_id": row.get::<_, String>(1)?,
                    "tokens": row.get::<_, i64>(2)?,
                }))
            }) {
                recent = rows.flatten().collect();
            }
        }
    }
    json!({
        "ok": true, "id": id, "uses": uses, "last_used_at": last_used_at,
        "tokens": tokens, "recent": recent,
    })
}

/* ---------------------------------------------------------------- */
/* routes                                                            */
/* ---------------------------------------------------------------- */

/// The list entry: discovery plus what this app knows about installing it.
fn skill_json(state: &AppState, skill: &Skill, usage: &HashMap<String, (i64, f64, i64)>) -> Value {
    let record = installed_record(&registry_path(state), &skill.id);
    let usage = usage.get(&skill.id).copied().unwrap_or((0, 0.0, 0));
    json!({
        "id": skill.id,
        "name": skill.name,
        "description": skill.description,
        "path": skill.path,
        "source": skill.source,
        "error": skill.error,
        "enabled": !disabled_list(state).contains(&skill.id),
        "version": if skill.version.is_empty() {
            record.as_ref().map(|entry| entry.version.clone()).unwrap_or_default()
        } else {
            skill.version.clone()
        },
        // A compatibility fact, not an error: the manifest is valid, it just
        // names a newer Studio than this build.
        "requires": skill.requires,
        "permissions": skill.permissions,
        "compatible": skill.compatible(),
        "installed_at": record.as_ref().map(|entry| entry.installed_at),
        "updated_at": record.as_ref().map(|entry| entry.updated_at),
        "writable": skill.source == "user",
        // A recorded Git origin is what the refresh action needs.
        "origin": record.as_ref().map(|entry| entry.origin.clone()).unwrap_or_default(),
        "git_ref": record.as_ref().map(|entry| entry.git_ref.clone()).unwrap_or_default(),
        // A fingerprint mismatch means the file was edited after installation;
        // the UI says so instead of implying the installed version is current.
        "modified": record
            .as_ref()
            .map(|entry| !entry.fingerprint.is_empty() && entry.fingerprint != skill.fingerprint)
            .unwrap_or(false),
        "uses": usage.0,
        "last_used_at": if usage.0 > 0 { Some(usage.1) } else { None },
        "tokens": usage.2,
    })
}

/// One row per skill for the unified plugin catalog ([`crate::plugins`]). Uses
/// the same discovery and the same disabled list as the Skills page, so the two
/// views can never disagree about whether a skill is active.
pub(crate) fn plugin_catalog(state: &AppState) -> Vec<Value> {
    let disabled = disabled_list(state);
    all_skills(state)
        .iter()
        .map(|skill| {
            let disabled = disabled.contains(&skill.id);
            json!({
                "kind": "skill",
                "id": skill.id,
                "name": skill.name,
                "version": skill.version,
                "description": skill.description,
                "author": "",
                "path": skill.path,
                "source": skill.source,
                "permissions": skill.permissions,
                "requires": skill.requires,
                "tools": [],
                "panels": [],
                "providers": [],
                "valid": skill.error.is_none(),
                "compatible": skill.compatible(),
                "runnable": skill.error.is_none() && skill.compatible() && !disabled,
                "enabled": !disabled,
                "blockedReason": if skill.compatible() {
                    String::new()
                } else {
                    format!("Requires Sarthi Studio {} or newer.", skill.requires)
                },
                "error": skill.error.clone().unwrap_or_default(),
                "settings": {},
            })
        })
        .collect()
}

/// Toggle a skill from the plugin manager. Writes the same list the Skills page
/// writes, so one switch works for both views.
pub(crate) fn set_plugin_enabled(state: &AppState, id: &str, enabled: bool) -> Result<(), String> {
    if id.is_empty() || slugify(id) != id {
        return Err("Invalid skill id.".to_string());
    }
    set_enabled(state, id, enabled)
}

/// The exact `SKILL.md` text, so a skill can be copied to another machine or
/// committed to a repository. Read-only: exporting never changes the file.
async fn export_skill(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response<Body> {
    let Some(skill) = all_skills(&state).into_iter().find(|skill| skill.id == id) else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such skill.");
    };
    match fs::read_to_string(&skill.path) {
        Ok(document) => Json(json!({
            "ok": true,
            "id": skill.id,
            "name": skill.name,
            "version": skill.version,
            "source": skill.source,
            "document": document,
            "file": MANIFEST,
        }))
        .into_response(),
        Err(error) => crate::json_error(
            StatusCode::CONFLICT,
            format!("Could not read {}: {error}", skill.path),
        ),
    }
}

pub(crate) async fn get_skills(State(state): State<AppState>) -> Json<Value> {
    let usage = usage_summary(&state.database_path);
    let skills: Vec<Value> = all_skills(&state)
        .iter()
        .map(|skill| skill_json(&state, skill, &usage))
        .collect();
    Json(json!({ "ok": true, "skills": skills }))
}

async fn get_skill(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response<Body> {
    match instructions_for(&id, &all_skills(&state)) {
        Some(skill) if skill.error.is_none() => {
            let usage = usage_summary(&state.database_path);
            let mut entry = skill_json(&state, &skill, &usage);
            entry["body"] = json!(skill.body);
            Json(json!({ "ok": true, "skill": entry })).into_response()
        }
        Some(skill) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "ok": false, "error": skill.error.unwrap_or_default() })),
        )
            .into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": "No such skill." })),
        )
            .into_response(),
    }
}

pub(crate) async fn set_skill_enabled(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(input): Json<Value>,
) -> Response<Body> {
    let enabled = input
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if let Err(error) = set_enabled(&state, &id, enabled) {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error);
    }
    Json(json!({ "ok": true, "id": id, "enabled": enabled })).into_response()
}

async fn install_skill(State(state): State<AppState>, Json(input): Json<Value>) -> Response<Body> {
    let approve = input
        .get("approve")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let name = input
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let instructions = input
        .get("instructions")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if name.is_empty() || instructions.trim().is_empty() {
        return crate::json_error(
            StatusCode::BAD_REQUEST,
            "A skill needs a name and instructions.",
        );
    }
    let slug = slugify(&name);
    if slug.is_empty() {
        return crate::json_error(
            StatusCode::BAD_REQUEST,
            "Use a name with at least one letter or digit.",
        );
    }
    let Some(root) = writable_root(&state) else {
        return crate::json_error(
            StatusCode::CONFLICT,
            "There is no writable skills folder: FREE_AI_STUDIO_SKILLS_DIR replaces the roots while it is set.",
        );
    };
    let target = root.join(&slug).join(MANIFEST).display().to_string();
    // Installing writes a file, so it is gated on the same `fs_write` rule as
    // every other write in the app.
    if let Some(response) = crate::permissions::guard_user(
        &state,
        crate::permissions::Action::FsWrite,
        &target,
        "",
        approve,
        "install a skill",
    ) {
        return response;
    }
    let version = input
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let version = if version.is_empty() {
        DEFAULT_VERSION.to_string()
    } else {
        version
    };
    let description = input
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("");
    // The manifest names the slug, not the typed title: the id is what every
    // route, the config's disabled list and the usage history key on.
    let document = manifest_text(&slug, description, &version, "", &instructions);
    let replace = input
        .get("replace")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    match write_manifest(&root.join(&slug), &document, replace) {
        Ok(manifest) => {
            if let Err(error) = remember_at(
                &registry_path(&state),
                &slug,
                &version,
                &fingerprint(&document),
                None,
                None,
            ) {
                return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error);
            }
            Json(json!({
                "ok": true, "id": slug, "version": version,
                "path": manifest.display().to_string(), "replaced": replace,
            }))
            .into_response()
        }
        Err(error) => crate::json_error(StatusCode::CONFLICT, error),
    }
}

/// Import a skill from a Git repository. Gated on `git`, because cloning runs
/// git; the operation text names the skills-folder write so one approval covers
/// both halves.
async fn import_skill(State(state): State<AppState>, Json(input): Json<Value>) -> Response<Body> {
    let approve = input
        .get("approve")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let source = input
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let git_ref = input
        .get("git_ref")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if source.is_empty() {
        return crate::json_error(
            StatusCode::BAD_REQUEST,
            "Give a Git URL, a folder holding a clone, or a skill folder to copy.",
        );
    }
    let Some(root) = writable_root(&state) else {
        return crate::json_error(
            StatusCode::CONFLICT,
            "There is no writable skills folder: FREE_AI_STUDIO_SKILLS_DIR replaces the roots while it is set.",
        );
    };
    // A folder without `.git` is a plain skill directory: copy it, so installing
    // from a local directory does not require the person to initialise a repo.
    if let Some(folder) = local_skill_folder(&source) {
        if !git_ref.is_empty() {
            return crate::json_error(
                StatusCode::BAD_REQUEST,
                "A branch or tag only applies to a Git repository; this folder has none.",
            );
        }
        if let Some(response) = crate::permissions::guard_user(
            &state,
            crate::permissions::Action::FsWrite,
            &root.display().to_string(),
            "",
            approve,
            "copy a skill folder into the skills folder",
        ) {
            return response;
        }
        let outcome = tokio::task::spawn_blocking(move || import_folder(&root, &folder)).await;
        // A copied folder has no repository, so it cannot be refreshed from Git.
        return finish_import(&state, outcome, None, None);
    }
    if let Some(response) = crate::permissions::guard_user(
        &state,
        crate::permissions::Action::Git,
        &source,
        "",
        approve,
        "clone a skill from a git repository into the skills folder",
    ) {
        return response;
    }
    // The registry keeps where this came from, so a later Refresh can find it
    // again without asking the user to retype the URL.
    let recorded_origin = source.clone();
    let recorded_ref = git_ref.clone();
    let reference = if git_ref.is_empty() {
        None
    } else {
        Some(git_ref)
    };
    // A clone is a blocking child process with a deadline of its own; it must
    // not sit on an async worker thread.
    let outcome =
        tokio::task::spawn_blocking(move || import_clone(&root, &source, reference.as_deref()))
            .await;
    finish_import(&state, outcome, Some(&recorded_origin), Some(&recorded_ref))
}

/// The shared tail of both import paths: record what was installed and answer.
fn finish_import(
    state: &AppState,
    outcome: Result<Result<Imported, String>, tokio::task::JoinError>,
    origin: Option<&str>,
    git_ref: Option<&str>,
) -> Response<Body> {
    match outcome {
        Ok(Ok(imported)) => {
            if let Ok(text) = fs::read_to_string(imported.path.join(MANIFEST)) {
                if let Err(error) = remember_at(
                    &registry_path(state),
                    &imported.id,
                    &imported.version,
                    &fingerprint(&text),
                    origin,
                    git_ref,
                ) {
                    return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error);
                }
            }
            Json(json!({
                "ok": true,
                "id": imported.id,
                "version": imported.version,
                "path": imported.path.display().to_string(),
                "files": imported.files,
                "bytes": imported.bytes,
            }))
            .into_response()
        }
        Ok(Err(error)) => crate::json_error(StatusCode::BAD_REQUEST, error),
        Err(error) => crate::json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("The import task failed: {error}"),
        ),
    }
}

/// Refresh a Git-imported skill from the repository it came from. The origin
/// and ref are read from `skills.json`, never from the request, and
/// `refresh_clone` keeps the replaced copy under `.removed/`.
async fn refresh_skill(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(input): Json<Value>,
) -> Response<Body> {
    let approve = input
        .get("approve")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let Some(skill) = all_skills(&state).into_iter().find(|skill| skill.id == id) else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such skill.");
    };
    if skill.source != "user" {
        return crate::json_error(
            StatusCode::CONFLICT,
            "Only a skill in your user skills folder can be refreshed from Git.",
        );
    }
    let Some(record) = installed_record(&registry_path(&state), &id) else {
        return crate::json_error(
            StatusCode::CONFLICT,
            "This skill was not installed here, so it has no recorded repository.",
        );
    };
    if record.origin.is_empty() {
        return crate::json_error(
            StatusCode::CONFLICT,
            "This skill has no recorded Git origin; import it from its repository first.",
        );
    }
    let Some(root) = writable_root(&state) else {
        return crate::json_error(
            StatusCode::CONFLICT,
            "There is no writable skills folder: FREE_AI_STUDIO_SKILLS_DIR replaces the roots while it is set.",
        );
    };
    let Some(dir) = folder_of(&skill) else {
        return crate::json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not find the skill's folder.",
        );
    };
    if !inside(&root, &dir) {
        return crate::json_error(
            StatusCode::CONFLICT,
            "That skill is not in the writable skills folder.",
        );
    }
    if let Some(response) = crate::permissions::guard_user(
        &state,
        crate::permissions::Action::Git,
        &record.origin,
        "",
        approve,
        "clone a skill's repository again and replace the installed copy",
    ) {
        return response;
    }
    let origin = record.origin.clone();
    let recorded_origin = origin.clone();
    let reference = record.git_ref.clone();
    let recorded_ref = reference.clone();
    let target = id.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let branch = if reference.is_empty() {
            None
        } else {
            Some(reference.as_str())
        };
        refresh_clone(&root, &target, &origin, branch)
    })
    .await;
    match outcome {
        Ok(Ok(imported)) => {
            if let Ok(text) = fs::read_to_string(imported.path.join(MANIFEST)) {
                if let Err(error) = remember_at(
                    &registry_path(&state),
                    &imported.id,
                    &imported.version,
                    &fingerprint(&text),
                    Some(&recorded_origin),
                    Some(&recorded_ref),
                ) {
                    return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error);
                }
            }
            Json(json!({
                "ok": true,
                "id": imported.id,
                "version": imported.version,
                "path": imported.path.display().to_string(),
                "files": imported.files,
                "bytes": imported.bytes,
                "replaced": true,
            }))
            .into_response()
        }
        Ok(Err(error)) => crate::json_error(StatusCode::BAD_REQUEST, error),
        Err(error) => crate::json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("The refresh task failed: {error}"),
        ),
    }
}

async fn update_skill(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(input): Json<Value>,
) -> Response<Body> {
    let approve = input
        .get("approve")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let Some(skill) = all_skills(&state).into_iter().find(|entry| entry.id == id) else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such skill.");
    };
    if skill.source != "user" {
        return crate::json_error(
            StatusCode::CONFLICT,
            format!(
                "\"{id}\" is a {} skill; edit its SKILL.md where it lives instead of from here.",
                skill.source
            ),
        );
    }
    let Some(root) = writable_root(&state) else {
        return crate::json_error(StatusCode::CONFLICT, "There is no writable skills folder.");
    };
    let Some(dir) = folder_of(&skill) else {
        return crate::json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "That skill has no containing folder.",
        );
    };
    if !inside(&root, &dir) {
        return crate::json_error(
            StatusCode::CONFLICT,
            "That skill is outside the user skills folder and is not editable from here.",
        );
    }
    let instructions = match input.get("instructions").and_then(Value::as_str) {
        Some(text) if !text.trim().is_empty() => text.to_string(),
        _ => {
            return crate::json_error(StatusCode::BAD_REQUEST, "Provide the instructions to save.")
        }
    };
    if let Some(response) = crate::permissions::guard_user(
        &state,
        crate::permissions::Action::FsWrite,
        &dir.join(MANIFEST).display().to_string(),
        "",
        approve,
        "update a skill",
    ) {
        return response;
    }
    // No version given means no version claim: keep the recorded one rather than
    // inventing a bump the user did not make.
    let recorded = installed_record(&registry_path(&state), &id)
        .map(|entry| entry.version)
        .filter(|version| !version.is_empty());
    let version = input
        .get("version")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|version| !version.is_empty())
        .map(str::to_string)
        .or_else(|| Some(skill.version.clone()).filter(|version| !version.is_empty()))
        .or(recorded)
        .unwrap_or_else(|| DEFAULT_VERSION.to_string());
    let description = input
        .get("description")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| skill.description.clone());
    let document = manifest_text(&id, &description, &version, &skill.requires, &instructions);
    match write_manifest(&dir, &document, true) {
        Ok(manifest) => {
            let target_id = parse_text(&id, &document, "user").id;
            if let Err(error) = remember_at(
                &registry_path(&state),
                &target_id,
                &version,
                &fingerprint(&document),
                None,
                None,
            ) {
                return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error);
            }
            Json(json!({
                "ok": true, "id": target_id, "version": version,
                "path": manifest.display().to_string(),
            }))
            .into_response()
        }
        Err(error) => crate::json_error(StatusCode::CONFLICT, error),
    }
}

async fn remove_skill(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    input: Option<Json<Value>>,
) -> Response<Body> {
    let approve = input
        .as_ref()
        .and_then(|Json(body)| body.get("approve"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let Some(skill) = all_skills(&state).into_iter().find(|entry| entry.id == id) else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such skill.");
    };
    if skill.source != "user" {
        return crate::json_error(
            StatusCode::CONFLICT,
            format!(
                "\"{id}\" is a {} skill; this app does not delete files it did not install.",
                skill.source
            ),
        );
    }
    let Some(root) = writable_root(&state) else {
        return crate::json_error(StatusCode::CONFLICT, "There is no writable skills folder.");
    };
    let Some(dir) = folder_of(&skill) else {
        return crate::json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "That skill has no containing folder.",
        );
    };
    if !inside(&root, &dir) {
        return crate::json_error(
            StatusCode::CONFLICT,
            "That skill is outside the user skills folder and is not removable from here.",
        );
    }
    if let Some(response) = crate::permissions::guard_user(
        &state,
        crate::permissions::Action::FsWrite,
        &dir.display().to_string(),
        "",
        approve,
        "remove a skill",
    ) {
        return response;
    }
    match move_out_of_the_way(&root, &dir) {
        Ok(target) => {
            if let Err(error) = forget_at(&registry_path(&state), &id) {
                return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error);
            }
            Json(json!({
                "ok": true, "id": id, "moved_to": target.display().to_string(),
            }))
            .into_response()
        }
        Err(error) => crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error),
    }
}

async fn get_usage(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response<Body> {
    let limit = 20usize;
    Json(usage_detail(&state.database_path, &id, limit)).into_response()
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/skills", get(get_skills))
        .route("/api/skills/install", post(install_skill))
        .route("/api/skills/import", post(import_skill))
        .route("/api/skills/:id/refresh", post(refresh_skill))
        .route("/api/skills/:id", get(get_skill))
        .route("/api/skills/:id/state", post(set_skill_enabled))
        .route("/api/skills/:id/update", post(update_skill))
        .route("/api/skills/:id/remove", post(remove_skill))
        .route("/api/skills/:id/usage", get(get_usage))
        .route("/api/skills/:id/export", get(export_skill))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "free-ai-studio-skills-test-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_skill(root: &FsPath, folder: &str, content: &str) {
        let dir = root.join(folder);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(MANIFEST), content).unwrap();
    }

    #[test]
    fn a_skill_declares_the_capabilities_its_instructions_expect() {
        let root = scratch("permissions");
        write_skill(
            &root,
            "deploy",
            "---\nname: deploy\npermissions:\n  - terminal.run\n  - network\n---\nRun the deploy.\n",
        );
        write_skill(
            &root,
            "review",
            "---\nname: review\npermissions: [workspace.read, workspace.write]\n---\nRead it.\n",
        );
        let skills = discover(&[("built-in".into(), root)]);
        let deploy = skills.iter().find(|skill| skill.id == "deploy").unwrap();
        assert_eq!(deploy.permissions, ["terminal.run", "network"]);
        let review = skills.iter().find(|skill| skill.id == "review").unwrap();
        assert_eq!(review.permissions, ["workspace.read", "workspace.write"]);
    }

    #[test]
    fn an_unknown_skill_permission_is_a_load_error_not_a_silent_drop() {
        let root = scratch("bad-permission");
        write_skill(
            &root,
            "danger",
            "---\nname: danger\npermissions: [root.everything]\n---\nDo it.\n",
        );
        let skills = discover(&[("built-in".into(), root)]);
        assert!(skills[0]
            .error
            .as_deref()
            .is_some_and(|error| error.contains("root.everything")));
    }

    #[test]
    fn parses_front_matter_and_body() {
        let root = scratch("parse");
        write_skill(
            &root,
            "review",
            "---\nname: code-review\ndescription: Review code for bugs.\n---\nFind the bug.\n",
        );
        let skills = discover(&[("built-in".into(), root)]);
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].id, "code-review");
        assert_eq!(skills[0].description, "Review code for bugs.");
        assert_eq!(skills[0].body, "Find the bug.");
        assert!(skills[0].error.is_none());
    }

    #[test]
    fn flags_a_manifest_without_instructions() {
        let root = scratch("broken");
        write_skill(
            &root,
            "empty",
            "---\nname: empty\ndescription: Nothing here.\n---\n",
        );
        let skills = discover(&[("built-in".into(), root)]);
        assert_eq!(skills.len(), 1);
        assert!(skills[0]
            .error
            .as_deref()
            .unwrap_or("")
            .contains("no instructions"));
    }

    #[test]
    fn agents_root_is_labelled_agents() {
        let root = scratch("agents-source");
        write_skill(
            &root,
            "ponytail",
            "---\nname: ponytail\ndescription: Lazy senior dev mode.\n---\nBe lazy.\n",
        );
        let skills = discover(&[("agents".into(), root)]);
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].source, "agents");
        assert_eq!(skills[0].id, "ponytail");
    }

    #[test]
    fn folds_a_block_scalar_description() {
        let root = scratch("block-description");
        write_skill(
            &root,
            "folded",
            "---\nname: folded\ndescription: >\n  Lazy senior dev mode: the smallest change\n  that fully solves the task.\n---\nDo the small thing.\n",
        );
        let skills = discover(&[("agents".into(), root)]);
        assert_eq!(skills.len(), 1);
        assert_eq!(
            skills[0].description,
            "Lazy senior dev mode: the smallest change that fully solves the task."
        );
        assert_eq!(skills[0].body, "Do the small thing.");
    }

    #[test]
    fn earlier_roots_shadow_later_ones() {
        let builtin = scratch("shadow-a");
        let project = scratch("shadow-b");
        write_skill(
            &builtin,
            "dup",
            "---\nname: dup\ndescription: Built-in copy.\n---\nA.\n",
        );
        write_skill(
            &project,
            "dup",
            "---\nname: dup\ndescription: Project copy.\n---\nB.\n",
        );
        let skills = discover(&[("built-in".into(), builtin), ("project".into(), project)]);
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].source, "built-in");
    }

    #[test]
    fn index_lists_enabled_skills_only() {
        let root = scratch("index");
        write_skill(
            &root,
            "a",
            "---\nname: a\ndescription: First skill.\n---\nGo.\n",
        );
        write_skill(
            &root,
            "b",
            "---\nname: b\ndescription: Second skill.\n---\nStop.\n",
        );
        let all = discover(&[("built-in".into(), root)]);
        let index = index_text(&["b".into()], &all).expect("index");
        assert!(index.contains("- a: First skill."));
        assert!(!index.contains("Second skill"));
    }

    #[test]
    fn a_requires_line_is_kept_and_compared_with_this_build() {
        let text = "---
name: compat
description: Needs a newer build.
requires: 99.0.0
---
Go.
";
        let skill = parse_text("compat", text, "user");
        assert!(skill.error.is_none(), "{:?}", skill.error);
        assert_eq!(skill.requires, "99.0.0");
        assert!(!skill.compatible(), "a 99.0.0 requirement cannot be met");
        let older = parse_text("compat", &text.replace("99.0.0", "0.0.1"), "user");
        assert!(older.compatible(), "an older requirement is met");
        // A rewritten manifest carries the claim forward instead of quietly
        // making the skill compatible at the next update.
        let document = manifest_text("compat", "Needs a newer build.", "1.0.0", "99.0.0", "Go.");
        let rewritten = parse_text("compat", &document, "user");
        assert_eq!(rewritten.requires, "99.0.0");
        assert!(!rewritten.compatible());
    }

    #[test]
    fn a_requires_value_that_is_not_a_version_fails_to_load() {
        for value in ["next", "3", "3.40", "3.40.0-beta"] {
            let text = format!(
                "---
name: bad
description: Bad.
requires: {value}
---
Go.
"
            );
            let skill = parse_text("bad", &text, "user");
            assert!(
                skill.error.unwrap_or_default().contains("not a version"),
                "{value} was accepted"
            );
        }
    }

    #[test]
    fn automatic_selection_skips_a_skill_that_needs_a_newer_studio() {
        let root = scratch("auto-compat");
        write_skill(
            &root,
            "review-skill",
            "---
name: Review Skill
description: Review code.
requires: 99.0.0
---
Go.
",
        );
        let all = discover(&[("user".into(), root)]);
        assert_eq!(all.len(), 1);
        assert!(!all[0].compatible());
        assert!(select_for("review my code", &[], &all).is_empty());
    }

    #[test]
    fn an_import_of_a_skill_for_a_newer_studio_is_refused() {
        let temp = scratch("import-compat");
        fs::write(
            temp.join(MANIFEST),
            "---\nname: Future\ndescription: Future.\nrequires: 99.0.0\n---\nGo.\n",
        )
        .unwrap();
        let error = match inspect_clone(&temp) {
            Ok(_) => panic!("a skill for 99.0.0 must not be staged"),
            Err(error) => error,
        };
        assert!(error.contains("needs Saarthi-Studio 99.0.0"), "{error}");
    }

    #[test]
    fn install_writes_a_manifest_and_keeps_the_version() {
        let root = scratch("install");
        let document = manifest_text(
            "code-review",
            "Review a file for bugs.",
            "1.2.0",
            "",
            "Read the file, then list the bugs you can prove.",
        );
        let manifest =
            write_manifest(&root.join("code-review"), &document, false).expect("install");
        assert!(manifest.is_file());
        let skills = discover(&[("user".into(), root.clone())]);
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].id, "code-review");
        assert_eq!(skills[0].version, "1.2.0");
        assert_eq!(skills[0].description, "Review a file for bugs.");
        assert!(skills[0].body.starts_with("Read the file"));
        assert!(skills[0].error.is_none());
    }

    #[test]
    fn install_refuses_to_overwrite_unless_asked() {
        let root = scratch("overwrite");
        let first = manifest_text("Review", "First copy.", "1.0.0", "", "First instructions.");
        let second = manifest_text(
            "Review",
            "Second copy.",
            "2.0.0",
            "",
            "Second instructions.",
        );
        write_manifest(&root.join("review"), &first, false).expect("first install");
        let error = write_manifest(&root.join("review"), &second, false)
            .expect_err("a second install without replace must not clobber");
        assert!(error.contains("already exists"), "{error}");
        // The refused write left the original untouched.
        let skills = discover(&[("user".into(), root.clone())]);
        assert_eq!(skills[0].body, "First instructions.");

        write_manifest(&root.join("review"), &second, true).expect("explicit replace");
        let skills = discover(&[("user".into(), root)]);
        assert_eq!(skills[0].version, "2.0.0");
        assert_eq!(skills[0].body, "Second instructions.");
    }

    #[test]
    fn an_install_with_no_instructions_creates_nothing() {
        let root = scratch("empty-install");
        let document = manifest_text("Empty", "Nothing to say.", "1.0.0", "", "   ");
        let error = write_manifest(&root.join("empty"), &document, false)
            .expect_err("an empty skill is refused");
        assert!(error.contains("no instructions"), "{error}");
        assert!(!root.join("empty").exists(), "nothing was written");
    }

    #[test]
    fn a_hand_edit_changes_the_fingerprint() {
        let installed = manifest_text("Edit", "Before.", "1.0.0", "", "Original instructions.");
        let edited = manifest_text("Edit", "Before.", "1.0.0", "", "Someone changed this.");
        assert_ne!(fingerprint(&installed), fingerprint(&edited));
        // Same text, same fingerprint: the comparison is about content only.
        assert_eq!(fingerprint(&edited), fingerprint(&edited.clone()));
    }

    #[test]
    fn the_registry_remembers_the_version_without_losing_the_install_time() {
        let dir = scratch("registry");
        let path = dir.join("skills.json");
        remember_at(
            &path,
            "review",
            "1.0.0",
            "aaaa",
            Some("https://example.com/skill"),
            Some("main"),
        )
        .expect("first install");
        let first = installed_record(&path, "review").expect("record");
        assert_eq!(first.version, "1.0.0");
        assert_eq!(first.installed_at, first.updated_at);

        // A later manual update passes no origin; the recorded one survives so
        // Refresh still knows where the skill came from.
        remember_at(&path, "review", "1.1.0", "bbbb", None, None).expect("update");
        let second = installed_record(&path, "review").expect("record");
        assert_eq!(second.version, "1.1.0");
        assert_eq!(second.fingerprint, "bbbb");
        assert_eq!(second.origin, "https://example.com/skill");
        assert_eq!(second.git_ref, "main");
        assert_eq!(
            second.installed_at, first.installed_at,
            "an update does not reset the install time"
        );

        forget_at(&path, "review").expect("forget");
        assert!(installed_record(&path, "review").is_none());
    }

    fn git_in(dir: &FsPath, args: &[&str]) {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git {:?}: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn git_commit(dir: &FsPath, message: &str) {
        git_in(dir, &["add", "."]);
        git_in(
            dir,
            &[
                "-c",
                "user.email=test@example.com",
                "-c",
                "user.name=Test",
                "commit",
                "--quiet",
                "-m",
                message,
            ],
        );
    }

    #[test]
    fn a_plain_folder_is_copied_into_the_skills_root() {
        let base = scratch("folder-import");
        let source = base.join("my-skill");
        fs::create_dir_all(source.join("assets")).unwrap();
        fs::write(
            source.join(MANIFEST),
            "---\nname: Folder Skill\nversion: 1.2.3\n---\nCopied instructions.\n",
        )
        .unwrap();
        fs::write(source.join("assets/notes.txt"), "notes").unwrap();
        let root = base.join("skills");
        let imported = import_folder(&root, &source).expect("folder import");
        assert_eq!(imported.id, "folder-skill");
        assert_eq!(imported.version, "1.2.3");
        assert_eq!(imported.files, 2);
        let installed = root.join("folder-skill");
        assert!(installed.join("assets/notes.txt").is_file());
        assert!(!installed.join(".git").exists());
        let text = fs::read_to_string(installed.join(MANIFEST)).unwrap();
        assert!(text.contains("name: folder-skill"), "{text}");
        assert!(text.contains("Copied instructions."), "{text}");
        // The staging folder is removed either way.
        let leftovers = fs::read_dir(&root)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(".import-"))
            .count();
        assert_eq!(leftovers, 0, "no staging folder should be left behind");
    }

    #[test]
    fn only_a_folder_without_git_is_treated_as_plain() {
        let base = scratch("folder-detect");
        let clone = base.join("clone");
        fs::create_dir_all(clone.join(".git")).unwrap();
        assert!(
            local_skill_folder(clone.to_str().unwrap()).is_none(),
            "a folder holding .git must take the clone path"
        );
        let plain = base.join("plain");
        fs::create_dir_all(&plain).unwrap();
        assert_eq!(
            local_skill_folder(plain.to_str().unwrap()),
            Some(plain.clone())
        );
        assert!(local_skill_folder(base.join("missing").to_str().unwrap()).is_none());
    }

    #[test]
    fn a_plain_folder_import_refuses_a_missing_manifest() {
        let base = scratch("folder-import-empty");
        let source = base.join("no-manifest");
        fs::create_dir_all(&source).unwrap();
        let error = import_folder(&base.join("skills"), &source).unwrap_err();
        assert!(error.contains("SKILL.md"), "{error}");
    }

    #[test]
    fn a_refresh_replaces_the_installed_copy_and_keeps_the_previous_one() {
        let base = scratch("refresh");
        let repo = git_repository(
            "refresh-source",
            &[(
                "SKILL.md",
                "---\nname: Refreshed Skill\nversion: 1.0.0\n---\nFirst instructions.\n",
            )],
        );
        let root = base.join("skills");
        import_clone(&root, repo.to_str().unwrap(), None).unwrap();
        assert!(root.join("refreshed-skill").join(MANIFEST).is_file());

        fs::write(
            repo.join(MANIFEST),
            "---\nname: Refreshed Skill\nversion: 3.0.0\n---\nSecond instructions.\n",
        )
        .unwrap();
        git_commit(&repo, "v2");
        let refreshed =
            refresh_clone(&root, "refreshed-skill", repo.to_str().unwrap(), None).expect("refresh");
        assert_eq!(refreshed.version, "3.0.0");
        let installed = fs::read_to_string(root.join("refreshed-skill").join(MANIFEST)).unwrap();
        assert!(installed.contains("Second instructions."), "{installed}");
        assert!(installed.contains("version: 3.0.0"), "{installed}");
        // The replaced copy is kept, not deleted.
        let kept = fs::read_dir(root.join(".removed"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .count();
        assert_eq!(kept, 1, "the previous copy should be under .removed");
    }

    #[test]
    fn a_refresh_refuses_a_repository_that_renamed_the_skill() {
        let base = scratch("refresh-rename");
        let root = base.join("skills");
        let first = git_repository(
            "refresh-old-name",
            &[("SKILL.md", "---\nname: Old Skill\n---\nOld instructions.\n")],
        );
        import_clone(&root, first.to_str().unwrap(), None).unwrap();
        let renamed = git_repository(
            "refresh-new-name",
            &[("SKILL.md", "---\nname: New Skill\n---\nNew instructions.\n")],
        );
        let error = refresh_clone(&root, "old-skill", renamed.to_str().unwrap(), None).unwrap_err();
        assert!(error.contains("remove"), "{error}");
        // The installed copy is untouched by the refusal.
        let installed = fs::read_to_string(root.join("old-skill").join(MANIFEST)).unwrap();
        assert!(installed.contains("Old instructions."), "{installed}");
    }

    #[test]
    fn slugs_cannot_escape_the_root() {
        assert_eq!(slugify("Code Review"), "code-review");
        assert_eq!(slugify("../../etc/passwd"), "etc-passwd");
        assert_eq!(slugify("already-slugged"), "already-slugged");
        assert_eq!(slugify("   "), "");
        assert_eq!(slugify("///"), "");
    }

    #[test]
    fn remove_moves_the_folder_into_the_trash_rather_than_deleting_it() {
        let root = scratch("remove");
        write_skill(
            &root,
            "temp",
            "---\nname: temp\ndescription: Temporary.\n---\nGo.\n",
        );
        let dir = root.join("temp");
        assert!(inside(&root, &dir));
        let moved = move_out_of_the_way(&root, &dir).expect("moved");
        assert!(!dir.exists(), "the skill left the list");
        assert!(
            moved.join(MANIFEST).is_file(),
            "its manifest is still on disk"
        );
        assert!(moved.starts_with(root.join(".removed")));
        // The trash is not a skill root entry: it has no manifest of its own.
        assert_eq!(discover(&[("user".into(), root.clone())]).len(), 0);
        // The root itself is never "inside" itself.
        assert!(!inside(&root, &root));
    }

    #[test]
    fn usage_history_counts_uses_and_reports_the_last_one() {
        let dir = scratch("usage");
        let db = dir.join("studio.db");
        record_use(&db, "review", "conversation-1", 40);
        record_use(&db, "review", "conversation-2", 60);
        record_use(&db, "other", "conversation-1", 5);

        let summary = usage_summary(&db);
        let (uses, last, tokens) = summary.get("review").copied().expect("review usage");
        assert_eq!(uses, 2);
        assert!(last > 0.0);
        assert_eq!(tokens, 100);

        let detail = usage_detail(&db, "review", 10);
        assert_eq!(detail["uses"], 2);
        assert_eq!(detail["tokens"], 100);
        let recent = detail["recent"].as_array().expect("recent rows");
        assert_eq!(recent.len(), 2);
        // Newest first.
        assert_eq!(recent[0]["conversation_id"], "conversation-2");

        // An unknown skill reads as never used rather than as an error.
        let none = usage_detail(&db, "missing", 10);
        assert_eq!(none["uses"], 0);
        assert_eq!(none["recent"].as_array().map(Vec::len), Some(0));
    }
    /// A skill with nothing on disk behind it, for the selection tests.
    fn built(id: &str, description: &str, body: &str) -> Skill {
        Skill {
            id: id.to_string(),
            name: id.replace('-', " "),
            description: description.to_string(),
            version: "1.0.0".to_string(),
            requires: String::new(),
            permissions: Vec::new(),
            body: body.to_string(),
            path: format!("/skills/{id}/SKILL.md"),
            source: "user",
            fingerprint: String::new(),
            error: None,
        }
    }

    fn ids(skills: &[Skill]) -> Vec<String> {
        skills.iter().map(|skill| skill.id.clone()).collect()
    }

    #[test]
    fn a_message_selects_the_skill_whose_name_it_uses() {
        let all = vec![
            built(
                "code-review",
                "Review a file for bugs and security problems.",
                "Read it.",
            ),
            built(
                "changelog",
                "Write a changelog entry for a release.",
                "Write it.",
            ),
        ];
        let chosen = select_for("please review src/main.rs before I merge", &[], &all);
        assert_eq!(ids(&chosen), ["code-review"]);
        // The cropped body is what an attachment would carry.
        assert_eq!(chosen[0].body, "Read it.");
    }

    #[test]
    fn a_description_alone_can_select_a_skill() {
        let all = vec![built(
            "house-style",
            "Keep the writing plain and short.",
            "Be plain.",
        )];
        let chosen = select_for("make the writing plain here", &[], &all);
        assert_eq!(ids(&chosen), ["house-style"]);
    }

    #[test]
    fn an_unrelated_message_selects_nothing() {
        let all = vec![built("code-review", "Review a file for bugs.", "Read it.")];
        assert!(select_for("what is the weather today", &[], &all).is_empty());
        assert!(select_for("??", &[], &all).is_empty());
        assert!(select_for("", &[], &all).is_empty());
    }

    #[test]
    fn selection_skips_disabled_and_broken_skills() {
        let all = vec![built("code-review", "Review a file for bugs.", "Read it.")];
        assert!(select_for("review this", &["code-review".to_string()], &all).is_empty());
        let mut broken = built("broken-review", "Review a file for bugs.", "");
        broken.error = Some("no instructions".to_string());
        assert!(select_for("review this", &[], &[broken]).is_empty());
    }

    #[test]
    fn selection_is_capped_and_the_same_message_picks_the_same_skills() {
        let all = vec![
            built("zeta-review", "Review things carefully.", ""),
            built("alpha-review", "Review things carefully.", ""),
            built("beta-review", "Review things carefully.", ""),
        ];
        let first = select_for("review this change", &[], &all);
        let second = select_for("review this change", &[], &all);
        // Equal scores break on id, and only two may ride along.
        assert_eq!(ids(&first), ["alpha-review", "beta-review"]);
        assert_eq!(ids(&first), ids(&second));
    }

    fn git_repository(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = scratch(name).join("repo");
        fs::create_dir_all(&dir).unwrap();
        for (path, text) in files {
            let full = dir.join(path);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(full, text).unwrap();
        }
        let run = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(args)
                .env("GIT_TERMINAL_PROMPT", "0")
                .output()
                .expect("git runs");
            assert!(
                output.status.success(),
                "git {:?}: {}",
                args,
                String::from_utf8_lossy(&output.stderr)
            );
        };
        run(&["init", "--quiet"]);
        run(&["add", "."]);
        run(&[
            "-c",
            "user.email=test@example.com",
            "-c",
            "user.name=Test",
            "commit",
            "--quiet",
            "-m",
            "skill",
        ]);
        dir
    }

    #[test]
    fn imports_a_skill_from_a_git_repository() {
        let base = scratch("import");
        let repo = git_repository(
            "import-source",
            &[
                (
                    "SKILL.md",
                    "---\nname: Imported Review\ndescription: From git.\nversion: 2.1.0\n---\nRead the diff.\n",
                ),
                ("notes/checklist.md", "- item\n"),
            ],
        );
        let root = base.join("skills");
        let imported = import_clone(&root, repo.to_str().unwrap(), None).unwrap();
        assert_eq!(imported.id, "imported-review");
        assert_eq!(imported.version, "2.1.0");
        assert_eq!(imported.files, 2);
        assert!(root.join("imported-review").join(MANIFEST).is_file());
        assert!(root.join("imported-review/notes/checklist.md").is_file());
        // Discovery keys ids on the manifest name, so it must name the folder.
        let installed = fs::read_to_string(root.join("imported-review").join(MANIFEST)).unwrap();
        assert!(installed.contains("name: imported-review"), "{installed}");
        let listed = discover(&[("user".to_string(), root.clone())]);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "imported-review");
        assert_eq!(listed[0].version, "2.1.0");
        assert!(listed[0].body.contains("Read the diff"));
        // The clone is a source, not part of the skill.
        assert!(!root.join("imported-review/.git").exists());
        let leftovers = fs::read_dir(&root)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(".import-"))
            .count();
        assert_eq!(leftovers, 0, "a temporary clone was left behind");
        // A second import is refused rather than overwriting an installed skill.
        let error = import_clone(&root, repo.to_str().unwrap(), None).unwrap_err();
        assert!(error.contains("already installed"), "{error}");
    }

    #[test]
    fn an_import_refuses_what_is_not_a_skill_and_bad_sources() {
        let base = scratch("import-refuse");
        let root = base.join("skills");
        let readme_only = git_repository("import-readme", &[("README.md", "no manifest\n")]);
        let error = import_clone(&root, readme_only.to_str().unwrap(), None).unwrap_err();
        assert!(error.contains("SKILL.md"), "{error}");
        assert!(import_clone(&root, base.join("missing").to_str().unwrap(), None).is_err());
        assert!(import_clone(&root, "http://example.com/skill.git", None).is_err());
        assert!(import_clone(&root, "file:///tmp/skill", None).is_err());
        let skill = git_repository(
            "import-ref",
            &[("SKILL.md", "---\nname: ref-skill\n---\nbody\n")],
        );
        assert!(import_clone(&root, skill.to_str().unwrap(), Some("-x")).is_err());
        assert!(import_clone(&root, "  ", None).is_err());
    }

    #[test]
    fn an_import_refuses_a_repository_over_the_size_cap() {
        let base = scratch("import-big");
        let root = base.join("skills");
        let big = "x".repeat(3 * 1024 * 1024);
        let repo = git_repository(
            "import-big-source",
            &[
                ("SKILL.md", "---\nname: big-skill\n---\nbody\n"),
                ("assets/blob.txt", &big),
            ],
        );
        let error = import_clone(&root, repo.to_str().unwrap(), None).unwrap_err();
        assert!(error.contains("larger than"), "{error}");
        assert!(
            !root.join("big-skill").exists(),
            "a half-copy was left behind"
        );
    }

    #[test]
    fn selection_stays_inside_its_token_budget() {
        let long = "x ".repeat(4000);
        let all = vec![
            built("alpha-review", "Review things carefully.", &long),
            built("beta-review", "Review things carefully.", &long),
        ];
        let chosen = select_for("review this change", &[], &all);
        assert_eq!(chosen.len(), 1, "a second full skill would blow the budget");
        assert!(crate::context::estimate_tokens(&chosen[0].body) <= 1200);
    }
}
