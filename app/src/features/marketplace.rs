//! Phase 25: the local-first ecosystem marketplace.
//!
//! One registry over the resources Studio already knows how to use: extension
//! folders, `SKILL.md` packages, workflow documents, declarative themes and
//! project templates. Nothing here invents a second plugin manager: an install
//! calls the same validator and installer as the Extensions, Skills and
//! Workflows panels.
//!
//! The registry is SQLite, in the existing database, and works with no network.
//! Built-in resources are seeded from the files shipped beside the binary. Local
//! publishers can submit a resource with a local publisher token; an
//! administrator token, configured outside the UI, is required to approve,
//! suspend or moderate. Neither token is shipped in the frontend, so hiding a
//! button is never what protects those operations.
//!
//! Trust is described, never asserted: `securityStatus` starts at
//! `manifest-validated` and is never presented as a safety guarantee. Ratings
//! and install counts are aggregates of rows in this database; an empty registry
//! shows zero, not an invented number.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::AppState;

const MAX_PAGE_SIZE: usize = 48;
const MAX_PACKAGE_FILES: usize = 500;
const MAX_PACKAGE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_TEMPLATE_FILES: usize = 200;
const MAX_TEMPLATE_BYTES: usize = 2 * 1024 * 1024;
const MAX_TEXT_CHARS: usize = 20_000;
const PUBLISHER_TOKEN_HEADER: &str = "x-saarthi-publisher-token";
const ADMIN_TOKEN_HEADER: &str = "x-saarthi-marketplace-admin";
const ADMIN_TOKEN_ENV: &str = "FREE_AI_STUDIO_MARKETPLACE_ADMIN";
const SKILL_PERMISSIONS: &[&str] = &[
    "filesystem.read",
    "filesystem.write",
    "terminal",
    "network",
    "repository",
];
const RESOURCE_KINDS: &[&str] = &[
    "extension",
    "agent",
    "skill",
    "mcp",
    "theme",
    "template",
    "workflow",
    "tool",
];
const PLATFORMS: &[&str] = &["linux", "windows", "macos", "android"];
const THEME_TOKENS: &[&str] = &[
    "--bg",
    "--bg-soft",
    "--panel",
    "--surface",
    "--surface-2",
    "--surface-3",
    "--line",
    "--line-soft",
    "--line-strong",
    "--text",
    "--text-strong",
    "--dim",
    "--mute",
    "--faint",
    "--accent",
    "--accent-hover",
    "--accent-soft",
    "--accent-border",
    "--accent-ring",
    "--accent-shadow",
    "--accent-ink",
    "--brand-grad",
    "--ok",
    "--ok-soft",
    "--ok-border",
    "--ok-ink",
    "--danger",
    "--danger-soft",
    "--danger-border",
    "--danger-ink",
    "--warn",
    "--info",
    "--code-bg",
    "--code-ink",
];

/// Create the marketplace tables and indexes. Called from `apply_schema`, where
/// every other module creates its own tables, so there is no second migration
/// mechanism. `IF NOT EXISTS` makes the call idempotent on every boot.
pub(crate) fn initialize(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS marketplace_resources (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            name TEXT NOT NULL,
            summary TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT '',
            documentation TEXT NOT NULL DEFAULT '',
            author TEXT NOT NULL DEFAULT '',
            publisher TEXT NOT NULL DEFAULT '',
            publisher_verified INTEGER NOT NULL DEFAULT 0,
            category TEXT NOT NULL DEFAULT '',
            tags TEXT NOT NULL DEFAULT '[]',
            version TEXT NOT NULL,
            min_studio TEXT NOT NULL DEFAULT '',
            max_studio TEXT NOT NULL DEFAULT '',
            platforms TEXT NOT NULL DEFAULT '[]',
            permissions TEXT NOT NULL DEFAULT '[]',
            dependencies TEXT NOT NULL DEFAULT '[]',
            source TEXT NOT NULL DEFAULT '',
            install_id TEXT NOT NULL,
            builtin INTEGER NOT NULL DEFAULT 0,
            manifest TEXT NOT NULL DEFAULT '{}',
            screenshots TEXT NOT NULL DEFAULT '[]',
            license TEXT NOT NULL DEFAULT '',
            repository TEXT NOT NULL DEFAULT '',
            featured INTEGER NOT NULL DEFAULT 0,
            deprecated INTEGER NOT NULL DEFAULT 0,
            security_status TEXT NOT NULL DEFAULT 'unreviewed',
            status TEXT NOT NULL DEFAULT 'draft',
            installs INTEGER NOT NULL DEFAULT 0,
            created_at REAL NOT NULL,
            updated_at REAL NOT NULL
        );
        CREATE INDEX IF NOT EXISTS marketplace_resources_listing
            ON marketplace_resources(status, kind, category, updated_at);
        CREATE INDEX IF NOT EXISTS marketplace_resources_publisher
            ON marketplace_resources(publisher, status);
        CREATE TABLE IF NOT EXISTS marketplace_versions (
            resource_id TEXT NOT NULL,
            version TEXT NOT NULL,
            notes TEXT NOT NULL DEFAULT '',
            source TEXT NOT NULL DEFAULT '',
            manifest TEXT NOT NULL DEFAULT '{}',
            integrity TEXT NOT NULL DEFAULT '',
            min_studio TEXT NOT NULL DEFAULT '',
            max_studio TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'published',
            created_at REAL NOT NULL,
            PRIMARY KEY(resource_id, version)
        );
        CREATE TABLE IF NOT EXISTS marketplace_publishers (
            name TEXT PRIMARY KEY,
            display_name TEXT NOT NULL,
            bio TEXT NOT NULL DEFAULT '',
            website TEXT NOT NULL DEFAULT '',
            token_hash TEXT NOT NULL,
            verified INTEGER NOT NULL DEFAULT 0,
            suspended INTEGER NOT NULL DEFAULT 0,
            created_at REAL NOT NULL
        );
        CREATE TABLE IF NOT EXISTS marketplace_submissions (
            id TEXT PRIMARY KEY,
            resource_id TEXT NOT NULL,
            version TEXT NOT NULL,
            publisher TEXT NOT NULL,
            status TEXT NOT NULL,
            validation TEXT NOT NULL DEFAULT '{}',
            review_note TEXT NOT NULL DEFAULT '',
            created_at REAL NOT NULL,
            updated_at REAL NOT NULL
        );
        CREATE INDEX IF NOT EXISTS marketplace_submissions_publisher
            ON marketplace_submissions(publisher, created_at);
        CREATE TABLE IF NOT EXISTS marketplace_reviews (
            id TEXT PRIMARY KEY,
            resource_id TEXT NOT NULL,
            profile TEXT NOT NULL DEFAULT 'local',
            rating INTEGER NOT NULL,
            title TEXT NOT NULL DEFAULT '',
            body TEXT NOT NULL DEFAULT '',
            verified INTEGER NOT NULL DEFAULT 0,
            status TEXT NOT NULL DEFAULT 'visible',
            publisher_response TEXT NOT NULL DEFAULT '',
            response_at REAL,
            created_at REAL NOT NULL,
            updated_at REAL NOT NULL,
            UNIQUE(resource_id, profile)
        );
        CREATE INDEX IF NOT EXISTS marketplace_reviews_resource
            ON marketplace_reviews(resource_id, status);
        CREATE TABLE IF NOT EXISTS marketplace_reports (
            id TEXT PRIMARY KEY,
            resource_id TEXT NOT NULL,
            review_id TEXT NOT NULL DEFAULT '',
            reason TEXT NOT NULL,
            details TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'open',
            created_at REAL NOT NULL,
            resolved_at REAL
        );
        CREATE TABLE IF NOT EXISTS marketplace_installs (
            resource_id TEXT PRIMARY KEY,
            version TEXT NOT NULL,
            install_id TEXT NOT NULL,
            path TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'installed',
            installed_at REAL NOT NULL,
            removed_at REAL
        );
        CREATE TABLE IF NOT EXISTS marketplace_install_history (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            resource_id TEXT NOT NULL,
            version TEXT NOT NULL,
            action TEXT NOT NULL,
            outcome TEXT NOT NULL,
            detail TEXT NOT NULL DEFAULT '',
            created_at REAL NOT NULL
        );
        CREATE INDEX IF NOT EXISTS marketplace_history_resource
            ON marketplace_install_history(resource_id, created_at);
        CREATE TABLE IF NOT EXISTS marketplace_audit (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            action TEXT NOT NULL,
            actor TEXT NOT NULL,
            resource_id TEXT NOT NULL DEFAULT '',
            detail TEXT NOT NULL DEFAULT '',
            created_at REAL NOT NULL
        );
        CREATE INDEX IF NOT EXISTS marketplace_audit_created
            ON marketplace_audit(created_at);",
    )
    .map_err(|error| format!("marketplace tables: {error}"))?;
    seed_builtins(conn)
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64())
        .unwrap_or(0.0)
}

fn seed_builtins(conn: &Connection) -> Result<(), String> {
    let created = now();
    let skills = [
        (
            "skill-code-review",
            "code-review",
            "Code Review",
            "Review code for correctness, security problems and readability, then propose a concrete fix.",
            "Skills",
        ),
        (
            "skill-debug",
            "debug",
            "Debug a Failure",
            "Trace an error from its message to the most likely cause and give the fix.",
            "Skills",
        ),
        (
            "skill-tests",
            "tests",
            "Write Focused Tests",
            "Write tests for edge cases and failure paths using the project's own framework.",
            "Skills",
        ),
    ];
    for (id, install_id, name, summary, category) in skills {
        let manifest = json!({
            "format": "sarthi.skill",
            "skill": install_id,
            "entry": "SKILL.md",
        });
        insert_builtin(
            conn,
            id,
            "skill",
            name,
            summary,
            category,
            "1.0.0",
            &format!("skills/{install_id}"),
            install_id,
            &manifest,
            created,
        )?;
    }

    insert_builtin(
        conn,
        "extension-hello-panel",
        "extension",
        "Hello Panel",
        "A read-only example extension panel, and the smallest complete extension package.",
        "Extensions",
        "1.0.0",
        "marketplace/hello-panel",
        "hello-panel",
        &json!({
            "format": "sarthi.extension",
            "entry": "panel.html",
            "example": true,
        }),
        created,
    )?;

    let themes = [
        (
            "theme-ember",
            "ember",
            "Ember",
            "Warm terracotta accents on Studio's dark canvas.",
            "Themes",
            json!({
                "--accent": "#d97757",
                "--accent-hover": "#e68d6f",
                "--accent-soft": "rgba(217, 119, 87, 0.16)",
                "--accent-border": "rgba(217, 119, 87, 0.36)",
                "--accent-ring": "rgba(217, 119, 87, 0.14)",
                "--accent-shadow": "rgba(217, 119, 87, 0.22)",
                "--accent-ink": "#1b0c06",
                "--brand-grad": "#e0a87e",
            }),
        ),
        (
            "theme-sage",
            "sage",
            "Sage",
            "Soft green accents for long reading sessions.",
            "Themes",
            json!({
                "--accent": "#6fae8d",
                "--accent-hover": "#84c2a1",
                "--accent-soft": "rgba(111, 174, 141, 0.16)",
                "--accent-border": "rgba(111, 174, 141, 0.36)",
                "--accent-ring": "rgba(111, 174, 141, 0.14)",
                "--accent-shadow": "rgba(111, 174, 141, 0.22)",
                "--accent-ink": "#06130c",
                "--ok": "#6fae8d",
            }),
        ),
    ];
    for (id, install_id, name, summary, category, tokens) in themes {
        let manifest = json!({
            "format": "sarthi.theme",
            "mode": "dark",
            "tokens": tokens,
        });
        insert_builtin(
            conn, id, "theme", name, summary, category, "1.0.0", "", install_id, &manifest, created,
        )?;
    }

    for template in builtin_templates() {
        insert_builtin(
            conn,
            &format!("template-{}", template.id),
            "template",
            template.name,
            template.summary,
            "Templates",
            "1.0.0",
            "",
            template.id,
            &template.manifest(),
            created,
        )?;
    }

    insert_builtin(
        conn,
        "workflow-review-diff",
        "workflow",
        "Review the Current Diff",
        "A reusable review prompt that reads the working diff and reports correctness and security risks.",
        "Workflows",
        "1.0.0",
        "",
        "review-diff",
        &json!({
            "format": "sarthi.workflow",
            "workflow": {
                "name": "Review the current diff",
                "prompt": "Review the current working-tree diff. Report correctness bugs first, then security problems, then readability. Give a concrete patch for each real issue and say which command verifies the fix.",
                "nodes": []
            }
        }),
        created,
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn insert_builtin(
    conn: &Connection,
    id: &str,
    kind: &str,
    name: &str,
    summary: &str,
    category: &str,
    version: &str,
    source: &str,
    install_id: &str,
    manifest: &Value,
    created: f64,
) -> Result<(), String> {
    let inserted = conn
        .execute(
            "INSERT OR IGNORE INTO marketplace_resources
             (id, kind, name, summary, description, documentation, author, publisher,
              publisher_verified, category, tags, version, min_studio, max_studio,
              platforms, permissions, dependencies, source, install_id, builtin, manifest,
              screenshots, license, repository, featured, deprecated, security_status,
              status, installs, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5, 'Sarthi Studio', 'sarthi', 1, ?6, '[]',
                     ?7, '', '', '[]', '[]', '[]', ?8, ?9, 1, ?10, '[]', 'MIT', '', 1, 0,
                     'builtin', 'published', 0, ?11, ?11)",
            params![
                id,
                kind,
                name,
                summary,
                format!(
                    "{summary}\n\nThis resource ships with this build of Saarthi Studio. Its package is read from the installed application, and installing it copies or generates real files in your workspace."
                ),
                category,
                version,
                source,
                install_id,
                manifest.to_string(),
                created
            ],
        )
        .map_err(|error| format!("seed {id}: {error}"))?;
    if inserted > 0 {
        conn.execute(
            "INSERT OR IGNORE INTO marketplace_versions
             (resource_id, version, notes, source, manifest, integrity, min_studio, max_studio,
              status, created_at)
             VALUES (?1, ?2, 'Ships with Saarthi Studio.', ?3, ?4, '', '', '', 'published', ?5)",
            params![id, version, source, manifest.to_string(), created],
        )
        .map_err(|error| format!("seed version {id}: {error}"))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Shared data

#[derive(Clone)]
struct Resource {
    id: String,
    kind: String,
    name: String,
    summary: String,
    description: String,
    documentation: String,
    author: String,
    publisher: String,
    publisher_verified: bool,
    category: String,
    tags: Vec<String>,
    version: String,
    min_studio: String,
    max_studio: String,
    platforms: Vec<String>,
    permissions: Vec<String>,
    dependencies: Vec<String>,
    source: String,
    install_id: String,
    builtin: bool,
    manifest: Value,
    screenshots: Vec<String>,
    license: String,
    repository: String,
    featured: bool,
    deprecated: bool,
    security_status: String,
    status: String,
    installs: i64,
    created_at: f64,
    updated_at: f64,
}

const RESOURCE_COLUMNS: &str = "id, kind, name, summary, description, documentation, author, publisher, publisher_verified, category, tags, version, min_studio, max_studio, platforms, permissions, dependencies, source, install_id, builtin, manifest, screenshots, license, repository, featured, deprecated, security_status, status, installs, created_at, updated_at";

impl Resource {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            kind: row.get(1)?,
            name: row.get(2)?,
            summary: row.get(3)?,
            description: row.get(4)?,
            documentation: row.get(5)?,
            author: row.get(6)?,
            publisher: row.get(7)?,
            publisher_verified: row.get::<_, i64>(8)? != 0,
            category: row.get(9)?,
            tags: string_array(&row.get::<_, String>(10)?),
            version: row.get(11)?,
            min_studio: row.get(12)?,
            max_studio: row.get(13)?,
            platforms: string_array(&row.get::<_, String>(14)?),
            permissions: string_array(&row.get::<_, String>(15)?),
            dependencies: string_array(&row.get::<_, String>(16)?),
            source: row.get(17)?,
            install_id: row.get(18)?,
            builtin: row.get::<_, i64>(19)? != 0,
            manifest: json_value(&row.get::<_, String>(20)?),
            screenshots: string_array(&row.get::<_, String>(21)?),
            license: row.get(22)?,
            repository: row.get(23)?,
            featured: row.get::<_, i64>(24)? != 0,
            deprecated: row.get::<_, i64>(25)? != 0,
            security_status: row.get(26)?,
            status: row.get(27)?,
            installs: row.get(28)?,
            created_at: row.get(29)?,
            updated_at: row.get(30)?,
        })
    }
}

#[derive(Clone)]
struct InstallRow {
    resource_id: String,
    version: String,
    install_id: String,
    path: String,
    installed_at: f64,
}

impl InstallRow {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            resource_id: row.get(0)?,
            version: row.get(1)?,
            install_id: row.get(2)?,
            path: row.get(3)?,
            installed_at: row.get(4)?,
        })
    }
}

