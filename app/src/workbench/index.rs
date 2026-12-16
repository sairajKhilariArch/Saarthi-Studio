//! Project code index: which files exist, what language they are, and the
//! symbols they declare — kept incrementally so a large folder stays cheap to
//! re-index.
//!
//! The walk is deliberately boring: directories that never hold project source
//! are skipped by name, files over the size cap or carrying a NUL byte are
//! skipped, and anything matching the user's privacy exclusions is skipped
//! before its bytes are read. What survives is stored in SQLite
//! (`code_index_files`, `code_index_symbols`) with a content digest, so a
//! refresh only re-extracts the files whose bytes changed.
//!
//! Everything here is derived from disk on this machine: the index is local
//! state, and search returns a path and a line for every hit, so a result can be
//! opened and checked rather than trusted.

use crate::{active_project_id, json_error, load_config, open_db, AppState};
use axum::{
    body::Body,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path as FsPath,
};

/// Folders that never hold source worth indexing. The list mirrors the outline's
/// skips and adds the language-ecosystem build/dependency folders.
const SKIP_DIRS: [&str; 20] = [
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "target",
    "build",
    "dist",
    "out",
    ".gradle",
    ".venv",
    "venv",
    "__pycache__",
    ".next",
    ".nuxt",
    ".cache",
    "vendor",
    "coverage",
    ".idea",
    ".terraform",
    "Pods",
];
/// A generated file above this size is data, not source.
const MAX_FILE_BYTES: u64 = 1 << 20;
/// Above this many changed paths, one full walk beats per-file upserts. A
/// checkout or a formatter run lands here; an editor save does not.
const BULK_REFRESH_PATHS: usize = 40;
/// The walk stops here and says so, rather than indexing a drive for minutes.
/// It is a default, not a hard ceiling: `index_max_files` in the config raises
/// or lowers it. Files are selected by kind, so test and source files are always
/// indexed before documentation, data and assets — a cap must never hide them.
pub(crate) const DEFAULT_MAX_FILES: usize = 20_000;
/// A cap below this is not useful, and one above this risks a long walk.
pub(crate) const MIN_MAX_FILES: usize = 100;
pub(crate) const MAX_MAX_FILES: usize = 200_000;
/// Discovery collects paths only; this bounds a pathological tree before the
/// kind-priority sort runs.
const MAX_DISCOVERED: usize = 500_000;
/// A single file more than this many symbols is minified or generated.
const MAX_SYMBOLS_PER_FILE: usize = 2000;
const MAX_HITS: usize = 50;

pub(crate) fn initialize(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS code_index_files (
            path TEXT PRIMARY KEY, language TEXT NOT NULL, bytes INTEGER NOT NULL,
            lines INTEGER NOT NULL, digest TEXT NOT NULL, indexed_at REAL NOT NULL
        );
        CREATE TABLE IF NOT EXISTS code_index_symbols (
            path TEXT NOT NULL, line INTEGER NOT NULL, kind TEXT NOT NULL,
            name TEXT NOT NULL,
            PRIMARY KEY (path, line, name)
        );
        CREATE INDEX IF NOT EXISTS code_index_symbol_name ON code_index_symbols(name);
        CREATE TABLE IF NOT EXISTS code_index_meta (
            key TEXT PRIMARY KEY, value TEXT NOT NULL
        );",
    )
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Symbol {
    pub line: usize,
    pub kind: String,
    pub name: String,
}

/// A stable content digest (FNV-1a 64). It exists to spot a changed file, not to
/// prove anything about it, so it is never called a checksum.
fn digest(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn skip_dir(name: &str) -> bool {
    SKIP_DIRS.contains(&name)
}

/// Secret-shaped files are never indexed, whatever the exclusions say: an index
/// is local, but it is also searchable, and a key in a search result is a key in
/// a screenshot.
fn secret_shaped(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with(".env")
        || lower.ends_with(".pem")
        || lower.ends_with(".key")
        || lower.ends_with(".p12")
        || lower == "id_rsa"
        || lower == "id_ed25519"
        || lower == ".npmrc"
        || lower == ".netrc"
}

/// Does a workspace-relative path fall under one of the user's exclusions? The
/// comparison mirrors the privacy filter: separators normalised, case folded on
/// Windows, prefix or equal.
fn excluded(relative: &str, exclusions: &[String]) -> bool {
    let path = relative.replace('\\', "/").to_ascii_lowercase();
    exclusions.iter().any(|rule| {
        let rule = rule.trim().replace('\\', "/").to_ascii_lowercase();
        let rule = rule
            .trim_start_matches("./")
            .trim_end_matches('/')
            .to_string();
        if rule.is_empty() {
            return false;
        }
        path == rule || path.starts_with(&format!("{rule}/"))
    })
}

/// Symbol extraction, per language family. Line-based on purpose: it needs no
/// parser, it cannot hang, and a missed symbol costs a search hit, not a wrong
/// answer. Markdown and data files declare nothing.
pub(crate) fn symbols_in(language: &str, text: &str) -> Vec<Symbol> {
    let keywords: &[(&str, &str)] = match language {
        "rust" => &[
            ("fn ", "fn"),
            ("struct ", "struct"),
            ("enum ", "enum"),
            ("trait ", "trait"),
            ("mod ", "mod"),
            ("impl ", "impl"),
            ("const ", "const"),
            ("static ", "static"),
            ("type ", "type"),
            ("macro_rules!", "macro"),
        ],
        "python" => &[("def ", "fn"), ("class ", "class")],
        "javascript" | "typescript" => &[
            ("function ", "fn"),
            ("class ", "class"),
            ("interface ", "interface"),
            ("type ", "type"),
            ("const ", "const"),
            ("let ", "const"),
            ("enum ", "enum"),
        ],
        "go" => &[("func ", "fn"), ("type ", "type")],
        "java" | "kotlin" | "csharp" => &[
            ("class ", "class"),
            ("interface ", "interface"),
            ("enum ", "enum"),
            ("record ", "record"),
            ("fun ", "fn"),
            ("struct ", "struct"),
        ],
        "ruby" => &[("def ", "fn"), ("class ", "class"), ("module ", "module")],
        "php" => &[("function ", "fn"), ("class ", "class")],
        "swift" => &[
            ("func ", "fn"),
            ("class ", "class"),
            ("struct ", "struct"),
            ("protocol ", "protocol"),
        ],
        "bash" => &[("function ", "fn")],
        _ => &[],
    };
    if keywords.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if out.len() >= MAX_SYMBOLS_PER_FILE {
            break;
        }
        let mut trimmed = line.trim_start();
        for prefix in [
            "pub(crate) ",
            "pub ",
            "export ",
            "async ",
            "public ",
            "private ",
            "protected ",
            "static ",
        ] {
            if let Some(rest) = trimmed.strip_prefix(prefix) {
                trimmed = rest.trim_start();
            }
        }
        for (token, kind) in keywords {
            let Some(rest) = trimmed.strip_prefix(token) else {
                continue;
            };
            let name: String = rest
                .trim_start()
                .chars()
                .take_while(|ch| {
                    ch.is_alphanumeric() || matches!(ch, '_' | '-' | ':' | '.' | '<' | '!')
                })
                .collect();
            let name = name.trim_end_matches(['<', ':']).to_string();
            if name.is_empty() || name.chars().all(|ch| ch == '_') {
                continue;
            }
            // A `const`/`let` only declares a symbol when it is a function value;
            // a plain numeric constant is noise here.
            if *kind == "const" && !(rest.contains("=>") || rest.contains("function")) {
                continue;
            }
            out.push(Symbol {
                line: index + 1,
                kind: (*kind).to_string(),
                name,
            });
            break;
        }
    }
    out
}

#[derive(Debug, Default)]
pub(crate) struct Report {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    pub unchanged: usize,
    pub files: usize,
    pub symbols: usize,
    pub skipped_oversize: usize,
    pub skipped_binary: usize,
    pub skipped_secret: usize,
    pub skipped_excluded: usize,
    pub truncated: bool,
}

/// Source extensions are indexed before prose, configuration and assets when a
/// cap is reached. The order is fixed so the same tree always yields the same
/// index.
const SOURCE_EXTENSIONS: [&str; 24] = [
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "go", "java", "kt", "kts", "swift", "c",
    "cc", "cpp", "h", "hpp", "cs", "rb", "php", "sh", "bash", "sql",
];
const TEXT_EXTENSIONS: [&str; 15] = [
    "md",
    "markdown",
    "json",
    "jsonc",
    "toml",
    "yml",
    "yaml",
    "xml",
    "html",
    "htm",
    "css",
    "scss",
    "txt",
    "gradle",
    "properties",
];