struct VersionRow {
    version: String,
    source: String,
    manifest: Value,
    integrity: String,
    min_studio: String,
    max_studio: String,
    status: String,
}

fn string_array(text: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(text).unwrap_or_default()
}

fn json_value(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|_| json!({}))
}

fn ok(value: Value) -> Response {
    Json(value).into_response()
}

fn bad(message: impl Into<String>) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "ok": false, "error": message.into() })),
    )
        .into_response()
}

fn conflict(message: impl Into<String>) -> Response {
    (
        StatusCode::CONFLICT,
        Json(json!({ "ok": false, "error": message.into() })),
    )
        .into_response()
}

fn not_found(message: impl Into<String>) -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "ok": false, "error": message.into() })),
    )
        .into_response()
}

fn forbidden(message: impl Into<String>) -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({ "ok": false, "error": message.into() })),
    )
        .into_response()
}

fn server_error(message: impl std::fmt::Display) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "ok": false, "error": message.to_string() })),
    )
        .into_response()
}

fn raw_query(params: &HashMap<String, String>, key: &str) -> String {
    params
        .get(key)
        .map(|value| value.trim().to_string())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Routes

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/marketplace", get(home))
        .route("/api/marketplace/resources", get(list))
        .route("/api/marketplace/categories", get(categories))
        .route("/api/marketplace/suggestions", get(suggestions))
        .route("/api/marketplace/recommendations", get(recommendations))
        .route("/api/marketplace/resources/:id", get(detail))
        .route("/api/marketplace/resources/:id/versions", get(versions))
        .route("/api/marketplace/resources/:id/install", post(install))
        .route("/api/marketplace/resources/:id/uninstall", post(uninstall))
        .route("/api/marketplace/resources/:id/update", post(update))
        .route("/api/marketplace/resources/:id/rollback", post(rollback))
        .route("/api/marketplace/resources/:id/reviews", post(write_review))
        .route("/api/marketplace/resources/:id/reports", post(report))
        .route("/api/marketplace/installed", get(installed))
        .route("/api/marketplace/history", get(history))
        .route("/api/marketplace/themes/active", get(active_theme))
        .route("/api/marketplace/themes/reset", post(reset_theme))
        .route("/api/marketplace/themes/:id/activate", post(activate_theme))
        .route("/api/marketplace/publishers", get(list_publishers))
        .route(
            "/api/marketplace/publisher/register",
            post(register_publisher),
        )
        .route(
            "/api/marketplace/publisher/submissions",
            get(my_submissions),
        )
        .route("/api/marketplace/submissions", post(submit))
        .route(
            "/api/marketplace/submissions/:id/submit",
            post(request_review),
        )
        .route(
            "/api/marketplace/submissions/:id/approve",
            post(approve_submission),
        )
        .route(
            "/api/marketplace/submissions/:id/reject",
            post(reject_submission),
        )
        .route("/api/marketplace/admin/reports", get(admin_reports))
        .route(
            "/api/marketplace/admin/reports/:id/resolve",
            post(resolve_report),
        )
        .route(
            "/api/marketplace/admin/reviews/:id/moderate",
            post(moderate_review),
        )
        .route(
            "/api/marketplace/admin/resources/:id/suspend",
            post(suspend_resource),
        )
        .route("/api/marketplace/admin/audit", get(admin_audit))
        .route("/api/marketplace/reviews/:id/respond", post(respond_review))
        .route(
            "/api/marketplace/admin/publishers/:name/state",
            post(set_publisher_state),
        )
}

// ---------------------------------------------------------------------------
// Catalog reads

fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn normalize_kind(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "extensions" | "plugins" | "plugin" => "extension",
        "agents" => "agent",
        "skills" => "skill",
        "mcps" | "mcp-servers" | "mcp_servers" => "mcp",
        "themes" => "theme",
        "templates" => "template",
        "workflows" => "workflow",
        "tools" => "tool",
        other => other,
    }
    .to_string()
}

fn platform_name() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        "android" => "android",
        _ => "linux",
    }
}

fn version_tuple(value: &str) -> Option<(u64, u64, u64)> {
    let parts: Vec<&str> = value.trim().split('.').collect();
    if parts.len() != 3 {
        return None;
    }
    Some((
        parts[0].parse().ok()?,
        parts[1].parse().ok()?,
        parts[2].parse().ok()?,
    ))
}

fn newer(a: &str, b: &str) -> bool {
    matches!((version_tuple(a), version_tuple(b)), (Some(a), Some(b)) if a > b)
}

fn compatibility(resource: &Resource) -> Value {
    let mut reasons = Vec::new();
    if !resource.min_studio.trim().is_empty() {
        if version_tuple(&resource.min_studio).is_none() {
            reasons.push(format!(
                "The declared minimum Studio version {} is not a version.",
                resource.min_studio
            ));
        } else if newer(&resource.min_studio, current_version()) {
            reasons.push(format!(
                "Needs Saarthi Studio {} or newer; this build is {}.",
                resource.min_studio,
                current_version()
            ));
        }
    }
    if !resource.max_studio.trim().is_empty() {
        if version_tuple(&resource.max_studio).is_none() {
            reasons.push(format!(
                "The declared maximum Studio version {} is not a version.",
                resource.max_studio
            ));
        } else if newer(current_version(), &resource.max_studio) {
            reasons.push(format!(
                "Supports Saarthi Studio up to {}; this build is {}.",
                resource.max_studio,
                current_version()
            ));
        }
    }
    if !resource.platforms.is_empty()
        && !resource
            .platforms
            .iter()
            .any(|item| item == "all" || item == platform_name())
    {
        reasons.push(format!(
            "This resource does not support {}; it lists {}.",
            platform_name(),
            resource.platforms.join(", ")
        ));
    }
    json!({
        "compatible": reasons.is_empty(),
        "reasons": reasons,
        "platform": platform_name(),
        "studioVersion": current_version(),
    })
}

#[derive(Clone, Copy, Default)]
struct RatingSummary {
    average: f64,
    count: i64,
}

fn ratings(conn: &Connection) -> Result<HashMap<String, RatingSummary>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT resource_id, AVG(rating), COUNT(*) FROM marketplace_reviews
             WHERE status='visible' GROUP BY resource_id",
        )
        .map_err(|error| error.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                RatingSummary {
                    average: row.get(1)?,
                    count: row.get(2)?,
                },
            ))
        })
        .map_err(|error| error.to_string())?;
    let mut map = HashMap::new();
    for row in rows {
        let (id, summary) = row.map_err(|error| error.to_string())?;
        map.insert(id, summary);
    }
    Ok(map)
}

fn installs(conn: &Connection) -> Result<HashMap<String, InstallRow>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT resource_id, version, install_id, path, installed_at
             FROM marketplace_installs WHERE status='installed'",
        )
        .map_err(|error| error.to_string())?;
    let rows = stmt
        .query_map([], InstallRow::from_row)
        .map_err(|error| error.to_string())?;
    let mut map = HashMap::new();
    for row in rows {
        let install = row.map_err(|error| error.to_string())?;
        map.insert(install.resource_id.clone(), install);
    }
    Ok(map)
}

fn all_published(conn: &Connection) -> Result<Vec<Resource>, String> {
    let sql =
        format!("SELECT {RESOURCE_COLUMNS} FROM marketplace_resources WHERE status='published'");
    let mut stmt = conn.prepare(&sql).map_err(|error| error.to_string())?;
    let rows = stmt
        .query_map([], Resource::from_row)
        .map_err(|error| error.to_string())?;
    let mut resources = Vec::new();
    for row in rows {
        resources.push(row.map_err(|error| error.to_string())?);
    }
    Ok(resources)
}

fn find_resource(conn: &Connection, id: &str) -> Result<Option<Resource>, String> {
    let sql = format!("SELECT {RESOURCE_COLUMNS} FROM marketplace_resources WHERE id=?1");
    let mut stmt = conn.prepare(&sql).map_err(|error| error.to_string())?;
    stmt.query_row([id], Resource::from_row)
        .optional()
        .map_err(|error| error.to_string())
}

fn resource_json(
    resource: &Resource,
    installs: &HashMap<String, InstallRow>,
    ratings: &HashMap<String, RatingSummary>,
) -> Value {
    let installed = installs.get(&resource.id);
    let rating = ratings.get(&resource.id).copied().unwrap_or_default();
    let compatibility = compatibility(resource);
    let update = installed
        .map(|install| newer(&resource.version, &install.version))
        .unwrap_or(false);
    json!({
        "id": resource.id,
        "kind": resource.kind,
        "name": resource.name,
        "summary": resource.summary,
        "description": resource.description,
        "documentation": resource.documentation,
        "author": resource.author,
        "publisher": resource.publisher,
        "publisherVerified": resource.publisher_verified,
        "category": resource.category,
        "tags": resource.tags,
        "version": resource.version,
        "minStudio": resource.min_studio,
        "maxStudio": resource.max_studio,
        "platforms": resource.platforms,
        "permissions": resource.permissions,
        "dependencies": resource.dependencies,
        "builtin": resource.builtin,
        "manifest": resource.manifest,
        "screenshots": resource.screenshots,
        "license": resource.license,
        "repository": resource.repository,
        "featured": resource.featured,
        "deprecated": resource.deprecated,
        "securityStatus": resource.security_status,
        "status": resource.status,
        "installs": resource.installs,
        "createdAt": resource.created_at,
        "updatedAt": resource.updated_at,
        "rating": {
            "average": (rating.average * 100.0).round() / 100.0,
            "count": rating.count,
        },
        "installed": installed.is_some(),
        "installedVersion": installed.map(|install| install.version.clone()),
        "updateAvailable": update,
        "compatibility": compatibility,
    })
}

pub(crate) async fn home(State(state): State<AppState>) -> Response {
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let resources = match all_published(&conn) {
        Ok(resources) => resources,
        Err(error) => return server_error(error),
    };
    let install_map = installs(&conn).unwrap_or_default();
    let rating_map = ratings(&conn).unwrap_or_default();
    let mut featured: Vec<&Resource> = resources.iter().filter(|item| item.featured).collect();
    featured.sort_by(|a, b| b.updated_at.total_cmp(&a.updated_at));
    let mut recent = resources.clone();
    recent.sort_by(|a, b| b.updated_at.total_cmp(&a.updated_at));
    let mut popular = resources.clone();
    popular.sort_by(|a, b| {
        b.installs
            .cmp(&a.installs)
            .then_with(|| b.updated_at.total_cmp(&a.updated_at))
    });
    let mut category_counts: BTreeMap<String, i64> = BTreeMap::new();
    for resource in &resources {
        *category_counts
            .entry(resource.category.clone())
            .or_insert(0) += 1;
    }
    let categories = category_counts
        .into_iter()
        .map(|(name, count)| json!({ "name": name, "count": count }))
        .collect::<Vec<_>>();
    let updates = install_map
        .values()
        .filter(|install| {
            resources
                .iter()
                .find(|resource| resource.id == install.resource_id)
                .is_some_and(|resource| newer(&resource.version, &install.version))
        })
        .count();
    ok(json!({
        "ok": true,
        "featured": featured.into_iter().take(6).map(|item| resource_json(item, &install_map, &rating_map)).collect::<Vec<_>>(),
        "recent": recent.iter().take(8).map(|item| resource_json(item, &install_map, &rating_map)).collect::<Vec<_>>(),
        "popular": popular.iter().take(6).map(|item| resource_json(item, &install_map, &rating_map)).collect::<Vec<_>>(),
        "categories": categories,
        "kinds": RESOURCE_KINDS,
        "stats": {
            "published": resources.len(),
            "installed": install_map.len(),
            "updates": updates,
        },
        "offline": true,
        "registry": "local",
    }))
}

pub(crate) async fn list(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let resources = match all_published(&conn) {
        Ok(resources) => resources,
        Err(error) => return server_error(error),
    };
    let install_map = installs(&conn).unwrap_or_default();
    let rating_map = ratings(&conn).unwrap_or_default();
    let kind = normalize_kind(&raw_query(&query, "kind"));
    let category = raw_query(&query, "category").to_ascii_lowercase();
    let needle = raw_query(&query, "q").to_ascii_lowercase();
    let compatible_only = raw_query(&query, "compatible") == "true";
    let installed_only = raw_query(&query, "installed") == "true";
    let updates_only = raw_query(&query, "updates") == "true";
    let featured_only = raw_query(&query, "featured") == "true";
    let min_rating = raw_query(&query, "rating").parse::<f64>().unwrap_or(0.0);
    let mut filtered: Vec<Resource> = resources
        .into_iter()
        .filter(|resource| {
            if !kind.is_empty() && resource.kind != kind {
                return false;
            }
            if !category.is_empty() && resource.category.to_ascii_lowercase() != category {
                return false;
            }
            if featured_only && !resource.featured {
                return false;
            }
            if installed_only && !install_map.contains_key(&resource.id) {
                return false;
            }
            if updates_only
                && !install_map
                    .get(&resource.id)
                    .is_some_and(|install| newer(&resource.version, &install.version))
            {
                return false;
            }
            if compatible_only && compatibility(resource)["compatible"] != json!(true) {
                return false;
            }
            if min_rating > 0.0 {
                let rating = rating_map.get(&resource.id).copied().unwrap_or_default();
                if rating.count == 0 || rating.average < min_rating {
                    return false;
                }
            }
            if !needle.is_empty() {
                let haystack = format!(
                    "{} {} {} {} {} {}",
                    resource.name,
                    resource.summary,
                    resource.description,
                    resource.author,
                    resource.tags.join(" "),
                    resource.kind
                )
                .to_ascii_lowercase();
                if !haystack.contains(&needle) {
                    return false;
                }
            }
            true
        })
        .collect();
    match raw_query(&query, "sort").as_str() {
        "name" => filtered.sort_by_key(|resource| resource.name.to_lowercase()),
        "rating" => filtered.sort_by(|a, b| {
            let a = rating_map.get(&a.id).copied().unwrap_or_default();
            let b = rating_map.get(&b.id).copied().unwrap_or_default();
            b.average
                .total_cmp(&a.average)
                .then_with(|| b.count.cmp(&a.count))
        }),
        "popular" => filtered.sort_by(|a, b| {
            b.installs
                .cmp(&a.installs)
                .then_with(|| b.updated_at.total_cmp(&a.updated_at))
        }),
        "recent" => filtered.sort_by(|a, b| b.created_at.total_cmp(&a.created_at)),
        _ => filtered.sort_by(|a, b| b.updated_at.total_cmp(&a.updated_at)),
    }
    let total = filtered.len();
    let page = raw_query(&query, "page")
        .parse::<usize>()
        .unwrap_or(1)
        .max(1);
    let per_page = raw_query(&query, "perPage")
        .parse::<usize>()
        .unwrap_or(12)
        .clamp(1, MAX_PAGE_SIZE);
    let start = (page - 1).saturating_mul(per_page);
    let items = filtered
        .iter()
        .skip(start)
        .take(per_page)
        .map(|resource| resource_json(resource, &install_map, &rating_map))
        .collect::<Vec<_>>();
    ok(json!({
        "ok": true,
        "items": items,
        "total": total,
        "page": page,
        "perPage": per_page,
        "pages": if total == 0 { 0 } else { total.div_ceil(per_page) },
        "offline": true
    }))
}

pub(crate) async fn categories(State(state): State<AppState>) -> Response {
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let mut stmt = match conn.prepare(
        "SELECT kind, category, COUNT(*) FROM marketplace_resources
         WHERE status='published' GROUP BY kind, category ORDER BY kind, category",
    ) {
        Ok(stmt) => stmt,
        Err(error) => return server_error(error),
    };
    let rows = match stmt.query_map([], |row| {
        Ok(json!({
            "kind": row.get::<_, String>(0)?,
            "name": row.get::<_, String>(1)?,
            "count": row.get::<_, i64>(2)?,
        }))
    }) {
        Ok(rows) => rows,
        Err(error) => return server_error(error),
    };
    let mut items = Vec::new();
    for row in rows {
        match row {
            Ok(value) => items.push(value),
            Err(error) => return server_error(error),
        }
    }
    ok(json!({ "ok": true, "items": items }))
}

pub(crate) async fn suggestions(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let needle = raw_query(&query, "q").to_ascii_lowercase();
    if needle.len() < 2 {
        return ok(json!({ "ok": true, "items": [] }));
    }
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let resources = match all_published(&conn) {
        Ok(resources) => resources,
        Err(error) => return server_error(error),
    };
    let mut seen = BTreeMap::new();
    for resource in resources {
        let candidates = std::iter::once(resource.name.clone())
            .chain(resource.tags.iter().cloned())
            .chain(std::iter::once(resource.category.clone()));
        for candidate in candidates {
            let lower = candidate.to_ascii_lowercase();
            if seen.contains_key(&lower) || !lower.contains(&needle) {
                continue;
            }
            seen.insert(
                lower,
                json!({ "text": candidate, "kind": resource.kind, "category": resource.category }),
            );
            if seen.len() >= 8 {
                break;
            }
        }
    }
    ok(json!({ "ok": true, "items": seen.into_values().collect::<Vec<_>>() }))
}

pub(crate) async fn recommendations(State(state): State<AppState>) -> Response {
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let resources = match all_published(&conn) {
        Ok(resources) => resources,
        Err(error) => return server_error(error),
    };
    let install_map = installs(&conn).unwrap_or_default();
    let rating_map = ratings(&conn).unwrap_or_default();
    let mut installed_tags: HashMap<String, usize> = HashMap::new();
    let mut installed_kinds: HashMap<String, usize> = HashMap::new();
    for resource in resources
        .iter()
        .filter(|item| install_map.contains_key(&item.id))
    {
        *installed_kinds.entry(resource.kind.clone()).or_insert(0) += 1;
        for tag in &resource.tags {
            *installed_tags.entry(tag.to_ascii_lowercase()).or_insert(0) += 1;
        }
    }
    let mut scored: Vec<(f64, &Resource, String)> = resources
        .iter()
        .filter(|resource| !install_map.contains_key(&resource.id))
        .filter(|resource| compatibility(resource)["compatible"] == json!(true))
        .map(|resource| {
            let overlap = resource
                .tags
                .iter()
                .filter(|tag| installed_tags.contains_key(&tag.to_ascii_lowercase()))
                .count();
            let kind_affinity = installed_kinds.get(&resource.kind).copied().unwrap_or(0);
            let popularity = (resource.installs.max(0) as f64 + 1.0).ln();
            let mut score = popularity + overlap as f64 * 3.0 + kind_affinity as f64;
            if resource.featured {
                score += 4.0;
            }
            let reason = if overlap > 0 {
                format!("Shares {overlap} tag(s) with resources you installed.")
            } else if kind_affinity > 0 {
                format!("Another {} resource you can add.", resource.kind)
            } else if resource.featured {
                "Featured in this local registry.".to_string()
            } else {
                "Recently updated in this local registry.".to_string()
            };
            (score, resource, reason)
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| b.1.updated_at.total_cmp(&a.1.updated_at))
    });
    let items = scored
        .into_iter()
        .take(8)
        .map(|(_, resource, reason)| {
            let mut value = resource_json(resource, &install_map, &rating_map);
            value["reason"] = json!(reason);
            value
        })
        .collect::<Vec<_>>();
    ok(
        json!({ "ok": true, "items": items, "personalized": !install_map.is_empty(), "offline": true }),
    )
}

pub(crate) async fn detail(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let resource = match find_resource(&conn, &id) {
        Ok(Some(resource)) if resource.status == "published" => resource,
        Ok(_) => return not_found("No such marketplace resource."),
        Err(error) => return server_error(error),
    };
    let install_map = installs(&conn).unwrap_or_default();
    let rating_map = ratings(&conn).unwrap_or_default();
    let mut value = resource_json(&resource, &install_map, &rating_map);
    let reviews = match reviews_json(&conn, &id, false) {
        Ok(reviews) => reviews,
        Err(error) => return server_error(error),
    };
    value["reviews"] = json!(reviews);
    value["myReview"] = match crate::open_db(&state.database_path)
        .ok()
        .and_then(|conn| review_for_profile(&conn, &id).ok().flatten())
    {
        Some(review) => review_json(&review),
        None => Value::Null,
    };
    ok(json!({ "ok": true, "resource": value }))
}

pub(crate) async fn versions(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let mut stmt = match conn.prepare(
        "SELECT version, notes, integrity, min_studio, max_studio, status, created_at
         FROM marketplace_versions WHERE resource_id=?1 ORDER BY created_at DESC",
    ) {
        Ok(stmt) => stmt,
        Err(error) => return server_error(error),
    };
    let rows = match stmt.query_map([&id], |row| {
        Ok(json!({
            "version": row.get::<_, String>(0)?,
            "notes": row.get::<_, String>(1)?,
            "integrity": row.get::<_, String>(2)?,
            "minStudio": row.get::<_, String>(3)?,
            "maxStudio": row.get::<_, String>(4)?,
            "status": row.get::<_, String>(5)?,
            "createdAt": row.get::<_, f64>(6)?,
        }))
    }) {
        Ok(rows) => rows,
        Err(error) => return server_error(error),
    };
    let mut items = Vec::new();
    for row in rows {
        match row {
            Ok(value) => items.push(value),
            Err(error) => return server_error(error),
        }
    }
    ok(json!({ "ok": true, "items": items }))
}

pub(crate) async fn installed(State(state): State<AppState>) -> Response {
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let install_map = match installs(&conn) {
        Ok(map) => map,
        Err(error) => return server_error(error),
    };
    let rating_map = ratings(&conn).unwrap_or_default();
    let mut items = Vec::new();
    for install in install_map.values() {
        match find_resource(&conn, &install.resource_id) {
            Ok(Some(resource)) => {
                let mut value = resource_json(&resource, &install_map, &rating_map);
                value["installedVersion"] = json!(install.version);
                value["installedAt"] = json!(install.installed_at);
                value["installPath"] = json!(install.path);
                items.push(value);
            }
            Ok(None) => items.push(json!({
                "id": install.resource_id,
                "installed": true,
                "installedVersion": install.version,
                "status": "missing-registry-entry",
            })),
            Err(error) => return server_error(error),
        }
    }
    items.sort_by(|a, b| {
        a["name"]
            .as_str()
            .unwrap_or("")
            .to_lowercase()
            .cmp(&b["name"].as_str().unwrap_or("").to_lowercase())
    });
    ok(json!({ "ok": true, "items": items }))
}

pub(crate) async fn history(State(state): State<AppState>) -> Response {
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let mut stmt = match conn.prepare(
        "SELECT id, resource_id, version, action, outcome, detail, created_at
         FROM marketplace_install_history ORDER BY created_at DESC LIMIT 200",
    ) {
        Ok(stmt) => stmt,
        Err(error) => return server_error(error),
    };
    let rows = match stmt.query_map([], |row| {
        Ok(json!({
            "id": row.get::<_, i64>(0)?,
            "resourceId": row.get::<_, String>(1)?,
            "version": row.get::<_, String>(2)?,
            "action": row.get::<_, String>(3)?,
            "outcome": row.get::<_, String>(4)?,
            "detail": row.get::<_, String>(5)?,
            "createdAt": row.get::<_, f64>(6)?,
        }))
    }) {
        Ok(rows) => rows,
        Err(error) => return server_error(error),
    };
    let mut items = Vec::new();
    for row in rows {
        match row {
            Ok(value) => items.push(value),
            Err(error) => return server_error(error),
        }
    }
    ok(json!({ "ok": true, "items": items }))
}

// ---------------------------------------------------------------------------
// Installation lifecycle

fn version_row(
    conn: &Connection,
    resource: &Resource,
    version: &str,
) -> Result<VersionRow, String> {
    let mut stmt = conn
        .prepare(
            "SELECT version, source, manifest, integrity, min_studio, max_studio, status
             FROM marketplace_versions WHERE resource_id=?1 AND version=?2",
        )
        .map_err(|error| error.to_string())?;
    stmt.query_row(params![resource.id, version], |row| {
        Ok(VersionRow {
            version: row.get(0)?,
            source: row.get(1)?,
            manifest: json_value(&row.get::<_, String>(2)?),
            integrity: row.get(3)?,
            min_studio: row.get(4)?,
            max_studio: row.get(5)?,
            status: row.get(6)?,
        })
    })
    .optional()
    .map_err(|error| error.to_string())?
    .ok_or_else(|| format!("Version {} is not in the registry.", version))
}

fn source_path(state: &AppState, resource: &Resource, version: &VersionRow) -> PathBuf {
    let source = if version.source.trim().is_empty() {
        resource.source.clone()
    } else {
        version.source.clone()
    };
    if resource.builtin {
        state.static_dir.join(source)
    } else {
        PathBuf::from(source)
    }
}