struct Candidate {
    absolute: std::path::PathBuf,
    name: String,
    relative: String,
    rank: u8,
}

/// Test files first, then source code, then other text, then everything else
/// the indexer accepts. A quality assessment reads tests and source, so those
/// must survive any cap.
fn candidate_rank(relative: &str, name: &str) -> u8 {
    let path = relative.to_ascii_lowercase();
    let lower = name.to_ascii_lowercase();
    let looks_like_test = path.starts_with("tests/")
        || path.contains("/tests/")
        || path.contains("/test/")
        || path.contains("/__tests__/")
        || path.contains("/spec/")
        || lower.starts_with("test_")
        || lower.contains("_test.")
        || lower.contains(".test.")
        || lower.contains(".spec.");
    if looks_like_test {
        return 0;
    }
    let extension = lower.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
    if SOURCE_EXTENSIONS.contains(&extension) {
        1
    } else if TEXT_EXTENSIONS.contains(&extension) {
        2
    } else {
        3
    }
}

/// Collect every candidate path, then let the caller sort and cap. Reading the
/// tree without indexing keeps the priority decision in one place.
fn collect(dir: &FsPath, base: &str, out: &mut Vec<Candidate>) -> Result<(), String> {
    if out.len() >= MAX_DISCOVERED {
        return Ok(());
    }
    let read = match fs::read_dir(dir) {
        Ok(read) => read,
        Err(_) => return Ok(()),
    };
    let mut items: Vec<fs::DirEntry> = read.flatten().collect();
    items.sort_by_key(|item| item.file_name());
    for item in items {
        if out.len() >= MAX_DISCOVERED {
            return Ok(());
        }
        let name = item.file_name().to_string_lossy().to_string();
        let relative = if base.is_empty() {
            name.clone()
        } else {
            format!("{base}/{name}")
        };
        let file_type = match item.file_type() {
            Ok(kind) => kind,
            Err(_) => continue,
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            if skip_dir(&name) {
                continue;
            }
            collect(&dir.join(&name), &relative, out)?;
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        out.push(Candidate {
            absolute: dir.join(&name),
            rank: candidate_rank(&relative, &name),
            name,
            relative,
        });
    }
    Ok(())
}

fn record_meta(conn: &Connection, key: &str, value: &str) {
    let _ = conn.execute(
        "INSERT INTO code_index_meta(key, value) VALUES(?1,?2) \
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![key, value],
    );
}

/// One file's rows, brought in line with the bytes on disk. The folder walk and
/// the single-file refresh a save uses share this, so both apply the same skip
/// rules. Answering `false` means the file is deliberately not indexed (secret,
/// excluded, oversize or binary), which lets a single-file refresh drop rows it
/// used to have.
#[allow(clippy::too_many_arguments)]
fn index_file(
    conn: &Connection,
    absolute: &FsPath,
    name: &str,
    relative: &str,
    exclusions: &[String],
    known: &HashMap<String, String>,
    seen: &mut HashSet<String>,
    report: &mut Report,
) -> Result<bool, String> {
    if secret_shaped(name) {
        report.skipped_secret += 1;
        return Ok(false);
    }
    if excluded(relative, exclusions) {
        report.skipped_excluded += 1;
        return Ok(false);
    }
    let size = fs::metadata(absolute).map(|meta| meta.len()).unwrap_or(0);
    if size > MAX_FILE_BYTES {
        report.skipped_oversize += 1;
        return Ok(false);
    }
    let bytes = match fs::read(absolute) {
        Ok(bytes) => bytes,
        Err(_) => return Ok(false),
    };
    if bytes.contains(&0) {
        report.skipped_binary += 1;
        return Ok(false);
    }
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => {
            report.skipped_binary += 1;
            return Ok(false);
        }
    };
    let language = crate::workspace::language_for(FsPath::new(name));
    let content_digest = digest(&text);
    report.files += 1;
    seen.insert(relative.to_string());
    match known.get(relative) {
        Some(previous) if previous == &content_digest => {
            report.unchanged += 1;
            return Ok(true);
        }
        Some(_) => report.updated += 1,
        None => report.added += 1,
    }
    let now = crate::now_seconds();
    conn.execute(
        "INSERT INTO code_index_files(path,language,bytes,lines,digest,indexed_at)
         VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(path) DO UPDATE SET language=?2, bytes=?3, lines=?4, digest=?5, indexed_at=?6",
        params![
            relative,
            language,
            text.len() as i64,
            text.lines().count() as i64,
            content_digest,
            now
        ],
    )
    .map_err(|e| e.to_string())?;
    conn.execute("DELETE FROM code_index_symbols WHERE path=?1", [relative])
        .map_err(|e| e.to_string())?;
    for symbol in symbols_in(&language, &text) {
        conn.execute(
            "INSERT OR IGNORE INTO code_index_symbols(path,line,kind,name) VALUES(?1,?2,?3,?4)",
            params![relative, symbol.line as i64, symbol.kind, symbol.name],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(true)
}

/// Bring the index in line with the folder. Unchanged files are left alone; a
/// changed file has its symbols replaced, never appended to.
/// Test-only shorthand for a default-cap walk; the server always passes the
/// configured cap through `refresh_limited`.
#[cfg(test)]
pub(crate) fn refresh(db: &FsPath, root: &FsPath, exclusions: &[String]) -> Result<Report, String> {
    refresh_limited(db, root, exclusions, DEFAULT_MAX_FILES)
}

/// The same walk with the caller's file cap, clamped to a usable range. The cap
/// is recorded with the index so readers can tell a complete index from a
/// capped one.
pub(crate) fn refresh_limited(
    db: &FsPath,
    root: &FsPath,
    exclusions: &[String],
    max_files: usize,
) -> Result<Report, String> {
    let max_files = max_files.clamp(MIN_MAX_FILES, MAX_MAX_FILES);
    let conn = open_db(db).map_err(|e| e.to_string())?;
    let mut known: HashMap<String, String> = HashMap::new();
    {
        let mut stmt = conn
            .prepare("SELECT path, digest FROM code_index_files")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?;
        for row in rows.flatten() {
            known.insert(row.0, row.1);
        }
    }
    let mut report = Report::default();
    let mut seen: HashSet<String> = HashSet::new();
    let mut candidates: Vec<Candidate> = Vec::new();
    collect(root, "", &mut candidates)?;
    candidates.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| a.relative.cmp(&b.relative))
    });
    let mut indexed = 0usize;
    let mut capped_at = None;
    for candidate in &candidates {
        if indexed >= max_files {
            report.truncated = true;
            capped_at = Some(candidate.rank);
            break;
        }
        if index_file(
            &conn,
            &candidate.absolute,
            &candidate.name,
            &candidate.relative,
            exclusions,
            &known,
            &mut seen,
            &mut report,
        )? {
            indexed += 1;
        }
    }
    if candidates.len() >= MAX_DISCOVERED {
        report.truncated = true;
        record_meta(&conn, "discovery_capped", "1");
    } else {
        record_meta(&conn, "discovery_capped", "0");
    }
    record_meta(&conn, "max_files", &max_files.to_string());
    record_meta(&conn, "truncated", if report.truncated { "1" } else { "0" });
    record_meta(
        &conn,
        "truncated_rank",
        &capped_at.map(|rank| rank.to_string()).unwrap_or_default(),
    );
    if !report.truncated {
        for path in known.keys() {
            if !seen.contains(path) {
                conn.execute("DELETE FROM code_index_files WHERE path=?1", [path])
                    .map_err(|e| e.to_string())?;
                conn.execute("DELETE FROM code_index_symbols WHERE path=?1", [path])
                    .map_err(|e| e.to_string())?;
                report.removed += 1;
            }
        }
    }
    report.symbols = conn
        .query_row("SELECT COUNT(*) FROM code_index_symbols", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap_or(0) as usize;
    report.files = conn
        .query_row("SELECT COUNT(*) FROM code_index_files", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap_or(0) as usize;
    Ok(report)
}

/// Bring one file's rows in line with the disk, without walking the folder.
///
/// The index is what an agent retrieves from, so a file the person just saved
/// (or the agent just wrote) must stop answering with its previous lines, and a
/// file that disappeared must stop answering at all. A path that is gone drops
/// its own rows plus, when it was a folder, every row beneath it; a file that is
/// now secret-shaped, excluded, oversize or binary drops its old rows instead of
/// keeping them.
pub(crate) fn refresh_path(
    db: &FsPath,
    root: &FsPath,
    relative: &str,
    exclusions: &[String],
) -> Result<(), String> {
    let relative = relative.trim_matches('/').replace('\\', "/");
    if relative.is_empty() {
        return Ok(());
    }
    let conn = open_db(db).map_err(|e| e.to_string())?;
    let absolute = root.join(&relative);
    let drop_rows = |like: bool| -> Result<(), String> {
        let pattern = format!("{relative}/%");
        for table in ["code_index_files", "code_index_symbols"] {
            let sql = if like {
                format!("DELETE FROM {table} WHERE path=?1 OR path LIKE ?2")
            } else {
                format!("DELETE FROM {table} WHERE path=?1")
            };
            if like {
                conn.execute(&sql, params![relative, pattern])
                    .map_err(|e| e.to_string())?;
            } else {
                conn.execute(&sql, params![relative])
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    };
    if !absolute.is_file() {
        // A deleted file, a deleted folder, or the old name of a rename.
        return drop_rows(true);
    }
    let name = absolute
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_default();
    let known: HashMap<String, String> = conn
        .query_row(
            "SELECT digest FROM code_index_files WHERE path=?1",
            params![relative],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .map(|digest| HashMap::from([(relative.clone(), digest)]))
        .unwrap_or_default();
    let mut report = Report::default();
    let mut seen = HashSet::new();
    let indexed = index_file(
        &conn,
        &absolute,
        &name,
        &relative,
        exclusions,
        &known,
        &mut seen,
        &mut report,
    )?;
    if !indexed {
        return drop_rows(false);
    }
    Ok(())
}

fn report_json(report: &Report) -> Value {
    json!({
        "added": report.added,
        "updated": report.updated,
        "removed": report.removed,
        "unchanged": report.unchanged,
        "files": report.files,
        "symbols": report.symbols,
        "skipped": {
            "oversize": report.skipped_oversize,
            "binary": report.skipped_binary,
            "secret": report.skipped_secret,
            "excluded": report.skipped_excluded,
        },
        "truncated": report.truncated,
    })
}

/// Index state as it stands: counts, languages, the newest indexed file, and
/// which folder the index belongs to.
pub(crate) fn status_json(db: &FsPath, root: Option<&FsPath>) -> Value {
    let conn = match open_db(db) {
        Ok(conn) => conn,
        Err(error) => return json!({"ok": false, "error": error.to_string()}),
    };
    let files: i64 = conn
        .query_row("SELECT COUNT(*) FROM code_index_files", [], |row| {
            row.get(0)
        })
        .unwrap_or(0);
    let symbols: i64 = conn
        .query_row("SELECT COUNT(*) FROM code_index_symbols", [], |row| {
            row.get(0)
        })
        .unwrap_or(0);
    let indexed_at: Option<f64> = conn
        .query_row("SELECT MAX(indexed_at) FROM code_index_files", [], |row| {
            row.get(0)
        })
        .ok()
        .flatten();
    let mut languages = Vec::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT language, COUNT(*) FROM code_index_files GROUP BY language ORDER BY COUNT(*) DESC, language",
    ) {
        if let Ok(rows) = stmt.query_map([], |row| {
            Ok(json!({"language": row.get::<_, String>(0)?, "files": row.get::<_, i64>(1)?}))
        }) {
            languages = rows.flatten().collect();
        }
    }
    let meta = |key: &str| -> Option<String> {
        conn.query_row(
            "SELECT value FROM code_index_meta WHERE key=?1",
            [key],
            |row| row.get(0),
        )
        .ok()
    };
    json!({
        "ok": true,
        "root": root.map(|path| path.display().to_string()).unwrap_or_default(),
        "files": files,
        "symbols": symbols,
        "indexed_at": indexed_at,
        "max_files": meta("max_files")
            .and_then(|cap| cap.parse::<usize>().ok())
            .unwrap_or(DEFAULT_MAX_FILES),
        "truncated": meta("truncated").as_deref() == Some("1"),
        "languages": languages,
    })
}

#[derive(Deserialize)]
struct SearchQuery {
    #[serde(default)]
    q: String,
}

pub(crate) fn search(db: &FsPath, query: &str) -> Result<Vec<Value>, String> {
    let wanted = crate::skills::keywords(query);
    if wanted.is_empty() {
        return Err(
            "Type at least one word of two or more characters to search the index.".to_string(),
        );
    }
    let conn = open_db(db).map_err(|e| e.to_string())?;
    // A query with no matching name or path cannot score: filter in SQLite
    // before materialising and lowercasing every symbol. This is still a scan
    // (the words are substrings), but the work happens in C and far fewer rows
    // cross into Rust on a large index.
    let mut clauses = Vec::new();
    let mut parameters: Vec<String> = Vec::new();
    for word in &wanted {
        clauses.push("(s.name LIKE ? OR s.path LIKE ?)".to_string());
        parameters.push(format!("%{word}%"));
        parameters.push(format!("%{word}%"));
    }
    let sql = format!(
        "SELECT s.path, s.line, s.kind, s.name, f.language
         FROM code_index_symbols s JOIN code_index_files f ON f.path = s.path
         WHERE {}",
        clauses.join(" OR ")
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(parameters.iter()), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let wanted_lower: Vec<String> = wanted.iter().cloned().collect();
    let mut hits: Vec<(usize, Value)> = Vec::new();
    let mut path_hits: HashMap<String, (usize, String)> = HashMap::new();
    for row in rows.flatten() {
        let (path, line, kind, name, language) = row;
        let lower_name = name.to_ascii_lowercase();
        let mut score = 0usize;
        for word in &wanted_lower {
            if lower_name == *word {
                score += 10;
            } else if lower_name.starts_with(word) {
                score += 6;
            } else if lower_name.contains(word) {
                score += 4;
            }
        }
        let lower_path = path.to_ascii_lowercase();
        for word in &wanted_lower {
            if lower_path.contains(word) {
                score += 2;
                let entry = path_hits
                    .entry(path.clone())
                    .or_insert((0, language.clone()));
                entry.0 += 2;
            }
        }
        if score == 0 {
            continue;
        }
        hits.push((
            score,
            json!({
                "path": path,
                "line": line,
                "kind": kind,
                "name": name,
                "language": language,
                "score": score,
            }),
        ));
    }
    // A file whose path matches is worth surfacing even when no symbol does.
    for (path, (score, language)) in path_hits {
        if hits
            .iter()
            .any(|(_, hit)| hit["path"].as_str() == Some(path.as_str()))
        {
            continue;
        }
        hits.push((
            score,
            json!({
                "path": path,
                "line": 0,
                "kind": "file",
                "name": "",
                "language": language,
                "score": score,
            }),
        ));
    }
    hits.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| {
                a.1["path"]
                    .as_str()
                    .unwrap_or("")
                    .cmp(b.1["path"].as_str().unwrap_or(""))
            })
            .then_with(|| {
                a.1["line"]
                    .as_i64()
                    .unwrap_or(0)
                    .cmp(&b.1["line"].as_i64().unwrap_or(0))
            })
    });
    Ok(hits
        .into_iter()
        .take(MAX_HITS)
        .map(|(_, hit)| hit)
        .collect())
}

/// One matched declaration and the lines around it, read from disk at recall
/// time so a stale index can never quote code that no longer exists.
#[derive(Clone, Debug)]
pub(crate) struct Snippet {
    pub path: String,
    pub line: usize,
    pub kind: String,
    pub name: String,
    pub language: String,
    pub excerpt: String,
}

const RETRIEVE_LIMIT: usize = 4;
const RETRIEVE_TOKENS: usize = 700;
/// How many lines a symbol hit brings with it: the declaration plus its opening
/// body, enough to judge whether the file is the right one.
const EXCERPT_LINES: usize = 6;

/// Code the index matched to a message, one snippet per file, best score first.
/// Every excerpt is read from disk now — an index is a pointer, not a copy.
/// The workspace-relative path a watcher event should refresh, or `None` when
/// the event is outside the folder, names the folder itself, or falls inside a
/// build/dependency folder or a secret-shaped file. Filtering here keeps a
/// `cargo build` or an `npm install` from producing an indexing storm.
pub(crate) fn watch_relative(root: &FsPath, path: &FsPath) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    let mut parts: Vec<String> = Vec::new();
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            return None;
        };
        let name = name.to_string_lossy();
        if skip_dir(&name) || secret_shaped(&name) {
            return None;
        }
        parts.push(name.to_string());
    }
    if parts.is_empty() {
        return None;
    }
    // A directory event is followed by events for the files in it; refreshing
    // the directory itself would try to index the folder as a file.
    if path.is_dir() {
        return None;
    }
    Some(parts.join("/"))
}