fn hash_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn package_digest(root: &Path) -> Result<String, String> {
    let mut files = Vec::new();
    let mut total = 0u64;
    collect_files(root, root, &mut files, 0, &mut total)?;
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut hasher = Sha256::new();
    for (relative, path) in files {
        hasher.update(relative.as_bytes());
        hasher.update([0]);
        let bytes = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn logical_digest(manifest: &Value) -> String {
    hash_bytes(
        serde_json::to_string(manifest)
            .unwrap_or_default()
            .as_bytes(),
    )
}

fn collect_files(
    root: &Path,
    dir: &Path,
    files: &mut Vec<(String, PathBuf)>,
    depth: usize,
    total: &mut u64,
) -> Result<(), String> {
    if depth > 24 {
        return Err("The package nests more than 24 directories deep.".to_string());
    }
    if files.len() > MAX_PACKAGE_FILES {
        return Err(format!(
            "The package has more than {MAX_PACKAGE_FILES} files."
        ));
    }
    let entries = fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
        if meta.file_type().is_symlink() {
            return Err(format!(
                "{} is a symbolic link; packages may not contain links.",
                path.display()
            ));
        }
        if meta.is_dir() {
            collect_files(root, &path, files, depth + 1, total)?;
        } else if meta.is_file() {
            if meta.len() > MAX_PACKAGE_BYTES {
                return Err(format!("{} is larger than 8 MiB.", path.display()));
            }
            *total = total.saturating_add(meta.len());
            if *total > MAX_PACKAGE_BYTES {
                return Err("The package is larger than 8 MiB in total.".to_string());
            }
            let relative = path
                .strip_prefix(root)
                .map_err(|_| "A package path escaped its folder.".to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            files.push((relative, path));
        }
    }
    Ok(())
}

fn check_dependencies(conn: &Connection, resource: &Resource) -> Result<Vec<String>, String> {
    let installed = installs(conn)?;
    let mut missing = Vec::new();
    for dependency in &resource.dependencies {
        match installed.get(dependency) {
            Some(install) => {
                if let Ok(Some(dep_resource)) = find_resource(conn, dependency) {
                    if !newer(&install.version, &dep_resource.version)
                        && install.version != dep_resource.version
                    {
                        missing.push(format!(
                            "{} needs {} or newer; {} is installed.",
                            resource.name, dep_resource.version, install.version
                        ));
                    }
                }
            }
            None => missing.push(format!("Install the dependency {dependency} first.")),
        }
    }
    Ok(missing)
}

fn record_install(
    conn: &Connection,
    resource: &Resource,
    version: &str,
    path: &str,
) -> Result<(), String> {
    conn.execute(
        "INSERT INTO marketplace_installs
         (resource_id, version, install_id, path, status, installed_at, removed_at)
         VALUES (?1, ?2, ?3, ?4, 'installed', ?5, NULL)
         ON CONFLICT(resource_id) DO UPDATE SET
           version=excluded.version, install_id=excluded.install_id, path=excluded.path,
           status='installed', installed_at=excluded.installed_at, removed_at=NULL",
        params![resource.id, version, resource.install_id, path, now()],
    )
    .map_err(|error| error.to_string())?;
    conn.execute(
        "UPDATE marketplace_resources SET installs=installs+1 WHERE id=?1",
        [&resource.id],
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

fn record_history(
    conn: &Connection,
    resource_id: &str,
    version: &str,
    action: &str,
    outcome: &str,
    detail: &str,
) {
    let _ = conn.execute(
        "INSERT INTO marketplace_install_history
         (resource_id, version, action, outcome, detail, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![resource_id, version, action, outcome, detail, now()],
    );
}

fn audit(conn: &Connection, action: &str, actor: &str, resource_id: &str, detail: &str) {
    let _ = conn.execute(
        "INSERT INTO marketplace_audit (action, actor, resource_id, detail, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![action, actor, resource_id, detail, now()],
    );
}

fn theme_dir(state: &AppState) -> PathBuf {
    state
        .config_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("marketplace-themes")
}

fn active_theme_path(state: &AppState) -> PathBuf {
    state
        .config_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("marketplace-theme.json")
}

fn backup_root(state: &AppState) -> PathBuf {
    state
        .config_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("marketplace-backups")
}

fn validate_theme(manifest: &Value) -> Result<Map<String, Value>, String> {
    let Some(tokens) = manifest.get("tokens").and_then(Value::as_object) else {
        return Err("A theme manifest needs a tokens object.".to_string());
    };
    if tokens.is_empty() {
        return Err("A theme must define at least one token.".to_string());
    }
    if tokens.len() > THEME_TOKENS.len() {
        return Err("A theme declares more tokens than Studio has.".to_string());
    }
    let mut clean = Map::new();
    for (name, value) in tokens {
        if !THEME_TOKENS.contains(&name.as_str()) {
            return Err(format!("Unknown theme token {name}."));
        }
        let Some(value) = value.as_str() else {
            return Err(format!("Theme token {name} must be a string."));
        };
        let lower = value.trim().to_ascii_lowercase();
        let safe = (lower.starts_with('#') && lower.len() <= 9)
            || lower.starts_with("rgb(")
            || lower.starts_with("rgba(")
            || lower.starts_with("hsl(")
            || lower.starts_with("hsla(");
        if !safe || value.contains(';') || value.contains('}') || value.contains("url(") {
            return Err(format!(
                "Theme token {name} must be a plain colour (hex, rgb, rgba, hsl or hsla)."
            ));
        }
        clean.insert(name.clone(), json!(value.trim()));
    }
    Ok(clean)
}

fn write_theme(
    state: &AppState,
    install_id: &str,
    resource_id: &str,
    manifest: &Value,
) -> Result<PathBuf, String> {
    let tokens = validate_theme(manifest)?;
    let dir = theme_dir(state);
    fs::create_dir_all(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let path = dir.join(format!("{install_id}.json"));
    if path.exists() {
        return Err(format!("A theme named {install_id} is already installed."));
    }
    let document = json!({
        "id": resource_id,
        "name": manifest.get("name").and_then(Value::as_str).unwrap_or(install_id),
        "mode": manifest.get("mode").and_then(Value::as_str).unwrap_or("dark"),
        "tokens": tokens,
    });
    let temp = dir.join(format!(".{install_id}.tmp"));
    fs::write(
        &temp,
        serde_json::to_vec_pretty(&document).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    fs::rename(&temp, &path).map_err(|error| {
        let _ = fs::remove_file(&temp);
        error.to_string()
    })?;
    Ok(path)
}

fn copy_tree(source: &Path, destination: &Path) -> Result<(), String> {
    let mut files = Vec::new();
    let mut total = 0u64;
    collect_files(source, source, &mut files, 0, &mut total)?;
    fs::create_dir_all(destination)
        .map_err(|error| format!("{}: {error}", destination.display()))?;
    for (relative, path) in files {
        let target = destination.join(&relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        fs::copy(&path, &target)
            .map_err(|error| format!("{} -> {}: {error}", path.display(), target.display()))?;
    }
    Ok(())
}

fn safe_install_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 80
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
        && value != "."
        && value != ".."
}

fn perform_install(
    state: &AppState,
    resource: &Resource,
    version: &VersionRow,
    body: &Value,
) -> Result<String, String> {
    if version.status != "published" && !resource.builtin {
        return Err(format!(
            "Version {} has not been approved.",
            version.version
        ));
    }
    if !compatibility(resource)["compatible"]
        .as_bool()
        .unwrap_or(false)
    {
        let reasons = compatibility(resource)["reasons"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        return Err(format!("Incompatible resource. {reasons}"));
    }
    if !version.min_studio.trim().is_empty() && newer(&version.min_studio, current_version()) {
        return Err(format!(
            "Version {} needs Saarthi Studio {} or newer; this build is {}.",
            version.version,
            version.min_studio,
            current_version()
        ));
    }
    if !version.max_studio.trim().is_empty() && newer(current_version(), &version.max_studio) {
        return Err(format!(
            "Version {} supports Saarthi Studio up to {}; this build is {}.",
            version.version,
            version.max_studio,
            current_version()
        ));
    }
    if !safe_install_id(&resource.install_id) {
        return Err("This resource has an unsafe install id.".to_string());
    }

    let source = source_path(state, resource, version);
    let manifest = if version
        .manifest
        .as_object()
        .is_some_and(|map| !map.is_empty())
    {
        version.manifest.clone()
    } else {
        resource.manifest.clone()
    };
    if !version.integrity.trim().is_empty() {
        let actual = match resource.kind.as_str() {
            "skill" | "extension" => package_digest(&source)?,
            _ => logical_digest(&manifest),
        };
        if actual != version.integrity {
            return Err(
                "Integrity check failed: the package changed after it was published.".to_string(),
            );
        }
    }

    match resource.kind.as_str() {
        "skill" => {
            let Some(root) = crate::skills::marketplace_user_root(state) else {
                return Err("No writable skills folder is available.".to_string());
            };
            let destination = root.join(&resource.install_id);
            if destination.exists() {
                return Err(format!(
                    "The skill {} already exists at {}.",
                    resource.install_id,
                    destination.display()
                ));
            }
            if let Err(error) = copy_tree(&source, &destination) {
                let _ = fs::remove_dir_all(&destination);
                return Err(error);
            }
            match crate::skills::marketplace_validate(&destination) {
                Ok(_) => Ok(destination.to_string_lossy().to_string()),
                Err(error) => {
                    let _ = fs::remove_dir_all(&destination);
                    Err(format!("The installed skill did not validate: {error}"))
                }
            }
        }
        "extension" => {
            crate::extensions::marketplace_validate(&source)?;
            let installed = crate::extensions::marketplace_install(
                state,
                &source,
                &resource.install_id,
            )?;
            Ok(installed)
        }
        "theme" => {
            let path = write_theme(state, &resource.install_id, &resource.id, &manifest)?;
            Ok(path.to_string_lossy().to_string())
        }
        "template" => generate_template(state, resource, &manifest, body),
        "workflow" => {
            let workflow = manifest
                .get("workflow")
                .cloned()
                .ok_or_else(|| "A workflow package needs a workflow object.".to_string())?;
            let imported = crate::workflow::import_value(state, &workflow)?;
            imported
                .get("id")
                .and_then(Value::as_str)
                .map(|id| id.to_string())
                .ok_or_else(|| "The imported workflow did not return an id.".to_string())
        }
        other => Err(format!(
            "This build does not install {other} packages yet. The registry lists them, but installation is not implemented."
        )),
    }
}

fn permissions_gate(resource: &Resource, body: &Value) -> Option<Response> {
    if resource.permissions.is_empty() || body.get("approve").and_then(Value::as_bool) == Some(true)
    {
        return None;
    }
    Some(
        (
            StatusCode::CONFLICT,
            Json(json!({
                "ok": false,
                "error": "This resource requests permissions. Review them and install with approval.",
                "requiresApproval": true,
                "permissions": resource.permissions,
            })),
        )
            .into_response(),
    )
}

pub(crate) async fn install(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let resource = match find_resource(&conn, &id) {
        Ok(Some(resource)) if resource.status == "published" => resource,
        Ok(_) => return not_found("No such marketplace resource."),
        Err(error) => return server_error(error),
    };
    if let Some(response) = permissions_gate(&resource, &body) {
        return response;
    }
    if let Ok(current) = installs(&conn) {
        if current.contains_key(&id) {
            return conflict("This resource is already installed. Use Update or Rollback.");
        }
    }
    let missing = match check_dependencies(&conn, &resource) {
        Ok(missing) => missing,
        Err(error) => return server_error(error),
    };
    if !missing.is_empty() {
        return conflict(missing.join(" "));
    }
    let requested = body
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or(&resource.version);
    let version = match version_row(&conn, &resource, requested) {
        Ok(version) => version,
        Err(error) => return bad(error),
    };
    match perform_install(&state, &resource, &version, &body) {
        Ok(path) => {
            if let Err(error) = record_install(&conn, &resource, &version.version, &path) {
                return server_error(error);
            }
            record_history(
                &conn,
                &resource.id,
                &version.version,
                "install",
                "succeeded",
                &path,
            );
            audit(&conn, "install", "local", &resource.id, &version.version);
            let mut value = resource_json(
                &resource,
                &installs(&conn).unwrap_or_default(),
                &ratings(&conn).unwrap_or_default(),
            );
            value["installedVersion"] = json!(version.version);
            value["installPath"] = json!(path);
            ok(json!({ "ok": true, "resource": value }))
        }
        Err(error) => {
            record_history(
                &conn,
                &resource.id,
                &version.version,
                "install",
                "failed",
                &error,
            );
            bad(error)
        }
    }
}

fn remove_installed_path(
    state: &AppState,
    resource: &Resource,
    install: &InstallRow,
    keep_copy: bool,
) -> Result<(), String> {
    match resource.kind.as_str() {
        "skill" => {
            let Some(root) = crate::skills::marketplace_user_root(state) else {
                return Err("No writable skills folder is available.".to_string());
            };
            let path = PathBuf::from(&install.path);
            let root = root.canonicalize().unwrap_or(root);
            let path_canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
            if !path_canonical.starts_with(&root) {
                return Err("The recorded skill path is outside the writable skills folder.".to_string());
            }
            if !path.exists() {
                return Ok(());
            }
            if keep_copy {
                let trash = backup_root(state).with_file_name("marketplace-trash");
                fs::create_dir_all(&trash).map_err(|error| error.to_string())?;
                let target = trash.join(format!(
                    "{}-{}",
                    resource.install_id,
                    now() as i64
                ));
                if fs::rename(&path, &target).is_err() {
                    copy_tree(&path, &target)?;
                    fs::remove_dir_all(&path).map_err(|error| error.to_string())?;
                }
                Ok(())
            } else {
                fs::remove_dir_all(&path).map_err(|error| error.to_string())
            }
        }
        "extension" => {
            if keep_copy {
                let source = crate::extensions::marketplace_dir(state).join(&install.install_id);
                if source.exists() {
                    let trash = backup_root(state).with_file_name("marketplace-trash");
                    fs::create_dir_all(&trash).map_err(|error| error.to_string())?;
                    let target = trash.join(format!("{}-{}", resource.install_id, now() as i64));
                    if fs::rename(&source, &target).is_err() {
                        copy_tree(&source, &target)?;
                    } else {
                        return Ok(());
                    }
                }
            }
            crate::extensions::marketplace_remove(state, &install.install_id)
        }
        "theme" => {
            let path = PathBuf::from(&install.path);
            if path.exists() {
                let target = backup_root(state).with_file_name("marketplace-trash");
                if keep_copy {
                    fs::create_dir_all(&target).map_err(|error| error.to_string())?;
                    let _ = fs::copy(
                        &path,
                        target.join(format!(
                            "{}-{}.json",
                            resource.install_id,
                            now() as i64
                        )),
                    );
                }
                fs::remove_file(&path).map_err(|error| error.to_string())?;
            }
            let active = active_theme_path(state);
            if fs::read_to_string(&active)
                .ok()
                .and_then(|text| json_value(&text).get("id").and_then(Value::as_str).map(str::to_string))
                .as_deref()
                == Some(resource.install_id.as_str())
            {
                let _ = fs::remove_file(active);
            }
            Ok(())
        }
        "workflow" => crate::workflow::remove_value(state, &install.path),
        "template" => Err(
            "Generated projects are ordinary workspace files. Remove them yourself so nothing is deleted unexpectedly."
                .to_string(),
        ),
        other => Err(format!("This build does not remove {other} packages.")),
    }
}

fn mark_removed(conn: &Connection, resource_id: &str) -> Result<(), String> {
    conn.execute(
        "UPDATE marketplace_installs SET status='removed', removed_at=?2 WHERE resource_id=?1",
        params![resource_id, now()],
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

pub(crate) async fn uninstall(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let resource = match find_resource(&conn, &id) {
        Ok(Some(resource)) => resource,
        Ok(None) => return not_found("No such marketplace resource."),
        Err(error) => return server_error(error),
    };
    let install = match installs(&conn) {
        Ok(map) => match map.get(&id) {
            Some(install) => install.clone(),
            None => return not_found("This resource is not installed."),
        },
        Err(error) => return server_error(error),
    };
    match remove_installed_path(&state, &resource, &install, true) {
        Ok(()) => {
            if let Err(error) = mark_removed(&conn, &id) {
                return server_error(error);
            }
            record_history(&conn, &id, &install.version, "uninstall", "succeeded", "");
            audit(&conn, "uninstall", "local", &id, &install.version);
            ok(json!({ "ok": true }))
        }
        Err(error) => {
            record_history(&conn, &id, &install.version, "uninstall", "failed", &error);
            bad(error)
        }
    }
}

async fn move_version(state: AppState, id: String, body: Value, rollback: bool) -> Response {
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let resource = match find_resource(&conn, &id) {
        Ok(Some(resource)) => resource,
        Ok(None) => return not_found("No such marketplace resource."),
        Err(error) => return server_error(error),
    };
    if let Some(response) = permissions_gate(&resource, &body) {
        return response;
    }
    let current = match installs(&conn) {
        Ok(map) => match map.get(&id) {
            Some(install) => install.clone(),
            None => return conflict("Install the resource before changing its version."),
        },
        Err(error) => return server_error(error),
    };
    let requested = body
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or(&resource.version);
    if requested == current.version {
        return conflict("That version is already installed.");
    }
    if rollback && newer(requested, &current.version) {
        return bad("Rollback only moves to an older version. Use Update for a newer one.");
    }
    if !rollback && !newer(requested, &current.version) {
        return bad("Update only moves to a newer version. Use Rollback for an older one.");
    }
    if resource.kind == "template" {
        return bad("Generated projects cannot be updated in place. Generate a new project from the new template.");
    }
    let version = match version_row(&conn, &resource, requested) {
        Ok(version) => version,
        Err(error) => return bad(error),
    };
    let missing = match check_dependencies(&conn, &resource) {
        Ok(missing) => missing,
        Err(error) => return server_error(error),
    };
    if !missing.is_empty() {
        return conflict(missing.join(" "));
    }

    let backup = match backup_current(&state, &resource, &current) {
        Ok(backup) => backup,
        Err(error) => return server_error(error),
    };
    if let Err(error) = remove_installed_path(&state, &resource, &current, false) {
        return server_error(format!("The current version could not be removed: {error}"));
    }
    let _ = mark_removed(&conn, &id);
    match perform_install(&state, &resource, &version, &body) {
        Ok(path) => {
            if let Err(error) = record_install(&conn, &resource, &version.version, &path) {
                return server_error(error);
            }
            record_history(
                &conn,
                &id,
                &version.version,
                if rollback { "rollback" } else { "update" },
                "succeeded",
                &path,
            );
            audit(
                &conn,
                if rollback { "rollback" } else { "update" },
                "local",
                &id,
                &version.version,
            );
            let mut value = resource_json(
                &resource,
                &installs(&conn).unwrap_or_default(),
                &ratings(&conn).unwrap_or_default(),
            );
            value["installedVersion"] = json!(version.version);
            value["installPath"] = json!(path);
            ok(json!({ "ok": true, "resource": value }))
        }
        Err(error) => {
            let restored = restore_backup(&state, &resource, &current, &backup);
            let suffix = match restored {
                Ok(new_path) => {
                    let path = new_path.as_deref().unwrap_or(&current.path);
                    let _ = record_install(&conn, &resource, &current.version, path);
                    " The previous version was restored."
                }
                Err(restore_error) => {
                    return server_error(format!(
                        "{error} Restoring the previous version also failed: {restore_error}"
                    ))
                }
            };
            record_history(
                &conn,
                &id,
                &version.version,
                if rollback { "rollback" } else { "update" },
                "failed",
                &error,
            );
            bad(format!("{error}{suffix}"))
        }
    }
}

pub(crate) async fn update(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    move_version(state, id, body, false).await
}

pub(crate) async fn rollback(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    move_version(state, id, body, true).await
}

struct Backup {
    path: Option<PathBuf>,
    workflow: Option<Value>,
}

fn backup_current(
    state: &AppState,
    resource: &Resource,
    install: &InstallRow,
) -> Result<Backup, String> {
    let root = backup_root(state);
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let stamp = now() as i64;
    match resource.kind.as_str() {
        "skill" | "extension" => {
            let source = if resource.kind == "extension" {
                crate::extensions::marketplace_dir(state).join(&install.install_id)
            } else {
                PathBuf::from(&install.path)
            };
            if !source.exists() {
                return Ok(Backup {
                    path: None,
                    workflow: None,
                });
            }
            let target = root.join(format!("{}-{stamp}", resource.install_id));
            copy_tree(&source, &target)?;
            Ok(Backup {
                path: Some(target),
                workflow: None,
            })
        }
        "theme" => {
            let source = PathBuf::from(&install.path);
            if !source.exists() {
                return Ok(Backup {
                    path: None,
                    workflow: None,
                });
            }
            let target = root.join(format!("{}-{stamp}.json", resource.install_id));
            fs::copy(&source, &target).map_err(|error| error.to_string())?;
            Ok(Backup {
                path: Some(target),
                workflow: None,
            })
        }
        "workflow" => Ok(Backup {
            path: None,
            workflow: crate::workflow::export_value(state, &install.path),
        }),
        _ => Ok(Backup {
            path: None,
            workflow: None,
        }),
    }
}

fn restore_backup(
    state: &AppState,
    resource: &Resource,
    install: &InstallRow,
    backup: &Backup,
) -> Result<Option<String>, String> {
    match resource.kind.as_str() {
        "skill" => {
            let Some(root) = crate::skills::marketplace_user_root(state) else {
                return Err("No writable skills folder is available.".to_string());
            };
            let path = PathBuf::from(&install.path);
            if !path.starts_with(&root) {
                return Err("The skill path is outside the writable skills folder.".to_string());
            }
            if path.exists() {
                fs::remove_dir_all(&path).map_err(|error| error.to_string())?;
            }
            if let Some(source) = &backup.path {
                copy_tree(source, &path)?;
            }
            Ok(None)
        }
        "extension" => {
            let _ = crate::extensions::marketplace_remove(state, &install.install_id);
            if let Some(source) = &backup.path {
                let target = crate::extensions::marketplace_dir(state).join(&install.install_id);
                copy_tree(source, &target)?;
            }
            Ok(None)
        }
        "theme" => {
            if let Some(source) = &backup.path {
                let target = PathBuf::from(&install.path);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                }
                fs::copy(source, &target).map_err(|error| error.to_string())?;
            }
            Ok(None)
        }
        "workflow" => {
            if let Some(document) = &backup.workflow {
                let imported = crate::workflow::import_value(state, document)?;
                let new_id = imported
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "The restored workflow has no id.".to_string())?
                    .to_string();
                return Ok(Some(new_id));
            }
            Ok(None)
        }
        _ => Ok(None),
    }
}

// ---------------------------------------------------------------------------
// Reviews and reports

#[derive(Clone)]
struct ReviewRow {
    id: String,
    profile: String,
    rating: i64,
    title: String,
    body: String,
    verified: bool,
    status: String,
    publisher_response: String,
    response_at: Option<f64>,
    created_at: f64,
    updated_at: f64,
}

impl ReviewRow {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            profile: row.get(2)?,
            rating: row.get(3)?,
            title: row.get(4)?,
            body: row.get(5)?,
            verified: row.get::<_, i64>(6)? != 0,
            status: row.get(7)?,
            publisher_response: row.get(8)?,
            response_at: row.get(9)?,
            created_at: row.get(10)?,
            updated_at: row.get(11)?,
        })
    }
}

fn review_json(review: &ReviewRow) -> Value {
    json!({
        "id": review.id,
        "rating": review.rating,
        "title": review.title,
        "body": review.body,
        "verified": review.verified,
        "status": review.status,
        "publisherResponse": review.publisher_response,
        "responseAt": review.response_at,
        "createdAt": review.created_at,
        "updatedAt": review.updated_at,
        "mine": review.profile == "local",
    })
}

fn reviews_json(
    conn: &Connection,
    resource_id: &str,
    include_hidden: bool,
) -> Result<Vec<Value>, String> {
    let sql = if include_hidden {
        "SELECT id, resource_id, profile, rating, title, body, verified, status,
                publisher_response, response_at, created_at, updated_at
         FROM marketplace_reviews WHERE resource_id=?1 ORDER BY created_at DESC"
    } else {
        "SELECT id, resource_id, profile, rating, title, body, verified, status,
                publisher_response, response_at, created_at, updated_at
         FROM marketplace_reviews WHERE resource_id=?1 AND status='visible'
         ORDER BY created_at DESC"
    };
    let mut stmt = conn.prepare(sql).map_err(|error| error.to_string())?;
    let rows = stmt
        .query_map([resource_id], ReviewRow::from_row)
        .map_err(|error| error.to_string())?;
    let mut reviews = Vec::new();
    for row in rows {
        reviews.push(review_json(&row.map_err(|error| error.to_string())?));
    }
    Ok(reviews)
}

fn review_for_profile(conn: &Connection, resource_id: &str) -> Result<Option<ReviewRow>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, resource_id, profile, rating, title, body, verified, status,
                    publisher_response, response_at, created_at, updated_at
             FROM marketplace_reviews WHERE resource_id=?1 AND profile='local'",
        )
        .map_err(|error| error.to_string())?;
    stmt.query_row([resource_id], ReviewRow::from_row)
        .optional()
        .map_err(|error| error.to_string())
}

fn has_install_history(conn: &Connection, resource_id: &str) -> Result<bool, String> {
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM marketplace_install_history
             WHERE resource_id=?1 AND outcome='succeeded'
               AND action IN ('install','update','rollback')",
            [resource_id],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    Ok(count > 0)
}

pub(crate) async fn write_review(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let resource = match find_resource(&conn, &id) {
        Ok(Some(resource)) if resource.status == "published" => resource,
        Ok(_) => return not_found("No such marketplace resource."),
        Err(error) => return server_error(error),
    };
    let verified = match has_install_history(&conn, &id) {
        Ok(verified) => verified,
        Err(error) => return server_error(error),
    };
    if !verified {
        return forbidden("Reviews are limited to resources installed in this Studio profile.");
    }
    let rating = body.get("rating").and_then(Value::as_i64).unwrap_or(0);
    if !(1..=5).contains(&rating) {
        return bad("A rating must be a whole number from 1 to 5.");
    }
    let title = body
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(120)
        .collect::<String>();
    let text = body
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(4_000)
        .collect::<String>();
    if text.is_empty() {
        return bad("Write a short review; a star rating alone is not enough.");
    }
    let existing = match review_for_profile(&conn, &id) {
        Ok(existing) => existing,
        Err(error) => return server_error(error),
    };
    let stamp = now();
    let review_id = existing
        .as_ref()
        .map(|review| review.id.clone())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let result = conn.execute(
        "INSERT INTO marketplace_reviews
         (id, resource_id, profile, rating, title, body, verified, status, created_at, updated_at)
         VALUES (?1, ?2, 'local', ?3, ?4, ?5, 1, 'visible', ?6, ?6)
         ON CONFLICT(resource_id, profile) DO UPDATE SET
           rating=excluded.rating, title=excluded.title, body=excluded.body,
           verified=1, updated_at=excluded.updated_at",
        params![review_id, id, rating, title, text, stamp],
    );
    if let Err(error) = result {
        return server_error(error);
    }
    audit(
        &conn,
        if existing.is_some() {
            "review-edit"
        } else {
            "review-create"
        },
        "local",
        &resource.id,
        &rating.to_string(),
    );
    let review = review_for_profile(&conn, &id).ok().flatten();
    ok(json!({
        "ok": true,
        "review": review.as_ref().map(review_json),
        "message": "Reviews are public to this local profile. A new account cannot submit a duplicate review for the same resource."
    }))
}

pub(crate) async fn report(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    if find_resource(&conn, &id).ok().flatten().is_none() {
        return not_found("No such marketplace resource.");
    }
    let reason = body
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(80)
        .collect::<String>();
    if reason.is_empty() {
        return bad("Choose a reason for the report.");
    }
    let details = body
        .get("details")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(2_000)
        .collect::<String>();
    let duplicate: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM marketplace_reports
             WHERE resource_id=?1 AND reason=?2 AND status='open'",
            params![id, reason],
            |row| row.get(0),
        )
        .unwrap_or(0);
    if duplicate > 0 {
        return conflict("An open report with that reason already exists.");
    }
    let report_id = uuid::Uuid::new_v4().to_string();
    if let Err(error) = conn.execute(
        "INSERT INTO marketplace_reports (id, resource_id, review_id, reason, details, status, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 'open', ?6)",
        params![
            report_id,
            id,
            body.get("reviewId").and_then(Value::as_str).unwrap_or(""),
            reason,
            details,
            now()
        ],
    ) {
        return server_error(error);
    }
    audit(&conn, "report", "local", &id, &reason);
    ok(json!({ "ok": true, "id": report_id }))
}

pub(crate) async fn respond_review(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let review: Option<(String, String)> = match conn
        .query_row(
            "SELECT r.resource_id, p.publisher FROM marketplace_reviews r
             JOIN marketplace_resources p ON p.id=r.resource_id WHERE r.id=?1",
            [&id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
    {
        Ok(review) => review,
        Err(error) => return server_error(error),
    };
    let Some((resource_id, publisher)) = review else {
        return not_found("No such review.");
    };
    let actor = match publisher_identity(&conn, &headers) {
        Ok(actor) => actor,
        Err(error) => return server_error(error),
    };
    if !is_admin(&headers) && actor.as_deref() != Some(publisher.as_str()) {
        return forbidden("The publisher token does not own this resource.");
    }
    let response = body
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(2_000)
        .collect::<String>();
    if response.is_empty() {
        return bad("Write a response before posting it.");
    }
    if let Err(error) = conn.execute(
        "UPDATE marketplace_reviews SET publisher_response=?2, response_at=?3 WHERE id=?1",
        params![id, response, now()],
    ) {
        return server_error(error);
    }
    audit(
        &conn,
        "publisher-response",
        actor.as_deref().unwrap_or("admin"),
        &resource_id,
        &id,
    );
    ok(json!({ "ok": true }))
}

// ---------------------------------------------------------------------------
// Themes

pub(crate) async fn active_theme(State(state): State<AppState>) -> Response {
    let path = active_theme_path(&state);
    match fs::read_to_string(&path) {
        Ok(text) => {
            let document = json_value(&text);
            if document.get("id").is_none() {
                return ok(json!({ "ok": true, "theme": null }));
            }
            ok(json!({ "ok": true, "theme": document }))
        }
        Err(_) => ok(json!({ "ok": true, "theme": null })),
    }
}

pub(crate) async fn activate_theme(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    match find_resource(&conn, &id) {
        Ok(Some(resource)) if resource.kind == "theme" => {}
        Ok(_) => return not_found("No such theme."),
        Err(error) => return server_error(error),
    }
    let install = match installs(&conn) {
        Ok(map) => match map.get(&id) {
            Some(install) => install.clone(),
            None => return conflict("Install the theme before activating it."),
        },
        Err(error) => return server_error(error),
    };
    let text = match fs::read_to_string(&install.path) {
        Ok(text) => text,
        Err(error) => return server_error(format!("The installed theme is unreadable: {error}")),
    };
    let document = json_value(&text);
    if let Err(error) = validate_theme(&document) {
        return bad(format!("The installed theme is invalid: {error}"));
    }
    let path = active_theme_path(&state);
    if let Some(parent) = path.parent() {
        if let Err(error) = fs::create_dir_all(parent) {
            return server_error(error);
        }
    }
    if let Err(error) = fs::write(
        &path,
        serde_json::to_vec_pretty(&document).unwrap_or_default(),
    ) {
        return server_error(error);
    }
    audit(&conn, "theme-activate", "local", &id, "");
    ok(json!({ "ok": true, "theme": document }))
}

pub(crate) async fn reset_theme(State(state): State<AppState>) -> Response {
    let _ = fs::remove_file(active_theme_path(&state));
    if let Ok(conn) = crate::open_db(&state.database_path) {
        audit(&conn, "theme-reset", "local", "", "");
    }
    ok(json!({ "ok": true, "theme": null }))
}

// ---------------------------------------------------------------------------
// Publishers and submissions

fn token_hash(token: &str) -> String {
    hash_bytes(token.as_bytes())
}

fn is_admin(headers: &HeaderMap) -> bool {
    let Some(expected) = std::env::var(ADMIN_TOKEN_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty())
    else {
        return false;
    };
    headers
        .get(ADMIN_TOKEN_HEADER)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value == expected)
}

fn publisher_identity(conn: &Connection, headers: &HeaderMap) -> Result<Option<String>, String> {
    let Some(token) = headers
        .get(PUBLISHER_TOKEN_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
    else {
        return Ok(None);
    };
    let hash = token_hash(token);
    conn.query_row(
        "SELECT name FROM marketplace_publishers
         WHERE token_hash=?1 AND suspended=0",
        [&hash],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .map_err(|error| error.to_string())
}

pub(crate) async fn list_publishers(State(state): State<AppState>) -> Response {
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let mut stmt = match conn.prepare(
        "SELECT name, display_name, bio, website, verified, suspended, created_at
         FROM marketplace_publishers ORDER BY created_at",
    ) {
        Ok(stmt) => stmt,
        Err(error) => return server_error(error),
    };
    let rows = match stmt.query_map([], |row| {
        Ok(json!({
            "name": row.get::<_, String>(0)?,
            "displayName": row.get::<_, String>(1)?,
            "bio": row.get::<_, String>(2)?,
            "website": row.get::<_, String>(3)?,
            "verified": row.get::<_, i64>(4)? != 0,
            "suspended": row.get::<_, i64>(5)? != 0,
            "createdAt": row.get::<_, f64>(6)?,
        }))
    }) {
        Ok(rows) => rows,
        Err(error) => return server_error(error),
    };
    let mut items = Vec::new();
    for row in rows {
        match row {
            Ok(value) => items.push(value),
            Err(error) => return server_error(error),
        }
    }
    ok(json!({ "ok": true, "items": items }))
}

pub(crate) async fn register_publisher(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Response {
    let name = body
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if !safe_install_id(&name) || name == "sarthi" {
        return bad("Choose a publisher name using letters, digits, dot, dash or underscore; sarthi is reserved.");
    }
    let display_name = body
        .get("displayName")
        .and_then(Value::as_str)
        .unwrap_or(&name)
        .trim()
        .chars()
        .take(80)
        .collect::<String>();
    if display_name.is_empty() {
        return bad("A display name is required.");
    }
    let bio = body
        .get("bio")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(1_000)
        .collect::<String>();
    let website = body
        .get("website")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if !website.is_empty() && !website.starts_with("https://") {
        return bad("A publisher website must start with https://.");
    }
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let token = uuid::Uuid::new_v4().to_string() + &uuid::Uuid::new_v4().to_string();
    match conn.execute(
        "INSERT INTO marketplace_publishers
         (name, display_name, bio, website, token_hash, verified, suspended, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 0, 0, ?6)",
        params![name, display_name, bio, website, token_hash(&token), now()],
    ) {
        Ok(_) => {
            audit(&conn, "publisher-register", &name, "", "");
            ok(json!({
                "ok": true,
                "publisher": { "name": name, "displayName": display_name, "verified": false },
                "token": token,
                "message": "Save this token now. It is stored hashed and is required for submissions and publisher responses."
            }))
        }
        Err(error) if error.to_string().contains("UNIQUE") => {
            conflict("That publisher name is already registered.")
        }
        Err(error) => server_error(error),
    }
}

pub(crate) async fn my_submissions(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let actor = match publisher_identity(&conn, &headers) {
        Ok(actor) => actor,
        Err(error) => return server_error(error),
    };
    if actor.is_none() && !is_admin(&headers) {
        return forbidden("A publisher token is required.");
    }
    let sql = if is_admin(&headers) {
        "SELECT s.id, s.resource_id, s.version, s.publisher, s.status, s.validation,
                s.review_note, s.created_at, s.updated_at, r.name, r.kind
         FROM marketplace_submissions s LEFT JOIN marketplace_resources r ON r.id=s.resource_id
         ORDER BY s.created_at DESC LIMIT 200"
            .to_string()
    } else {
        "SELECT s.id, s.resource_id, s.version, s.publisher, s.status, s.validation,
                s.review_note, s.created_at, s.updated_at, r.name, r.kind
         FROM marketplace_submissions s LEFT JOIN marketplace_resources r ON r.id=s.resource_id
         WHERE s.publisher=?1 ORDER BY s.created_at DESC LIMIT 200"
            .to_string()
    };
    let mut stmt = match conn.prepare(&sql) {
        Ok(stmt) => stmt,
        Err(error) => return server_error(error),
    };
    let mapper = |row: &Row<'_>| {
        Ok(json!({
            "id": row.get::<_, String>(0)?,
            "resourceId": row.get::<_, String>(1)?,
            "version": row.get::<_, String>(2)?,
            "publisher": row.get::<_, String>(3)?,
            "status": row.get::<_, String>(4)?,
            "validation": json_value(&row.get::<_, String>(5)?),
            "reviewNote": row.get::<_, String>(6)?,
            "createdAt": row.get::<_, f64>(7)?,
            "updatedAt": row.get::<_, f64>(8)?,
            "name": row.get::<_, Option<String>>(9)?,
            "kind": row.get::<_, Option<String>>(10)?,
        }))
    };
    let rows = if is_admin(&headers) {
        stmt.query_map([], mapper)
    } else {
        stmt.query_map([actor.as_deref().unwrap_or("")], mapper)
    };
    let rows = match rows {
        Ok(rows) => rows,
        Err(error) => return server_error(error),
    };
    let mut items = Vec::new();
    for row in rows {
        match row {
            Ok(value) => items.push(value),
            Err(error) => return server_error(error),
        }
    }
    ok(json!({ "ok": true, "items": items }))
}

fn text_field(body: &Value, key: &str, max: usize) -> String {
    body.get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(max)
        .collect::<String>()
}

fn array_field(body: &Value, key: &str) -> Vec<String> {
    body.get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .take(32)
                .collect()
        })
        .unwrap_or_default()
}

struct SubmissionFacts {
    kind: String,
    id: String,
    install_id: String,
    name: String,
    version: String,
    source: String,
    manifest: Value,
    permissions: Vec<String>,
    dependencies: Vec<String>,
    min_studio: String,
    max_studio: String,
    platforms: Vec<String>,
    integrity: String,
}

fn validate_submission(
    body: &Value,
    resuming: Option<&Resource>,
) -> Result<(SubmissionFacts, Vec<String>), Vec<String>> {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let kind = normalize_kind(&text_field(body, "kind", 32));
    if !RESOURCE_KINDS.contains(&kind.as_str()) {
        errors.push(format!("Unknown resource kind {kind:?}."));
    }
    if matches!(kind.as_str(), "agent" | "mcp" | "tool") {
        errors.push(format!(
            "{kind} packages are listed by the registry, but this build has no validated installer for them yet."
        ));
    }
    let id = text_field(body, "id", 64).to_ascii_lowercase();
    if !safe_install_id(&id) {
        errors
            .push("The resource id must use letters, digits, dot, dash or underscore.".to_string());
    }
    let mut version = text_field(body, "version", 32);
    let min_studio = text_field(body, "minStudio", 32);
    if !min_studio.is_empty() && version_tuple(&min_studio).is_none() {
        errors.push("minStudio must be a three-part version.".to_string());
    }
    let max_studio = text_field(body, "maxStudio", 32);
    if !max_studio.is_empty() && version_tuple(&max_studio).is_none() {
        errors.push("maxStudio must be a three-part version.".to_string());
    }
    if !min_studio.is_empty() && !max_studio.is_empty() && newer(&min_studio, &max_studio) {
        errors.push("minStudio is newer than maxStudio.".to_string());
    }
    let mut permissions = array_field(body, "permissions");
    for permission in &permissions {
        if !SKILL_PERMISSIONS.contains(&permission.as_str()) {
            errors.push(format!("Unknown permission {permission:?}."));
        }
    }
    let platforms = array_field(body, "platforms");
    for platform in &platforms {
        if !PLATFORMS.contains(&platform.as_str()) && platform != "all" {
            errors.push(format!("Unknown platform {platform:?}."));
        }
    }
    let dependencies = array_field(body, "dependencies");
    for dependency in &dependencies {
        if !safe_install_id(dependency) {
            errors.push(format!("Dependency id {dependency:?} is not valid."));
        }
    }
    let mut install_id = id.clone();
    let mut name = text_field(body, "name", 80);
    let mut manifest = body.get("manifest").cloned().unwrap_or_else(|| json!({}));
    let source = text_field(body, "source", 4_096);
    let mut integrity = String::new();
    if matches!(kind.as_str(), "skill" | "extension") {
        if source.is_empty() {
            errors.push("A skill or extension submission needs a source folder.".to_string());
        } else {
            let path = PathBuf::from(&source);
            if !path.is_dir() {
                errors.push(format!("The source folder {} does not exist.", source));
            } else {
                let validated = if kind == "skill" {
                    crate::skills::marketplace_validate(&path)
                } else {
                    crate::extensions::marketplace_validate(&path)
                };
                match validated {
                    Ok(value) => {
                        if let Some(technical_id) = value.get("id").and_then(Value::as_str) {
                            install_id = technical_id.to_string();
                        }
                        if name.is_empty() {
                            name = value
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                        }
                        let tech_version = value
                            .get("version")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        if version.is_empty() && !tech_version.is_empty() {
                            version = tech_version.clone();
                            warnings.push(format!("Using the manifest version {tech_version}."));
                        } else if !version.is_empty()
                            && !tech_version.is_empty()
                            && version != tech_version
                        {
                            warnings.push(format!(
                                "The submission version {version} differs from the package manifest version {tech_version}."
                            ));
                        }
                        if name.is_empty() {
                            errors.push(
                                "The package has no name; add one to the submission.".to_string(),
                            );
                        }
                        if !value
                            .get("permissions")
                            .and_then(Value::as_array)
                            .is_some_and(|items| items.is_empty())
                        {
                            for permission in value
                                .get("permissions")
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default()
                            {
                                if let Some(permission) = permission.as_str() {
                                    if !permissions.iter().any(|item| item == permission) {
                                        permissions.push(permission.to_string());
                                    }
                                }
                            }
                        }
                        manifest = json!({
                            "format": if kind == "skill" { "sarthi.skill" } else { "sarthi.extension" },
                            "validated": value,
                        });
                        integrity = package_digest(&path).unwrap_or_default();
                    }
                    Err(error) => errors.push(error),
                }
            }
        }
    } else if kind == "theme" {
        if let Err(error) = validate_theme(&manifest) {
            errors.push(error);
        }
        integrity = logical_digest(&manifest);
    } else if kind == "template" {
        let files = manifest.get("files").and_then(Value::as_object);
        if files.map_or(true, |files| files.is_empty()) {
            errors.push(
                "A template manifest needs a files object with at least one file.".to_string(),
            );
        }
        if let Some(files) = files {
            if files.len() > MAX_TEMPLATE_FILES {
                errors.push(format!(
                    "A template may contain at most {MAX_TEMPLATE_FILES} files."
                ));
            }
            let mut total = 0usize;
            for (path, content) in files {
                if !safe_relative_path(path) {
                    errors.push(format!(
                        "Template path {path:?} is not a safe relative path."
                    ));
                }
                let Some(content) = content.as_str() else {
                    errors.push(format!("Template file {path:?} must be text."));
                    continue;
                };
                total += content.len();
            }
            if total > MAX_TEMPLATE_BYTES {
                errors.push("The template is larger than 2 MiB.".to_string());
            }
        }
        integrity = logical_digest(&manifest);
    } else if kind == "workflow" {
        if manifest
            .get("workflow")
            .and_then(Value::as_object)
            .is_none()
        {
            errors.push("A workflow manifest needs a workflow object.".to_string());
        }
        integrity = logical_digest(&manifest);
    }
    if version_tuple(&version).is_none() {
        errors.push("The version must be three numbers, for example 1.2.0.".to_string());
    }
    if let Some(existing) = resuming {
        if id != existing.id {
            errors.push("An update must keep the existing resource id.".to_string());
        }
        if !newer(&version, &existing.version) {
            errors.push(format!(
                "The new version must be newer than the published {}.",
                existing.version
            ));
        }
        if existing.builtin {
            errors.push("Built-in resources cannot be replaced by a submission.".to_string());
        }
    }
    if name.is_empty() {
        errors.push("A name is required.".to_string());
    }
    if !install_id.is_empty() && !safe_install_id(&install_id) {
        errors.push("The package install id is unsafe.".to_string());
    }
    if text_field(body, "documentation", MAX_TEXT_CHARS).is_empty() {
        warnings.push("No documentation was provided.".to_string());
    }
    if body.get("screenshots").is_none() {
        warnings.push("No screenshots were provided.".to_string());
    }
    if text_field(body, "license", 80).is_empty() {
        warnings.push("No license was declared.".to_string());
    }
    let facts = SubmissionFacts {
        kind,
        id,
        install_id,
        name,
        version,
        source,
        manifest,
        permissions,
        dependencies,
        min_studio,
        max_studio,
        platforms,
        integrity,
    };
    if errors.is_empty() {
        Ok((facts, warnings))
    } else {
        Err(errors)
    }
}

fn safe_relative_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 240
        && !path.starts_with('/')
        && !path.starts_with('\\')
        && !path.contains("..")
        && !path.contains(':')
        && path
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '/' | '.' | '-' | '_' | ' '))
}