/// Refresh one debounced batch of changed paths. A large batch is a checkout or
/// a formatter touching half the tree, where one walk is cheaper and more
/// consistent than hundreds of per-file upserts.
pub(crate) fn refresh_many(
    db: &FsPath,
    root: &FsPath,
    relative_paths: &[String],
    exclusions: &[String],
    max_files: usize,
) -> Result<(), String> {
    if relative_paths.len() > BULK_REFRESH_PATHS {
        refresh_limited(db, root, exclusions, max_files)?;
        return Ok(());
    }
    for relative in relative_paths {
        if excluded(relative, exclusions) {
            continue;
        }
        refresh_path(db, root, relative, exclusions)?;
    }
    Ok(())
}

pub(crate) fn retrieve(root: &FsPath, db: &FsPath, message: &str) -> Vec<Snippet> {
    let hits = match search(db, message) {
        Ok(hits) => hits,
        Err(_) => return Vec::new(),
    };
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<Snippet> = Vec::new();
    let mut tokens = 0usize;
    for hit in hits {
        let path = hit["path"].as_str().unwrap_or("").to_string();
        if path.is_empty() || !seen.insert(path.clone()) {
            continue;
        }
        let line = hit["line"].as_i64().unwrap_or(0).max(0) as usize;
        let kind = hit["kind"].as_str().unwrap_or("").to_string();
        let name = hit["name"].as_str().unwrap_or("").to_string();
        let language = hit["language"].as_str().unwrap_or("text").to_string();
        let Ok(full) = crate::workspace::resolve_inside(root, &path) else {
            continue;
        };
        let Ok(bytes) = fs::read(&full) else { continue };
        if bytes.len() as u64 > MAX_FILE_BYTES || bytes.contains(&0) {
            continue;
        }
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        let lines: Vec<&str> = text.lines().collect();
        // A file-level hit shows its head; a symbol hit shows its declaration.
        let start = if line == 0 { 0 } else { line.saturating_sub(1) };
        let end = (start + EXCERPT_LINES).min(lines.len());
        if start >= lines.len() {
            continue;
        }
        let excerpt = lines[start..end].join("\n");
        let cost =
            crate::context::estimate_tokens(&excerpt) + crate::context::estimate_tokens(&path);
        if tokens + cost > RETRIEVE_TOKENS {
            break;
        }
        tokens += cost;
        out.push(Snippet {
            path,
            line,
            kind,
            name,
            language,
            excerpt,
        });
        if out.len() == RETRIEVE_LIMIT {
            break;
        }
    }
    out
}

/// The retrieval block: labelled with path and line so the model (and the user)
/// can point at the exact place a claim came from.
pub(crate) fn prompt_block(snippets: &[Snippet]) -> Option<String> {
    if snippets.is_empty() {
        return None;
    }
    let mut parts = vec![
        "Project code the index matched to this message — open the path before relying on it:"
            .to_string(),
    ];
    for snippet in snippets {
        let label = if snippet.line == 0 {
            format!("{} (head of file)", snippet.path)
        } else {
            format!("{}:{}", snippet.path, snippet.line)
        };
        let title = if snippet.name.is_empty() {
            String::new()
        } else {
            format!(" — {} {}", snippet.kind, snippet.name)
        };
        parts.push(format!(
            "{label}{title}\n```{}\n{}\n```",
            snippet.language, snippet.excerpt
        ));
    }
    Some(parts.join("\n\n"))
}

async fn get_status(State(state): State<AppState>) -> Json<Value> {
    Json(status_json(
        &state.database_path,
        state.workspace.current_root().as_deref(),
    ))
}

async fn refresh_index(State(state): State<AppState>) -> Response<Body> {
    let root = match state.workspace.root() {
        Ok(root) => root,
        Err(error) => return json_error(StatusCode::BAD_REQUEST, error.message().to_string()),
    };
    let cfg = load_config(&state);
    match refresh_limited(
        &state.database_path,
        &root,
        &cfg.privacy_exclusions,
        cfg.index_max_files,
    ) {
        Ok(report) => Json(json!({
            "ok": true,
            "project": active_project_id(&state),
            "report": report_json(&report),
        }))
        .into_response(),
        Err(error) => json_error(StatusCode::INTERNAL_SERVER_ERROR, error),
    }
}

async fn search_index(
    State(state): State<AppState>,
    Query(query): Query<SearchQuery>,
) -> Response<Body> {
    match search(&state.database_path, &query.q) {
        Ok(hits) => Json(json!({"ok": true, "hits": hits})).into_response(),
        Err(error) => json_error(StatusCode::BAD_REQUEST, error),
    }
}

/// How many candidates a completion request answers with unless it asks for
/// fewer; a popup shows a handful, and the index can hold thousands of symbols.
pub(crate) const MAX_COMPLETIONS: usize = 20;
/// The most one request may ask for, so a client cannot pull the whole index
/// into a keystroke.
const MAX_COMPLETION_LIMIT: usize = 50;
/// One character is not enough to know what is being typed.
const MIN_COMPLETION_PREFIX: usize = 2;