pub(crate) async fn submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let admin = is_admin(&headers);
    let identity = match publisher_identity(&conn, &headers) {
        Ok(identity) => identity,
        Err(error) => return server_error(error),
    };
    let publisher =
        if admin {
            text_field(&body, "publisher", 64).to_ascii_lowercase()
        } else {
            match identity {
                Some(identity) => identity,
                None => return forbidden(
                    "Register a publisher profile and send its token in x-saarthi-publisher-token.",
                ),
            }
        };
    if publisher.is_empty() {
        return bad("A publisher name is required.");
    }
    let existing = match find_resource(&conn, &text_field(&body, "id", 64).to_ascii_lowercase()) {
        Ok(existing) => existing,
        Err(error) => return server_error(error),
    };
    if let Some(existing) = &existing {
        if !admin && existing.publisher != publisher {
            return forbidden("This publisher token does not own that resource id.");
        }
    }
    let (facts, warnings) = match validate_submission(&body, existing.as_ref()) {
        Ok(value) => value,
        Err(errors) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "ok": false, "error": "The submission did not validate.", "errors": errors })),
            )
                .into_response()
        }
    };
    let summary = {
        let explicit = text_field(&body, "summary", 240);
        if !explicit.is_empty() {
            explicit
        } else {
            text_field(&body, "description", 160)
        }
    };
    if summary.is_empty() {
        return bad("A one-line summary is required.");
    }
    let description = text_field(&body, "description", MAX_TEXT_CHARS);
    let documentation = text_field(&body, "documentation", 60_000);
    let category = {
        let value = text_field(&body, "category", 60);
        if value.is_empty() {
            format!(
                "{}s",
                facts.kind.chars().next().unwrap_or('R').to_uppercase()
            )
        } else {
            value
        }
    };
    let tags = array_field(&body, "tags");
    let screenshots = array_field(&body, "screenshots");
    for screenshot in &screenshots {
        if !screenshot.starts_with("https://") {
            return bad(
                "Screenshots must be https URLs; local files are not uploaded by this build.",
            );
        }
    }
    let license = text_field(&body, "license", 80);
    let repository = text_field(&body, "repository", 500);
    if !repository.is_empty() && !repository.starts_with("https://") {
        return bad("The repository URL must start with https://.");
    }
    let notes = text_field(&body, "releaseNotes", 8_000);
    let stamp = now();
    let submission_id = uuid::Uuid::new_v4().to_string();
    let existing_version = existing.as_ref().map(|item| item.version.clone());
    let validation = json!({ "warnings": warnings, "validatedAt": stamp });
    let result = (|| -> Result<(), String> {
        let tx = conn
            .unchecked_transaction()
            .map_err(|error| error.to_string())?;
        if let Some(existing) = &existing {
            tx.execute(
                "UPDATE marketplace_resources SET name=?2, summary=?3, description=?4,
                 documentation=?5, category=?6, tags=?7, min_studio=?8, max_studio=?9,
                 platforms=?10, permissions=?11, dependencies=?12, source=?13, install_id=?14,
                 manifest=?15, screenshots=?16, license=?17, repository=?18, updated_at=?19
                 WHERE id=?1",
                params![
                    existing.id,
                    facts.name,
                    summary,
                    description,
                    documentation,
                    category,
                    json!(tags).to_string(),
                    facts.min_studio,
                    facts.max_studio,
                    json!(facts.platforms).to_string(),
                    json!(facts.permissions).to_string(),
                    json!(facts.dependencies).to_string(),
                    facts.source,
                    facts.install_id,
                    facts.manifest.to_string(),
                    json!(screenshots).to_string(),
                    license,
                    repository,
                    stamp
                ],
            )
            .map_err(|error| error.to_string())?;
        } else {
            tx.execute(
                "INSERT INTO marketplace_resources
                 (id, kind, name, summary, description, documentation, author, publisher,
                  publisher_verified, category, tags, version, min_studio, max_studio,
                  platforms, permissions, dependencies, source, install_id, builtin, manifest,
                  screenshots, license, repository, featured, deprecated, security_status,
                  status, installs, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9, ?10, ?11, ?12, ?13, ?14,
                         ?15, ?16, ?17, ?18, 0, ?19, ?20, ?21, ?22, 0, 0, 'unreviewed',
                         'draft', 0, ?23, ?23)",
                params![
                    facts.id,
                    facts.kind,
                    facts.name,
                    summary,
                    description,
                    documentation,
                    publisher,
                    publisher,
                    category,
                    json!(tags).to_string(),
                    facts.version,
                    facts.min_studio,
                    facts.max_studio,
                    json!(facts.platforms).to_string(),
                    json!(facts.permissions).to_string(),
                    json!(facts.dependencies).to_string(),
                    facts.source,
                    facts.install_id,
                    facts.manifest.to_string(),
                    json!(screenshots).to_string(),
                    license,
                    repository,
                    stamp
                ],
            )
            .map_err(|error| error.to_string())?;
        }
        tx.execute(
            "INSERT INTO marketplace_versions
             (resource_id, version, notes, source, manifest, integrity, min_studio, max_studio,
              status, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'draft', ?9)",
            params![
                facts.id,
                facts.version,
                notes,
                facts.source,
                facts.manifest.to_string(),
                facts.integrity,
                facts.min_studio,
                facts.max_studio,
                stamp
            ],
        )
        .map_err(|error| {
            if error.to_string().contains("UNIQUE") {
                format!(
                    "Version {} already exists for this resource.",
                    facts.version
                )
            } else {
                error.to_string()
            }
        })?;
        tx.execute(
            "INSERT INTO marketplace_submissions
             (id, resource_id, version, publisher, status, validation, review_note, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'draft', ?5, '', ?6, ?6)",
            params![
                submission_id,
                facts.id,
                facts.version,
                publisher,
                validation.to_string(),
                stamp
            ],
        )
        .map_err(|error| error.to_string())?;
        tx.commit().map_err(|error| error.to_string())?;
        Ok(())
    })();
    if let Err(error) = result {
        return conflict(error);
    }
    audit(
        &conn,
        "submission-create",
        &publisher,
        &facts.id,
        &facts.version,
    );
    ok(json!({
        "ok": true,
        "submission": {
            "id": submission_id,
            "resourceId": facts.id,
            "version": facts.version,
            "status": "draft",
            "validation": validation,
        },
        "previousVersion": existing_version,
        "next": "Call /api/marketplace/submissions/{id}/submit to request review."
    }))
}