/// Symbols whose name contains `prefix`, best first. A name declared more than
/// once is one suggestion, shown at the place closest to the buffer being
/// edited: the same file beats the same folder, which beats the rest, and a
/// name that starts with the prefix beats one that only contains it.
fn complete(db: &FsPath, prefix: &str, path: &str, limit: usize) -> Result<Vec<Value>, String> {
    let prefix = prefix.trim();
    if prefix.chars().count() < MIN_COMPLETION_PREFIX {
        return Err(format!(
            "Type at least {MIN_COMPLETION_PREFIX} characters to complete from the index."
        ));
    }
    let wanted = prefix.to_lowercase();
    let conn = open_db(db).map_err(|e| e.to_string())?;
    // Matched in Rust rather than with `LIKE`: the name is compared as plain
    // text, so a `%` or `_` the caller typed is a character, not a wildcard.
    let mut stmt = conn
        .prepare(
            "SELECT s.name, s.kind, s.path, s.line, f.language
             FROM code_index_symbols s JOIN code_index_files f ON f.path = s.path
             ORDER BY s.name, s.path, s.line",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, String>(4)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let directory = path.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("");
    let mut best: HashMap<String, (usize, Value)> = HashMap::new();
    for row in rows.flatten() {
        let (name, kind, symbol_path, line, language) = row;
        let lower = name.to_lowercase();
        if !lower.contains(&wanted) {
            continue;
        }
        let mut score = if lower.starts_with(&wanted) { 3 } else { 1 };
        if !path.is_empty() {
            if symbol_path == path {
                score += 2;
            } else if symbol_path
                .rsplit_once('/')
                .map(|(dir, _)| dir)
                .unwrap_or("")
                == directory
            {
                score += 1;
            }
        }
        let entry = (
            score,
            json!({
                "name": name,
                "kind": kind,
                "path": symbol_path,
                "line": line,
                "language": language,
            }),
        );
        match best.get(&name) {
            Some((seen, _)) if *seen >= score => {}
            _ => {
                best.insert(name, entry);
            }
        }
    }
    let mut items: Vec<(usize, Value)> = best.into_values().collect();
    items.sort_by(|a, b| {
        let (left, right) = (
            a.1["name"].as_str().unwrap_or(""),
            b.1["name"].as_str().unwrap_or(""),
        );
        b.0.cmp(&a.0)
            .then_with(|| left.len().cmp(&right.len()))
            .then_with(|| left.cmp(right))
    });
    items.truncate(limit.clamp(1, MAX_COMPLETION_LIMIT));
    Ok(items.into_iter().map(|(_, item)| item).collect())
}

#[derive(Deserialize)]
pub(crate) struct CompleteQuery {
    #[serde(default)]
    prefix: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    limit: Option<usize>,
}

async fn complete_symbols(
    State(state): State<AppState>,
    Query(query): Query<CompleteQuery>,
) -> Response<Body> {
    let limit = query.limit.unwrap_or(MAX_COMPLETIONS);
    match complete(&state.database_path, &query.prefix, &query.path, limit) {
        Ok(items) => {
            // An empty answer is not an error: an unrefreshed index is the
            // common cause, so it is named instead of leaving a blank popup.
            let note = if items.is_empty() {
                "Nothing in the index matches — refresh the index or keep typing."
            } else {
                ""
            };
            Json(json!({
                "ok": true,
                "prefix": query.prefix.trim(),
                "items": items,
                "note": note,
            }))
            .into_response()
        }
        Err(error) => json_error(StatusCode::BAD_REQUEST, error),
    }
}

/// How many declarations one definition answer names: a name can be declared
/// once per platform or trait impl, and a chooser shows a handful.
pub(crate) const MAX_DEFINITIONS: usize = 20;
/// The most one request may ask for.
const MAX_DEFINITION_LIMIT: usize = 50;

/// Every declaration of `name`, best first. Unlike completion this is not a
/// prefix search: a longer name that merely starts with the text is a different
/// symbol and is not offered. An exact spelling outranks a case-insensitive
/// one, and the declaration closest to the buffer being edited comes first.
fn definitions(db: &FsPath, name: &str, path: &str, limit: usize) -> Result<Vec<Value>, String> {
    let wanted = name.trim();
    if wanted.is_empty() {
        return Err("Name a symbol to look up.".to_string());
    }
    let lower = wanted.to_lowercase();
    let conn = open_db(db).map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT s.name, s.kind, s.path, s.line, f.language
             FROM code_index_symbols s JOIN code_index_files f ON f.path = s.path
             ORDER BY s.path, s.line",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, String>(4)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let directory = path.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("");
    let mut items: Vec<(usize, Value)> = Vec::new();
    for row in rows.flatten() {
        let (symbol, kind, symbol_path, line, language) = row;
        let exact = symbol == wanted;
        if !exact && symbol.to_lowercase() != lower {
            continue;
        }
        let mut score = if exact { 4 } else { 2 };
        if !path.is_empty() {
            if symbol_path == path {
                score += 2;
            } else if symbol_path
                .rsplit_once('/')
                .map(|(dir, _)| dir)
                .unwrap_or("")
                == directory
            {
                score += 1;
            }
        }
        items.push((
            score,
            json!({
                "name": symbol,
                "kind": kind,
                "path": symbol_path,
                "line": line,
                "language": language,
            }),
        ));
    }
    items.sort_by(|a, b| {
        let (left, right) = (
            a.1["path"].as_str().unwrap_or(""),
            b.1["path"].as_str().unwrap_or(""),
        );
        b.0.cmp(&a.0)
            .then_with(|| left.len().cmp(&right.len()))
            .then_with(|| left.cmp(right))
            .then_with(|| a.1["line"].as_i64().cmp(&b.1["line"].as_i64()))
    });
    items.truncate(limit.clamp(1, MAX_DEFINITION_LIMIT));
    Ok(items.into_iter().map(|(_, item)| item).collect())
}

#[derive(Deserialize)]
pub(crate) struct DefinitionQuery {
    #[serde(default)]
    name: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    limit: Option<usize>,
}

async fn definition_symbols(
    State(state): State<AppState>,
    Query(query): Query<DefinitionQuery>,
) -> Response<Body> {
    let limit = query.limit.unwrap_or(MAX_DEFINITIONS);
    match definitions(&state.database_path, &query.name, &query.path, limit) {
        Ok(items) => {
            // An empty answer is not an error: an unrefreshed index or a typo is
            // the common cause, so it is named instead of leaving a blank menu.
            let note = if items.is_empty() {
                "Nothing in the index declares that name — refresh the index or check the spelling."
            } else {
                ""
            };
            Json(json!({
                "ok": true,
                "name": query.name.trim(),
                "items": items,
                "note": note,
            }))
            .into_response()
        }
        Err(error) => json_error(StatusCode::BAD_REQUEST, error),
    }
}

/// How many symbols one file's outline lists: enough for a large module, still
/// one cheap query from the index.
pub(crate) const MAX_SYMBOLS: usize = 200;
/// The most one request may ask for; the index itself stops at 2000 per file.
const MAX_SYMBOL_LIMIT: usize = 2000;

/// The declarations of one indexed file, in source order. An outline is a
/// reading aid, so line order matters more than any ranking.
fn symbols_for(db: &FsPath, path: &str, limit: usize) -> Result<Vec<Value>, String> {
    let relative = path.trim();
    if relative.is_empty() {
        return Err("Name a file to list its symbols.".to_string());
    }
    let conn = open_db(db).map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT s.name, s.kind, s.line, f.language
             FROM code_index_symbols s JOIN code_index_files f ON f.path = s.path
             WHERE s.path = ?1
             ORDER BY s.line, s.name",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([relative], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    Ok(rows
        .flatten()
        .take(limit.clamp(1, MAX_SYMBOL_LIMIT))
        .map(|(name, kind, line, language)| {
            json!({
                "name": name,
                "kind": kind,
                "path": relative,
                "line": line,
                "language": language,
            })
        })
        .collect())
}

#[derive(Deserialize)]
pub(crate) struct SymbolsQuery {
    #[serde(default)]
    path: String,
    #[serde(default)]
    limit: Option<usize>,
}

async fn file_symbols(
    State(state): State<AppState>,
    Query(query): Query<SymbolsQuery>,
) -> Response<Body> {
    let limit = query.limit.unwrap_or(MAX_SYMBOLS);
    match symbols_for(&state.database_path, &query.path, limit) {
        Ok(items) => {
            // A file that is not indexed is an ordinary answer, not an error:
            // the outline just has nothing to show until the index sees it.
            let note = if items.is_empty() {
                "This file is not in the index — refresh the index or open an indexed file."
            } else {
                ""
            };
            Json(json!({
                "ok": true,
                "path": query.path.trim(),
                "items": items,
                "note": note,
            }))
            .into_response()
        }
        Err(error) => json_error(StatusCode::BAD_REQUEST, error),
    }
}

/// How many places one reference request answers with: a common name appears
/// hundreds of times, and a jump list is read rather than scrolled forever.
pub(crate) const MAX_REFERENCES: usize = 200;
/// The most one request may ask for.
const MAX_REFERENCE_LIMIT: usize = 500;
/// How much text one request may read from disk before it answers with what it
/// has. The index knows the files, so a scan is bounded without walking anew.
const MAX_REFERENCE_BYTES: usize = 32 * 1024 * 1024;

struct ReferenceScan {
    items: Vec<Value>,
    files: usize,
    bytes: usize,
    truncated: bool,
}

/// The identifier characters the editor uses, so `login` is not found inside
/// `login_again` here just because the editor would not complete it there.
fn is_name_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '$'
}

/// The first whole-word mention of `name` on one line, as its 1-based character
/// column and the trimmed line. One row per line keeps a list readable; the jump
/// lands on the line either way.
fn mention_in(line: &str, name: &str) -> Option<(usize, String)> {
    let mut from = 0;
    while let Some(offset) = line[from..].find(name) {
        let at = from + offset;
        let before = line[..at].chars().next_back();
        let after = line[at + name.len()..].chars().next();
        let bounded =
            !before.map(is_name_char).unwrap_or(false) && !after.map(is_name_char).unwrap_or(false);
        if bounded {
            let column = line[..at].chars().count() + 1;
            let snippet: String = line.trim().chars().take(160).collect();
            return Some((column, snippet));
        }
        from = at + name.len();
    }
    None
}

/// Every indexed file that mentions `name`, the buffer's own file first and then
/// by path and line. This reads text, so it finds mentions the symbol extractor
/// never recorded (a call, a field use, a comment) but knows nothing about
/// scope: a mention of the same spelling in another module is listed too.
fn references(
    db: &FsPath,
    root: &FsPath,
    name: &str,
    path: &str,
    limit: usize,
    budget: usize,
) -> Result<ReferenceScan, String> {
    let wanted = name.trim();
    if wanted.is_empty() {
        return Err("Name a symbol to find references for.".to_string());
    }
    let conn = open_db(db).map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT path, language FROM code_index_files")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|e| e.to_string())?;
    // The source file is read first, so a cap or a budget stops after it rather
    // than before the places the reader is most likely to want.
    let mut files: Vec<(String, String)> = rows.flatten().collect();
    files.sort_by(|a, b| {
        let left_here = !path.is_empty() && a.0 == path;
        let right_here = !path.is_empty() && b.0 == path;
        right_here.cmp(&left_here).then_with(|| a.0.cmp(&b.0))
    });
    let cap = limit.clamp(1, MAX_REFERENCE_LIMIT);
    let mut scan = ReferenceScan {
        items: Vec::new(),
        files: 0,
        bytes: 0,
        truncated: false,
    };
    for (relative, language) in files {
        if scan.items.len() >= cap {
            scan.truncated = true;
            break;
        }
        let Ok(text) = fs::read_to_string(root.join(&relative)) else {
            continue;
        };
        if scan.bytes + text.len() > budget {
            scan.truncated = true;
            break;
        }
        scan.files += 1;
        scan.bytes += text.len();
        for (index, line) in text.lines().enumerate() {
            let Some((column, snippet)) = mention_in(line, wanted) else {
                continue;
            };
            scan.items.push(json!({
                "name": wanted,
                "path": relative,
                "line": index + 1,
                "column": column,
                "snippet": snippet,
                "language": language,
            }));
            if scan.items.len() >= cap {
                scan.truncated = true;
                break;
            }
        }
    }
    Ok(scan)
}

#[derive(Deserialize)]
pub(crate) struct ReferencesQuery {
    #[serde(default)]
    name: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    limit: Option<usize>,
}