pub(crate) async fn request_review(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
) -> Response {
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let submission: Option<(String, String, String, String)> = match conn
        .query_row(
            "SELECT resource_id, version, publisher, status FROM marketplace_submissions WHERE id=?1",
            [&id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
    {
        Ok(submission) => submission,
        Err(error) => return server_error(error),
    };
    let Some((resource_id, version, publisher, status)) = submission else {
        return not_found("No such submission.");
    };
    let identity = match publisher_identity(&conn, &headers) {
        Ok(identity) => identity,
        Err(error) => return server_error(error),
    };
    if !is_admin(&headers) && identity.as_deref() != Some(publisher.as_str()) {
        return forbidden("The publisher token does not own this submission.");
    }
    if status != "draft" && status != "rejected" {
        return conflict(format!("A {status} submission cannot be sent for review."));
    }
    let tx = match conn.unchecked_transaction() {
        Ok(tx) => tx,
        Err(error) => return server_error(error),
    };
    if let Err(error) = tx.execute(
        "UPDATE marketplace_submissions SET status='pending_review', updated_at=?2 WHERE id=?1",
        params![id, now()],
    ) {
        return server_error(error);
    }
    if let Err(error) = tx.execute(
        "UPDATE marketplace_resources SET status='pending_review', updated_at=?2
         WHERE id=?1 AND status='draft'",
        params![resource_id, now()],
    ) {
        return server_error(error);
    }
    if let Err(error) = tx.commit() {
        return server_error(error);
    }
    audit(
        &conn,
        "submission-review-request",
        &publisher,
        &resource_id,
        &version,
    );
    ok(json!({
        "ok": true,
        "status": "pending_review",
        "message": "Submitted for local administrator review. Approval requires the configured administrator token."
    }))
}

pub(crate) async fn approve_submission(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if !is_admin(&headers) {
        return forbidden(format!(
            "Administrator authorization is required. Configure {ADMIN_TOKEN_ENV} and send it in {ADMIN_TOKEN_HEADER}."
        ));
    }
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let submission: Option<(String, String, String, String)> = match conn
        .query_row(
            "SELECT resource_id, version, publisher, status FROM marketplace_submissions WHERE id=?1",
            [&id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
    {
        Ok(submission) => submission,
        Err(error) => return server_error(error),
    };
    let Some((resource_id, version, publisher, status)) = submission else {
        return not_found("No such submission.");
    };
    if status != "pending_review" {
        return conflict(format!("A {status} submission cannot be approved."));
    }
    let note = text_field(&body, "note", 2_000);
    let tx = match conn.unchecked_transaction() {
        Ok(tx) => tx,
        Err(error) => return server_error(error),
    };
    if let Err(error) = tx.execute(
        "UPDATE marketplace_versions SET status='published' WHERE resource_id=?1 AND version=?2",
        params![resource_id, version],
    ) {
        return server_error(error);
    }
    if let Err(error) = tx.execute(
        "UPDATE marketplace_resources SET version=?2, status='published',
         security_status='reviewed-local', updated_at=?3 WHERE id=?1",
        params![resource_id, version, now()],
    ) {
        return server_error(error);
    }
    if let Err(error) = tx.execute(
        "UPDATE marketplace_submissions SET status='approved', review_note=?2, updated_at=?3 WHERE id=?1",
        params![id, note, now()],
    ) {
        return server_error(error);
    }
    if let Err(error) = tx.commit() {
        return server_error(error);
    }
    audit(&conn, "submission-approve", "admin", &resource_id, &version);
    ok(
        json!({ "ok": true, "status": "published", "resourceId": resource_id, "version": version, "publisher": publisher }),
    )
}

pub(crate) async fn reject_submission(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if !is_admin(&headers) {
        return forbidden("Administrator authorization is required.");
    }
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let note = text_field(&body, "note", 2_000);
    if note.is_empty() {
        return bad("Give the publisher a reason for the rejection.");
    }
    let changed = match conn.execute(
        "UPDATE marketplace_submissions SET status='rejected', review_note=?2, updated_at=?3
         WHERE id=?1 AND status='pending_review'",
        params![id, note, now()],
    ) {
        Ok(changed) => changed,
        Err(error) => return server_error(error),
    };
    if changed == 0 {
        return conflict("That submission is not waiting for review.");
    }
    audit(&conn, "submission-reject", "admin", "", &note);
    ok(json!({ "ok": true, "status": "rejected" }))
}

// ---------------------------------------------------------------------------
// Administration

fn require_admin(headers: &HeaderMap) -> Option<Response> {
    if is_admin(headers) {
        None
    } else {
        Some(forbidden(format!(
            "Administrator authorization is required. Configure {ADMIN_TOKEN_ENV} and send it in {ADMIN_TOKEN_HEADER}."
        )))
    }
}

pub(crate) async fn admin_reports(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if let Some(response) = require_admin(&headers) {
        return response;
    }
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let status = raw_query(&query, "status");
    let mut stmt = match conn.prepare(
        "SELECT r.id, r.resource_id, r.review_id, r.reason, r.details, r.status,
                r.created_at, r.resolved_at, p.name
         FROM marketplace_reports r LEFT JOIN marketplace_resources p ON p.id=r.resource_id
         WHERE (?1='' OR r.status=?1) ORDER BY r.created_at DESC LIMIT 200",
    ) {
        Ok(stmt) => stmt,
        Err(error) => return server_error(error),
    };
    let rows = match stmt.query_map([status], |row| {
        Ok(json!({
            "id": row.get::<_, String>(0)?,
            "resourceId": row.get::<_, String>(1)?,
            "reviewId": row.get::<_, String>(2)?,
            "reason": row.get::<_, String>(3)?,
            "details": row.get::<_, String>(4)?,
            "status": row.get::<_, String>(5)?,
            "createdAt": row.get::<_, f64>(6)?,
            "resolvedAt": row.get::<_, Option<f64>>(7)?,
            "resourceName": row.get::<_, Option<String>>(8)?,
        }))
    }) {
        Ok(rows) => rows,
        Err(error) => return server_error(error),
    };
    let mut items = Vec::new();
    for row in rows {
        match row {
            Ok(value) => items.push(value),
            Err(error) => return server_error(error),
        }
    }
    ok(json!({ "ok": true, "items": items }))
}

pub(crate) async fn resolve_report(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
) -> Response {
    if let Some(response) = require_admin(&headers) {
        return response;
    }
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    match conn.execute(
        "UPDATE marketplace_reports SET status='resolved', resolved_at=?2 WHERE id=?1",
        params![id, now()],
    ) {
        Ok(changed) if changed > 0 => {
            audit(&conn, "report-resolve", "admin", "", &id);
            ok(json!({ "ok": true }))
        }
        Ok(_) => not_found("No such report."),
        Err(error) => server_error(error),
    }
}

pub(crate) async fn moderate_review(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(response) = require_admin(&headers) {
        return response;
    }
    let status = text_field(&body, "status", 20);
    if !matches!(status.as_str(), "visible" | "hidden") {
        return bad("Review status must be visible or hidden.");
    }
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    match conn.execute(
        "UPDATE marketplace_reviews SET status=?2, updated_at=?3 WHERE id=?1",
        params![id, status, now()],
    ) {
        Ok(changed) if changed > 0 => {
            audit(
                &conn,
                "review-moderate",
                "admin",
                "",
                &format!("{id}:{status}"),
            );
            ok(json!({ "ok": true, "status": status }))
        }
        Ok(_) => not_found("No such review."),
        Err(error) => server_error(error),
    }
}

pub(crate) async fn suspend_resource(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(response) = require_admin(&headers) {
        return response;
    }
    let suspended = body
        .get("suspended")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let reason = text_field(&body, "reason", 1_000);
    let status = if suspended { "suspended" } else { "published" };
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    match conn.execute(
        "UPDATE marketplace_resources SET status=?2, updated_at=?3 WHERE id=?1",
        params![id, status, now()],
    ) {
        Ok(changed) if changed > 0 => {
            audit(
                &conn,
                if suspended {
                    "resource-suspend"
                } else {
                    "resource-resume"
                },
                "admin",
                &id,
                &reason,
            );
            ok(json!({ "ok": true, "status": status }))
        }
        Ok(_) => not_found("No such resource."),
        Err(error) => server_error(error),
    }
}

pub(crate) async fn set_publisher_state(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(response) = require_admin(&headers) {
        return response;
    }
    let suspended = body.get("suspended").and_then(Value::as_bool);
    let verified = body.get("verified").and_then(Value::as_bool);
    if suspended.is_none() && verified.is_none() {
        return bad("Set suspended or verified.");
    }
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    if let Some(suspended) = suspended {
        if let Err(error) = conn.execute(
            "UPDATE marketplace_publishers SET suspended=?2 WHERE name=?1",
            params![name, suspended as i64],
        ) {
            return server_error(error);
        }
        if suspended {
            let _ = conn.execute(
                "UPDATE marketplace_resources SET status='suspended', updated_at=?2
                 WHERE publisher=?1 AND status='published'",
                params![name, now()],
            );
        }
    }
    if let Some(verified) = verified {
        if let Err(error) = conn.execute(
            "UPDATE marketplace_publishers SET verified=?2 WHERE name=?1",
            params![name, verified as i64],
        ) {
            return server_error(error);
        }
        if let Err(error) = conn.execute(
            "UPDATE marketplace_resources SET publisher_verified=?2 WHERE publisher=?1",
            params![name, verified as i64],
        ) {
            return server_error(error);
        }
    }
    audit(&conn, "publisher-state", "admin", "", &name);
    ok(json!({ "ok": true }))
}

pub(crate) async fn admin_audit(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(response) = require_admin(&headers) {
        return response;
    }
    let conn = match crate::open_db(&state.database_path) {
        Ok(conn) => conn,
        Err(error) => return server_error(error),
    };
    let mut stmt = match conn.prepare(
        "SELECT id, action, actor, resource_id, detail, created_at FROM marketplace_audit
         ORDER BY created_at DESC LIMIT 300",
    ) {
        Ok(stmt) => stmt,
        Err(error) => return server_error(error),
    };
    let rows = match stmt.query_map([], |row| {
        Ok(json!({
            "id": row.get::<_, i64>(0)?,
            "action": row.get::<_, String>(1)?,
            "actor": row.get::<_, String>(2)?,
            "resourceId": row.get::<_, String>(3)?,
            "detail": row.get::<_, String>(4)?,
            "createdAt": row.get::<_, f64>(5)?,
        }))
    }) {
        Ok(rows) => rows,
        Err(error) => return server_error(error),
    };
    let mut items = Vec::new();
    for row in rows {
        match row {
            Ok(value) => items.push(value),
            Err(error) => return server_error(error),
        }
    }
    ok(json!({ "ok": true, "items": items }))
}

// ---------------------------------------------------------------------------
// Project templates

struct TemplateDef {
    id: &'static str,
    name: &'static str,
    summary: &'static str,
    language: &'static str,
    framework: &'static str,
    dependencies: &'static [&'static str],
    files: &'static [&'static str],
    setup: &'static str,
}

impl TemplateDef {
    fn manifest(&self) -> Value {
        json!({
            "format": "sarthi.template",
            "language": self.language,
            "framework": self.framework,
            "dependencies": self.dependencies,
            "previewFiles": self.files,
            "setup": self.setup,
        })
    }
}

fn builtin_templates() -> Vec<TemplateDef> {
    vec![
        TemplateDef {
            id: "rust-cli",
            name: "Rust Command-Line App",
            summary: "A Cargo binary with argument parsing and a tested library function.",
            language: "Rust",
            framework: "Cargo",
            dependencies: &[],
            files: &["Cargo.toml", "src/main.rs", "src/lib.rs", "tests/greet.rs", "README.md", ".gitignore"],
            setup: "cargo run -- World",
        },
        TemplateDef {
            id: "python-cli",
            name: "Python Command-Line App",
            summary: "A src-layout Python package with argparse, pytest and a console entry point.",
            language: "Python",
            framework: "setuptools",
            dependencies: &["pytest"],
            files: &["pyproject.toml", "src/app/__init__.py", "src/app/main.py", "tests/test_main.py", "README.md", ".gitignore"],
            setup: "python -m pip install -e . && python -m pytest",
        },
        TemplateDef {
            id: "java-cli",
            name: "Java Command-Line App",
            summary: "A Maven project for Java 17 with a runnable main class and JUnit test.",
            language: "Java",
            framework: "Maven",
            dependencies: &["junit-jupiter"],
            files: &["pom.xml", "src/main/java/dev/saarthi/App.java", "src/test/java/dev/saarthi/AppTest.java", "README.md", ".gitignore"],
            setup: "mvn test && mvn exec:java -Dexec.args=World",
        },
        TemplateDef {
            id: "web-app",
            name: "Web App",
            summary: "A small Vite-style browser app with vanilla modules and no runtime dependencies.",
            language: "JavaScript",
            framework: "Browser modules",
            dependencies: &[],
            files: &["package.json", "index.html", "src/main.js", "src/style.css", "README.md", ".gitignore"],
            setup: "npm install && npm run dev",
        },
        TemplateDef {
            id: "api-service",
            name: "Backend API",
            summary: "A dependency-free Node HTTP API with health and JSON echo routes.",
            language: "JavaScript",
            framework: "Node HTTP",
            dependencies: &[],
            files: &["package.json", "src/server.js", "README.md", ".gitignore"],
            setup: "npm start",
        },
        TemplateDef {
            id: "ai-project",
            name: "AI / ML Project",
            summary: "A Python OpenAI-compatible client with an offline prompt fixture and no hard-coded key.",
            language: "Python",
            framework: "OpenAI-compatible API",
            dependencies: &["openai", "python-dotenv"],
            files: &["requirements.txt", "app.py", ".env.example", "README.md", ".gitignore"],
            setup: "python -m venv .venv && . .venv/bin/activate && pip install -r requirements.txt && python app.py",
        },
        TemplateDef {
            id: "database-app",
            name: "Database Application",
            summary: "A SQLite schema and a Python data-access layer with a real migration file.",
            language: "Python",
            framework: "SQLite",
            dependencies: &[],
            files: &["schema.sql", "app.py", "README.md", ".gitignore"],
            setup: "python app.py",
        },
        TemplateDef {
            id: "desktop-app",
            name: "Desktop Application",
            summary: "A cross-platform Tkinter window with a working form and status line.",
            language: "Python",
            framework: "Tkinter",
            dependencies: &[],
            files: &["main.py", "README.md", ".gitignore"],
            setup: "python main.py",
        },
        TemplateDef {
            id: "general-project",
            name: "General Software Project",
            summary: "A language-neutral repository with a Makefile, architecture note and contribution guide.",
            language: "Any",
            framework: "Make",
            dependencies: &[],
            files: &["README.md", "Makefile", "docs/architecture.md", "CONTRIBUTING.md", ".gitignore"],
            setup: "make check",
        },
    ]
}

fn package_name(name: &str) -> String {
    let mut clean = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            clean.push(ch.to_ascii_lowercase());
        } else if !clean.ends_with('-') {
            clean.push('-');
        }
    }
    let clean = clean.trim_matches('-').to_string();
    if clean.is_empty() {
        "project".to_string()
    } else {
        clean
    }
}

fn builtin_template_files(id: &str, project: &str) -> Option<BTreeMap<String, String>> {
    let package = package_name(project);
    let crate_name = package.replace('-', "_");
    let mut files = BTreeMap::new();
    let add = |files: &mut BTreeMap<String, String>, path: &str, content: &str| {
        files.insert(
            path.to_string(),
            content
                .replace("{{project}}", project)
                .replace("{{package}}", &package)
                .replace("{{crate}}", &crate_name),
        );
    };
    match id {
        "rust-cli" => {
            add(&mut files, "Cargo.toml", "[package]\nname = \"{{package}}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n");
            add(&mut files, "src/main.rs", "fn main() {\n    let name = std::env::args().nth(1).unwrap_or_else(|| \"World\".to_string());\n    println!(\"{}\", {{crate}}::greet(&name));\n}\n");
            add(&mut files, "src/lib.rs", "/// Return the greeting this project prints.\npub fn greet(name: &str) -> String {\n    format!(\"Hello, {name}!\")\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn greets_a_name() {\n        assert_eq!(greet(\"Ada\"), \"Hello, Ada!\");\n    }\n}\n");
            add(&mut files, "tests/greet.rs", "#[test]\nfn the_library_is_usable_from_an_integration_test() {\n    assert_eq!({{crate}}::greet(\"integration\"), \"Hello, integration!\");\n}\n");
            add(&mut files, "README.md", "# {{project}}\n\nA Rust command-line application generated by Saarthi Studio.\n\n## Run\n\n```sh\ncargo run -- World\n```\n\n## Test\n\n```sh\ncargo test\n```\n");
            add(&mut files, ".gitignore", "/target\n");
            Some(files)
        }
        "python-cli" => {
            add(&mut files, "pyproject.toml", "[build-system]\nrequires = [\"setuptools>=68\"]\nbuild-backend = \"setuptools.build_meta\"\n\n[project]\nname = \"{{package}}\"\nversion = \"0.1.0\"\ndescription = \"Generated by Saarthi Studio\"\nrequires-python = \">=3.10\"\n\n[project.scripts]\n{{package}} = \"app.main:main\"\n\n[tool.setuptools.packages.find]\nwhere = [\"src\"]\n\n[tool.pytest.ini_options]\npythonpath = [\"src\"]\n");
            add(
                &mut files,
                "src/app/__init__.py",
                "\"\"\"Application package.\"\"\"\n\n__version__ = \"0.1.0\"\n",
            );
            add(&mut files, "src/app/main.py", "import argparse\n\n\ndef greeting(name: str) -> str:\n    return f\"Hello, {name}!\"\n\n\ndef main() -> None:\n    parser = argparse.ArgumentParser(description=\"{{project}}\")\n    parser.add_argument(\"name\", nargs=\"?\", default=\"World\")\n    args = parser.parse_args()\n    print(greeting(args.name))\n\n\nif __name__ == \"__main__\":\n    main()\n");
            add(&mut files, "tests/test_main.py", "from app.main import greeting\n\n\ndef test_greeting() -> None:\n    assert greeting(\"Ada\") == \"Hello, Ada!\"\n");
            add(&mut files, "README.md", "# {{project}}\n\nA Python command-line application generated by Saarthi Studio.\n\n```sh\npython -m pip install -e .\n{{package}} World\npython -m pytest\n```\n");
            add(
                &mut files,
                ".gitignore",
                "__pycache__/\n*.egg-info/\n.venv/\n.pytest_cache/\n",
            );
            Some(files)
        }
        "java-cli" => {
            add(&mut files, "pom.xml", "<project xmlns=\"http://maven.apache.org/POM/4.0.0\">\n  <modelVersion>4.0.0</modelVersion>\n  <groupId>dev.saarthi</groupId>\n  <artifactId>{{package}}</artifactId>\n  <version>0.1.0</version>\n  <properties>\n    <maven.compiler.release>17</maven.compiler.release>\n    <project.build.sourceEncoding>UTF-8</project.build.sourceEncoding>\n  </properties>\n  <dependencies>\n    <dependency>\n      <groupId>org.junit.jupiter</groupId>\n      <artifactId>junit-jupiter</artifactId>\n      <version>5.10.2</version>\n      <scope>test</scope>\n    </dependency>\n  </dependencies>\n  <build>\n    <plugins>\n      <plugin>\n        <groupId>org.apache.maven.plugins</groupId>\n        <artifactId>maven-surefire-plugin</artifactId>\n        <version>3.2.5</version>\n      </plugin>\n    </plugins>\n  </build>\n</project>\n");
            add(&mut files, "src/main/java/dev/saarthi/App.java", "package dev.saarthi;\n\npublic final class App {\n    private App() {}\n\n    public static String greeting(String name) {\n        return \"Hello, \" + name + \"!\";\n    }\n\n    public static void main(String[] args) {\n        String name = args.length > 0 ? args[0] : \"World\";\n        System.out.println(greeting(name));\n    }\n}\n");
            add(&mut files, "src/test/java/dev/saarthi/AppTest.java", "package dev.saarthi;\n\nimport static org.junit.jupiter.api.Assertions.assertEquals;\nimport org.junit.jupiter.api.Test;\n\nclass AppTest {\n    @Test\n    void greetsAName() {\n        assertEquals(\"Hello, Ada!\", App.greeting(\"Ada\"));\n    }\n}\n");
            add(&mut files, "README.md", "# {{project}}\n\nA Java 17 Maven project generated by Saarthi Studio.\n\n```sh\nmvn test\nmvn package\n```\n");
            add(&mut files, ".gitignore", "target/\n");
            Some(files)
        }
        "web-app" => {
            add(&mut files, "package.json", "{\n  \"name\": \"{{package}}\",\n  \"private\": true,\n  \"version\": \"0.1.0\",\n  \"type\": \"module\",\n  \"scripts\": {\n    \"dev\": \"python3 -m http.server 5173\",\n    \"start\": \"python3 -m http.server 5173\"\n  }\n}\n");
            add(&mut files, "index.html", "<!doctype html>\n<html lang=\"en\">\n<head>\n  <meta charset=\"utf-8\">\n  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n  <title>{{project}}</title>\n  <link rel=\"stylesheet\" href=\"/src/style.css\">\n</head>\n<body>\n  <main>\n    <h1>{{project}}</h1>\n    <p id=\"message\">Loading…</p>\n    <button id=\"action\" type=\"button\">Say hello</button>\n  </main>\n  <script type=\"module\" src=\"/src/main.js\"></script>\n</body>\n</html>\n");
            add(&mut files, "src/main.js", "const message = document.querySelector('#message');\nconst action = document.querySelector('#action');\n\nif (!message || !action) {\n  throw new Error('The page structure changed.');\n}\n\nmessage.textContent = 'The app is running.';\naction.addEventListener('click', () => {\n  message.textContent = 'Hello from {{project}}.';\n});\n");
            add(&mut files, "src/style.css", ":root { color-scheme: dark; --bg: #061111; --surface: #0c1b1a; --text: #efede4; --accent: #6b7fff; }\nbody { margin: 0; min-height: 100vh; display: grid; place-items: center; background: var(--bg); color: var(--text); font: 16px/1.6 system-ui, sans-serif; }\nmain { padding: 2rem; border: 1px solid #1d3230; border-radius: 12px; background: var(--surface); }\nbutton { padding: .6rem 1rem; border: 0; border-radius: 8px; background: var(--accent); color: #0a0c1e; font: inherit; cursor: pointer; }\n");
            add(&mut files, "README.md", "# {{project}}\n\nA browser app generated by Saarthi Studio. It uses native ES modules and needs no build step.\n\n```sh\nnpm run dev\n```\n\nOpen http://localhost:5173.\n");
            add(&mut files, ".gitignore", "node_modules/\n.DS_Store\n");
            Some(files)
        }
        "api-service" => {
            add(&mut files, "package.json", "{\n  \"name\": \"{{package}}\",\n  \"private\": true,\n  \"version\": \"0.1.0\",\n  \"type\": \"module\",\n  \"scripts\": { \"start\": \"node src/server.js\" }\n}\n");
            add(&mut files, "src/server.js", "import { createServer } from 'node:http';\n\nconst port = Number(process.env.PORT || 3000);\n\nconst server = createServer((request, response) => {\n  const url = new URL(request.url, `http://${request.headers.host}`);\n  response.setHeader('content-type', 'application/json; charset=utf-8');\n\n  if (url.pathname === '/health') {\n    response.end(JSON.stringify({ ok: true, service: '{{package}}' }));\n    return;\n  }\n\n  if (url.pathname === '/echo' && request.method === 'POST') {\n    let body = '';\n    request.on('data', (chunk) => { body += chunk; });\n    request.on('end', () => {\n      try {\n        response.end(JSON.stringify({ received: JSON.parse(body || '{}') }));\n      } catch {\n        response.statusCode = 400;\n        response.end(JSON.stringify({ error: 'Invalid JSON.' }));\n      }\n    });\n    return;\n  }\n\n  response.statusCode = 404;\n  response.end(JSON.stringify({ error: 'Not found.' }));\n});\n\nserver.listen(port, '127.0.0.1', () => {\n  console.log(`{{project}} listening on http://127.0.0.1:${port}`);\n});\n");
            add(&mut files, "README.md", "# {{project}}\n\nA dependency-free Node HTTP API generated by Saarthi Studio.\n\n```sh\nnpm start\ncurl http://127.0.0.1:3000/health\n```\n");
            add(&mut files, ".gitignore", "node_modules/\n.env\n");
            Some(files)
        }
        "ai-project" => {
            add(
                &mut files,
                "requirements.txt",
                "openai>=1.30\npython-dotenv>=1.0\n",
            );
            add(&mut files, "app.py", "import os\nfrom openai import OpenAI\nfrom dotenv import load_dotenv\n\nload_dotenv()\n\nclient = OpenAI(\n    api_key=os.environ.get(\"OPENAI_API_KEY\"),\n    base_url=os.environ.get(\"OPENAI_BASE_URL\", \"https://api.openai.com/v1\"),\n)\n\ndef main() -> None:\n    response = client.chat.completions.create(\n        model=os.environ.get(\"OPENAI_MODEL\", \"gpt-4o-mini\"),\n        messages=[{\"role\": \"user\", \"content\": \"Say hello in one sentence.\"}],\n    )\n    print(response.choices[0].message.content)\n\n\nif __name__ == \"__main__\":\n    main()\n");
            add(&mut files, ".env.example", "OPENAI_API_KEY=\nOPENAI_BASE_URL=https://api.openai.com/v1\nOPENAI_MODEL=gpt-4o-mini\n");
            add(&mut files, "README.md", "# {{project}}\n\nAn AI project generated by Saarthi Studio. It works with any OpenAI-compatible endpoint, including a local server.\n\n```sh\npython -m venv .venv\n. .venv/bin/activate\npip install -r requirements.txt\ncp .env.example .env\n# put your key and base URL in .env\npython app.py\n```\n\nNever commit `.env`.\n");
            add(&mut files, ".gitignore", ".env\n.venv/\n__pycache__/\n");
            Some(files)
        }
        "database-app" => {
            add(&mut files, "schema.sql", "PRAGMA foreign_keys = ON;\n\nCREATE TABLE IF NOT EXISTS items (\n    id INTEGER PRIMARY KEY AUTOINCREMENT,\n    name TEXT NOT NULL,\n    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP\n);\n");
            add(&mut files, "app.py", "import sqlite3\nfrom pathlib import Path\n\nDB = Path(__file__).with_name('app.db')\n\ndef connect() -> sqlite3.Connection:\n    conn = sqlite3.connect(DB)\n    conn.row_factory = sqlite3.Row\n    return conn\n\ndef initialize() -> None:\n    with connect() as conn:\n        conn.executescript(Path(__file__).with_name('schema.sql').read_text())\n\ndef add_item(name: str) -> None:\n    with connect() as conn:\n        conn.execute('INSERT INTO items (name) VALUES (?)', (name,))\n\ndef list_items() -> list[dict]:\n    with connect() as conn:\n        return [dict(row) for row in conn.execute('SELECT id, name, created_at FROM items ORDER BY id')]\n\nif __name__ == '__main__':\n    initialize()\n    add_item('First item')\n    print(list_items())\n");
            add(&mut files, "README.md", "# {{project}}\n\nA SQLite application generated by Saarthi Studio. `app.py` creates the database from `schema.sql` and exercises the data-access layer.\n\n```sh\npython app.py\n```\n");
            add(&mut files, ".gitignore", "*.db\n__pycache__/\n");
            Some(files)
        }
        "desktop-app" => {
            add(&mut files, "main.py", "import tkinter as tk\nfrom tkinter import ttk\n\nroot = tk.Tk()\nroot.title('{{project}}')\nroot.geometry('520x320')\n\nframe = ttk.Frame(root, padding=24)\nframe.pack(fill='both', expand=True)\n\nttk.Label(frame, text='{{project}}', font=('TkDefaultFont', 18, 'bold')).pack(anchor='w')\nname = tk.StringVar()\nttk.Entry(frame, textvariable=name).pack(fill='x', pady=(16, 8))\nstatus = ttk.Label(frame, text='Enter a name.')\nstatus.pack(anchor='w')\n\ndef greet() -> None:\n    value = name.get().strip() or 'World'\n    status.configure(text=f'Hello, {value}!')\n\nttk.Button(frame, text='Greet', command=greet).pack(anchor='w', pady=12)\nroot.mainloop()\n");
            add(&mut files, "README.md", "# {{project}}\n\nA cross-platform Tkinter desktop application generated by Saarthi Studio.\n\n```sh\npython main.py\n```\n");
            add(&mut files, ".gitignore", "__pycache__/\n");
            Some(files)
        }
        "general-project" => {
            add(&mut files, "README.md", "# {{project}}\n\nDescribe what this project does, how to run it and how to verify a change.\n\n## Quick start\n\n```sh\nmake check\n```\n");
            add(&mut files, "Makefile", ".PHONY: check test\n\ncheck: test\n\ntest:\n\t@echo \"Add this project's test command.\"\n");
            add(&mut files, "docs/architecture.md", "# Architecture\n\nRecord the boundaries that matter: what owns state, what crosses a process or network boundary, and which invariants must stay true.\n");
            add(&mut files, "CONTRIBUTING.md", "# Contributing\n\n1. Make a focused change.\n2. Run the project's checks.\n3. Explain the behaviour that changed and how you verified it.\n");
            add(&mut files, ".gitignore", ".DS_Store\n*.log\n");
            Some(files)
        }
        _ => None,
    }
}