async fn find_references(
    State(state): State<AppState>,
    Query(query): Query<ReferencesQuery>,
) -> Response<Body> {
    let root = match state.workspace.root() {
        Ok(root) => root,
        Err(error) => return json_error(StatusCode::BAD_REQUEST, error.message().to_string()),
    };
    let limit = query.limit.unwrap_or(MAX_REFERENCES);
    match references(
        &state.database_path,
        &root,
        &query.name,
        &query.path,
        limit,
        MAX_REFERENCE_BYTES,
    ) {
        Ok(scan) => {
            let mut note = String::new();
            if scan.items.is_empty() {
                note.push_str(
                    "Nothing in the index mentions that name — refresh the index or check the spelling.",
                );
            } else if scan.truncated {
                note.push_str("The list stops at the first matches; try a rarer name.");
            }
            Json(json!({
                "ok": true,
                "name": query.name.trim(),
                "items": scan.items,
                "scanned": { "files": scan.files, "bytes": scan.bytes },
                "truncated": scan.truncated,
                "note": note,
            }))
            .into_response()
        }
        Err(error) => json_error(StatusCode::BAD_REQUEST, error),
    }
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/index", get(get_status))
        .route("/api/index/refresh", post(refresh_index))
        .route("/api/index/search", get(search_index))
        .route("/api/index/complete", get(complete_symbols))
        .route("/api/index/definition", get(definition_symbols))
        .route("/api/index/symbols", get(file_symbols))
        .route("/api/index/references", get(find_references))
        .route(
            "/api/index/semantic",
            get(crate::embeddings::semantic_endpoint),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn the_watcher_skips_build_folders_and_secret_files() {
        let root = std::env::temp_dir().join("studio-watch-root");
        let relative = |path: &str| watch_relative(&root, &root.join(path)).unwrap_or_default();
        assert_eq!(
            watch_relative(&root, &root.join("src/main.rs")).as_deref(),
            Some("src/main.rs")
        );
        assert_eq!(relative("target/debug/app.rs"), "");
        assert_eq!(relative("node_modules/pkg/index.js"), "");
        assert_eq!(relative(".git/HEAD"), "");
        assert_eq!(relative("apps/web/dist/bundle.js"), "");
        assert_eq!(relative("config/.env.local"), "");
        assert_eq!(relative("server.pem"), "");
        assert_eq!(watch_relative(&root, &root), None, "the folder itself");
        assert_eq!(
            watch_relative(&root, FsPath::new("/elsewhere/file.rs")),
            None,
            "an event outside the watched folder"
        );
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "free-ai-studio-index-test-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The database lives beside the indexed folder, never inside it: a SQLite
    /// file in the tree would be walked and skipped as binary, which is not
    /// what these tests are measuring.
    fn database(dir: &FsPath) -> PathBuf {
        let path = dir.with_extension("db");
        let _ = fs::remove_file(&path);
        initialize(&open_db(&path).unwrap()).unwrap();
        path
    }

    fn write(root: &FsPath, relative: &str, text: &str) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, text).unwrap();
    }

    #[test]
    fn symbols_are_found_per_language() {
        let rust = symbols_in(
            "rust",
            "pub fn open(path: &str) -> Self {}\nstruct Store;\n// fn not_this\n",
        );
        assert_eq!(
            rust,
            [
                Symbol {
                    line: 1,
                    kind: "fn".into(),
                    name: "open".into()
                },
                Symbol {
                    line: 2,
                    kind: "struct".into(),
                    name: "Store".into()
                },
            ]
        );
        let python = symbols_in("python", "async def fetch(url):\nclass Client:\n");
        assert_eq!(python.len(), 2);
        assert_eq!(python[0].name, "fetch");
        let ts = symbols_in(
            "typescript",
            "export function run() {}\nexport const helper = () => 1;\nconst answer = 42;\ninterface Options {}\n",
        );
        assert_eq!(
            ts.iter()
                .map(|symbol| symbol.name.as_str())
                .collect::<Vec<_>>(),
            ["run", "helper", "Options"]
        );
        assert!(symbols_in("markdown", "fn not_code()").is_empty());
    }

    #[test]
    fn secrets_build_folders_and_oversize_files_are_skipped() {
        let dir = scratch("skips");
        let db = database(&dir);
        write(&dir, "src/main.rs", "fn main() {}\n");
        write(&dir, ".env", "SECRET=1\n");
        write(&dir, "certs/server.pem", "-----BEGIN-----\n");
        write(&dir, "node_modules/dep/index.js", "function dep() {}\n");
        write(&dir, "secret/notes.txt", "nothing to see\n");
        write(&dir, "bin.dat", "\u{0}\u{1}\u{2}");
        let report = refresh(&db, &dir, &["secret".to_string()]).unwrap();
        assert_eq!(report.added, 1, "{report:?}");
        assert_eq!(report.files, 1);
        assert_eq!(report.skipped_secret, 2, "the .env and the .pem");
        assert!(report.skipped_excluded >= 1, "the excluded folder");
        assert_eq!(report.skipped_binary, 1);
        let hits = search(&db, "main").unwrap();
        assert!(hits.iter().all(|hit| hit["path"] != json!(".env")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_refresh_is_incremental() {
        let dir = scratch("incremental");
        let db = database(&dir);
        write(&dir, "a.rs", "fn alpha() {}\n");
        write(&dir, "b.py", "def beta():\n    pass\n");
        let first = refresh(&db, &dir, &[]).unwrap();
        assert_eq!((first.added, first.unchanged), (2, 0));
        assert_eq!(first.symbols, 2);
        let second = refresh(&db, &dir, &[]).unwrap();
        assert_eq!((second.added, second.updated, second.unchanged), (0, 0, 2));
        write(&dir, "a.rs", "fn gamma() {}\n");
        let third = refresh(&db, &dir, &[]).unwrap();
        assert_eq!((third.added, third.updated, third.unchanged), (0, 1, 1));
        let gamma = search(&db, "gamma").unwrap();
        assert_eq!(gamma.len(), 1, "{gamma:?}");
        assert!(
            search(&db, "alpha").unwrap().is_empty(),
            "the old symbol must be gone"
        );
        fs::remove_file(dir.join("b.py")).unwrap();
        let fourth = refresh(&db, &dir, &[]).unwrap();
        assert_eq!(fourth.removed, 1);
        assert!(search(&db, "beta").unwrap().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn search_ranks_names_above_paths_and_reports_the_line() {
        let dir = scratch("search");
        let db = database(&dir);
        write(&dir, "src/auth.rs", "fn login() {}\nfn logout() {}\n");
        write(&dir, "src/session.rs", "fn refresh_auth() {}\n");
        write(&dir, "src/other.rs", "fn unrelated() {}\n");
        refresh(&db, &dir, &[]).unwrap();
        let hits = search(&db, "login").unwrap();
        assert_eq!(hits[0]["path"], json!("src/auth.rs"));
        assert_eq!(hits[0]["line"], json!(1));
        assert_eq!(hits[0]["kind"], json!("fn"));
        let auth = search(&db, "auth").unwrap();
        assert!(auth.len() >= 2, "{auth:?}");
        assert!(search(&db, "unrelated").unwrap().len() == 1);
        assert!(search(&db, " ").is_err(), "an empty query is refused");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn status_reports_what_was_indexed() {
        let dir = scratch("status");
        let db = database(&dir);
        write(&dir, "main.go", "func main() {}\n");
        refresh(&db, &dir, &[]).unwrap();
        let status = status_json(&db, Some(dir.as_path()));
        assert_eq!(status["files"], json!(1));
        assert_eq!(status["symbols"], json!(1));
        assert_eq!(status["languages"][0]["language"], json!("go"));
        assert!(status["indexed_at"].as_f64().is_some());
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn retrieval_returns_the_matched_lines() {
        let dir = scratch("retrieve");
        let db = database(&dir);
        write(
            &dir,
            "src/auth.rs",
            "use std::fmt;\n\npub fn login(user: &str) -> bool {\n    !user.is_empty()\n}\n\nfn logout() {}\n",
        );
        write(&dir, "src/other.rs", "fn unrelated() {}\n");
        refresh(&db, &dir, &[]).unwrap();
        let snippets = retrieve(&dir, &db, "where is login handled?");
        assert_eq!(snippets.len(), 1, "{snippets:?}");
        assert_eq!(snippets[0].path, "src/auth.rs");
        assert_eq!(snippets[0].line, 3);
        assert_eq!(snippets[0].kind, "fn");
        assert_eq!(snippets[0].name, "login");
        assert!(snippets[0].excerpt.contains("pub fn login(user: &str)"));
        let block = prompt_block(&snippets).unwrap();
        assert!(block.contains("src/auth.rs:3 — fn login"), "{block}");
        assert!(block.contains("before relying on it"), "{block}");
        assert!(prompt_block(&[]).is_none());
        assert!(retrieve(&dir, &db, "what about the weather").is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn retrieval_keeps_one_snippet_per_file_and_reads_from_disk() {
        let dir = scratch("retrieve-dedupe");
        let db = database(&dir);
        write(
            &dir,
            "src/auth.rs",
            "fn login() {}\nfn logout() {}\nfn authenticate() {}\n",
        );
        refresh(&db, &dir, &[]).unwrap();
        let snippets = retrieve(&dir, &db, "auth login logout authenticate");
        assert_eq!(snippets.len(), 1, "one snippet per file: {snippets:?}");
        // The index still points at the old bytes; a deleted file must not be
        // quoted from memory.
        fs::remove_file(dir.join("src/auth.rs")).unwrap();
        assert!(retrieve(&dir, &db, "auth login").is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn completion_prefers_the_open_file_then_the_prefix() {
        let dir = scratch("complete");
        let db = database(&dir);
        write(
            &dir,
            "src/auth.rs",
            "pub fn login(user: &str) -> bool { true }\npub fn logout() {}\n",
        );
        write(
            &dir,
            "src/session.rs",
            "fn login() {}\nfn login_token() {}\n",
        );
        refresh(&db, &dir, &[]).unwrap();

        // `login` is declared twice; the copy in the buffer being edited wins,
        // and the same prefix from the other file picks that copy instead.
        let items = complete(&db, "log", "src/session.rs", MAX_COMPLETIONS).unwrap();
        assert_eq!(items[0]["name"], "login");
        assert_eq!(items[0]["path"], "src/session.rs");
        let items = complete(&db, "log", "src/auth.rs", MAX_COMPLETIONS).unwrap();
        assert_eq!(items[0]["path"], "src/auth.rs");
        // A name that starts with the prefix outranks one that only contains it.
        let items = complete(&db, "log", "", MAX_COMPLETIONS).unwrap();
        assert_eq!(items[0]["name"], "login", "{items:?}");

        // One character, or none, is refused rather than answered with the
        // whole index.
        assert!(complete(&db, "l", "", MAX_COMPLETIONS).is_err());
        assert!(complete(&db, "", "", MAX_COMPLETIONS).is_err());
        // A wildcard character is literal text: `%%` matches nothing, where a
        // pattern would match every symbol in the index.
        assert!(complete(&db, "%%", "", MAX_COMPLETIONS).unwrap().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn completion_caps_the_answer_and_clamps_what_it_is_asked_for() {
        let dir = scratch("complete-limit");
        let db = database(&dir);
        let mut text = String::new();
        for index in 0..30 {
            text.push_str(&format!("fn token_{index}() {{}}\n"));
        }
        write(&dir, "src/many.rs", &text);
        refresh(&db, &dir, &[]).unwrap();

        assert_eq!(
            complete(&db, "tok", "", MAX_COMPLETIONS).unwrap().len(),
            MAX_COMPLETIONS
        );
        // Under the hard cap every match is returned, and a zero ask is one
        // item rather than an empty popup that looks like a failure.
        assert_eq!(
            complete(&db, "tok", "", MAX_COMPLETION_LIMIT)
                .unwrap()
                .len(),
            30
        );
        assert_eq!(complete(&db, "tok", "", 0).unwrap().len(), 1);
        // Equal scores fall back to the shorter name, then the alphabet.
        let items = complete(&db, "tok", "", 2).unwrap();
        assert_eq!(items[0]["name"], "token_0");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn definition_matches_the_whole_name_and_prefers_the_open_file() {
        let dir = scratch("definition");
        let db = database(&dir);
        write(
            &dir,
            "src/auth.rs",
            "pub fn login(user: &str) -> bool { true }\npub fn login_token() {}\n",
        );
        write(&dir, "src/session.rs", "fn login() {}\nfn logout() {}\n");
        refresh(&db, &dir, &[]).unwrap();

        // Both declarations are named exactly `login`; the open file's copy wins
        // even though the other path is shorter.
        let items = definitions(&db, "login", "src/session.rs", MAX_DEFINITIONS).unwrap();
        assert_eq!(items.len(), 2, "{items:?}");
        assert_eq!(items[0]["path"], "src/session.rs");
        assert_eq!(items[0]["line"], 1);
        // `login_token` is a different symbol: a definition is not a prefix
        // search, so it is never offered.
        assert!(items.iter().all(|item| item["name"] == "login"));
        // With no buffer to prefer, the shorter path comes first.
        let items = definitions(&db, "login", "", MAX_DEFINITIONS).unwrap();
        assert_eq!(items[0]["path"], "src/auth.rs");
        // A name spelled differently is still found, and an unknown name is an
        // empty answer rather than an error.
        assert_eq!(
            definitions(&db, "LOGIN", "", MAX_DEFINITIONS)
                .unwrap()
                .len(),
            2
        );
        assert!(definitions(&db, "missing", "", MAX_DEFINITIONS)
            .unwrap()
            .is_empty());
        // Nothing to look up is refused.
        assert!(definitions(&db, "  ", "", MAX_DEFINITIONS).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn definition_caps_the_answer_and_clamps_what_it_is_asked_for() {
        let dir = scratch("definition-limit");
        let db = database(&dir);
        let mut text = String::new();
        for _ in 0..30 {
            text.push_str("fn dup() {}\n");
        }
        write(&dir, "src/many.rs", &text);
        refresh(&db, &dir, &[]).unwrap();

        assert_eq!(
            definitions(&db, "dup", "", MAX_DEFINITIONS).unwrap().len(),
            MAX_DEFINITIONS
        );
        assert_eq!(
            definitions(&db, "dup", "", MAX_DEFINITION_LIMIT)
                .unwrap()
                .len(),
            30
        );
        // A zero ask is one item rather than an empty menu that looks broken.
        assert_eq!(definitions(&db, "dup", "", 0).unwrap().len(), 1);
        // Equal scores in one file fall back to the earlier line.
        let items = definitions(&db, "dup", "", 2).unwrap();
        assert_eq!(items[0]["line"], 1);
        assert_eq!(items[1]["line"], 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_symbols_lists_one_file_in_source_order() {
        let dir = scratch("symbols");
        let db = database(&dir);
        write(
            &dir,
            "src/lib.rs",
            "pub struct Beta;\npub fn gamma() {}\npub fn alpha() {}\n",
        );
        write(&dir, "src/other.rs", "fn delta() {}\n");
        refresh(&db, &dir, &[]).unwrap();

        // Source order, not the alphabet: line 1, 2, 3.
        let items = symbols_for(&db, "src/lib.rs", MAX_SYMBOLS).unwrap();
        assert_eq!(items.len(), 3, "{items:?}");
        assert_eq!(items[0]["name"], "Beta");
        assert_eq!(items[0]["kind"], "struct");
        assert_eq!(items[1]["name"], "gamma");
        assert_eq!(items[1]["line"], 2);
        assert_eq!(items[2]["name"], "alpha");
        assert!(items.iter().all(|item| item["language"] == "rust"));
        assert!(items.iter().all(|item| item["path"] == "src/lib.rs"));

        // Another file's symbols are not mixed in, an unindexed path is an
        // empty answer rather than an error, and no path at all is refused.
        assert_eq!(
            symbols_for(&db, "src/other.rs", MAX_SYMBOLS).unwrap().len(),
            1
        );
        assert!(symbols_for(&db, "src/missing.rs", MAX_SYMBOLS)
            .unwrap()
            .is_empty());
        assert!(symbols_for(&db, "  ", MAX_SYMBOLS).is_err());

        // The cap keeps the start of the file, and a zero ask is one symbol.
        assert_eq!(symbols_for(&db, "src/lib.rs", 0).unwrap().len(), 1);
        let items = symbols_for(&db, "src/lib.rs", 2).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[1]["line"], 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn references_find_whole_words_and_report_columns() {
        let dir = scratch("references");
        let db = database(&dir);
        write(
            &dir,
            "src/auth.rs",
            "pub fn login() {}\npub fn login_again() {}\n",
        );
        write(
            &dir,
            "src/session.rs",
            "fn start() {\n    login();\n    login_again();\n}\n",
        );
        refresh(&db, &dir, &[]).unwrap();

        let scan = references(
            &db,
            &dir,
            "login",
            "src/session.rs",
            MAX_REFERENCES,
            MAX_REFERENCE_BYTES,
        )
        .unwrap();
        // `login_again` is a different word: one mention in the buffer, then the
        // declaration in the other file.
        assert_eq!(scan.items.len(), 2, "{:?}", scan.items);
        assert_eq!(scan.items[0]["path"], "src/session.rs");
        assert_eq!(scan.items[0]["line"], 2);
        assert_eq!(scan.items[0]["column"], 5);
        assert_eq!(scan.items[0]["snippet"], "login();");
        assert_eq!(scan.items[1]["path"], "src/auth.rs");
        assert_eq!(scan.items[1]["line"], 1);
        assert!(!scan.truncated);
        assert_eq!(scan.files, 2);
        assert!(scan.bytes > 0);

        // No name is refused; an unknown name is an empty scan, not an error.
        assert!(references(&db, &dir, "  ", "", MAX_REFERENCES, MAX_REFERENCE_BYTES).is_err());
        assert!(references(
            &db,
            &dir,
            "missing",
            "",
            MAX_REFERENCES,
            MAX_REFERENCE_BYTES
        )
        .unwrap()
        .items
        .is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn references_stop_at_the_cap_and_before_a_budget_they_cannot_afford() {
        let dir = scratch("references-limit");
        let db = database(&dir);
        let mut text = String::from("fn use_it() {\n");
        for _ in 0..30 {
            text.push_str("    dup();\n");
        }
        text.push_str("}\n");
        write(&dir, "src/many.rs", &text);
        refresh(&db, &dir, &[]).unwrap();

        let scan = references(&db, &dir, "dup", "", 5, MAX_REFERENCE_BYTES).unwrap();
        assert_eq!(scan.items.len(), 5);
        assert!(scan.truncated);
        // A budget smaller than the file stops before reading it at all.
        let scan = references(&db, &dir, "dup", "", MAX_REFERENCES, 10).unwrap();
        assert!(scan.items.is_empty());
        assert!(scan.truncated);
        assert_eq!(scan.files, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    /// Symbol names the index holds for one file, in a stable order.
    fn names_for(db: &FsPath, path: &str) -> Vec<String> {
        let conn = open_db(db).unwrap();
        let mut stmt = conn
            .prepare("SELECT name FROM code_index_symbols WHERE path=?1 ORDER BY name")
            .unwrap();
        let rows = stmt
            .query_map([path], |row| row.get::<_, String>(0))
            .unwrap();
        rows.flatten().collect()
    }

    #[test]
    fn a_saved_file_replaces_its_rows_without_touching_another_file() {
        let dir = scratch("refresh-path-save");
        let db = database(&dir);
        write(&dir, "src/a.rs", "pub fn before() {}\n");
        write(&dir, "src/b.rs", "pub fn untouched() {}\n");
        refresh(&db, &dir, &[]).unwrap();
        assert_eq!(names_for(&db, "src/a.rs"), vec!["before"]);

        write(&dir, "src/a.rs", "pub fn after() {}\n");
        refresh_path(&db, &dir, "src/a.rs", &[]).unwrap();

        // The changed file answers with its new declaration, never both.
        assert_eq!(names_for(&db, "src/a.rs"), vec!["after"]);
        assert_eq!(names_for(&db, "src/b.rs"), vec!["untouched"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_deleted_file_and_its_folder_leave_the_index() {
        let dir = scratch("refresh-path-delete");
        let db = database(&dir);
        write(&dir, "src/keep.rs", "pub fn keep() {}\n");
        write(&dir, "src/gone/one.rs", "pub fn one() {}\n");
        write(&dir, "src/gone/two.rs", "pub fn two() {}\n");
        refresh(&db, &dir, &[]).unwrap();

        fs::remove_file(dir.join("src/keep.rs")).unwrap();
        refresh_path(&db, &dir, "src/keep.rs", &[]).unwrap();
        assert!(names_for(&db, "src/keep.rs").is_empty());

        fs::remove_dir_all(dir.join("src/gone")).unwrap();
        refresh_path(&db, &dir, "src/gone", &[]).unwrap();
        assert!(names_for(&db, "src/gone/one.rs").is_empty());
        assert!(names_for(&db, "src/gone/two.rs").is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_privacy_exclusion_drops_rows_a_file_already_had() {
        let dir = scratch("refresh-path-excluded");
        let db = database(&dir);
        write(&dir, "config/keys.rs", "pub fn secret() {}\n");
        refresh(&db, &dir, &[]).unwrap();
        assert_eq!(names_for(&db, "config/keys.rs"), vec!["secret"]);

        refresh_path(&db, &dir, "config/keys.rs", &["config".to_string()]).unwrap();

        // An exclusion is a promise the index stops quoting the file.
        assert!(names_for(&db, "config/keys.rs").is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_small_cap_keeps_test_and_source_files_and_reports_what_it_dropped() {
        // Ranking is what guarantees this; assert it directly as well as through
        // a capped walk.
        assert_eq!(
            candidate_rank("app/static/tests/quality.test.js", "quality.test.js"),
            0,
            "a test file outranks everything"
        );
        assert_eq!(candidate_rank("app/src/main.rs", "main.rs"), 1);
        assert_eq!(candidate_rank("README.md", "README.md"), 2);
        assert_eq!(candidate_rank("assets/logo.svg", "logo.svg"), 3);

        let dir = scratch("priority-cap");
        let db = database(&dir);
        write(
            &dir,
            "app/static/tests/ui.test.js",
            "function uiTest() {}\n",
        );
        write(&dir, "app/src/main.rs", "pub fn start() {}\n");
        for index in 0..120 {
            write(
                &dir,
                &format!("assets/icon-{index}.svg"),
                "<svg><path d=\"M0 0\"/></svg>\n",
            );
        }
        // MIN_MAX_FILES is the floor, so a cap of 100 across 122 files leaves
        // 100 rows: the test, the source file, and 98 assets.
        let report = refresh_limited(&db, &dir, &[], 100).unwrap();
        assert!(report.truncated, "{report:?}");
        assert_eq!(report.files, 100, "{report:?}");
        assert_eq!(
            names_for(&db, "app/static/tests/ui.test.js"),
            vec!["uiTest"]
        );
        assert_eq!(names_for(&db, "app/src/main.rs"), vec!["start"]);

        // The cap is recorded, with the kind of file that was left out, so a
        // reader can tell a capped index from a complete one.
        assert_eq!(meta_for(&db, "truncated").as_deref(), Some("1"));
        assert_eq!(meta_for(&db, "max_files").as_deref(), Some("100"));
        assert_eq!(meta_for(&db, "truncated_rank").as_deref(), Some("3"));
        let _ = fs::remove_dir_all(&dir);
    }

    fn meta_for(db: &FsPath, key: &str) -> Option<String> {
        open_db(db)
            .ok()?
            .query_row(
                "SELECT value FROM code_index_meta WHERE key=?1",
                [key],
                |row| row.get::<_, String>(0),
            )
            .ok()
    }
}