fn template_files(
    resource: &Resource,
    manifest: &Value,
    project: &str,
) -> Result<BTreeMap<String, String>, String> {
    if let Some(files) = manifest.get("files").and_then(Value::as_object) {
        let mut result = BTreeMap::new();
        let mut total = 0usize;
        for (path, content) in files {
            if !safe_relative_path(path) {
                return Err(format!("Template path {path:?} is not safe."));
            }
            let Some(content) = content.as_str() else {
                return Err(format!("Template file {path:?} must be text."));
            };
            total += content.len();
            if total > MAX_TEMPLATE_BYTES {
                return Err("The template is larger than 2 MiB.".to_string());
            }
            result.insert(
                path.clone(),
                content
                    .replace("{{project}}", project)
                    .replace("{{package}}", &package_name(project)),
            );
        }
        if result.is_empty() {
            return Err("The template has no files.".to_string());
        }
        return Ok(result);
    }
    builtin_template_files(&resource.install_id, project)
        .ok_or_else(|| "This template has no generator in this build.".to_string())
}

fn generate_template(
    state: &AppState,
    resource: &Resource,
    manifest: &Value,
    body: &Value,
) -> Result<String, String> {
    let project = text_field(body, "projectName", 64);
    if project.is_empty() {
        return Err("Choose a project folder name.".to_string());
    }
    if !safe_relative_path(&project) || project.contains('/') || project.starts_with('.') {
        return Err("The project name must be one safe folder name using letters, digits, dot, dash, underscore or spaces.".to_string());
    }
    let root = match state.workspace.current_root() {
        Some(root) if root.is_dir() => root,
        _ => return Err("Open a workspace folder before generating a project.".to_string()),
    };
    let destination = root.join(&project);
    if destination.exists() {
        return Err(format!(
            "{} already exists. Choose another name; existing files are never overwritten.",
            destination.display()
        ));
    }
    let files = template_files(resource, manifest, &project)?;
    let temp = root.join(format!(".saarthi-template-{}", uuid::Uuid::new_v4()));
    let result = (|| -> Result<(), String> {
        fs::create_dir_all(&temp).map_err(|error| error.to_string())?;
        for (relative, content) in &files {
            let path = temp.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            fs::write(&path, content).map_err(|error| format!("{relative}: {error}"))?;
        }
        fs::rename(&temp, &destination).map_err(|error| error.to_string())?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_dir_all(&temp);
        return Err(error);
    }
    Ok(destination.to_string_lossy().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_resource() -> Resource {
        Resource {
            id: "sample".into(),
            kind: "theme".into(),
            name: "Sample".into(),
            summary: "A sample.".into(),
            description: String::new(),
            documentation: String::new(),
            author: "Test".into(),
            publisher: "test".into(),
            publisher_verified: false,
            category: "Themes".into(),
            tags: Vec::new(),
            version: "1.0.0".into(),
            min_studio: String::new(),
            max_studio: String::new(),
            platforms: Vec::new(),
            permissions: Vec::new(),
            dependencies: Vec::new(),
            source: String::new(),
            install_id: "sample".into(),
            builtin: true,
            manifest: json!({}),
            screenshots: Vec::new(),
            license: "MIT".into(),
            repository: String::new(),
            featured: false,
            deprecated: false,
            security_status: "builtin".into(),
            status: "published".into(),
            installs: 0,
            created_at: 0.0,
            updated_at: 0.0,
        }
    }

    #[test]
    fn initialize_seeds_real_builtins_and_no_fake_install_counts() {
        let conn = Connection::open_in_memory().expect("in-memory db");
        initialize(&conn).expect("schema and seeds");
        let resources: i64 = conn
            .query_row("SELECT COUNT(*) FROM marketplace_resources", [], |row| {
                row.get(0)
            })
            .expect("count");
        assert_eq!(resources, 16);
        let installs: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(installs), 0) FROM marketplace_resources",
                [],
                |row| row.get(0),
            )
            .expect("installs");
        assert_eq!(installs, 0);
        let reviews: i64 = conn
            .query_row("SELECT COUNT(*) FROM marketplace_reviews", [], |row| {
                row.get(0)
            })
            .expect("reviews");
        assert_eq!(reviews, 0);
    }

    #[test]
    fn versions_compare_only_three_part_numbers() {
        assert!(newer("1.2.0", "1.1.9"));
        assert!(!newer("1.2.0", "1.2.0"));
        assert!(!newer("1.2", "1.1.0"));
        assert_eq!(version_tuple("01.2.3"), Some((1, 2, 3)));
        assert_eq!(version_tuple("1.2.3-beta"), None);
    }

    #[test]
    fn compatibility_names_an_unsupported_platform() {
        let mut resource = sample_resource();
        resource.platforms = if cfg!(target_os = "linux") {
            vec!["windows".into(), "macos".into()]
        } else {
            vec!["linux".into()]
        };
        let result = compatibility(&resource);
        assert_eq!(result["compatible"], json!(false));
        assert!(result["reasons"][0]
            .as_str()
            .unwrap_or_default()
            .contains("does not support"));
    }

    #[test]
    fn theme_tokens_reject_css_execution() {
        let safe = json!({ "tokens": { "--accent": "#d97757" } });
        assert!(validate_theme(&safe).is_ok());
        let executable = json!({ "tokens": { "--accent": "url(https://example.com/x.css)" } });
        assert!(validate_theme(&executable).is_err());
        let unknown = json!({ "tokens": { "--made-up": "#fff" } });
        assert!(validate_theme(&unknown).is_err());
    }

    #[test]
    fn every_builtin_template_generates_files() {
        for template in builtin_templates() {
            let files = builtin_template_files(template.id, "my project")
                .unwrap_or_else(|| panic!("{} has no files", template.id));
            assert_eq!(
                files.len(),
                template.files.len(),
                "{} file count",
                template.id
            );
            for content in files.values() {
                assert!(!content.contains("{{project}}"));
                assert!(!content.contains("{{package}}"));
                assert!(!content.contains("{{crate}}"));
            }
            assert!(files.keys().all(|path| safe_relative_path(path)));
        }
    }

    #[test]
    fn template_submission_rejects_path_traversal() {
        let body = json!({
            "id": "bad-template",
            "kind": "template",
            "name": "Bad",
            "summary": "Bad",
            "version": "1.0.0",
            "manifest": { "files": { "../escape.txt": "no" } }
        });
        let error = validate_submission(&body, None)
            .err()
            .expect("traversal must fail");
        assert!(error.iter().any(|item| item.contains("safe relative path")));
    }

    #[test]
    fn permissions_require_explicit_approval() {
        let mut resource = sample_resource();
        resource.permissions = vec!["filesystem.read".into()];
        assert!(permissions_gate(&resource, &json!({})).is_some());
        assert!(permissions_gate(&resource, &json!({ "approve": true })).is_none());
    }

    #[test]
    fn package_digest_changes_with_content() {
        let root = std::env::temp_dir().join(format!("sarthi-digest-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).expect("temp dir");
        fs::write(root.join("a.txt"), "one").expect("write");
        let first = package_digest(&root).expect("digest");
        fs::write(root.join("a.txt"), "two").expect("write");
        let second = package_digest(&root).expect("digest");
        assert_ne!(first, second);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn install_ids_and_package_names_are_safe() {
        assert!(safe_install_id("my-skill_2"));
        assert!(!safe_install_id("../escape"));
        assert!(!safe_install_id("a/b"));
        assert_eq!(package_name("My Cool App"), "my-cool-app");
        assert_eq!(package_name("***"), "project");
    }
}
