//! Phase 19 — enterprise collaboration and team engineering.
//!
//! The app is local-first: there is no account server, so this module adds an
//! explicit collaboration identity layer on top of the existing local install.
//! A member is scoped to an organization; a session token (hashed at rest) is
//! the only thing the API accepts, and every route resolves the caller from
//! that token before it touches a row. The loopback bootstrap route can mint a
//! fresh owner session, which is the same trust boundary the local app already
//! has; remote members join through single-use invitation tokens instead.
//!
//! What is reused rather than rebuilt:
//! * `projects` — shared projects point at the existing project row;
//! * `quality::status_of` — project health on the dashboard;
//! * `multi_agent` — assigned agents run as real missions, never a new executor;
//! * Git — review diffs, branches and merge history come from the repository;
//! * `events` — the same SSE transport pattern carries collaboration events;
//! * `permissions` — agent tasks still pass the command permission before work.

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path as FsPath;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::{now_seconds, AppState};

const SESSION_TTL: f64 = 7.0 * 24.0 * 3600.0;
const INVITE_TTL: f64 = 48.0 * 3600.0;
const MAX_BODY_CHARS: usize = 20_000;
const MAX_DIFF_CHARS: usize = 200_000;
const PRESENCE_TTL_SECS: f64 = 90.0;
const ACTIVITY_RETENTION_DAYS: f64 = 365.0;

const ROLE_VIEWER: &str = "viewer";
const ROLE_REVIEWER: &str = "reviewer";
const ROLE_DEVELOPER: &str = "developer";
const ROLE_ADMIN: &str = "administrator";
const ROLE_OWNER: &str = "owner";

pub(crate) const ROLES: [&str; 5] = [
    ROLE_OWNER,
    ROLE_ADMIN,
    ROLE_DEVELOPER,
    ROLE_REVIEWER,
    ROLE_VIEWER,
];

pub(crate) const TASK_STATUSES: [&str; 7] = [
    "backlog",
    "planned",
    "in-progress",
    "in-review",
    "testing",
    "completed",
    "blocked",
];

const PRIORITIES: [&str; 4] = ["low", "medium", "high", "urgent"];

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Action {
    Read,
    Comment,
    ReviewDecide,
    KnowledgeWrite,
    TaskWrite,
    ReviewWrite,
    AgentAssign,
    ProjectManage,
    MemberManage,
    OrgManage,
    AuditRead,
}

impl Action {
    fn required(self) -> usize {
        match self {
            Action::Read => 4,
            Action::Comment | Action::ReviewDecide => 3,
            Action::KnowledgeWrite
            | Action::TaskWrite
            | Action::ReviewWrite
            | Action::AgentAssign => 2,
            Action::ProjectManage | Action::MemberManage | Action::AuditRead => 1,
            Action::OrgManage => 0,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Action::Read => "read",
            Action::Comment => "comment",
            Action::ReviewDecide => "review-decide",
            Action::KnowledgeWrite => "knowledge-write",
            Action::TaskWrite => "task-write",
            Action::ReviewWrite => "review-write",
            Action::AgentAssign => "agent-assign",
            Action::ProjectManage => "project-manage",
            Action::MemberManage => "member-manage",
            Action::OrgManage => "org-manage",
            Action::AuditRead => "audit-read",
        }
    }
}

fn rank(role: &str) -> Option<usize> {
    Some(match role {
        ROLE_OWNER => 0,
        ROLE_ADMIN => 1,
        ROLE_DEVELOPER => 2,
        ROLE_REVIEWER => 3,
        ROLE_VIEWER => 4,
        _ => return None,
    })
}

fn role_allows(role: &str, action: Action) -> bool {
    rank(role)
        .map(|rank| rank <= action.required())
        .unwrap_or(false)
}

#[derive(Clone)]
struct Member {
    id: String,
    org_id: String,
    team_id: String,
    handle: String,
    display_name: String,
    email: String,
    role: String,
    prefs: String,
}

impl Member {
    fn json(&self) -> Value {
        json!({
            "id": self.id,
            "orgId": self.org_id,
            "teamId": self.team_id,
            "handle": self.handle,
            "displayName": self.display_name,
            "email": self.email,
            "role": self.role,
            "permissions": ROLES.iter().filter(|role| **role == self.role).flat_map(|_| {
                ["read", "comment", "review-decide", "knowledge-write", "task-write", "review-write", "agent-assign", "project-manage", "member-manage", "org-manage", "audit-read"]
                    .into_iter()
                    .filter(|action| action_allows_label(&self.role, action))
                    .collect::<Vec<_>>()
            }).collect::<Vec<_>>(),
        })
    }
}

fn action_allows_label(role: &str, label: &str) -> bool {
    let action = match label {
        "read" => Action::Read,
        "comment" => Action::Comment,
        "review-decide" => Action::ReviewDecide,
        "knowledge-write" => Action::KnowledgeWrite,
        "task-write" => Action::TaskWrite,
        "review-write" => Action::ReviewWrite,
        "agent-assign" => Action::AgentAssign,
        "project-manage" => Action::ProjectManage,
        "member-manage" => Action::MemberManage,
        "org-manage" => Action::OrgManage,
        "audit-read" => Action::AuditRead,
        _ => return false,
    };
    role_allows(role, action)
}

#[derive(Clone)]
struct SharedProject {
    id: String,
    org_id: String,
    project_id: String,
    name: String,
    owner_member_id: String,
    revision: i64,
    settings: String,
}

fn db(state: &AppState) -> Result<Connection, String> {
    crate::open_db(&state.database_path).map_err(|error| format!("Database error: {error}"))
}

pub(crate) fn initialize(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS collab_organizations(
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            slug TEXT NOT NULL UNIQUE,
            owner_member_id TEXT NOT NULL DEFAULT '',
            created_at REAL NOT NULL,
            updated_at REAL NOT NULL
        );
        CREATE TABLE IF NOT EXISTS collab_teams(
            id TEXT PRIMARY KEY,
            org_id TEXT NOT NULL,
            name TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT '',
            created_at REAL NOT NULL,
            updated_at REAL NOT NULL
        );
        CREATE TABLE IF NOT EXISTS collab_members(
            id TEXT PRIMARY KEY,
            org_id TEXT NOT NULL,
            team_id TEXT NOT NULL DEFAULT '',
            handle TEXT NOT NULL,
            display_name TEXT NOT NULL,
            email TEXT NOT NULL DEFAULT '',
            role TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'active',
            prefs TEXT NOT NULL DEFAULT '{}',
            created_at REAL NOT NULL,
            updated_at REAL NOT NULL,
            UNIQUE(org_id, handle)
        );
        CREATE TABLE IF NOT EXISTS collab_sessions(
            token_hash TEXT PRIMARY KEY,
            member_id TEXT NOT NULL,
            created_at REAL NOT NULL,
            expires_at REAL NOT NULL,
            last_used REAL NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS collab_invitations(
            id TEXT PRIMARY KEY,
            org_id TEXT NOT NULL,
            team_id TEXT NOT NULL DEFAULT '',
            email TEXT NOT NULL,
            role TEXT NOT NULL,
            token_hash TEXT NOT NULL UNIQUE,
            invited_by TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'pending',
            expires_at REAL NOT NULL,
            created_at REAL NOT NULL,
            accepted_member_id TEXT NOT NULL DEFAULT ''
        );
        CREATE TABLE IF NOT EXISTS collab_projects(
            id TEXT PRIMARY KEY,
            org_id TEXT NOT NULL,
            team_id TEXT NOT NULL DEFAULT '',
            project_id TEXT NOT NULL,
            name TEXT NOT NULL,
            owner_member_id TEXT NOT NULL,
            revision INTEGER NOT NULL DEFAULT 1,
            settings TEXT NOT NULL DEFAULT '{}',
            created_at REAL NOT NULL,
            updated_at REAL NOT NULL,
            UNIQUE(org_id, project_id)
        );
        CREATE TABLE IF NOT EXISTS collab_project_members(
            project_id TEXT NOT NULL,
            member_id TEXT NOT NULL,
            role TEXT NOT NULL,
            added_at REAL NOT NULL,
            PRIMARY KEY(project_id, member_id)
        );
        CREATE TABLE IF NOT EXISTS collab_tasks(
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            title TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT '',
            acceptance TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'backlog',
            priority TEXT NOT NULL DEFAULT 'medium',
            assignee_kind TEXT NOT NULL DEFAULT '',
            assignee_id TEXT NOT NULL DEFAULT '',
            creator_member_id TEXT NOT NULL,
            deadline REAL,
            revision INTEGER NOT NULL DEFAULT 1,
            origin TEXT NOT NULL DEFAULT 'human',
            created_at REAL NOT NULL,
            updated_at REAL NOT NULL,
            completed_at REAL
        );
        CREATE TABLE IF NOT EXISTS collab_task_deps(
            task_id TEXT NOT NULL,
            depends_on TEXT NOT NULL,
            PRIMARY KEY(task_id, depends_on)
        );
        CREATE TABLE IF NOT EXISTS collab_task_comments(
            id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            author_member_id TEXT NOT NULL,
            body TEXT NOT NULL,
            created_at REAL NOT NULL
        );
        CREATE TABLE IF NOT EXISTS collab_task_history(
            id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            actor_member_id TEXT NOT NULL,
            event TEXT NOT NULL,
            detail TEXT NOT NULL DEFAULT '',
            created_at REAL NOT NULL
        );
        CREATE TABLE IF NOT EXISTS collab_reviews(
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            task_id TEXT NOT NULL DEFAULT '',
            title TEXT NOT NULL,
            branch TEXT NOT NULL,
            base_commit TEXT NOT NULL,
            head_commit TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'open',
            requested_by TEXT NOT NULL,
            created_at REAL NOT NULL,
            updated_at REAL NOT NULL
        );
        CREATE TABLE IF NOT EXISTS collab_review_files(
            review_id TEXT NOT NULL,
            path TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'modified',
            additions INTEGER NOT NULL DEFAULT 0,
            deletions INTEGER NOT NULL DEFAULT 0,
            diff TEXT NOT NULL DEFAULT '',
            PRIMARY KEY(review_id, path)
        );
        CREATE TABLE IF NOT EXISTS collab_review_reviewers(
            review_id TEXT NOT NULL,
            member_id TEXT NOT NULL,
            assigned_at REAL NOT NULL,
            PRIMARY KEY(review_id, member_id)
        );
        CREATE TABLE IF NOT EXISTS collab_review_comments(
            id TEXT PRIMARY KEY,
            review_id TEXT NOT NULL,
            author_member_id TEXT NOT NULL,
            path TEXT NOT NULL,
            line INTEGER NOT NULL DEFAULT 0,
            side TEXT NOT NULL DEFAULT 'new',
            body TEXT NOT NULL,
            created_at REAL NOT NULL
        );
        CREATE TABLE IF NOT EXISTS collab_review_decisions(
            review_id TEXT NOT NULL,
            reviewer_member_id TEXT NOT NULL,
            decision TEXT NOT NULL,
            note TEXT NOT NULL DEFAULT '',
            created_at REAL NOT NULL,
            PRIMARY KEY(review_id, reviewer_member_id)
        );
        CREATE TABLE IF NOT EXISTS collab_threads(
            id TEXT PRIMARY KEY,
            org_id TEXT NOT NULL,
            project_id TEXT NOT NULL,
            scope TEXT NOT NULL DEFAULT 'project',
            scope_id TEXT NOT NULL DEFAULT '',
            title TEXT NOT NULL,
            created_by TEXT NOT NULL,
            created_at REAL NOT NULL,
            updated_at REAL NOT NULL
        );
        CREATE TABLE IF NOT EXISTS collab_messages(
            id TEXT PRIMARY KEY,
            thread_id TEXT NOT NULL,
            author_member_id TEXT NOT NULL,
            author_kind TEXT NOT NULL DEFAULT 'human',
            body TEXT NOT NULL,
            mentions TEXT NOT NULL DEFAULT '',
            created_at REAL NOT NULL
        );
        CREATE TABLE IF NOT EXISTS collab_activity(
            id TEXT PRIMARY KEY,
            org_id TEXT NOT NULL,
            project_id TEXT NOT NULL DEFAULT '',
            actor_member_id TEXT NOT NULL DEFAULT '',
            actor_kind TEXT NOT NULL DEFAULT 'human',
            event_type TEXT NOT NULL,
            detail TEXT NOT NULL DEFAULT '',
            metadata TEXT NOT NULL DEFAULT '{}',
            created_at REAL NOT NULL
        );
        CREATE TABLE IF NOT EXISTS collab_notifications(
            id TEXT PRIMARY KEY,
            member_id TEXT NOT NULL,
            org_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            title TEXT NOT NULL,
            body TEXT NOT NULL DEFAULT '',
            link TEXT NOT NULL DEFAULT '',
            dedupe_key TEXT NOT NULL,
            read_at REAL,
            created_at REAL NOT NULL,
            UNIQUE(member_id, dedupe_key)
        );
        CREATE TABLE IF NOT EXISTS collab_knowledge(
            id TEXT PRIMARY KEY,
            org_id TEXT NOT NULL,
            project_id TEXT NOT NULL,
            title TEXT NOT NULL,
            category TEXT NOT NULL DEFAULT 'note',
            body TEXT NOT NULL,
            revision INTEGER NOT NULL DEFAULT 1,
            created_by TEXT NOT NULL,
            updated_by TEXT NOT NULL,
            created_at REAL NOT NULL,
            updated_at REAL NOT NULL
        );
        CREATE TABLE IF NOT EXISTS collab_knowledge_versions(
            id TEXT PRIMARY KEY,
            note_id TEXT NOT NULL,
            revision INTEGER NOT NULL,
            title TEXT NOT NULL,
            body TEXT NOT NULL,
            edited_by TEXT NOT NULL,
            created_at REAL NOT NULL,
            UNIQUE(note_id, revision)
        );
        CREATE TABLE IF NOT EXISTS collab_branches(
            project_id TEXT NOT NULL,
            branch TEXT NOT NULL,
            owner_member_id TEXT NOT NULL DEFAULT '',
            updated_at REAL NOT NULL,
            PRIMARY KEY(project_id, branch)
        );
        CREATE TABLE IF NOT EXISTS collab_changes(
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            task_id TEXT NOT NULL DEFAULT '',
            review_id TEXT NOT NULL DEFAULT '',
            origin TEXT NOT NULL,
            summary TEXT NOT NULL,
            files TEXT NOT NULL DEFAULT '[]',
            commit_sha TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'proposed',
            created_by TEXT NOT NULL,
            decided_by TEXT NOT NULL DEFAULT '',
            created_at REAL NOT NULL,
            decided_at REAL
        );
        CREATE TABLE IF NOT EXISTS collab_access_log(
            id TEXT PRIMARY KEY,
            member_id TEXT NOT NULL DEFAULT '',
            org_id TEXT NOT NULL DEFAULT '',
            event TEXT NOT NULL,
            detail TEXT NOT NULL DEFAULT '',
            created_at REAL NOT NULL
        );
        CREATE INDEX IF NOT EXISTS collab_access_org_time ON collab_access_log(org_id, created_at DESC);
        CREATE INDEX IF NOT EXISTS collab_access_member_time ON collab_access_log(member_id, created_at DESC);
        CREATE INDEX IF NOT EXISTS collab_activity_org_time ON collab_activity(org_id, created_at DESC);
        CREATE INDEX IF NOT EXISTS collab_activity_project_time ON collab_activity(project_id, created_at DESC);
        CREATE INDEX IF NOT EXISTS collab_notifications_member ON collab_notifications(member_id, created_at DESC);
        CREATE INDEX IF NOT EXISTS collab_tasks_project ON collab_tasks(project_id, status, updated_at DESC);
        CREATE INDEX IF NOT EXISTS collab_members_org ON collab_members(org_id, status);
        CREATE INDEX IF NOT EXISTS collab_reviews_project ON collab_reviews(project_id, status, updated_at DESC);
        CREATE INDEX IF NOT EXISTS collab_messages_thread ON collab_messages(thread_id, created_at);
        CREATE INDEX IF NOT EXISTS collab_knowledge_project ON collab_knowledge(project_id, updated_at DESC);
        CREATE INDEX IF NOT EXISTS collab_sessions_member ON collab_sessions(member_id);",
    )?;
    Ok(())
}

fn text(input: &Value, key: &str, max: usize) -> String {
    input
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(max)
        .collect()
}

fn clip(value: &str, max: usize) -> String {
    value.chars().take(max).collect()
}

fn bad(status: StatusCode, message: impl Into<String>) -> Response {
    crate::json_error(status, message.into())
}

fn id(prefix: &str) -> String {
    format!("{prefix}-{}", Uuid::new_v4().simple())
}

fn hash_token(token: &str) -> String {
    format!("{:x}", Sha256::digest(token.as_bytes()))
}

fn new_token() -> String {
    let mut bytes = [0u8; 32];
    if getrandom::getrandom(&mut bytes).is_err() {
        // A token that cannot use the OS entropy source must not be issued.
        return String::new();
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn member_from(conn: &Connection, id: &str) -> Result<Member, String> {
    conn.query_row(
        "SELECT id, org_id, team_id, handle, display_name, email, role, prefs
         FROM collab_members WHERE id=?1 AND status='active'",
        params![id],
        |row| {
            Ok(Member {
                id: row.get(0)?,
                org_id: row.get(1)?,
                team_id: row.get(2)?,
                handle: row.get(3)?,
                display_name: row.get(4)?,
                email: row.get(5)?,
                role: row.get(6)?,
                prefs: row.get(7)?,
            })
        },
    )
    .map_err(|_| "That member does not exist or is not active.".to_string())
}

fn session_member(conn: &Connection, token: &str) -> Result<Member, String> {
    if token.trim().is_empty() {
        return Err("A collaboration session is required.".to_string());
    }
    let hash = hash_token(token.trim());
    let found: Option<(String, f64)> = conn
        .query_row(
            "SELECT member_id, expires_at FROM collab_sessions WHERE token_hash=?1",
            params![hash],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .ok();
    let Some((member_id, expires)) = found else {
        access_log(
            conn,
            "",
            "",
            "auth-failed",
            "unknown or revoked session token",
        );
        return Err("The collaboration session is not valid.".to_string());
    };
    if expires <= now_seconds() {
        access_log(
            conn,
            &member_id,
            "",
            "auth-expired",
            "expired session token",
        );
        return Err("The collaboration session has expired.".to_string());
    }
    let _ = conn.execute(
        "UPDATE collab_sessions SET last_used=?1 WHERE token_hash=?2",
        params![now_seconds(), hash],
    );
    member_from(conn, &member_id)
}

fn token_from_headers(headers: &HeaderMap) -> String {
    headers
        .get("x-saarthi-collab")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string()
}

fn authenticate(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(Connection, Member), (StatusCode, String)> {
    let conn = db(state).map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error))?;
    let member = session_member(&conn, &token_from_headers(headers))
        .map_err(|error| (StatusCode::UNAUTHORIZED, error))?;
    touch_presence(&member, "");
    Ok((conn, member))
}

/// The security subsystem's view of the authenticated collaborator. It is
/// deliberately a small value, not the member row: callers get the identity
/// fields and must still ask this module for project access.
#[derive(Clone, Debug)]
pub(crate) struct Actor {
    pub member_id: String,
    pub org_id: String,
    pub role: String,
    pub handle: String,
}

pub(crate) fn actor_from_headers(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Actor, (StatusCode, String)> {
    let (_conn, member) = authenticate(state, headers)?;
    Ok(Actor {
        member_id: member.id,
        org_id: member.org_id,
        role: member.role,
        handle: member.handle,
    })
}

/// Append an authentication/session event. It is intentionally best-effort:
/// logging must never turn a valid login into a failure, and test schemas that
/// predate Phase 20 simply have no table to write to.
fn access_log(conn: &Connection, member_id: &str, org_id: &str, event: &str, detail: &str) {
    let _ = conn.execute(
        "INSERT INTO collab_access_log(id,member_id,org_id,event,detail,created_at) VALUES(?1,?2,?3,?4,?5,?6)",
        params![id("access"), member_id, org_id, event, clip(detail, 300), now_seconds()],
    );
}

fn authenticate_token(state: &AppState, token: &str) -> Result<(Connection, Member), String> {
    let conn = db(state)?;
    let member = session_member(&conn, token)?;
    Ok((conn, member))
}

fn require(member: &Member, action: Action) -> Result<(), (StatusCode, String)> {
    if role_allows(&member.role, action) {
        Ok(())
    } else {
        Err((
            StatusCode::FORBIDDEN,
            format!(
                "Your role {:?} cannot {} here; that needs a higher role.",
                member.role,
                action.as_str()
            ),
        ))
    }
}

fn project(
    conn: &Connection,
    member: &Member,
    id: &str,
) -> Result<SharedProject, (StatusCode, String)> {
    let found = conn
        .query_row(
            "SELECT id, org_id, project_id, name, owner_member_id, revision, settings
             FROM collab_projects WHERE id=?1 AND org_id=?2",
            params![id, member.org_id],
            |row| {
                Ok(SharedProject {
                    id: row.get(0)?,
                    org_id: row.get(1)?,
                    project_id: row.get(2)?,
                    name: row.get(3)?,
                    owner_member_id: row.get(4)?,
                    revision: row.get(5)?,
                    settings: row.get(6)?,
                })
            },
        )
        .map_err(|_| {
            (
                StatusCode::NOT_FOUND,
                "That project is not in your organization.".to_string(),
            )
        })?;
    Ok(found)
}

fn project_role(conn: &Connection, member: &Member, project: &SharedProject) -> Option<String> {
    if rank(&member.role) <= Some(1) {
        return Some(member.role.clone());
    }
    if project.owner_member_id == member.id {
        return Some(ROLE_OWNER.to_string());
    }
    conn.query_row(
        "SELECT role FROM collab_project_members WHERE project_id=?1 AND member_id=?2",
        params![project.id, member.id],
        |row| row.get::<_, String>(0),
    )
    .ok()
}

fn authorize_project(
    conn: &Connection,
    member: &Member,
    project_id: &str,
    action: Action,
) -> Result<(SharedProject, String), (StatusCode, String)> {
    let found = project(conn, member, project_id)?;
    let Some(role) = project_role(conn, member, &found) else {
        return Err((
            StatusCode::FORBIDDEN,
            "That project is not shared with you.".to_string(),
        ));
    };
    if !role_allows(&role, action) {
        return Err((
            StatusCode::FORBIDDEN,
            format!(
                "Your project role {role:?} cannot {} here.",
                action.as_str()
            ),
        ));
    }
    Ok((found, role))
}

fn touch_presence(member: &Member, project_id: &str) {
    let Ok(mut presence) = presence().lock() else {
        return;
    };
    let key = member.id.clone();
    let entry = presence.entry(key).or_insert_with(|| Presence {
        member_id: member.id.clone(),
        org_id: member.org_id.clone(),
        project_id: String::new(),
        editing: String::new(),
        at: now_seconds(),
    });
    entry.at = now_seconds();
    if !project_id.is_empty() {
        entry.project_id = project_id.to_string();
    }
}

struct Presence {
    member_id: String,
    org_id: String,
    project_id: String,
    editing: String,
    at: f64,
}

fn presence() -> &'static Mutex<HashMap<String, Presence>> {
    static PRESENCE: OnceLock<Mutex<HashMap<String, Presence>>> = OnceLock::new();
    PRESENCE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn presence_json(org_id: &str) -> Vec<Value> {
    let now = now_seconds();
    let Ok(mut presence) = presence().lock() else {
        return Vec::new();
    };
    presence.retain(|_, entry| now - entry.at <= PRESENCE_TTL_SECS);
    presence
        .values()
        .filter(|entry| entry.org_id == org_id)
        .map(|entry| {
            json!({
                "memberId": entry.member_id,
                "projectId": entry.project_id,
                "editing": entry.editing,
                "online": true,
                "lastSeen": entry.at,
            })
        })
        .collect()
}

#[derive(Clone)]
struct CollabHub {
    sender: broadcast::Sender<String>,
}

fn hub() -> &'static CollabHub {
    static HUB: OnceLock<CollabHub> = OnceLock::new();
    HUB.get_or_init(|| {
        let (sender, _) = broadcast::channel(512);
        CollabHub { sender }
    })
}

fn publish(org_id: &str, project_id: &str, kind: &str, detail: &str, actor: &str) {
    let _ = hub().sender.send(
        json!({
            "type": "collab-changed",
            "kind": kind,
            "orgId": org_id,
            "projectId": project_id,
            "detail": clip(detail, 300),
            "actor": actor,
            "at": now_seconds(),
        })
        .to_string(),
    );
}

fn rate_limit(key: &str, limit: u32) -> bool {
    static LIMITS: OnceLock<Mutex<HashMap<String, (Instant, u32)>>> = OnceLock::new();
    let limits = LIMITS.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut limits) = limits.lock() else {
        return false;
    };
    let now = Instant::now();
    let entry = limits.entry(key.to_string()).or_insert((now, 0));
    if now.duration_since(entry.0) > Duration::from_secs(60) {
        *entry = (now, 0);
    }
    entry.1 += 1;
    entry.1 <= limit
}

fn audit(
    conn: &Connection,
    member: &Member,
    project_id: &str,
    event_type: &str,
    detail: &str,
    metadata: Value,
) {
    let _ = conn.execute(
        "INSERT INTO collab_activity(id, org_id, project_id, actor_member_id, actor_kind, event_type, detail, metadata, created_at)
         VALUES(?1,?2,?3,?4,'human',?5,?6,?7,?8)",
        params![
            id("activity"),
            member.org_id,
            project_id,
            member.id,
            event_type,
            clip(detail, 500),
            metadata.to_string(),
            now_seconds()
        ],
    );
    publish(
        &member.org_id,
        project_id,
        event_type,
        detail,
        &member.handle,
    );
}

fn notify(
    conn: &Connection,
    member_id: &str,
    kind: &str,
    title: &str,
    body: &str,
    link: &str,
    dedupe_key: &str,
) {
    let Ok((org_id, prefs)) = conn.query_row(
        "SELECT org_id, prefs FROM collab_members WHERE id=?1",
        params![member_id],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    ) else {
        return;
    };
    if let Ok(value) = serde_json::from_str::<Value>(&prefs) {
        if value.get(kind).and_then(Value::as_bool) == Some(false) {
            return;
        }
    }
    let _ = conn.execute(
        "INSERT OR IGNORE INTO collab_notifications(id, member_id, org_id, kind, title, body, link, dedupe_key, created_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![
            id("notification"),
            member_id,
            org_id,
            kind,
            clip(title, 160),
            clip(body, 500),
            clip(link, 300),
            dedupe_key,
            now_seconds()
        ],
    );
}

fn mentioned_members(conn: &Connection, org_id: &str, body: &str) -> Vec<String> {
    let mut found = Vec::new();
    for word in body.split_whitespace() {
        if let Some(handle) = word.strip_prefix('@') {
            let handle = handle
                .trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_')
                .to_lowercase();
            if handle.is_empty() {
                continue;
            }
            if let Ok(member_id) = conn.query_row(
                "SELECT id FROM collab_members WHERE org_id=?1 AND lower(handle)=?2 AND status='active'",
                params![org_id, handle],
                |row| row.get::<_, String>(0),
            ) {
                if !found.contains(&member_id) {
                    found.push(member_id);
                }
            }
        }
    }
    found
}

// ---------------------------------------------------------------------------
// Sessions, organizations, teams and members
// ---------------------------------------------------------------------------

fn create_session(conn: &Connection, member_id: &str) -> Result<String, String> {
    let token = new_token();
    if token.is_empty() {
        return Err(
            "The operating system entropy source is unavailable; no session was issued."
                .to_string(),
        );
    }
    conn.execute(
        "INSERT INTO collab_sessions(token_hash, member_id, created_at, expires_at, last_used)
         VALUES(?1,?2,?3,?4,?3)",
        params![
            hash_token(&token),
            member_id,
            now_seconds(),
            now_seconds() + SESSION_TTL
        ],
    )
    .map_err(|error| error.to_string())?;
    let org_id: String = conn
        .query_row(
            "SELECT org_id FROM collab_members WHERE id=?1",
            params![member_id],
            |row| row.get(0),
        )
        .unwrap_or_default();
    access_log(
        conn,
        member_id,
        &org_id,
        "session-created",
        "local or invited session",
    );
    Ok(token)
}

pub(crate) fn bootstrap(state: &AppState) -> Result<Value, String> {
    let conn = db(state)?;
    let existing: Option<(String, String, String)> = conn
        .query_row(
            "SELECT o.id, o.name, o.owner_member_id FROM collab_organizations o
             ORDER BY o.created_at LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .ok();
    let (org_id, org_name, owner_id) = match existing {
        Some(found) => {
            let owner = member_from(&conn, &found.2).or_else(|_| {
                member_from(
                    &conn,
                    &conn
                        .query_row(
                            "SELECT id FROM collab_members WHERE org_id=?1 AND role IN ('owner','administrator') AND status='active' ORDER BY created_at LIMIT 1",
                            params![found.0],
                            |row| row.get::<_, String>(0),
                        )
                        .map_err(|error| error.to_string())?,
                )
            })?;
            (found.0, found.1, owner.id)
        }
        None => {
            let now = now_seconds();
            let org = id("org");
            let owner = id("member");
            let handle = "owner";
            conn.execute(
                "INSERT INTO collab_organizations(id,name,slug,owner_member_id,created_at,updated_at)
                 VALUES(?1,'Local workspace','local',?2,?3,?3)",
                params![org, owner, now],
            )
            .map_err(|error| error.to_string())?;
            conn.execute(
                "INSERT INTO collab_members(id,org_id,team_id,handle,display_name,email,role,status,prefs,created_at,updated_at)
                 VALUES(?1,?2,'',?3,'Local owner','',?4,'active','{}',?5,?5)",
                params![owner, org, handle, ROLE_OWNER, now],
            )
            .map_err(|error| error.to_string())?;
            (org, "Local workspace".to_string(), owner)
        }
    };
    let token = create_session(&conn, &owner_id)?;
    let member = member_from(&conn, &owner_id)?;
    let org_slug: String = conn
        .query_row(
            "SELECT slug FROM collab_organizations WHERE id=?1",
            params![org_id],
            |row| row.get(0),
        )
        .unwrap_or_default();
    Ok(json!({
        "ok": true,
        "token": token,
        "expiresIn": SESSION_TTL,
        "member": member.json(),
        "organization": { "id": org_id, "name": org_name, "slug": org_slug },
    }))
}

async fn bootstrap_route(State(state): State<AppState>) -> Response {
    if !rate_limit("bootstrap:loopback", 30) {
        return bad(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many session bootstrap attempts; wait a minute.",
        );
    }
    match bootstrap(&state) {
        Ok(value) => Json(value).into_response(),
        Err(error) => bad(StatusCode::INTERNAL_SERVER_ERROR, error),
    }
}

async fn sessions(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let current = hash_token(&token_from_headers(&headers));
    let now = now_seconds();
    let mut stmt = match conn.prepare(
        "SELECT token_hash, created_at, expires_at, last_used FROM collab_sessions
         WHERE member_id=?1 ORDER BY created_at DESC",
    ) {
        Ok(stmt) => stmt,
        Err(error) => return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    };
    let rows = stmt
        .query_map(params![member.id], |row| {
            let hash: String = row.get(0)?;
            Ok(json!({
                "id": hash.chars().take(16).collect::<String>(),
                "current": hash == current,
                "createdAt": row.get::<_, f64>(1)?,
                "expiresAt": row.get::<_, f64>(2)?,
                "lastUsed": row.get::<_, f64>(3)?,
                "active": row.get::<_, f64>(2)? > now,
            }))
        })
        .map(|rows| rows.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    Json(json!({ "ok": true, "memberId": member.id, "sessions": rows })).into_response()
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let hash = hash_token(&token_from_headers(&headers));
    let _ = conn.execute(
        "DELETE FROM collab_sessions WHERE token_hash=?1 AND member_id=?2",
        params![hash, member.id],
    );
    access_log(
        &conn,
        &member.id,
        &member.org_id,
        "logout",
        "session ended by the member",
    );
    Json(json!({ "ok": true, "loggedOut": true })).into_response()
}

async fn revoke_sessions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let revoke_all = input.get("all").and_then(Value::as_bool).unwrap_or(false);
    let prefix = text(&input, "id", 64);
    let current = hash_token(&token_from_headers(&headers));
    let mut removed = 0usize;
    if revoke_all {
        removed = conn
            .execute(
                "DELETE FROM collab_sessions WHERE member_id=?1 AND token_hash<>?2",
                params![member.id, current],
            )
            .unwrap_or(0);
    } else if !prefix.is_empty() {
        let hashes: Vec<String> = conn
            .prepare("SELECT token_hash FROM collab_sessions WHERE member_id=?1")
            .and_then(|mut stmt| {
                stmt.query_map(params![member.id], |row| row.get::<_, String>(0))
                    .map(|rows| rows.filter_map(Result::ok).collect())
            })
            .unwrap_or_default();
        for hash in hashes {
            if hash.starts_with(&prefix) && hash != current {
                removed += conn
                    .execute(
                        "DELETE FROM collab_sessions WHERE token_hash=?1 AND member_id=?2",
                        params![hash, member.id],
                    )
                    .unwrap_or(0);
            }
        }
    } else {
        return bad(
            StatusCode::BAD_REQUEST,
            "Choose a session id, or all: true.",
        );
    }
    access_log(
        &conn,
        &member.id,
        &member.org_id,
        "sessions-revoked",
        &format!("{removed} session(s) revoked"),
    );
    Json(json!({ "ok": true, "revoked": removed })).into_response()
}

async fn access_history(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let all = role_allows(&member.role, Action::AuditRead);
    let sql = if all {
        "SELECT l.event, l.detail, l.created_at, l.member_id, COALESCE(m.handle,'system')
         FROM collab_access_log l LEFT JOIN collab_members m ON m.id=l.member_id
         WHERE l.org_id=?1 ORDER BY l.created_at DESC LIMIT 100"
    } else {
        "SELECT l.event, l.detail, l.created_at, l.member_id, COALESCE(m.handle,'system')
         FROM collab_access_log l LEFT JOIN collab_members m ON m.id=l.member_id
         WHERE l.member_id=?2 ORDER BY l.created_at DESC LIMIT 100"
    };
    let mut stmt = match conn.prepare(sql) {
        Ok(stmt) => stmt,
        Err(error) => return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    };
    let rows = stmt
        .query_map(params![member.org_id, member.id], |row| {
            Ok(json!({
                "event": row.get::<_, String>(0)?,
                "detail": row.get::<_, String>(1)?,
                "createdAt": row.get::<_, f64>(2)?,
                "memberId": row.get::<_, String>(3)?,
                "handle": row.get::<_, String>(4)?,
            }))
        })
        .map(|rows| rows.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    Json(json!({ "ok": true, "entries": rows, "scope": if all { "organization" } else { "member" } })).into_response()
}

async fn me(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match authenticate(&state, &headers) {
        Ok((conn, member)) => {
            let org = conn
                .query_row(
                    "SELECT id, name, slug, created_at FROM collab_organizations WHERE id=?1",
                    params![member.org_id],
                    |row| {
                        Ok(json!({
                            "id": row.get::<_, String>(0)?,
                            "name": row.get::<_, String>(1)?,
                            "slug": row.get::<_, String>(2)?,
                            "createdAt": row.get::<_, f64>(3)?,
                        }))
                    },
                )
                .unwrap_or(Value::Null);
            let team = if member.team_id.is_empty() {
                Value::Null
            } else {
                conn.query_row(
                    "SELECT id, name FROM collab_teams WHERE id=?1 AND org_id=?2",
                    params![member.team_id, member.org_id],
                    |row| Ok(json!({"id": row.get::<_, String>(0)?, "name": row.get::<_, String>(1)?})),
                )
                .unwrap_or(Value::Null)
            };
            Json(json!({"ok": true, "member": member.json(), "organization": org, "team": team}))
                .into_response()
        }
        Err((status, error)) => bad(status, error),
    }
}

async fn organizations(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (_conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let Ok(conn) = db(&state) else {
        return bad(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    let mut stmt = match conn.prepare(
        "SELECT id, name, slug, owner_member_id, created_at FROM collab_organizations WHERE id=?1",
    ) {
        Ok(stmt) => stmt,
        Err(error) => return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    };
    let rows = stmt
        .query_map(params![member.org_id], |row| {
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "name": row.get::<_, String>(1)?,
                "slug": row.get::<_, String>(2)?,
                "ownerMemberId": row.get::<_, String>(3)?,
                "createdAt": row.get::<_, f64>(4)?,
            }))
        })
        .map(|rows| rows.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    Json(json!({"ok": true, "organizations": rows, "current": member.org_id})).into_response()
}

async fn create_organization(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Response {
    let (_conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    if !rate_limit(&format!("org:{}", member.id), 5) {
        return bad(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many organizations created this minute.",
        );
    }
    let name = text(&input, "name", 120);
    if name.is_empty() {
        return bad(StatusCode::BAD_REQUEST, "Name the organization.");
    }
    let slug_base: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(40)
        .collect();
    let slug = if slug_base.is_empty() {
        format!("org-{}", Uuid::new_v4().simple())
    } else {
        format!("{slug_base}-{}", &Uuid::new_v4().simple().to_string()[..6])
    };
    let Ok(conn) = db(&state) else {
        return bad(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    let org = id("org");
    let owner = id("member");
    let now = now_seconds();
    let result = conn.execute(
        "INSERT INTO collab_organizations(id,name,slug,owner_member_id,created_at,updated_at)
         VALUES(?1,?2,?3,?4,?5,?5)",
        params![org, name, slug, owner, now],
    );
    if let Err(error) = result {
        return bad(
            StatusCode::CONFLICT,
            format!("The organization could not be created: {error}"),
        );
    }
    let handle = if member.handle.is_empty() {
        "owner".to_string()
    } else {
        member.handle.clone()
    };
    let _ = conn.execute(
        "INSERT INTO collab_members(id,org_id,team_id,handle,display_name,email,role,status,prefs,created_at,updated_at)
         VALUES(?1,?2,'',?3,?4,?5,'owner','active','{}',?6,?6)",
        params![owner, org, handle, member.display_name, member.email, now],
    );
    let token = match create_session(&conn, &owner) {
        Ok(token) => token,
        Err(error) => return bad(StatusCode::INTERNAL_SERVER_ERROR, error),
    };
    // The creator is an owner of the new organization, not of any older one.
    let new_member = member_from(&conn, &owner).ok();
    if let Some(ref new_member) = new_member {
        audit(
            &conn,
            new_member,
            "",
            "organization-created",
            &format!("Created organization {name}"),
            json!({"slug": slug}),
        );
    }
    Json(json!({"ok": true, "token": token, "organization": {"id": org, "name": name, "slug": slug}, "member": new_member.map(|m| m.json())})).into_response()
}

async fn teams(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (_conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let Ok(conn) = db(&state) else {
        return bad(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    let mut stmt = match conn.prepare(
        "SELECT t.id, t.name, t.description, t.created_at,
                (SELECT COUNT(*) FROM collab_members m WHERE m.team_id=t.id AND m.status='active')
         FROM collab_teams t WHERE t.org_id=?1 ORDER BY t.name",
    ) {
        Ok(stmt) => stmt,
        Err(error) => return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    };
    let rows = stmt
        .query_map(params![member.org_id], |row| {
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "name": row.get::<_, String>(1)?,
                "description": row.get::<_, String>(2)?,
                "createdAt": row.get::<_, f64>(3)?,
                "memberCount": row.get::<_, i64>(4)?,
            }))
        })
        .map(|rows| rows.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    Json(json!({"ok": true, "teams": rows})).into_response()
}

async fn create_team(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    if let Err((status, error)) = require(&member, Action::MemberManage) {
        return bad(status, error);
    }
    let name = text(&input, "name", 120);
    if name.is_empty() {
        return bad(StatusCode::BAD_REQUEST, "Name the team.");
    }
    let team = id("team");
    let now = now_seconds();
    if let Err(error) = conn.execute(
        "INSERT INTO collab_teams(id,org_id,name,description,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?5)",
        params![team, member.org_id, name, text(&input, "description", 2000), now],
    ) {
        return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string());
    }
    audit(
        &conn,
        &member,
        "",
        "team-created",
        &format!("Created team {name}"),
        json!({"teamId": team}),
    );
    Json(json!({"ok": true, "team": {"id": team, "name": name}})).into_response()
}

async fn members(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let mut stmt = match conn.prepare(
        "SELECT m.id, m.handle, m.display_name, m.email, m.role, m.team_id, m.status, m.created_at
         FROM collab_members m WHERE m.org_id=?1 AND m.status='active' ORDER BY m.created_at",
    ) {
        Ok(stmt) => stmt,
        Err(error) => return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    };
    let rows = stmt
        .query_map(params![member.org_id], |row| {
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "handle": row.get::<_, String>(1)?,
                "displayName": row.get::<_, String>(2)?,
                "email": row.get::<_, String>(3)?,
                "role": row.get::<_, String>(4)?,
                "teamId": row.get::<_, String>(5)?,
                "status": row.get::<_, String>(6)?,
                "createdAt": row.get::<_, f64>(7)?,
            }))
        })
        .map(|rows| rows.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    Json(json!({"ok": true, "members": rows, "presence": presence_json(&member.org_id)}))
        .into_response()
}

async fn invite(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    if let Err((status, error)) = require(&member, Action::MemberManage) {
        return bad(status, error);
    }
    if !rate_limit(&format!("invite:{}", member.id), 20) {
        return bad(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many invitations this minute.",
        );
    }
    let email = text(&input, "email", 200).to_lowercase();
    if email.is_empty() || !email.contains('@') {
        return bad(StatusCode::BAD_REQUEST, "Send the invitee's email address.");
    }
    let role = text(&input, "role", 20);
    if !ROLES.contains(&role.as_str()) || role == ROLE_OWNER {
        return bad(
            StatusCode::BAD_REQUEST,
            "Invite with one of owner-independent roles: administrator, developer, reviewer or viewer. Ownership transfers, it is not invited.",
        );
    }
    let team_id = text(&input, "teamId", 80);
    if !team_id.is_empty()
        && conn
            .query_row(
                "SELECT 1 FROM collab_teams WHERE id=?1 AND org_id=?2",
                params![team_id, member.org_id],
                |_| Ok(()),
            )
            .is_err()
    {
        return bad(
            StatusCode::BAD_REQUEST,
            "That team is not in this organization.",
        );
    }
    let days = input
        .get("expiresInDays")
        .and_then(Value::as_f64)
        .unwrap_or(INVITE_TTL / 86400.0)
        .clamp(0.25, 7.0);
    let token = new_token();
    if token.is_empty() {
        return bad(
            StatusCode::INTERNAL_SERVER_ERROR,
            "No invitation token could be generated.",
        );
    }
    let invite_id = id("invite");
    let now = now_seconds();
    if let Err(error) = conn.execute(
        "INSERT INTO collab_invitations(id,org_id,team_id,email,role,token_hash,invited_by,status,expires_at,created_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,'pending',?8,?9)",
        params![
            invite_id,
            member.org_id,
            team_id,
            email,
            role,
            hash_token(&token),
            member.id,
            now + days * 24.0 * 3600.0,
            now
        ],
    ) {
        return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string());
    }
    audit(
        &conn,
        &member,
        "",
        "member-invited",
        &format!("Invited {} as {role}", email),
        json!({"invitationId": invite_id, "role": role}),
    );
    Json(json!({
        "ok": true,
        "invitation": {
            "id": invite_id,
            "email": email,
            "role": role,
            "teamId": team_id,
            "expiresAt": now + days * 24.0 * 3600.0,
            "token": token,
        },
        "warning": "This token is shown once. Send it over a channel you trust; it cannot be read back.",
    }))
    .into_response()
}

async fn invitations(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    if let Err((status, error)) = require(&member, Action::MemberManage) {
        return bad(status, error);
    }
    let mut stmt = match conn.prepare(
        "SELECT id, email, role, team_id, status, expires_at, created_at FROM collab_invitations
         WHERE org_id=?1 ORDER BY created_at DESC LIMIT 100",
    ) {
        Ok(stmt) => stmt,
        Err(error) => return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    };
    let rows = stmt
        .query_map(params![member.org_id], |row| {
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "email": row.get::<_, String>(1)?,
                "role": row.get::<_, String>(2)?,
                "teamId": row.get::<_, String>(3)?,
                "status": row.get::<_, String>(4)?,
                "expiresAt": row.get::<_, f64>(5)?,
                "createdAt": row.get::<_, f64>(6)?,
            }))
        })
        .map(|rows| rows.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    Json(json!({"ok": true, "invitations": rows})).into_response()
}

async fn accept_invitation(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    if !rate_limit("invite-accept", 30) {
        return bad(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many invitation attempts this minute.",
        );
    }
    let token = text(&input, "token", 200);
    let accept = input.get("accept").and_then(Value::as_bool).unwrap_or(true);
    if token.is_empty() {
        return bad(StatusCode::BAD_REQUEST, "Send the invitation token.");
    }
    let Ok(conn) = db(&state) else {
        return bad(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    let found: Option<(String, String, String, String, String, String, f64)> = conn
        .query_row(
            "SELECT id, org_id, team_id, email, role, invited_by, expires_at FROM collab_invitations
             WHERE token_hash=?1 AND status='pending'",
            params![hash_token(&token)],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            },
        )
        .ok();
    let Some((invite_id, org_id, team_id, email, role, invited_by, expires)) = found else {
        return bad(
            StatusCode::BAD_REQUEST,
            "That invitation is not valid or has already been used.",
        );
    };
    if expires <= now_seconds() {
        let _ = conn.execute(
            "UPDATE collab_invitations SET status='expired' WHERE id=?1",
            params![invite_id],
        );
        return bad(
            StatusCode::BAD_REQUEST,
            "That invitation has expired; ask for a new one.",
        );
    }
    if !accept {
        let _ = conn.execute(
            "UPDATE collab_invitations SET status='declined' WHERE id=?1",
            params![invite_id],
        );
        return Json(json!({"ok": true, "accepted": false})).into_response();
    }
    let handle = text(&input, "handle", 60).to_lowercase();
    if handle.is_empty()
        || !handle
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return bad(
            StatusCode::BAD_REQUEST,
            "Choose a handle using letters, numbers, hyphens or underscores.",
        );
    }
    let display_name = {
        let name = text(&input, "displayName", 120);
        if name.is_empty() {
            handle.clone()
        } else {
            name
        }
    };
    let member_id = id("member");
    let now = now_seconds();
    if let Err(error) = conn.execute(
        "INSERT INTO collab_members(id,org_id,team_id,handle,display_name,email,role,status,prefs,created_at,updated_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,'active','{}',?8,?8)",
        params![member_id, org_id, team_id, handle, display_name, email, role, now],
    ) {
        return bad(
            StatusCode::CONFLICT,
            format!("That handle is already used in this organization: {error}"),
        );
    }
    let _ = conn.execute(
        "UPDATE collab_invitations SET status='accepted', accepted_member_id=?1 WHERE id=?2",
        params![member_id, invite_id],
    );
    let token = match create_session(&conn, &member_id) {
        Ok(token) => token,
        Err(error) => return bad(StatusCode::INTERNAL_SERVER_ERROR, error),
    };
    if let Ok(new_member) = member_from(&conn, &member_id) {
        audit(
            &conn,
            &new_member,
            "",
            "invitation-accepted",
            &format!("{handle} joined the organization"),
            json!({"invitationId": invite_id}),
        );
        notify(
            &conn,
            &invited_by,
            "invitation",
            &format!("{display_name} accepted the invitation"),
            &format!("{handle} joined as {role}."),
            "#collaboration",
            &format!("invite-accepted:{invite_id}"),
        );
    }
    Json(json!({
        "ok": true,
        "accepted": true,
        "token": token,
        "memberId": member_id,
        "member": member_from(&conn, &member_id).ok().map(|m| m.json()),
    }))
    .into_response()
}

async fn revoke_invitation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(invite_id): Path<String>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    if let Err((status, error)) = require(&member, Action::MemberManage) {
        return bad(status, error);
    }
    let changed = conn
        .execute(
            "UPDATE collab_invitations SET status='revoked' WHERE id=?1 AND org_id=?2 AND status='pending'",
            params![invite_id, member.org_id],
        )
        .unwrap_or(0);
    if changed == 0 {
        return bad(
            StatusCode::NOT_FOUND,
            "No pending invitation with that id is in your organization.",
        );
    }
    audit(
        &conn,
        &member,
        "",
        "invitation-revoked",
        "Revoked an invitation",
        json!({"invitationId": invite_id}),
    );
    Json(json!({"ok": true})).into_response()
}

async fn change_member_role(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(member_id): Path<String>,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    if let Err((status, error)) = require(&member, Action::MemberManage) {
        return bad(status, error);
    }
    let role = text(&input, "role", 20);
    if !ROLES.contains(&role.as_str()) {
        return bad(StatusCode::BAD_REQUEST, "That is not a collaboration role.");
    }
    if member_id == member.id {
        return bad(
            StatusCode::BAD_REQUEST,
            "Ask another administrator to change your own role.",
        );
    }
    let target_role: Result<String, _> = conn.query_row(
        "SELECT role FROM collab_members WHERE id=?1 AND org_id=?2 AND status='active'",
        params![member_id, member.org_id],
        |row| row.get(0),
    );
    let Ok(target_role) = target_role else {
        return bad(
            StatusCode::NOT_FOUND,
            "No active member with that id is in this organization.",
        );
    };
    if target_role == ROLE_OWNER || role == ROLE_OWNER {
        return bad(
            StatusCode::BAD_REQUEST,
            "Ownership is transferred explicitly, not through a role change.",
        );
    }
    if rank(&target_role).unwrap_or(4) < rank(&member.role).unwrap_or(4) {
        return bad(
            StatusCode::FORBIDDEN,
            "You cannot change the role of someone above you.",
        );
    }
    let _ = conn.execute(
        "UPDATE collab_members SET role=?1, updated_at=?2 WHERE id=?3 AND org_id=?4",
        params![role, now_seconds(), member_id, member.org_id],
    );
    if let Ok(target) = member_from(&conn, &member_id) {
        notify(
            &conn,
            &member_id,
            "permission",
            "Your role changed",
            &format!("{} changed your role to {role}.", member.display_name),
            "#collaboration",
            &format!("role:{}:{role}:{}", member_id, now_seconds() as i64 / 60),
        );
        audit(
            &conn,
            &member,
            "",
            "member-role-changed",
            &format!("Changed {} to {role}", target.handle),
            json!({"memberId": member_id, "role": role}),
        );
    }
    Json(json!({"ok": true, "role": role})).into_response()
}

async fn remove_member(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(member_id): Path<String>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    if let Err((status, error)) = require(&member, Action::MemberManage) {
        return bad(status, error);
    }
    if member_id == member.id {
        return bad(StatusCode::BAD_REQUEST, "You cannot remove yourself.");
    }
    let target: Option<(String, String)> = conn
        .query_row(
            "SELECT handle, role FROM collab_members WHERE id=?1 AND org_id=?2 AND status='active'",
            params![member_id, member.org_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .ok();
    let Some((handle, role)) = target else {
        return bad(
            StatusCode::NOT_FOUND,
            "No active member with that id is in this organization.",
        );
    };
    if role == ROLE_OWNER {
        return bad(
            StatusCode::FORBIDDEN,
            "The owner cannot be removed; transfer ownership first.",
        );
    }
    let _ = conn.execute(
        "UPDATE collab_members SET status='removed', updated_at=?1 WHERE id=?2 AND org_id=?3",
        params![now_seconds(), member_id, member.org_id],
    );
    let _ = conn.execute(
        "DELETE FROM collab_sessions WHERE member_id=?1",
        params![member_id],
    );
    let _ = conn.execute(
        "DELETE FROM collab_project_members WHERE member_id=?1",
        params![member_id],
    );
    audit(
        &conn,
        &member,
        "",
        "member-removed",
        &format!("Removed {handle}"),
        json!({"memberId": member_id}),
    );
    Json(json!({"ok": true})).into_response()
}

async fn transfer_organization(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    if let Err((status, error)) = require(&member, Action::OrgManage) {
        return bad(status, error);
    }
    let target_id = text(&input, "memberId", 80);
    let target = member_from(&conn, &target_id).ok();
    let Some(target) = target.filter(|target| target.org_id == member.org_id) else {
        return bad(
            StatusCode::NOT_FOUND,
            "That member is not in this organization.",
        );
    };
    if target.id == member.id {
        return bad(
            StatusCode::BAD_REQUEST,
            "You already own this organization.",
        );
    }
    let now = now_seconds();
    let _ = conn.execute(
        "UPDATE collab_organizations SET owner_member_id=?1, updated_at=?2 WHERE id=?3",
        params![target.id, now, member.org_id],
    );
    let _ = conn.execute(
        "UPDATE collab_members SET role='administrator', updated_at=?1 WHERE id=?2",
        params![now, member.id],
    );
    let _ = conn.execute(
        "UPDATE collab_members SET role='owner', updated_at=?1 WHERE id=?2",
        params![now, target.id],
    );
    notify(
        &conn,
        &target.id,
        "permission",
        "You now own the organization",
        &format!("{} transferred ownership to you.", member.display_name),
        "#collaboration",
        &format!("org-transfer:{}", now as i64),
    );
    audit(
        &conn,
        &member,
        "",
        "organization-transferred",
        &format!("Transferred ownership to {}", target.handle),
        json!({"memberId": target.id}),
    );
    Json(json!({"ok": true, "ownerMemberId": target.id})).into_response()
}

// ---------------------------------------------------------------------------
// Shared project workspaces
// ---------------------------------------------------------------------------

fn project_json(conn: &Connection, found: &SharedProject, role: &str) -> Value {
    let members: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM collab_project_members WHERE project_id=?1",
            params![found.id],
            |row| row.get(0),
        )
        .unwrap_or(0);
    let open_tasks: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM collab_tasks WHERE project_id=?1 AND status NOT IN ('completed')",
            params![found.id],
            |row| row.get(0),
        )
        .unwrap_or(0);
    let pending_reviews: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM collab_reviews WHERE project_id=?1 AND status='open'",
            params![found.id],
            |row| row.get(0),
        )
        .unwrap_or(0);
    json!({
        "id": found.id,
        "projectId": found.project_id,
        "orgId": found.org_id,
        "name": found.name,
        "ownerMemberId": found.owner_member_id,
        "revision": found.revision,
        "settings": serde_json::from_str::<Value>(&found.settings).unwrap_or_else(|_| json!({})),
        "role": role,
        "members": members,
        "openTasks": open_tasks,
        "pendingReviews": pending_reviews,
    })
}

async fn projects(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    if let Err((status, error)) = require(&member, Action::Read) {
        return bad(status, error);
    }
    let mut stmt = match conn.prepare(
        "SELECT p.id, p.org_id, p.project_id, p.name, p.owner_member_id, p.revision, p.settings, p.team_id
         FROM collab_projects p
         WHERE p.org_id=?1 AND (
            ?2 <= 1 OR p.owner_member_id=?3 OR EXISTS(
                SELECT 1 FROM collab_project_members m WHERE m.project_id=p.id AND m.member_id=?3
            )
         )
         ORDER BY p.updated_at DESC LIMIT 200",
    ) {
        Ok(stmt) => stmt,
        Err(error) => return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    };
    let rows = stmt
        .query_map(
            params![
                member.org_id,
                rank(&member.role).unwrap_or(4) as i64,
                member.id
            ],
            |row| {
                let found = SharedProject {
                    id: row.get(0)?,
                    org_id: row.get(1)?,
                    project_id: row.get(2)?,
                    name: row.get(3)?,
                    owner_member_id: row.get(4)?,
                    revision: row.get(5)?,
                    settings: row.get(6)?,
                };
                let team_id: String = row.get(7)?;
                let role = if found.owner_member_id == member.id {
                    ROLE_OWNER.to_string()
                } else if rank(&member.role).unwrap_or(4) <= 1 {
                    member.role.clone()
                } else {
                    "member".to_string()
                };
                let mut value = project_json(&conn, &found, &role);
                value["teamId"] = json!(team_id);
                Ok(value)
            },
        )
        .map(|rows| rows.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    Json(json!({"ok": true, "projects": rows})).into_response()
}

async fn share_project(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    if let Err((status, error)) = require(&member, Action::ProjectManage) {
        return bad(status, error);
    }
    if !rate_limit(&format!("share:{}", member.id), 30) {
        return bad(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many project changes this minute.",
        );
    }
    let project_id = text(&input, "projectId", 80);
    if project_id.is_empty() {
        return bad(StatusCode::BAD_REQUEST, "Choose a project to share.");
    }
    let local_name: Option<String> = conn
        .query_row(
            "SELECT name FROM projects WHERE id=?1",
            params![project_id],
            |row| row.get(0),
        )
        .ok();
    let Some(local_name) = local_name else {
        return bad(
            StatusCode::NOT_FOUND,
            "That project does not exist in this Studio install.",
        );
    };
    let existing: Option<String> = conn
        .query_row(
            "SELECT id FROM collab_projects WHERE org_id=?1 AND project_id=?2",
            params![member.org_id, project_id],
            |row| row.get(0),
        )
        .ok();
    if let Some(existing) = existing {
        return bad(
            StatusCode::CONFLICT,
            format!("That project is already shared as {existing}."),
        );
    }
    let team_id = text(&input, "teamId", 80);
    if !team_id.is_empty()
        && conn
            .query_row(
                "SELECT 1 FROM collab_teams WHERE id=?1 AND org_id=?2",
                params![team_id, member.org_id],
                |_| Ok(()),
            )
            .is_err()
    {
        return bad(
            StatusCode::BAD_REQUEST,
            "That team is not in this organization.",
        );
    }
    let name = {
        let name = text(&input, "name", 120);
        if name.is_empty() {
            local_name
        } else {
            name
        }
    };
    let settings = input
        .get("settings")
        .cloned()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let shared_id = id("shared");
    let now = now_seconds();
    if let Err(error) = conn.execute(
        "INSERT INTO collab_projects(id,org_id,team_id,project_id,name,owner_member_id,revision,settings,created_at,updated_at)
         VALUES(?1,?2,?3,?4,?5,?6,1,?7,?8,?8)",
        params![shared_id, member.org_id, team_id, project_id, name, member.id, settings.to_string(), now],
    ) {
        return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string());
    }
    if let Some(entries) = input.get("members").and_then(Value::as_array) {
        for entry in entries.iter().take(100) {
            let target = entry.get("memberId").and_then(Value::as_str).unwrap_or("");
            let role = entry
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or(ROLE_DEVELOPER);
            if !ROLES.contains(&role) || role == ROLE_OWNER {
                return bad(
                    StatusCode::BAD_REQUEST,
                    "Project members get viewer, reviewer, developer or administrator.",
                );
            }
            if member_from(&conn, target)
                .map(|m| m.org_id != member.org_id)
                .unwrap_or(true)
            {
                return bad(
                    StatusCode::BAD_REQUEST,
                    "A project member must be active in this organization.",
                );
            }
            let _ = conn.execute(
                "INSERT OR REPLACE INTO collab_project_members(project_id,member_id,role,added_at) VALUES(?1,?2,?3,?4)",
                params![shared_id, target, role, now],
            );
        }
    }
    audit(
        &conn,
        &member,
        &shared_id,
        "project-shared",
        &format!("Shared project {name}"),
        json!({"projectId": project_id}),
    );
    let found = project(&conn, &member, &shared_id).ok();
    Json(json!({
        "ok": true,
        "project": found.map(|found| project_json(&conn, &found, ROLE_OWNER)),
    }))
    .into_response()
}

async fn project_members(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(shared_id): Path<String>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let (found, _role) = match authorize_project(&conn, &member, &shared_id, Action::Read) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let mut stmt = match conn.prepare(
        "SELECT m.id, m.handle, m.display_name, m.role, pm.role
         FROM collab_project_members pm JOIN collab_members m ON m.id=pm.member_id
         WHERE pm.project_id=?1 AND m.status='active' ORDER BY m.display_name",
    ) {
        Ok(stmt) => stmt,
        Err(error) => return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    };
    let rows = stmt
        .query_map(params![found.id], |row| {
            Ok(json!({
                "memberId": row.get::<_, String>(0)?,
                "handle": row.get::<_, String>(1)?,
                "displayName": row.get::<_, String>(2)?,
                "orgRole": row.get::<_, String>(3)?,
                "role": row.get::<_, String>(4)?,
            }))
        })
        .map(|rows| rows.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    Json(json!({"ok": true, "members": rows, "ownerMemberId": found.owner_member_id}))
        .into_response()
}

async fn set_project_member(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(shared_id): Path<String>,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    if let Err((status, error)) =
        authorize_project(&conn, &member, &shared_id, Action::ProjectManage)
    {
        return bad(status, error);
    }
    let member_id = text(&input, "memberId", 80);
    let role = text(&input, "role", 20);
    let remove = input
        .get("remove")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let target = member_from(&conn, &member_id).ok();
    let Some(target) = target.filter(|target| target.org_id == member.org_id) else {
        return bad(
            StatusCode::NOT_FOUND,
            "That member is not in this organization.",
        );
    };
    if remove {
        let _ = conn.execute(
            "DELETE FROM collab_project_members WHERE project_id=?1 AND member_id=?2",
            params![shared_id, member_id],
        );
        audit(
            &conn,
            &member,
            &shared_id,
            "project-member-removed",
            &format!("Removed {} from the project", target.handle),
            json!({"memberId": member_id}),
        );
        return Json(json!({"ok": true, "removed": true})).into_response();
    }
    if !ROLES.contains(&role.as_str()) || role == ROLE_OWNER {
        return bad(
            StatusCode::BAD_REQUEST,
            "Project roles are viewer, reviewer, developer or administrator.",
        );
    }
    let _ = conn.execute(
        "INSERT INTO collab_project_members(project_id,member_id,role,added_at) VALUES(?1,?2,?3,?4)
         ON CONFLICT(project_id,member_id) DO UPDATE SET role=excluded.role",
        params![shared_id, member_id, role, now_seconds()],
    );
    notify(
        &conn,
        &member_id,
        "project",
        "Project access granted",
        &format!(
            "{} shared a project with you as {role}.",
            member.display_name
        ),
        "#collaboration",
        &format!("project-member:{shared_id}:{member_id}:{role}"),
    );
    audit(
        &conn,
        &member,
        &shared_id,
        "project-member-added",
        &format!("Gave {} project role {role}", target.handle),
        json!({"memberId": member_id, "role": role}),
    );
    Json(json!({"ok": true, "role": role})).into_response()
}

async fn update_project_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(shared_id): Path<String>,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let (found, _role) = match authorize_project(&conn, &member, &shared_id, Action::ProjectManage)
    {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let expected = input.get("expectedRevision").and_then(Value::as_i64);
    if expected != Some(found.revision) {
        return Json(json!({
            "ok": false,
            "error": "Someone else changed this project. Reload the current revision before saving.",
            "conflict": true,
            "currentRevision": found.revision,
        }))
        .into_response();
    }
    let settings = input
        .get("settings")
        .cloned()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let _ = conn.execute(
        "UPDATE collab_projects SET settings=?1, revision=revision+1, updated_at=?2 WHERE id=?3",
        params![settings.to_string(), now_seconds(), found.id],
    );
    audit(
        &conn,
        &member,
        &found.id,
        "project-settings-updated",
        "Updated shared project settings",
        json!({"revision": found.revision + 1}),
    );
    Json(json!({"ok": true, "revision": found.revision + 1, "settings": settings})).into_response()
}

async fn transfer_project(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(shared_id): Path<String>,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let (found, _role) = match authorize_project(&conn, &member, &shared_id, Action::ProjectManage)
    {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let target_id = text(&input, "memberId", 80);
    let target = member_from(&conn, &target_id).ok();
    let Some(target) = target.filter(|target| target.org_id == member.org_id) else {
        return bad(
            StatusCode::NOT_FOUND,
            "That member is not in this organization.",
        );
    };
    let _ = conn.execute(
        "UPDATE collab_projects SET owner_member_id=?1, revision=revision+1, updated_at=?2 WHERE id=?3",
        params![target.id, now_seconds(), found.id],
    );
    let _ = conn.execute(
        "INSERT OR REPLACE INTO collab_project_members(project_id,member_id,role,added_at) VALUES(?1,?2,'administrator',?3)",
        params![found.id, target.id, now_seconds()],
    );
    notify(
        &conn,
        &target.id,
        "project",
        "Project ownership transferred",
        &format!("{} transferred {} to you.", member.display_name, found.name),
        "#collaboration",
        &format!("project-owner:{}:{}", found.id, now_seconds() as i64),
    );
    audit(
        &conn,
        &member,
        &found.id,
        "project-transferred",
        &format!("Transferred project to {}", target.handle),
        json!({"memberId": target.id}),
    );
    Json(json!({"ok": true, "ownerMemberId": target.id})).into_response()
}

// ---------------------------------------------------------------------------
// Team tasks and AI assignments
// ---------------------------------------------------------------------------

fn task_json(conn: &Connection, row: &rusqlite::Row) -> rusqlite::Result<Value> {
    let task_id: String = row.get(0)?;
    let comments: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM collab_task_comments WHERE task_id=?1",
            params![task_id],
            |row| row.get(0),
        )
        .unwrap_or(0);
    let deps: Vec<String> = conn
        .prepare("SELECT depends_on FROM collab_task_deps WHERE task_id=?1 ORDER BY depends_on")
        .and_then(|mut stmt| {
            stmt.query_map(params![task_id], |row| row.get::<_, String>(0))
                .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    Ok(json!({
        "id": task_id,
        "projectId": row.get::<_, String>(1)?,
        "title": row.get::<_, String>(2)?,
        "description": row.get::<_, String>(3)?,
        "acceptance": row.get::<_, String>(4)?,
        "status": row.get::<_, String>(5)?,
        "priority": row.get::<_, String>(6)?,
        "assigneeKind": row.get::<_, String>(7)?,
        "assigneeId": row.get::<_, String>(8)?,
        "creatorMemberId": row.get::<_, String>(9)?,
        "deadline": row.get::<_, Option<f64>>(10)?,
        "revision": row.get::<_, i64>(11)?,
        "origin": row.get::<_, String>(12)?,
        "createdAt": row.get::<_, f64>(13)?,
        "updatedAt": row.get::<_, f64>(14)?,
        "completedAt": row.get::<_, Option<f64>>(15)?,
        "comments": comments,
        "dependencies": deps,
    }))
}

const TASK_COLUMNS: &str = "t.id, t.project_id, t.title, t.description, t.acceptance, t.status, t.priority, \
    t.assignee_kind, t.assignee_id, t.creator_member_id, t.deadline, t.revision, t.origin, t.created_at, t.updated_at, t.completed_at";

fn valid_assignee(
    conn: &Connection,
    org_id: &str,
    kind: &str,
    assignee: &str,
) -> Result<(), String> {
    if kind.is_empty() && assignee.is_empty() {
        return Ok(());
    }
    match kind {
        "human" => {
            let member = member_from(conn, assignee)?;
            if member.org_id != org_id {
                return Err("That member is not in this organization.".to_string());
            }
            Ok(())
        }
        "agent" => {
            if crate::multi_agent::role(assignee).is_none() {
                return Err("That is not one of the configured agent roles.".to_string());
            }
            Ok(())
        }
        _ => Err("An assignee is either a human member or an agent role.".to_string()),
    }
}

fn dependency_cycle(conn: &Connection, task_id: &str, depends_on: &str) -> bool {
    if task_id == depends_on {
        return true;
    }
    let mut cursor = depends_on.to_string();
    for _ in 0..64 {
        let next: Option<String> = conn
            .query_row(
                "SELECT depends_on FROM collab_task_deps WHERE task_id=?1 LIMIT 1",
                params![cursor],
                |row| row.get(0),
            )
            .ok();
        match next {
            Some(next) if next == task_id => return true,
            Some(next) => cursor = next,
            None => return false,
        }
    }
    true
}

async fn tasks(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let shared = query.get("project").and_then(Value::as_str).unwrap_or("");
    if shared.is_empty() {
        return bad(StatusCode::BAD_REQUEST, "Name the shared project.");
    }
    let (found, _role) = match authorize_project(&conn, &member, shared, Action::Read) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let status = query.get("status").and_then(Value::as_str).unwrap_or("");
    if !status.is_empty() && !TASK_STATUSES.contains(&status) {
        return bad(StatusCode::BAD_REQUEST, "That is not a task status.");
    }
    let limit = query
        .get("limit")
        .and_then(Value::as_str)
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(50)
        .clamp(1, 200);
    let offset = query
        .get("offset")
        .and_then(Value::as_str)
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(0)
        .max(0);
    let sql = format!(
        "SELECT {TASK_COLUMNS} FROM collab_tasks t
         WHERE t.project_id=?1 AND (?2='' OR t.status=?2)
         ORDER BY CASE t.priority WHEN 'urgent' THEN 0 WHEN 'high' THEN 1 WHEN 'medium' THEN 2 ELSE 3 END,
                  t.updated_at DESC LIMIT ?3 OFFSET ?4"
    );
    let mut stmt = match conn.prepare(&sql) {
        Ok(stmt) => stmt,
        Err(error) => return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    };
    let rows = stmt
        .query_map(params![found.id, status, limit, offset], |row| {
            task_json(&conn, row)
        })
        .map(|rows| rows.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    let total: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM collab_tasks WHERE project_id=?1 AND (?2='' OR status=?2)",
            params![found.id, status],
            |row| row.get(0),
        )
        .unwrap_or(0);
    Json(json!({"ok": true, "tasks": rows, "total": total, "limit": limit, "offset": offset}))
        .into_response()
}

async fn create_task(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let shared = text(&input, "project", 80);
    let (found, _role) = match authorize_project(&conn, &member, &shared, Action::TaskWrite) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let title = text(&input, "title", 200);
    if title.is_empty() {
        return bad(StatusCode::BAD_REQUEST, "Give the task a title.");
    }
    let status = input
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("backlog");
    if !TASK_STATUSES.contains(&status) {
        return bad(StatusCode::BAD_REQUEST, "That is not a task status.");
    }
    let priority = input
        .get("priority")
        .and_then(Value::as_str)
        .unwrap_or("medium");
    if !PRIORITIES.contains(&priority) {
        return bad(
            StatusCode::BAD_REQUEST,
            "Priority is low, medium, high or urgent.",
        );
    }
    let kind = text(&input, "assigneeKind", 20);
    let assignee = text(&input, "assigneeId", 80);
    if kind == "agent" {
        if let Err((status, error)) = require(&member, Action::AgentAssign) {
            return bad(status, error);
        }
    }
    if let Err(error) = valid_assignee(&conn, &member.org_id, &kind, &assignee) {
        return bad(StatusCode::BAD_REQUEST, error);
    }
    let task = id("task");
    let now = now_seconds();
    let deadline = input.get("deadline").and_then(Value::as_f64);
    if let Err(error) = conn.execute(
        "INSERT INTO collab_tasks(id,project_id,title,description,acceptance,status,priority,assignee_kind,assignee_id,creator_member_id,deadline,revision,origin,created_at,updated_at,completed_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,1,'human',?12,?12,?13)",
        params![
            task,
            found.id,
            title,
            text(&input, "description", MAX_BODY_CHARS),
            text(&input, "acceptance", MAX_BODY_CHARS),
            status,
            priority,
            kind,
            assignee,
            member.id,
            deadline,
            now,
            if status == "completed" { Some(now) } else { None }
        ],
    ) {
        return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string());
    }
    if let Some(deps) = input.get("dependsOn").and_then(Value::as_array) {
        for dependency in deps.iter().take(50) {
            let dependency = dependency.as_str().unwrap_or("");
            if dependency.is_empty() || dependency == task {
                continue;
            }
            let exists: Option<String> = conn
                .query_row(
                    "SELECT id FROM collab_tasks WHERE id=?1 AND project_id=?2",
                    params![dependency, found.id],
                    |row| row.get(0),
                )
                .ok();
            if exists.is_some() {
                let _ = conn.execute(
                    "INSERT OR IGNORE INTO collab_task_deps(task_id,depends_on) VALUES(?1,?2)",
                    params![task, dependency],
                );
            }
        }
    }
    let _ = conn.execute(
        "INSERT INTO collab_task_history(id,task_id,actor_member_id,event,detail,created_at) VALUES(?1,?2,?3,'created',?4,?5)",
        params![id("history"), task, member.id, format!("Created {title}"), now],
    );
    if kind == "human" && !assignee.is_empty() {
        notify(
            &conn,
            &assignee,
            "task",
            "Task assigned to you",
            &format!("{} assigned {title}.", member.display_name),
            "#collaboration",
            &format!("task-assigned:{task}:{assignee}"),
        );
    }
    audit(
        &conn,
        &member,
        &found.id,
        "task-created",
        &format!("Created task {title}"),
        json!({"taskId": task, "assigneeKind": kind, "assigneeId": assignee}),
    );
    Json(json!({"ok": true, "task": {"id": task, "revision": 1}})).into_response()
}

async fn task_detail(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT project_id, title FROM collab_tasks WHERE id=?1",
            params![task_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .ok();
    let Some((shared, _title)) = row else {
        return bad(StatusCode::NOT_FOUND, "That task does not exist.");
    };
    let (found, _role) = match authorize_project(&conn, &member, &shared, Action::Read) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let task: Option<Value> = conn
        .query_row(
            &format!("SELECT {TASK_COLUMNS} FROM collab_tasks t WHERE t.id=?1 AND t.project_id=?2"),
            params![task_id, found.id],
            |row| task_json(&conn, row),
        )
        .ok();
    let comments: Vec<Value> = conn
        .prepare(
            "SELECT c.id, c.author_member_id, m.handle, m.display_name, c.body, c.created_at
             FROM collab_task_comments c LEFT JOIN collab_members m ON m.id=c.author_member_id
             WHERE c.task_id=?1 ORDER BY c.created_at LIMIT 500",
        )
        .and_then(|mut stmt| {
            stmt.query_map(params![task_id], |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "authorMemberId": row.get::<_, String>(1)?,
                    "handle": row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    "displayName": row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    "body": row.get::<_, String>(4)?,
                    "createdAt": row.get::<_, f64>(5)?,
                }))
            })
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    let history: Vec<Value> = conn
        .prepare(
            "SELECT h.id, h.event, h.detail, h.actor_member_id, m.handle, h.created_at
             FROM collab_task_history h LEFT JOIN collab_members m ON m.id=h.actor_member_id
             WHERE h.task_id=?1 ORDER BY h.created_at DESC LIMIT 200",
        )
        .and_then(|mut stmt| {
            stmt.query_map(params![task_id], |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "event": row.get::<_, String>(1)?,
                    "detail": row.get::<_, String>(2)?,
                    "actorMemberId": row.get::<_, String>(3)?,
                    "actor": row.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    "createdAt": row.get::<_, f64>(5)?,
                }))
            })
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    let changes: Vec<Value> = conn
        .prepare(
            "SELECT id, origin, summary, files, commit_sha, status, created_by, created_at, decided_by, decided_at
             FROM collab_changes WHERE task_id=?1 ORDER BY created_at DESC LIMIT 100",
        )
        .and_then(|mut stmt| {
            stmt.query_map(params![task_id], |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "origin": row.get::<_, String>(1)?,
                    "summary": row.get::<_, String>(2)?,
                    "files": serde_json::from_str::<Value>(&row.get::<_, String>(3)?).unwrap_or_else(|_| json!([])),
                    "commit": row.get::<_, String>(4)?,
                    "status": row.get::<_, String>(5)?,
                    "createdBy": row.get::<_, String>(6)?,
                    "createdAt": row.get::<_, f64>(7)?,
                    "decidedBy": row.get::<_, String>(8)?,
                    "decidedAt": row.get::<_, Option<f64>>(9)?,
                }))
            })
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    Json(json!({"ok": true, "task": task, "comments": comments, "history": history, "changes": changes, "project": project_json(&conn, &found, &_role)})).into_response()
}

async fn update_task(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let row: Option<(String, String, String, String, String, i64)> = conn
        .query_row(
            "SELECT project_id, title, assignee_kind, assignee_id, status, revision FROM collab_tasks WHERE id=?1",
            params![task_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?)),
        )
        .ok();
    let Some((shared, title, old_kind, old_assignee, old_status, revision)) = row else {
        return bad(StatusCode::NOT_FOUND, "That task does not exist.");
    };
    let (found, _role) = match authorize_project(&conn, &member, &shared, Action::TaskWrite) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    if input.get("expectedRevision").and_then(Value::as_i64) != Some(revision) {
        return Json(json!({
            "ok": false,
            "error": "The task changed since you loaded it. Reload before saving so two people do not overwrite each other.",
            "conflict": true,
            "currentRevision": revision,
        }))
        .into_response();
    }
    let kind = input
        .get("assigneeKind")
        .and_then(Value::as_str)
        .map(|value| clip(value, 20))
        .unwrap_or(old_kind.clone());
    let assignee = input
        .get("assigneeId")
        .and_then(Value::as_str)
        .map(|value| clip(value, 80))
        .unwrap_or(old_assignee.clone());
    if kind == "agent" && kind != old_kind {
        if let Err((status, error)) = require(&member, Action::AgentAssign) {
            return bad(status, error);
        }
    }
    if let Err(error) = valid_assignee(&conn, &member.org_id, &kind, &assignee) {
        return bad(StatusCode::BAD_REQUEST, error);
    }
    let status = input
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or(&old_status)
        .to_string();
    if !TASK_STATUSES.contains(&status.as_str()) {
        return bad(StatusCode::BAD_REQUEST, "That is not a task status.");
    }
    let priority = input
        .get("priority")
        .and_then(Value::as_str)
        .unwrap_or("medium")
        .to_string();
    if !PRIORITIES.contains(&priority.as_str()) {
        return bad(
            StatusCode::BAD_REQUEST,
            "Priority is low, medium, high or urgent.",
        );
    }
    let new_title = input
        .get("title")
        .and_then(Value::as_str)
        .map(|value| clip(value, 200))
        .unwrap_or_else(|| title.clone());
    if new_title.trim().is_empty() {
        return bad(StatusCode::BAD_REQUEST, "A task keeps a title.");
    }
    let completed = if status == "completed" {
        Some(now_seconds())
    } else {
        None
    };
    let description = input
        .get("description")
        .and_then(Value::as_str)
        .map(|value| clip(value, MAX_BODY_CHARS));
    let acceptance = input
        .get("acceptance")
        .and_then(Value::as_str)
        .map(|value| clip(value, MAX_BODY_CHARS));
    let deadline = input.get("deadline").and_then(Value::as_f64);
    let result = conn.execute(
        "UPDATE collab_tasks SET title=?1, status=?2, priority=?3, assignee_kind=?4, assignee_id=?5,
            description=COALESCE(?6,description), acceptance=COALESCE(?7,acceptance),
            deadline=COALESCE(?8,deadline), completed_at=?9, revision=revision+1, updated_at=?10
         WHERE id=?11 AND revision=?12",
        params![
            new_title,
            status,
            priority,
            kind,
            assignee,
            description,
            acceptance,
            deadline,
            completed,
            now_seconds(),
            task_id,
            revision
        ],
    );
    match result {
        Ok(0) => Json(json!({"ok": false, "conflict": true, "error": "The task changed while you were saving. Reload and retry.", "currentRevision": revision})).into_response(),
        Ok(_) => {
            let detail = format!("{old_status} → {status}");
            let _ = conn.execute(
                "INSERT INTO collab_task_history(id,task_id,actor_member_id,event,detail,created_at) VALUES(?1,?2,?3,'updated',?4,?5)",
                params![id("history"), task_id, member.id, detail, now_seconds()],
            );
            if kind == "human" && !assignee.is_empty() && (kind != old_kind || assignee != old_assignee) {
                notify(
                    &conn,
                    &assignee,
                    "task",
                    "Task assigned to you",
                    &format!("{} assigned {new_title}.", member.display_name),
                    "#collaboration",
                    &format!("task-assigned:{task_id}:{assignee}:{}", revision + 1),
                );
            }
            if status == "completed" {
                audit(&conn, &member, &found.id, "task-completed", &format!("Completed {new_title}"), json!({"taskId": task_id}));
            }
            audit(&conn, &member, &found.id, "task-updated", &format!("Updated {new_title}: {detail}"), json!({"taskId": task_id, "revision": revision + 1}));
            Json(json!({"ok": true, "revision": revision + 1})).into_response()
        }
        Err(error) => bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    }
}

async fn task_comment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT project_id, title FROM collab_tasks WHERE id=?1",
            params![task_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .ok();
    let Some((shared, title)) = row else {
        return bad(StatusCode::NOT_FOUND, "That task does not exist.");
    };
    let (found, _role) = match authorize_project(&conn, &member, &shared, Action::Comment) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let body = text(&input, "body", MAX_BODY_CHARS);
    if body.is_empty() {
        return bad(StatusCode::BAD_REQUEST, "Write the comment first.");
    }
    let mentioned = mentioned_members(&conn, &member.org_id, &body);
    let comment = id("comment");
    let now = now_seconds();
    let _ = conn.execute(
        "INSERT INTO collab_task_comments(id,task_id,author_member_id,body,created_at) VALUES(?1,?2,?3,?4,?5)",
        params![comment, task_id, member.id, body, now],
    );
    let _ = conn.execute(
        "INSERT INTO collab_task_history(id,task_id,actor_member_id,event,detail,created_at) VALUES(?1,?2,?3,'commented',?4,?5)",
        params![id("history"), task_id, member.id, clip(&body, 300), now],
    );
    for target in &mentioned {
        if target != &member.id {
            notify(
                &conn,
                target,
                "mention",
                &format!("{} mentioned you on {title}", member.display_name),
                &clip(&body, 400),
                "#collaboration",
                &format!("mention:task:{comment}:{target}"),
            );
        }
    }
    audit(
        &conn,
        &member,
        &found.id,
        "task-commented",
        &format!("Commented on {title}"),
        json!({"taskId": task_id}),
    );
    Json(json!({"ok": true, "commentId": comment, "mentions": mentioned})).into_response()
}

async fn add_task_dependency(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let shared: Option<String> = conn
        .query_row(
            "SELECT project_id FROM collab_tasks WHERE id=?1",
            params![task_id],
            |row| row.get(0),
        )
        .ok();
    let Some(shared) = shared else {
        return bad(StatusCode::NOT_FOUND, "That task does not exist.");
    };
    let (found, _role) = match authorize_project(&conn, &member, &shared, Action::TaskWrite) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let dependency = text(&input, "dependsOn", 80);
    if dependency.is_empty() {
        return bad(
            StatusCode::BAD_REQUEST,
            "Name the task this one depends on.",
        );
    }
    let exists: Option<String> = conn
        .query_row(
            "SELECT id FROM collab_tasks WHERE id=?1 AND project_id=?2",
            params![dependency, found.id],
            |row| row.get(0),
        )
        .ok();
    if exists.is_none() {
        return bad(
            StatusCode::BAD_REQUEST,
            "A dependency must be a task in the same project.",
        );
    }
    if dependency_cycle(&conn, &task_id, &dependency) {
        return bad(
            StatusCode::BAD_REQUEST,
            "That dependency would create a cycle.",
        );
    }
    let _ = conn.execute(
        "INSERT OR IGNORE INTO collab_task_deps(task_id,depends_on) VALUES(?1,?2)",
        params![task_id, dependency],
    );
    let _ = conn.execute(
        "INSERT INTO collab_task_history(id,task_id,actor_member_id,event,detail,created_at) VALUES(?1,?2,?3,'dependency',?4,?5)",
        params![id("history"), task_id, member.id, format!("Depends on {dependency}"), now_seconds()],
    );
    audit(
        &conn,
        &member,
        &found.id,
        "task-dependency",
        "Added a task dependency",
        json!({"taskId": task_id, "dependsOn": dependency}),
    );
    Json(json!({"ok": true, "dependsOn": dependency})).into_response()
}

async fn assign_agent(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let row: Option<(String, String, String, String, String)> = conn
        .query_row(
            "SELECT project_id, title, description, acceptance, status FROM collab_tasks WHERE id=?1",
            params![task_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )
        .ok();
    let Some((shared, title, description, acceptance, status)) = row else {
        return bad(StatusCode::NOT_FOUND, "That task does not exist.");
    };
    let (found, _role) = match authorize_project(&conn, &member, &shared, Action::TaskWrite) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    if let Err((status, error)) = require(&member, Action::AgentAssign) {
        return bad(status, error);
    }
    let agent = text(&input, "agent", 40);
    if crate::multi_agent::role(&agent).is_none() {
        return bad(
            StatusCode::BAD_REQUEST,
            "Assign one of the configured agent roles (for example coding, testing, review or security).",
        );
    }
    let _ = conn.execute(
        "UPDATE collab_tasks SET assignee_kind='agent', assignee_id=?1, status='in-progress', revision=revision+1, updated_at=?2 WHERE id=?3",
        params![agent, now_seconds(), task_id],
    );
    let _ = conn.execute(
        "INSERT INTO collab_task_history(id,task_id,actor_member_id,event,detail,created_at) VALUES(?1,?2,?3,'agent-assigned',?4,?5)",
        params![id("history"), task_id, member.id, format!("Assigned agent {agent}"), now_seconds()],
    );
    audit(
        &conn,
        &member,
        &found.id,
        "agent-assigned",
        &format!("Assigned {agent} to {title}"),
        json!({"taskId": task_id, "agent": agent}),
    );

    let start = input.get("start").and_then(Value::as_bool).unwrap_or(false);
    if !start {
        return Json(json!({"ok": true, "agent": agent, "started": false})).into_response();
    }
    if input.get("approve").and_then(Value::as_bool) != Some(true) {
        return bad(
            StatusCode::CONFLICT,
            "Starting an agent runs commands: send {\"approve\": true} after reviewing the task.",
        );
    }
    if status == "completed" {
        return bad(
            StatusCode::BAD_REQUEST,
            "A completed task cannot be handed to an agent.",
        );
    }
    let goal = format!(
        "Work only on team task {task_id} in the open project. Do not read or modify projects outside it.\n\
         Title: {title}\nDescription: {description}\nAcceptance criteria: {acceptance}\n\
         Report the files you changed and do not merge, push or rewrite history."
    );
    let mission_input = json!({
        "goal": clip(&goal, 8000),
        "template": "custom",
        "tasks": [{
            "id": "team-task",
            "role": agent,
            "title": title,
            "goal": clip(&goal, 8000),
            "needsApproval": true
        }],
    });
    match crate::multi_agent::create_mission_with(&state, mission_input).await {
        Ok(mission_id) => {
            let _ = conn.execute(
                "INSERT INTO collab_task_history(id,task_id,actor_member_id,event,detail,created_at) VALUES(?1,?2,?3,'agent-started',?4,?5)",
                params![id("history"), task_id, member.id, format!("Mission {mission_id}"), now_seconds()],
            );
            let _ = conn.execute(
                "INSERT INTO collab_changes(id,project_id,task_id,origin,summary,files,status,created_by,created_at)
                 VALUES(?1,?2,?3,'ai-suggested',?4,'[]','proposed',?5,?6)",
                params![
                    id("change"),
                    found.id,
                    task_id,
                    format!("{agent} mission {mission_id} started; review its output before approving"),
                    member.id,
                    now_seconds()
                ],
            );
            audit(
                &conn,
                &member,
                &found.id,
                "agent-started",
                &format!("Started {agent} on {title}"),
                json!({"taskId": task_id, "missionId": mission_id}),
            );
            Json(json!({"ok": true, "agent": agent, "started": true, "missionId": mission_id}))
                .into_response()
        }
        Err((status, error)) => bad(status, error),
    }
}

async fn record_change(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let shared: Option<String> = conn
        .query_row(
            "SELECT project_id FROM collab_tasks WHERE id=?1",
            params![task_id],
            |row| row.get(0),
        )
        .ok();
    let Some(shared) = shared else {
        return bad(StatusCode::NOT_FOUND, "That task does not exist.");
    };
    let (found, _role) = match authorize_project(&conn, &member, &shared, Action::TaskWrite) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let origin = text(&input, "origin", 20);
    if !matches!(origin.as_str(), "human" | "ai-suggested") {
        return bad(
            StatusCode::BAD_REQUEST,
            "Record a change as human or ai-suggested. AI-approved and human-approved are decisions, not origins.",
        );
    }
    let summary = text(&input, "summary", 500);
    if summary.is_empty() {
        return bad(StatusCode::BAD_REQUEST, "Describe the change.");
    }
    let files = input
        .get("files")
        .and_then(Value::as_array)
        .map(|files| {
            files
                .iter()
                .take(200)
                .filter_map(Value::as_str)
                .map(|file| clip(file, 300))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let commit = text(&input, "commit", 64);
    if !commit.is_empty()
        && (commit.len() < 4
            || !commit
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == '-' || c == '_'))
    {
        return bad(
            StatusCode::BAD_REQUEST,
            "A commit reference is a short or full hexadecimal SHA.",
        );
    }
    let change = id("change");
    let _ = conn.execute(
        "INSERT INTO collab_changes(id,project_id,task_id,origin,summary,files,commit_sha,status,created_by,created_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,'proposed',?8,?9)",
        params![change, found.id, task_id, origin, summary, json!(files).to_string(), commit, member.id, now_seconds()],
    );
    audit(
        &conn,
        &member,
        &found.id,
        "change-recorded",
        &format!("Recorded {origin} change: {summary}"),
        json!({"taskId": task_id, "changeId": change}),
    );
    Json(json!({"ok": true, "changeId": change, "status": "proposed"})).into_response()
}

async fn decide_change(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(change_id): Path<String>,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let row: Option<(String, String, String, String, String)> = conn
        .query_row(
            "SELECT project_id, task_id, origin, status, created_by FROM collab_changes WHERE id=?1",
            params![change_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )
        .ok();
    let Some((shared, task_id, origin, status, created_by)) = row else {
        return bad(StatusCode::NOT_FOUND, "That change does not exist.");
    };
    let (found, _role) = match authorize_project(&conn, &member, &shared, Action::ReviewDecide) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    if status != "proposed" {
        return bad(StatusCode::CONFLICT, "That change was already decided.");
    }
    if created_by == member.id && origin == "ai-suggested" {
        return bad(
            StatusCode::FORBIDDEN,
            "The person who recorded an AI suggestion cannot also approve it; ask another reviewer.",
        );
    }
    let approve = input
        .get("approve")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let note = text(&input, "note", 1000);
    let decision = if approve { "approved" } else { "rejected" };
    let _ = conn.execute(
        "UPDATE collab_changes SET status=?1, decided_by=?2, decided_at=?3 WHERE id=?4 AND status='proposed'",
        params![decision, member.id, now_seconds(), change_id],
    );
    if !task_id.is_empty() {
        let _ = conn.execute(
            "INSERT INTO collab_task_history(id,task_id,actor_member_id,event,detail,created_at) VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                id("history"),
                task_id,
                member.id,
                format!("change-{decision}"),
                if note.is_empty() { format!("{origin} change {decision}") } else { note.clone() },
                now_seconds()
            ],
        );
        if !created_by.is_empty() {
            notify(
                &conn,
                &created_by,
                "review",
                &format!("A change was {decision}"),
                &if note.is_empty() {
                    format!("{origin} change {change_id}")
                } else {
                    note.clone()
                },
                "#collaboration",
                &format!("change-decision:{change_id}"),
            );
        }
    }
    audit(
        &conn,
        &member,
        &found.id,
        &format!("change-{decision}"),
        &format!("{origin} change {decision}"),
        json!({"changeId": change_id, "taskId": task_id}),
    );
    Json(json!({"ok": true, "status": decision, "origin": origin})).into_response()
}

fn safe_ref(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 200
        && !value.starts_with('-')
        && !value.contains("..")
        && !value.contains(' ')
        && !value.contains('\n')
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '~' | '^'))
}

fn git_output(root: &FsPath, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|error| format!("Git could not run: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Git refused: {}",
            String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(300)
                .collect::<String>()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

fn git_diff_files(root: &FsPath, base: &str, head: &str) -> Result<Vec<Value>, String> {
    if !safe_ref(base) || !safe_ref(head) {
        return Err("Base and head must be commit-ish names, not options.".to_string());
    }
    for reference in [base, head] {
        git_output(
            root,
            &["rev-parse", "--verify", &format!("{reference}^{{commit}}")],
        )?;
    }
    let range = format!("{base}..{head}");
    let numstat = git_output(root, &["diff", "--numstat", "--no-renames", &range])?;
    let status = git_output(root, &["diff", "--name-status", "--no-renames", &range])?;
    let mut by_path: HashMap<String, (i64, i64)> = HashMap::new();
    for line in numstat.lines() {
        let mut parts = line.split('\t');
        let additions = parts
            .next()
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(0);
        let deletions = parts
            .next()
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(0);
        let Some(path) = parts.next() else { continue };
        by_path.insert(path.to_string(), (additions, deletions));
    }
    let mut status_by_path: HashMap<String, String> = HashMap::new();
    for line in status.lines() {
        let mut parts = line.split('\t');
        let kind = parts.next().unwrap_or("M");
        if let Some(path) = parts.next() {
            status_by_path.insert(path.to_string(), kind.to_string());
        }
    }
    let diff = git_output(root, &["diff", "--no-color", "--unified=3", &range])?;
    let mut chunks: HashMap<String, String> = HashMap::new();
    let mut current = String::new();
    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            current = line.split(" b/").nth(1).unwrap_or("").to_string();
            chunks.entry(current.clone()).or_default();
        }
        if !current.is_empty() {
            if let Some(chunk) = chunks.get_mut(&current) {
                if chunk.chars().count() < MAX_DIFF_CHARS {
                    chunk.push_str(line);
                    chunk.push('\n');
                }
            }
        }
    }
    let mut files = Vec::new();
    let mut paths: Vec<String> = by_path.keys().cloned().collect();
    paths.sort();
    for path in paths.into_iter().take(300) {
        let (additions, deletions) = by_path.get(&path).cloned().unwrap_or((0, 0));
        files.push(json!({
            "path": path,
            "status": status_by_path.get(&path).cloned().unwrap_or_else(|| "M".to_string()),
            "additions": additions,
            "deletions": deletions,
            "diff": chunks.get(&path).cloned().unwrap_or_default(),
        }));
    }
    Ok(files)
}

// ---------------------------------------------------------------------------
// Code review
// ---------------------------------------------------------------------------

async fn reviews(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let shared = query.get("project").and_then(Value::as_str).unwrap_or("");
    let (found, _role) = match authorize_project(&conn, &member, shared, Action::Read) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let status_filter = query.get("status").and_then(Value::as_str).unwrap_or("");
    let mut stmt = match conn.prepare(
        "SELECT r.id, r.title, r.branch, r.base_commit, r.head_commit, r.status, r.requested_by,
                r.task_id, r.created_at, r.updated_at,
                (SELECT COUNT(*) FROM collab_review_comments c WHERE c.review_id=r.id),
                (SELECT COUNT(*) FROM collab_review_reviewers v WHERE v.review_id=r.id)
         FROM collab_reviews r WHERE r.project_id=?1 AND (?2='' OR r.status=?2)
         ORDER BY r.updated_at DESC LIMIT 200",
    ) {
        Ok(stmt) => stmt,
        Err(error) => return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    };
    let rows = stmt
        .query_map(params![found.id, status_filter], |row| {
            let review_id: String = row.get(0)?;
            let decisions: Vec<String> = conn
                .prepare("SELECT decision FROM collab_review_decisions WHERE review_id=?1")
                .and_then(|mut stmt| {
                    stmt.query_map(params![review_id], |row| row.get::<_, String>(0))
                        .map(|rows| rows.flatten().collect())
                })
                .unwrap_or_default();
            Ok(json!({
                "id": review_id,
                "title": row.get::<_, String>(1)?,
                "branch": row.get::<_, String>(2)?,
                "base": row.get::<_, String>(3)?,
                "head": row.get::<_, String>(4)?,
                "status": row.get::<_, String>(5)?,
                "requestedBy": row.get::<_, String>(6)?,
                "taskId": row.get::<_, String>(7)?,
                "createdAt": row.get::<_, f64>(8)?,
                "updatedAt": row.get::<_, f64>(9)?,
                "comments": row.get::<_, i64>(10)?,
                "reviewers": row.get::<_, i64>(11)?,
                "decisions": decisions,
            }))
        })
        .map(|rows| rows.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    Json(json!({"ok": true, "reviews": rows})).into_response()
}

async fn create_review(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let shared = text(&input, "project", 80);
    let (found, _role) = match authorize_project(&conn, &member, &shared, Action::ReviewWrite) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let title = text(&input, "title", 200);
    if title.is_empty() {
        return bad(StatusCode::BAD_REQUEST, "Give the review a title.");
    }
    let branch = text(&input, "branch", 200);
    let base = text(&input, "base", 200);
    let head = text(&input, "head", 200);
    if branch.is_empty() || base.is_empty() || head.is_empty() {
        return bad(
            StatusCode::BAD_REQUEST,
            "A review needs a branch, a base commit and a head commit.",
        );
    }
    if !safe_ref(&branch) || !safe_ref(&base) || !safe_ref(&head) {
        return bad(
            StatusCode::BAD_REQUEST,
            "Branch and commit names must not look like Git options.",
        );
    }
    let Ok(root) = state.workspace.root() else {
        return bad(
            StatusCode::BAD_REQUEST,
            "Open the project folder before creating a review.",
        );
    };
    if !crate::git::is_repository_root(&root) {
        return bad(
            StatusCode::BAD_REQUEST,
            "The open folder is not a Git repository, so there is no diff to review.",
        );
    }
    let files = match git_diff_files(&root, &base, &head) {
        Ok(files) => files,
        Err(error) => return bad(StatusCode::BAD_REQUEST, error),
    };
    if files.is_empty() {
        return bad(
            StatusCode::BAD_REQUEST,
            "Those commits are identical; there is nothing to review.",
        );
    }
    let task_id = text(&input, "taskId", 80);
    if !task_id.is_empty() {
        let task_project: Option<String> = conn
            .query_row(
                "SELECT project_id FROM collab_tasks WHERE id=?1",
                params![task_id],
                |row| row.get(0),
            )
            .ok();
        if task_project.as_deref() != Some(found.id.as_str()) {
            return bad(
                StatusCode::BAD_REQUEST,
                "A review can only link to a task in the same project.",
            );
        }
    }
    let review = id("review");
    let now = now_seconds();
    if let Err(error) = conn.execute(
        "INSERT INTO collab_reviews(id,project_id,task_id,title,branch,base_commit,head_commit,status,requested_by,created_at,updated_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,'open',?8,?9,?9)",
        params![review, found.id, task_id, title, branch, base, head, member.id, now],
    ) {
        return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string());
    }
    for file in &files {
        let _ = conn.execute(
            "INSERT INTO collab_review_files(review_id,path,status,additions,deletions,diff) VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                review,
                file["path"].as_str().unwrap_or(""),
                file["status"].as_str().unwrap_or("M"),
                file["additions"].as_i64().unwrap_or(0),
                file["deletions"].as_i64().unwrap_or(0),
                file["diff"].as_str().unwrap_or("")
            ],
        );
    }
    let mut assigned = Vec::new();
    if let Some(reviewers) = input.get("reviewers").and_then(Value::as_array) {
        for entry in reviewers.iter().take(20) {
            let reviewer_id = entry.as_str().unwrap_or("");
            let Ok(reviewer) = member_from(&conn, reviewer_id) else {
                continue;
            };
            if reviewer.org_id != member.org_id || project_role(&conn, &reviewer, &found).is_none()
            {
                continue;
            }
            if reviewer.id == member.id {
                continue;
            }
            let _ = conn.execute(
                "INSERT OR IGNORE INTO collab_review_reviewers(review_id,member_id,assigned_at) VALUES(?1,?2,?3)",
                params![review, reviewer.id, now],
            );
            notify(
                &conn,
                &reviewer.id,
                "review",
                "Review requested",
                &format!("{} asked you to review {title}.", member.display_name),
                &format!("#collaboration?review={review}"),
                &format!("review-request:{review}:{}", reviewer.id),
            );
            assigned.push(reviewer.id);
        }
    }
    audit(
        &conn,
        &member,
        &found.id,
        "review-created",
        &format!("Opened review {title}"),
        json!({"reviewId": review, "files": files.len(), "reviewers": assigned}),
    );
    Json(json!({
        "ok": true,
        "review": {
            "id": review,
            "title": title,
            "status": "open",
            "files": files.len(),
            "reviewers": assigned,
            "merged": false,
        }
    }))
    .into_response()
}

async fn review_detail(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(review_id): Path<String>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let project_id: Option<String> = conn
        .query_row(
            "SELECT project_id FROM collab_reviews WHERE id=?1",
            params![review_id],
            |row| row.get(0),
        )
        .ok();
    let Some(project_id) = project_id else {
        return bad(StatusCode::NOT_FOUND, "That review does not exist.");
    };
    let (found, _role) = match authorize_project(&conn, &member, &project_id, Action::Read) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let review: Option<Value> = conn
        .query_row(
            "SELECT id, title, branch, base_commit, head_commit, status, requested_by, task_id, created_at, updated_at
             FROM collab_reviews WHERE id=?1 AND project_id=?2",
            params![review_id, found.id],
            |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "title": row.get::<_, String>(1)?,
                    "branch": row.get::<_, String>(2)?,
                    "base": row.get::<_, String>(3)?,
                    "head": row.get::<_, String>(4)?,
                    "status": row.get::<_, String>(5)?,
                    "requestedBy": row.get::<_, String>(6)?,
                    "taskId": row.get::<_, String>(7)?,
                    "createdAt": row.get::<_, f64>(8)?,
                    "updatedAt": row.get::<_, f64>(9)?,
                }))
            },
        )
        .ok();
    let files: Vec<Value> = conn
        .prepare(
            "SELECT path, status, additions, deletions, diff FROM collab_review_files WHERE review_id=?1 ORDER BY path",
        )
        .and_then(|mut stmt| {
            stmt.query_map(params![review_id], |row| {
                Ok(json!({
                    "path": row.get::<_, String>(0)?,
                    "status": row.get::<_, String>(1)?,
                    "additions": row.get::<_, i64>(2)?,
                    "deletions": row.get::<_, i64>(3)?,
                    "diff": row.get::<_, String>(4)?,
                }))
            })
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    let comments: Vec<Value> = conn
        .prepare(
            "SELECT c.id, c.path, c.line, c.side, c.body, c.author_member_id, m.handle, c.created_at
             FROM collab_review_comments c LEFT JOIN collab_members m ON m.id=c.author_member_id
             WHERE c.review_id=?1 ORDER BY c.path, c.line, c.created_at LIMIT 1000",
        )
        .and_then(|mut stmt| {
            stmt.query_map(params![review_id], |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "path": row.get::<_, String>(1)?,
                    "line": row.get::<_, i64>(2)?,
                    "side": row.get::<_, String>(3)?,
                    "body": row.get::<_, String>(4)?,
                    "authorMemberId": row.get::<_, String>(5)?,
                    "handle": row.get::<_, Option<String>>(6)?.unwrap_or_default(),
                    "createdAt": row.get::<_, f64>(7)?,
                }))
            })
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    let decisions: Vec<Value> = conn
        .prepare(
            "SELECT d.reviewer_member_id, m.handle, d.decision, d.note, d.created_at
             FROM collab_review_decisions d LEFT JOIN collab_members m ON m.id=d.reviewer_member_id
             WHERE d.review_id=?1 ORDER BY d.created_at",
        )
        .and_then(|mut stmt| {
            stmt.query_map(params![review_id], |row| {
                Ok(json!({
                    "reviewerMemberId": row.get::<_, String>(0)?,
                    "handle": row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    "decision": row.get::<_, String>(2)?,
                    "note": row.get::<_, String>(3)?,
                    "createdAt": row.get::<_, f64>(4)?,
                }))
            })
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    Json(json!({"ok": true, "review": review, "files": files, "comments": comments, "decisions": decisions, "merged": false})).into_response()
}

async fn review_comment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(review_id): Path<String>,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let project_id: Option<String> = conn
        .query_row(
            "SELECT project_id FROM collab_reviews WHERE id=?1",
            params![review_id],
            |row| row.get(0),
        )
        .ok();
    let Some(project_id) = project_id else {
        return bad(StatusCode::NOT_FOUND, "That review does not exist.");
    };
    let (found, _role) = match authorize_project(&conn, &member, &project_id, Action::Comment) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let path = text(&input, "path", 500);
    let line = input
        .get("line")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .clamp(0, 10_000_000);
    let body = text(&input, "body", MAX_BODY_CHARS);
    if body.is_empty() {
        return bad(StatusCode::BAD_REQUEST, "Write the review comment first.");
    }
    if !path.is_empty() {
        let known: Option<String> = conn
            .query_row(
                "SELECT path FROM collab_review_files WHERE review_id=?1 AND path=?2",
                params![review_id, path],
                |row| row.get(0),
            )
            .ok();
        if known.is_none() {
            return bad(
                StatusCode::BAD_REQUEST,
                "A review comment must point at a changed file in this review.",
            );
        }
    }
    let side = if text(&input, "side", 10) == "old" {
        "old"
    } else {
        "new"
    };
    let mentioned = mentioned_members(&conn, &member.org_id, &body);
    let comment = id("comment");
    let now = now_seconds();
    let _ = conn.execute(
        "INSERT INTO collab_review_comments(id,review_id,author_member_id,path,line,side,body,created_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![comment, review_id, member.id, path, line, side, body, now],
    );
    for target in mentioned {
        if target != member.id {
            notify(
                &conn,
                &target,
                "mention",
                "You were mentioned in a review",
                &clip(&body, 400),
                &format!("#collaboration?review={review_id}"),
                &format!("mention:review:{comment}:{target}"),
            );
        }
    }
    audit(
        &conn,
        &member,
        &found.id,
        "review-commented",
        "Commented on a review",
        json!({"reviewId": review_id, "path": path, "line": line}),
    );
    Json(json!({"ok": true, "commentId": comment})).into_response()
}

async fn decide_review(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(review_id): Path<String>,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let row: Option<(String, String, String)> = conn
        .query_row(
            "SELECT project_id, requested_by, status FROM collab_reviews WHERE id=?1",
            params![review_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .ok();
    let Some((project_id, requested_by, status)) = row else {
        return bad(StatusCode::NOT_FOUND, "That review does not exist.");
    };
    let (found, _role) = match authorize_project(&conn, &member, &project_id, Action::ReviewDecide)
    {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    if requested_by == member.id {
        return bad(
            StatusCode::FORBIDDEN,
            "Reviewers cannot decide their own review; ask another reviewer.",
        );
    }
    if status == "merged" {
        return bad(StatusCode::CONFLICT, "That review is already merged.");
    }
    let decision = text(&input, "decision", 30);
    if decision != "approved" && decision != "changes-requested" {
        return bad(
            StatusCode::BAD_REQUEST,
            "A decision is approved or changes-requested.",
        );
    }
    let note = text(&input, "note", 2000);
    let now = now_seconds();
    let _ = conn.execute(
        "INSERT INTO collab_review_decisions(review_id,reviewer_member_id,decision,note,created_at)
         VALUES(?1,?2,?3,?4,?5)
         ON CONFLICT(review_id,reviewer_member_id) DO UPDATE SET decision=excluded.decision, note=excluded.note, created_at=excluded.created_at",
        params![review_id, member.id, decision, note, now],
    );
    let blocked: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM collab_review_decisions WHERE review_id=?1 AND decision='changes-requested'",
            params![review_id],
            |row| row.get(0),
        )
        .unwrap_or(0);
    let next_status = if blocked > 0 {
        "changes-requested"
    } else {
        "approved"
    };
    let _ = conn.execute(
        "UPDATE collab_reviews SET status=?1, updated_at=?2 WHERE id=?3",
        params![next_status, now, review_id],
    );
    if !requested_by.is_empty() {
        notify(
            &conn,
            &requested_by,
            "review",
            &format!("Review {next_status}"),
            &format!("{} decided {review_id}.", member.display_name),
            &format!("#collaboration?review={review_id}"),
            &format!("review-decision:{review_id}:{next_status}"),
        );
    }
    audit(
        &conn,
        &member,
        &found.id,
        &format!("review-{next_status}"),
        &format!("Review {review_id}: {decision}"),
        json!({"reviewId": review_id, "decision": decision, "merged": false}),
    );
    Json(json!({
        "ok": true,
        "status": next_status,
        "decision": decision,
        "merged": false,
        "note": "Decisions never merge code. Merge in Git after the required approval.",
    }))
    .into_response()
}

async fn review_files(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(review_id): Path<String>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let row: Option<(String, String, String)> = conn
        .query_row(
            "SELECT project_id, base_commit, head_commit FROM collab_reviews WHERE id=?1",
            params![review_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .ok();
    let Some((project_id, base, head)) = row else {
        return bad(StatusCode::NOT_FOUND, "That review does not exist.");
    };
    let (found, _role) = match authorize_project(&conn, &member, &project_id, Action::Read) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let Ok(root) = state.workspace.root() else {
        return bad(StatusCode::BAD_REQUEST, "The project folder is not open.");
    };
    let files = match git_diff_files(&root, &base, &head) {
        Ok(files) => files,
        Err(error) => return bad(StatusCode::BAD_REQUEST, error),
    };
    for file in &files {
        let _ = conn.execute(
            "INSERT INTO collab_review_files(review_id,path,status,additions,deletions,diff) VALUES(?1,?2,?3,?4,?5,?6)
             ON CONFLICT(review_id,path) DO UPDATE SET status=excluded.status, additions=excluded.additions, deletions=excluded.deletions, diff=excluded.diff",
            params![
                review_id,
                file["path"].as_str().unwrap_or(""),
                file["status"].as_str().unwrap_or("M"),
                file["additions"].as_i64().unwrap_or(0),
                file["deletions"].as_i64().unwrap_or(0),
                file["diff"].as_str().unwrap_or("")
            ],
        );
    }
    audit(
        &conn,
        &member,
        &found.id,
        "review-refreshed",
        "Refreshed a review diff",
        json!({"reviewId": review_id}),
    );
    Json(json!({"ok": true, "files": files})).into_response()
}

// ---------------------------------------------------------------------------
// Discussion threads
// ---------------------------------------------------------------------------

async fn threads(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let shared = query.get("project").and_then(Value::as_str).unwrap_or("");
    let (found, _role) = match authorize_project(&conn, &member, shared, Action::Read) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let search = query
        .get("q")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let mut stmt = match conn.prepare(
        "SELECT t.id, t.scope, t.scope_id, t.title, t.created_by, t.created_at, t.updated_at,
                (SELECT COUNT(*) FROM collab_messages m WHERE m.thread_id=t.id)
         FROM collab_threads t WHERE t.project_id=?1
           AND (?2='' OR lower(t.title) LIKE ?3 OR EXISTS(
                SELECT 1 FROM collab_messages m WHERE m.thread_id=t.id AND lower(m.body) LIKE ?3))
         ORDER BY t.updated_at DESC LIMIT 100",
    ) {
        Ok(stmt) => stmt,
        Err(error) => return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    };
    let pattern = format!("%{search}%");
    let rows = stmt
        .query_map(params![found.id, search, pattern], |row| {
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "scope": row.get::<_, String>(1)?,
                "scopeId": row.get::<_, String>(2)?,
                "title": row.get::<_, String>(3)?,
                "createdBy": row.get::<_, String>(4)?,
                "createdAt": row.get::<_, f64>(5)?,
                "updatedAt": row.get::<_, f64>(6)?,
                "messages": row.get::<_, i64>(7)?,
            }))
        })
        .map(|rows| rows.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    Json(json!({"ok": true, "threads": rows})).into_response()
}

async fn create_thread(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let shared = text(&input, "project", 80);
    let (found, _role) = match authorize_project(&conn, &member, &shared, Action::Comment) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let title = text(&input, "title", 200);
    if title.is_empty() {
        return bad(StatusCode::BAD_REQUEST, "Give the discussion a title.");
    }
    let scope = text(&input, "scope", 20);
    let scope = if matches!(scope.as_str(), "task" | "review") {
        scope
    } else {
        "project".to_string()
    };
    let scope_id = text(&input, "scopeId", 80);
    if scope == "task" {
        let belongs: Option<String> = conn
            .query_row(
                "SELECT id FROM collab_tasks WHERE id=?1 AND project_id=?2",
                params![scope_id, found.id],
                |row| row.get(0),
            )
            .ok();
        if belongs.is_none() {
            return bad(
                StatusCode::BAD_REQUEST,
                "A task discussion needs a task in this project.",
            );
        }
    }
    if scope == "review" {
        let belongs: Option<String> = conn
            .query_row(
                "SELECT id FROM collab_reviews WHERE id=?1 AND project_id=?2",
                params![scope_id, found.id],
                |row| row.get(0),
            )
            .ok();
        if belongs.is_none() {
            return bad(
                StatusCode::BAD_REQUEST,
                "A review discussion needs a review in this project.",
            );
        }
    }
    let thread = id("thread");
    let now = now_seconds();
    let _ = conn.execute(
        "INSERT INTO collab_threads(id,org_id,project_id,scope,scope_id,title,created_by,created_at,updated_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?8)",
        params![thread, member.org_id, found.id, scope, scope_id, title, member.id, now],
    );
    audit(
        &conn,
        &member,
        &found.id,
        "thread-created",
        &format!("Started discussion {title}"),
        json!({"threadId": thread}),
    );
    Json(json!({"ok": true, "thread": {"id": thread, "title": title, "scope": scope}}))
        .into_response()
}

async fn thread_detail(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(thread_id): Path<String>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let row: Option<(String, String, String, String, String, f64)> = conn
        .query_row(
            "SELECT project_id, scope, scope_id, title, created_by, created_at FROM collab_threads WHERE id=?1",
            params![thread_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?)),
        )
        .ok();
    let Some((project_id, scope, scope_id, title, created_by, created_at)) = row else {
        return bad(StatusCode::NOT_FOUND, "That discussion does not exist.");
    };
    let (found, _role) = match authorize_project(&conn, &member, &project_id, Action::Read) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let messages: Vec<Value> = conn
        .prepare(
            "SELECT m.id, m.author_member_id, COALESCE(mb.handle,''), COALESCE(mb.display_name,''),
                    m.author_kind, m.body, m.mentions, m.created_at
             FROM collab_messages m LEFT JOIN collab_members mb ON mb.id=m.author_member_id
             WHERE m.thread_id=?1 ORDER BY m.created_at LIMIT 1000",
        )
        .and_then(|mut stmt| {
            stmt.query_map(params![thread_id], |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "authorMemberId": row.get::<_, String>(1)?,
                    "handle": row.get::<_, String>(2)?,
                    "displayName": row.get::<_, String>(3)?,
                    "authorKind": row.get::<_, String>(4)?,
                    "body": row.get::<_, String>(5)?,
                    "mentions": row.get::<_, String>(6)?,
                    "createdAt": row.get::<_, f64>(7)?,
                }))
            })
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    Json(json!({
        "ok": true,
        "thread": {
            "id": thread_id, "projectId": found.id, "scope": scope, "scopeId": scope_id,
            "title": title, "createdBy": created_by, "createdAt": created_at,
        },
        "messages": messages,
    }))
    .into_response()
}

async fn post_message(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(thread_id): Path<String>,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let project_id: Option<String> = conn
        .query_row(
            "SELECT project_id FROM collab_threads WHERE id=?1",
            params![thread_id],
            |row| row.get(0),
        )
        .ok();
    let Some(project_id) = project_id else {
        return bad(StatusCode::NOT_FOUND, "That discussion does not exist.");
    };
    let (found, _role) = match authorize_project(&conn, &member, &project_id, Action::Comment) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let body = text(&input, "body", MAX_BODY_CHARS);
    if body.is_empty() {
        return bad(StatusCode::BAD_REQUEST, "Write the message first.");
    }
    if !rate_limit(&format!("message:{}", member.id), 60) {
        return bad(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many messages this minute.",
        );
    }
    let mentioned = mentioned_members(&conn, &member.org_id, &body);
    let message = id("message");
    let now = now_seconds();
    let _ = conn.execute(
        "INSERT INTO collab_messages(id,thread_id,author_member_id,author_kind,body,mentions,created_at)
         VALUES(?1,?2,?3,'human',?4,?5,?6)",
        params![message, thread_id, member.id, body, mentioned.join(","), now],
    );
    let _ = conn.execute(
        "UPDATE collab_threads SET updated_at=?1 WHERE id=?2",
        params![now, thread_id],
    );
    for target in &mentioned {
        if target != &member.id {
            notify(
                &conn,
                target,
                "mention",
                "You were mentioned in a discussion",
                &clip(&body, 400),
                &format!("#collaboration?thread={thread_id}"),
                &format!("mention:thread:{message}:{target}"),
            );
        }
    }
    audit(
        &conn,
        &member,
        &found.id,
        "message-posted",
        "Posted in a discussion",
        json!({"threadId": thread_id, "messageId": message}),
    );
    Json(json!({"ok": true, "messageId": message, "mentions": mentioned})).into_response()
}

// ---------------------------------------------------------------------------
// Notifications
// ---------------------------------------------------------------------------

const NOTIFICATION_KINDS: [&str; 9] = [
    "invitation",
    "task",
    "mention",
    "review",
    "project",
    "agent",
    "build",
    "deployment",
    "permission",
];

fn notification_json(row: &rusqlite::Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": row.get::<_, String>(0)?,
        "kind": row.get::<_, String>(1)?,
        "title": row.get::<_, String>(2)?,
        "body": row.get::<_, String>(3)?,
        "link": row.get::<_, String>(4)?,
        "read": row.get::<_, Option<f64>>(5)?.is_some(),
        "createdAt": row.get::<_, f64>(6)?,
    }))
}

async fn notifications(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let unread_only = query.get("unread").and_then(Value::as_str) == Some("1");
    let limit = query
        .get("limit")
        .and_then(Value::as_str)
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(50)
        .clamp(1, 200);
    let offset = query
        .get("offset")
        .and_then(Value::as_str)
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(0)
        .max(0);
    let mut stmt = match conn.prepare(
        "SELECT id, kind, title, body, link, read_at, created_at FROM collab_notifications
         WHERE member_id=?1 AND org_id=?2 AND (?3=0 OR read_at IS NULL)
         ORDER BY created_at DESC LIMIT ?4 OFFSET ?5",
    ) {
        Ok(stmt) => stmt,
        Err(error) => return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    };
    let rows = stmt
        .query_map(
            params![member.id, member.org_id, unread_only as i64, limit, offset],
            notification_json,
        )
        .map(|rows| rows.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    let unread: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM collab_notifications WHERE member_id=?1 AND read_at IS NULL",
            params![member.id],
            |row| row.get(0),
        )
        .unwrap_or(0);
    Json(json!({"ok": true, "notifications": rows, "unread": unread})).into_response()
}

async fn read_notifications(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    if input.get("all").and_then(Value::as_bool) == Some(true) {
        let _ = conn.execute(
            "UPDATE collab_notifications SET read_at=?1 WHERE member_id=?2 AND read_at IS NULL",
            params![now_seconds(), member.id],
        );
        return Json(json!({"ok": true, "all": true})).into_response();
    }
    let ids = input
        .get("ids")
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .take(200)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for notification_id in &ids {
        let _ = conn.execute(
            "UPDATE collab_notifications SET read_at=?1 WHERE id=?2 AND member_id=?3",
            params![now_seconds(), notification_id, member.id],
        );
    }
    Json(json!({"ok": true, "updated": ids.len()})).into_response()
}

async fn notification_prefs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let mut prefs = serde_json::from_str::<Value>(&member.prefs).unwrap_or_else(|_| json!({}));
    for kind in NOTIFICATION_KINDS {
        if let Some(enabled) = input.get(kind).and_then(Value::as_bool) {
            prefs[kind] = json!(enabled);
        }
    }
    let _ = conn.execute(
        "UPDATE collab_members SET prefs=?1, updated_at=?2 WHERE id=?3",
        params![prefs.to_string(), now_seconds(), member.id],
    );
    Json(json!({"ok": true, "preferences": prefs})).into_response()
}

// ---------------------------------------------------------------------------
// Activity timeline
// ---------------------------------------------------------------------------

async fn activity(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let requested_project = query.get("project").and_then(Value::as_str).unwrap_or("");
    let mut accessible = Vec::new();
    if !requested_project.is_empty() {
        if let Err((status, error)) =
            authorize_project(&conn, &member, requested_project, Action::Read)
        {
            return bad(status, error);
        }
    } else if !role_allows(&member.role, Action::AuditRead) {
        let mut stmt = match conn.prepare(
            "SELECT id FROM collab_projects WHERE org_id=?1 AND (owner_member_id=?2 OR EXISTS(
                SELECT 1 FROM collab_project_members m WHERE m.project_id=collab_projects.id AND m.member_id=?2))",
        ) {
            Ok(stmt) => stmt,
            Err(error) => return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
        };
        accessible = stmt
            .query_map(params![member.org_id, member.id], |row| {
                row.get::<_, String>(0)
            })
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default();
    }
    let event_type = query.get("type").and_then(Value::as_str).unwrap_or("");
    let actor = query.get("actor").and_then(Value::as_str).unwrap_or("");
    let before = query
        .get("before")
        .and_then(Value::as_str)
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(now_seconds() + 1.0);
    let limit = query
        .get("limit")
        .and_then(Value::as_str)
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(50)
        .clamp(1, 200);
    let project_filter = requested_project;
    let restricted = accessible.is_empty()
        && project_filter.is_empty()
        && !role_allows(&member.role, Action::AuditRead);
    let mut sql = String::from(
        "SELECT a.id, a.project_id, a.actor_member_id, COALESCE(m.handle,'system'), a.actor_kind,
                a.event_type, a.detail, a.metadata, a.created_at
         FROM collab_activity a LEFT JOIN collab_members m ON m.id=a.actor_member_id
         WHERE a.org_id=?1 AND a.created_at<?2 AND (?3='' OR a.project_id=?3)
           AND (?4='' OR a.event_type=?4) AND (?5='' OR m.handle=?5)",
    );
    if restricted {
        sql.push_str(" AND 0");
    } else if project_filter.is_empty() && !role_allows(&member.role, Action::AuditRead) {
        sql.push_str(" AND a.project_id IN (");
        sql.push_str(&vec!["?"; accessible.len()].join(","));
        sql.push(')');
    }
    sql.push_str(" ORDER BY a.created_at DESC LIMIT ?6");
    let mut values: Vec<Box<dyn rusqlite::ToSql>> = vec![
        Box::new(member.org_id.clone()),
        Box::new(before),
        Box::new(project_filter.to_string()),
        Box::new(event_type.to_string()),
        Box::new(actor.to_string()),
    ];
    if !accessible.is_empty()
        && project_filter.is_empty()
        && !role_allows(&member.role, Action::AuditRead)
    {
        for accessible_id in &accessible {
            values.push(Box::new(accessible_id.clone()));
        }
        // The WHERE clause above uses ?6 for LIMIT when accessible ids are bound;
        // renumber the final placeholder to after the ids.
        sql = sql.replace("LIMIT ?6", &format!("LIMIT ?{}", values.len() + 1));
    }
    values.push(Box::new(limit));
    let mut stmt = match conn.prepare(&sql) {
        Ok(stmt) => stmt,
        Err(error) => return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    };
    let refs: Vec<&dyn rusqlite::ToSql> = values.iter().map(|value| value.as_ref()).collect();
    let rows = stmt
        .query_map(refs.as_slice(), |row| {
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "projectId": row.get::<_, String>(1)?,
                "actorMemberId": row.get::<_, String>(2)?,
                "actor": row.get::<_, String>(3)?,
                "actorKind": row.get::<_, String>(4)?,
                "type": row.get::<_, String>(5)?,
                "detail": row.get::<_, String>(6)?,
                "metadata": serde_json::from_str::<Value>(&row.get::<_, String>(7)?).unwrap_or_else(|_| json!({})),
                "createdAt": row.get::<_, f64>(8)?,
            }))
        })
        .map(|rows| rows.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    let next = rows.last().and_then(|row| row["createdAt"].as_f64());
    Json(json!({"ok": true, "activity": rows, "nextCursor": next, "limit": limit})).into_response()
}

// ---------------------------------------------------------------------------
// Shared knowledge base
// ---------------------------------------------------------------------------

const KNOWLEDGE_CATEGORIES: [&str; 6] = [
    "note",
    "architecture",
    "decision",
    "guideline",
    "discussion",
    "task-doc",
];

async fn knowledge(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let shared = query.get("project").and_then(Value::as_str).unwrap_or("");
    let (found, _role) = match authorize_project(&conn, &member, shared, Action::Read) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let search = query
        .get("q")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let category = query.get("category").and_then(Value::as_str).unwrap_or("");
    let pattern = format!("%{}%", search.to_lowercase());
    let mut stmt = match conn.prepare(
        "SELECT k.id, k.title, k.category, k.revision, k.updated_at, k.created_by, k.updated_by,
                (SELECT COUNT(*) FROM collab_knowledge_versions v WHERE v.note_id=k.id)
         FROM collab_knowledge k WHERE k.project_id=?1
           AND (?2='' OR k.category=?2)
           AND (?3='' OR lower(k.title) LIKE ?4 OR lower(k.body) LIKE ?4)
         ORDER BY k.updated_at DESC LIMIT 200",
    ) {
        Ok(stmt) => stmt,
        Err(error) => return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    };
    let rows = stmt
        .query_map(params![found.id, category, search, pattern], |row| {
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "title": row.get::<_, String>(1)?,
                "category": row.get::<_, String>(2)?,
                "revision": row.get::<_, i64>(3)?,
                "updatedAt": row.get::<_, f64>(4)?,
                "createdBy": row.get::<_, String>(5)?,
                "updatedBy": row.get::<_, String>(6)?,
                "versions": row.get::<_, i64>(7)?,
            }))
        })
        .map(|rows| rows.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    let mut related = Vec::new();
    if !search.is_empty() {
        if let Ok(local_project) = conn.query_row(
            "SELECT folder_path FROM projects WHERE id=?1",
            params![found.project_id],
            |row| row.get::<_, String>(0),
        ) {
            if let Ok(root) = state.workspace.root() {
                if !local_project.is_empty() && root.display().to_string() == local_project {
                    related = crate::index::search(&state.database_path, &search)
                        .unwrap_or_default()
                        .into_iter()
                        .take(8)
                        .map(|hit| json!({"path": hit["path"], "line": hit["line"], "name": hit["name"], "kind": hit["kind"]}))
                        .collect();
                }
            }
        }
    }
    Json(json!({"ok": true, "notes": rows, "relatedCode": related})).into_response()
}

async fn create_note(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let shared = text(&input, "project", 80);
    let (found, _role) = match authorize_project(&conn, &member, &shared, Action::KnowledgeWrite) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let title = text(&input, "title", 200);
    let body = text(&input, "body", MAX_BODY_CHARS);
    if title.is_empty() || body.is_empty() {
        return bad(StatusCode::BAD_REQUEST, "A note needs a title and a body.");
    }
    let category = text(&input, "category", 30);
    let category = if KNOWLEDGE_CATEGORIES.contains(&category.as_str()) {
        category
    } else {
        "note".to_string()
    };
    let note = id("note");
    let now = now_seconds();
    let _ = conn.execute(
        "INSERT INTO collab_knowledge(id,org_id,project_id,title,category,body,revision,created_by,updated_by,created_at,updated_at)
         VALUES(?1,?2,?3,?4,?5,?6,1,?7,?7,?8,?8)",
        params![note, member.org_id, found.id, title, category, body, member.id, now],
    );
    let _ = conn.execute(
        "INSERT INTO collab_knowledge_versions(id,note_id,revision,title,body,edited_by,created_at)
         VALUES(?1,?2,1,?3,?4,?5,?6)",
        params![id("version"), note, title, body, member.id, now],
    );
    audit(
        &conn,
        &member,
        &found.id,
        "knowledge-created",
        &format!("Wrote note {title}"),
        json!({"noteId": note}),
    );
    Json(json!({"ok": true, "note": {"id": note, "revision": 1}})).into_response()
}

async fn note_detail(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(note_id): Path<String>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    type NoteRow = (
        String,
        String,
        String,
        String,
        i64,
        String,
        String,
        f64,
        f64,
    );
    let row: Option<NoteRow> = conn
        .query_row(
            "SELECT project_id, title, category, body, revision, created_by, updated_by, created_at, updated_at
             FROM collab_knowledge WHERE id=?1",
            params![note_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?, row.get(7)?, row.get(8)?)),
        )
        .ok();
    let Some((
        project_id,
        title,
        category,
        body,
        revision,
        created_by,
        updated_by,
        created_at,
        updated_at,
    )) = row
    else {
        return bad(StatusCode::NOT_FOUND, "That note does not exist.");
    };
    let (found, _role) = match authorize_project(&conn, &member, &project_id, Action::Read) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let versions: Vec<Value> = conn
        .prepare("SELECT revision, title, edited_by, created_at FROM collab_knowledge_versions WHERE note_id=?1 ORDER BY revision DESC LIMIT 100")
        .and_then(|mut stmt| {
            stmt.query_map(params![note_id], |row| {
                Ok(json!({
                    "revision": row.get::<_, i64>(0)?,
                    "title": row.get::<_, String>(1)?,
                    "editedBy": row.get::<_, String>(2)?,
                    "createdAt": row.get::<_, f64>(3)?,
                }))
            })
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    Json(json!({
        "ok": true,
        "note": {
            "id": note_id, "projectId": found.id, "title": title, "category": category,
            "body": body, "revision": revision, "createdBy": created_by, "updatedBy": updated_by,
            "createdAt": created_at, "updatedAt": updated_at,
        },
        "versions": versions,
    }))
    .into_response()
}

async fn update_note(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(note_id): Path<String>,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let row: Option<(String, String, String, String, i64)> = conn
        .query_row(
            "SELECT project_id, title, category, body, revision FROM collab_knowledge WHERE id=?1",
            params![note_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .ok();
    let Some((project_id, title, category, body, revision)) = row else {
        return bad(StatusCode::NOT_FOUND, "That note does not exist.");
    };
    let (found, _role) =
        match authorize_project(&conn, &member, &project_id, Action::KnowledgeWrite) {
            Ok(value) => value,
            Err((status, error)) => return bad(status, error),
        };
    if input.get("expectedRevision").and_then(Value::as_i64) != Some(revision) {
        return Json(json!({
            "ok": false,
            "error": "Someone edited this note. Reload its current revision before saving; older text is kept in history.",
            "conflict": true,
            "currentRevision": revision,
        }))
        .into_response();
    }
    let new_title = input
        .get("title")
        .and_then(Value::as_str)
        .map(|value| clip(value, 200))
        .unwrap_or(title);
    let new_body = input
        .get("body")
        .and_then(Value::as_str)
        .map(|value| clip(value, MAX_BODY_CHARS))
        .unwrap_or(body);
    if new_title.trim().is_empty() || new_body.trim().is_empty() {
        return bad(StatusCode::BAD_REQUEST, "A note keeps a title and a body.");
    }
    let new_category = input
        .get("category")
        .and_then(Value::as_str)
        .unwrap_or(&category)
        .to_string();
    let new_category = if KNOWLEDGE_CATEGORIES.contains(&new_category.as_str()) {
        new_category
    } else {
        category
    };
    let next = revision + 1;
    let now = now_seconds();
    let _ = conn.execute(
        "UPDATE collab_knowledge SET title=?1, category=?2, body=?3, revision=?4, updated_by=?5, updated_at=?6 WHERE id=?7 AND revision=?8",
        params![new_title, new_category, new_body, next, member.id, now, note_id, revision],
    );
    let _ = conn.execute(
        "INSERT INTO collab_knowledge_versions(id,note_id,revision,title,body,edited_by,created_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![
            id("version"),
            note_id,
            next,
            new_title,
            new_body,
            member.id,
            now
        ],
    );
    audit(
        &conn,
        &member,
        &found.id,
        "knowledge-updated",
        &format!("Updated note {new_title}"),
        json!({"noteId": note_id, "revision": next}),
    );
    Json(json!({"ok": true, "revision": next})).into_response()
}

// ---------------------------------------------------------------------------
// Git collaboration (read-only and metadata only)
// ---------------------------------------------------------------------------

async fn git_branches(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let shared = query.get("project").and_then(Value::as_str).unwrap_or("");
    let (found, _role) = match authorize_project(&conn, &member, shared, Action::Read) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let Ok(root) = state.workspace.root() else {
        return bad(
            StatusCode::BAD_REQUEST,
            "Open the project folder to read its branches.",
        );
    };
    if !crate::git::is_repository_root(&root) {
        return bad(
            StatusCode::BAD_REQUEST,
            "The open folder is not a Git repository.",
        );
    }
    let (current, commit, dirty) = crate::git::head_info(&root);
    let raw = match git_output(
        &root,
        &[
            "for-each-ref",
            "--format=%(refname:short)|%(objectname:short)|%(committerdate:unix)",
            "refs/heads",
        ],
    ) {
        Ok(raw) => raw,
        Err(error) => return bad(StatusCode::BAD_REQUEST, error),
    };
    let mut branches = Vec::new();
    for line in raw.lines().take(300) {
        let mut parts = line.split('|');
        let name = parts.next().unwrap_or("");
        if name.is_empty() {
            continue;
        }
        let sha = parts.next().unwrap_or("");
        let at = parts
            .next()
            .and_then(|value| value.parse::<f64>().ok())
            .unwrap_or(0.0);
        let owner: Option<String> = conn
            .query_row(
                "SELECT b.owner_member_id FROM collab_branches b WHERE b.project_id=?1 AND b.branch=?2",
                params![found.id, name],
                |row| row.get(0),
            )
            .ok();
        let last_author =
            git_output(&root, &["log", "-1", "--format=%an", name]).unwrap_or_default();
        let latest_commit =
            git_output(&root, &["log", "-1", "--format=%s", name]).unwrap_or_default();
        branches.push(json!({
            "name": name,
            "commit": sha,
            "updatedAt": at,
            "current": name == current,
            "ownerMemberId": owner,
            "lastAuthor": last_author.trim(),
            "lastCommit": clip(latest_commit.trim(), 200),
        }));
    }
    Json(json!({
        "ok": true,
        "branches": branches,
        "head": {"branch": current, "commit": commit, "dirty": dirty},
        "note": "Read-only. Studio does not merge, force-push or rewrite branches here.",
    }))
    .into_response()
}

async fn git_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let shared = query.get("project").and_then(Value::as_str).unwrap_or("");
    let (found, _role) = match authorize_project(&conn, &member, shared, Action::Read) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let Ok(root) = state.workspace.root() else {
        return bad(
            StatusCode::BAD_REQUEST,
            "Open the project folder to read Git status.",
        );
    };
    if !crate::git::is_repository_root(&root) {
        return bad(
            StatusCode::BAD_REQUEST,
            "The open folder is not a Git repository.",
        );
    }
    let (branch, commit, dirty) = crate::git::head_info(&root);
    let status = git_output(&root, &["status", "--porcelain=v1"]).unwrap_or_default();
    let mut pending = Vec::new();
    let mut conflicts = Vec::new();
    for line in status.lines().take(1000) {
        if line.len() < 4 {
            continue;
        }
        let code = &line[..2];
        let path = line[3..].to_string();
        if code.contains('U') || code == "AA" || code == "DD" {
            conflicts.push(path.clone());
        }
        pending.push(json!({"code": code, "path": path}));
    }
    let reviews: Vec<Value> = conn
        .prepare("SELECT id, branch, status FROM collab_reviews WHERE project_id=?1 AND status IN ('open','approved','changes-requested') ORDER BY updated_at DESC LIMIT 50")
        .and_then(|mut stmt| {
            stmt.query_map(params![found.id], |row| {
                Ok(json!({"id": row.get::<_, String>(0)?, "branch": row.get::<_, String>(1)?, "status": row.get::<_, String>(2)?}))
            })
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    Json(json!({
        "ok": true,
        "branch": branch,
        "commit": commit,
        "dirty": dirty,
        "pending": pending,
        "conflicts": conflicts,
        "reviews": reviews,
        "note": "Uncommitted work is reported, never touched. Resolve conflicts in Git and let a person decide the merge.",
    }))
    .into_response()
}

async fn register_branch(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let shared = text(&input, "project", 80);
    let (found, _role) = match authorize_project(&conn, &member, &shared, Action::ReviewWrite) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let branch = text(&input, "branch", 200);
    if !safe_ref(&branch) {
        return bad(StatusCode::BAD_REQUEST, "That is not a branch name.");
    }
    let Ok(root) = state.workspace.root() else {
        return bad(StatusCode::BAD_REQUEST, "Open the project folder first.");
    };
    if git_output(
        &root,
        &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
    )
    .is_err()
    {
        return bad(StatusCode::BAD_REQUEST, "No local branch has that name.");
    }
    let _ = conn.execute(
        "INSERT INTO collab_branches(project_id,branch,owner_member_id,updated_at) VALUES(?1,?2,?3,?4)
         ON CONFLICT(project_id,branch) DO UPDATE SET owner_member_id=excluded.owner_member_id, updated_at=excluded.updated_at",
        params![found.id, branch, member.id, now_seconds()],
    );
    audit(
        &conn,
        &member,
        &found.id,
        "branch-registered",
        &format!("Claimed branch {branch}"),
        json!({"branch": branch}),
    );
    Json(json!({"ok": true, "branch": branch, "ownerMemberId": member.id})).into_response()
}

async fn merge_history(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let shared = query.get("project").and_then(Value::as_str).unwrap_or("");
    let (found, _role) = match authorize_project(&conn, &member, shared, Action::Read) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let Ok(root) = state.workspace.root() else {
        return bad(
            StatusCode::BAD_REQUEST,
            "Open the project folder to read merge history.",
        );
    };
    let raw = git_output(
        &root,
        &["log", "--merges", "-n", "50", "--format=%h|%an|%s|%ct"],
    )
    .unwrap_or_default();
    let merges = raw
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('|');
            Some(json!({
                "commit": parts.next()?,
                "author": parts.next()?,
                "subject": parts.next()?,
                "at": parts.next().and_then(|value| value.parse::<f64>().ok()).unwrap_or(0.0),
            }))
        })
        .collect::<Vec<_>>();
    let contributors = git_output(&root, &["log", "-n", "100", "--format=%an"]).unwrap_or_default();
    let mut counts: HashMap<String, i64> = HashMap::new();
    for author in contributors.lines().filter(|line| !line.trim().is_empty()) {
        *counts.entry(author.trim().to_string()).or_insert(0) += 1;
    }
    let mut contributors = counts.into_iter().collect::<Vec<_>>();
    contributors.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    Json(json!({
        "ok": true,
        "merges": merges,
        "contributors": contributors.into_iter().take(50).map(|(name, commits)| json!({"name": name, "commits": commits})).collect::<Vec<_>>(),
        "project": found.id,
    }))
    .into_response()
}

// ---------------------------------------------------------------------------
// Presence, live events and the dashboard
// ---------------------------------------------------------------------------

async fn presence_route(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (_conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    Json(json!({"ok": true, "presence": presence_json(&member.org_id), "ttlSeconds": PRESENCE_TTL_SECS})).into_response()
}

async fn heartbeat(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Response {
    let (_conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let project_id = text(&input, "project", 80);
    if !project_id.is_empty() {
        let Ok(conn) = db(&state) else {
            return bad(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
        };
        if authorize_project(&conn, &member, &project_id, Action::Read).is_err() {
            return bad(
                StatusCode::FORBIDDEN,
                "That project is not shared with you.",
            );
        }
    }
    touch_presence(&member, &project_id);
    publish(
        &member.org_id,
        &project_id,
        "presence",
        "presence heartbeat",
        &member.handle,
    );
    Json(json!({"ok": true, "presence": presence_json(&member.org_id)})).into_response()
}

async fn editing(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let shared = text(&input, "project", 80);
    let (found, _role) = match authorize_project(&conn, &member, &shared, Action::Read) {
        Ok(value) => value,
        Err((status, error)) => return bad(status, error),
    };
    let path = text(&input, "path", 500);
    if !path.is_empty() {
        let Ok(root) = state.workspace.root() else {
            return bad(StatusCode::BAD_REQUEST, "The project folder is not open.");
        };
        let normalised = match crate::git::normalise_path(&path) {
            Ok(normalised) => normalised,
            Err(error) => return bad(StatusCode::BAD_REQUEST, error),
        };
        if !root.join(&normalised).exists() {
            return bad(
                StatusCode::BAD_REQUEST,
                "That file is not in the open project.",
            );
        }
    }
    if let Ok(mut presence) = presence().lock() {
        if let Some(entry) = presence.get_mut(&member.id) {
            entry.editing = path.clone();
            entry.project_id = found.id.clone();
            entry.at = now_seconds();
        }
    }
    publish(
        &member.org_id,
        &found.id,
        "editing",
        if path.is_empty() {
            "stopped editing"
        } else {
            "editing a file"
        },
        &member.handle,
    );
    Json(json!({"ok": true, "editing": path})).into_response()
}

async fn events(State(state): State<AppState>, Query(query): Query<Value>) -> Response {
    use futures_util::StreamExt;
    let token = query.get("token").and_then(Value::as_str).unwrap_or("");
    let org_id = match authenticate_token(&state, token) {
        Ok((_conn, member)) => member.org_id,
        Err(error) => return bad(StatusCode::UNAUTHORIZED, error),
    };
    let receiver = hub().sender.subscribe();
    let stream = tokio_stream::wrappers::BroadcastStream::new(receiver)
        .filter_map(move |item| {
            let org_id = org_id.clone();
            async move {
                let payload = item.ok()?;
                let value = serde_json::from_str::<Value>(&payload).ok()?;
                if value["orgId"].as_str() != Some(org_id.as_str()) {
                    return None;
                }
                Event::default()
                    .event("collab-changed")
                    .json_data(value)
                    .ok()
            }
        })
        .map(Ok::<Event, std::convert::Infallible>);
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

async fn report(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (conn, member) = match authenticate(&state, &headers) {
        Ok(found) => found,
        Err((status, error)) => return bad(status, error),
    };
    let mut projects_stmt = match conn.prepare(
        "SELECT p.id, p.name, p.project_id, p.owner_member_id, p.revision, p.settings,
            (SELECT COUNT(*) FROM collab_tasks t WHERE t.project_id=p.id AND t.status NOT IN ('completed')),
            (SELECT COUNT(*) FROM collab_reviews r WHERE r.project_id=p.id AND r.status='open'),
            (SELECT COUNT(*) FROM collab_tasks t WHERE t.project_id=p.id AND t.assignee_kind='agent' AND t.status NOT IN ('completed'))
         FROM collab_projects p WHERE p.org_id=?1 AND (?2<=1 OR p.owner_member_id=?3 OR EXISTS(
            SELECT 1 FROM collab_project_members m WHERE m.project_id=p.id AND m.member_id=?3))
         ORDER BY p.updated_at DESC",
    ) {
        Ok(stmt) => stmt,
        Err(error) => return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    };
    let projects = projects_stmt
        .query_map(
            params![
                member.org_id,
                rank(&member.role).unwrap_or(4) as i64,
                member.id
            ],
            |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "name": row.get::<_, String>(1)?,
                    "projectId": row.get::<_, String>(2)?,
                    "ownerMemberId": row.get::<_, String>(3)?,
                    "revision": row.get::<_, i64>(4)?,
                    "openTasks": row.get::<_, i64>(6)?,
                    "pendingReviews": row.get::<_, i64>(7)?,
                    "agentTasks": row.get::<_, i64>(8)?,
                }))
            },
        )
        .map(|rows| rows.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    let project_ids = projects
        .iter()
        .filter_map(|project| project["id"].as_str())
        .map(|id| id.to_string())
        .collect::<Vec<_>>();
    let mut task_counts: Vec<Value> = Vec::new();
    for status in TASK_STATUSES {
        let mut total = 0i64;
        for project_id in &project_ids {
            total += conn
                .query_row(
                    "SELECT COUNT(*) FROM collab_tasks WHERE project_id=?1 AND status=?2",
                    params![project_id, status],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap_or(0);
        }
        task_counts.push(json!({"status": status, "count": total}));
    }
    let pending_reviews = project_ids
        .iter()
        .map(|project_id| {
            conn.query_row(
                "SELECT COUNT(*) FROM collab_reviews WHERE project_id=?1 AND status='open'",
                params![project_id],
                |row| row.get::<_, i64>(0),
            )
            .unwrap_or(0)
        })
        .sum::<i64>();
    let agent_assignments = project_ids
        .iter()
        .map(|project_id| {
            conn.query_row(
                "SELECT COUNT(*) FROM collab_tasks WHERE project_id=?1 AND assignee_kind='agent' AND status NOT IN ('completed')",
                params![project_id],
                |row| row.get::<_, i64>(0),
            )
            .unwrap_or(0)
        })
        .sum::<i64>();
    let unread: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM collab_notifications WHERE member_id=?1 AND read_at IS NULL",
            params![member.id],
            |row| row.get(0),
        )
        .unwrap_or(0);
    let member_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM collab_members WHERE org_id=?1 AND status='active'",
            params![member.org_id],
            |row| row.get(0),
        )
        .unwrap_or(0);
    let team_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM collab_teams WHERE org_id=?1",
            params![member.org_id],
            |row| row.get(0),
        )
        .unwrap_or(0);
    let mut recent = Vec::new();
    if !project_ids.is_empty() || role_allows(&member.role, Action::AuditRead) {
        let mut stmt = match conn.prepare(
            "SELECT a.id, a.project_id, COALESCE(m.handle,'system'), a.event_type, a.detail, a.created_at
             FROM collab_activity a LEFT JOIN collab_members m ON m.id=a.actor_member_id
             WHERE a.org_id=?1 ORDER BY a.created_at DESC LIMIT 20",
        ) {
            Ok(stmt) => stmt,
            Err(error) => return bad(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
        };
        recent = stmt
            .query_map(params![member.org_id], |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "projectId": row.get::<_, String>(1)?,
                    "actor": row.get::<_, String>(2)?,
                    "type": row.get::<_, String>(3)?,
                    "detail": row.get::<_, String>(4)?,
                    "createdAt": row.get::<_, f64>(5)?,
                }))
            })
            .map(|rows| {
                rows.flatten()
                    .filter(|row| {
                        role_allows(&member.role, Action::AuditRead)
                            || row["projectId"]
                                .as_str()
                                .map(|id| id.is_empty() || project_ids.iter().any(|p| p == id))
                                .unwrap_or(false)
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
    }
    let org: Option<Value> = conn
        .query_row(
            "SELECT id, name, slug, owner_member_id FROM collab_organizations WHERE id=?1",
            params![member.org_id],
            |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "name": row.get::<_, String>(1)?,
                    "slug": row.get::<_, String>(2)?,
                    "ownerMemberId": row.get::<_, String>(3)?,
                }))
            },
        )
        .ok();
    let quality = crate::quality::status_of(&state).map(|(status, score, confirmed)| {
        json!({"status": status, "score": score, "confirmedFindings": confirmed, "source": "quality assessment"})
    });
    // Presence entries can outlive the transaction; drop expired ones first.
    let online = presence_json(&member.org_id);
    let _ = conn.execute(
        "DELETE FROM collab_sessions WHERE expires_at<?1",
        params![now_seconds()],
    );
    let _ = conn.execute(
        "DELETE FROM collab_activity WHERE created_at<?1",
        params![now_seconds() - ACTIVITY_RETENTION_DAYS * 86400.0],
    );
    Json(json!({
        "ok": true,
        "organization": org,
        "member": member.json(),
        "members": member_count,
        "teams": team_count,
        "projects": projects,
        "tasks": {"total": task_counts.iter().filter_map(|entry| entry["count"].as_i64()).sum::<i64>(), "byStatus": task_counts},
        "pendingReviews": pending_reviews,
        "agentAssignments": agent_assignments,
        "unreadNotifications": unread,
        "presence": online,
        "recentActivity": recent,
        "projectHealth": quality,
        "unavailable": [
            "Real-time text co-editing (CRDT/OT) is not implemented; conflict detection is revision-based on tasks, settings and notes.",
            "Build and deployment failure notifications are not raised as team notifications; the DevOps view owns those failures.",
        ],
    }))
    .into_response()
}

// ---------------------------------------------------------------------------
// Routes
// ---------------------------------------------------------------------------

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/collab/bootstrap", post(bootstrap_route))
        .route("/api/collab/me", get(me))
        .route("/api/collab/sessions", get(sessions))
        .route("/api/collab/logout", post(logout))
        .route("/api/collab/sessions/revoke", post(revoke_sessions))
        .route("/api/collab/access-history", get(access_history))
        .route("/api/collab/report", get(report))
        .route("/api/collab/organizations", get(organizations))
        .route("/api/collab/organizations", post(create_organization))
        .route("/api/collab/teams", get(teams))
        .route("/api/collab/teams", post(create_team))
        .route("/api/collab/members", get(members))
        .route("/api/collab/members/:id/role", post(change_member_role))
        .route("/api/collab/members/:id/remove", post(remove_member))
        .route(
            "/api/collab/organization/transfer",
            post(transfer_organization),
        )
        .route("/api/collab/invitations", get(invitations))
        .route("/api/collab/invitations", post(invite))
        .route("/api/collab/invitations/accept", post(accept_invitation))
        .route(
            "/api/collab/invitations/:id/revoke",
            post(revoke_invitation),
        )
        .route("/api/collab/projects", get(projects))
        .route("/api/collab/projects", post(share_project))
        .route("/api/collab/projects/:id/members", get(project_members))
        .route("/api/collab/projects/:id/members", post(set_project_member))
        .route(
            "/api/collab/projects/:id/settings",
            post(update_project_settings),
        )
        .route("/api/collab/projects/:id/transfer", post(transfer_project))
        .route("/api/collab/tasks", get(tasks))
        .route("/api/collab/tasks", post(create_task))
        .route("/api/collab/tasks/:id", get(task_detail))
        .route("/api/collab/tasks/:id/update", post(update_task))
        .route("/api/collab/tasks/:id/comment", post(task_comment))
        .route(
            "/api/collab/tasks/:id/dependency",
            post(add_task_dependency),
        )
        .route("/api/collab/tasks/:id/agent", post(assign_agent))
        .route("/api/collab/tasks/:id/changes", post(record_change))
        .route("/api/collab/changes/:id/decide", post(decide_change))
        .route("/api/collab/reviews", get(reviews))
        .route("/api/collab/reviews", post(create_review))
        .route("/api/collab/reviews/:id", get(review_detail))
        .route("/api/collab/reviews/:id/comment", post(review_comment))
        .route("/api/collab/reviews/:id/decide", post(decide_review))
        .route("/api/collab/reviews/:id/files", post(review_files))
        .route("/api/collab/threads", get(threads))
        .route("/api/collab/threads", post(create_thread))
        .route("/api/collab/threads/:id", get(thread_detail))
        .route("/api/collab/threads/:id/messages", post(post_message))
        .route("/api/collab/notifications", get(notifications))
        .route("/api/collab/notifications/read", post(read_notifications))
        .route(
            "/api/collab/notifications/preferences",
            post(notification_prefs),
        )
        .route("/api/collab/activity", get(activity))
        .route("/api/collab/knowledge", get(knowledge))
        .route("/api/collab/knowledge", post(create_note))
        .route("/api/collab/knowledge/:id", get(note_detail))
        .route("/api/collab/knowledge/:id/update", post(update_note))
        .route("/api/collab/git/branches", get(git_branches))
        .route("/api/collab/git/status", get(git_status))
        .route("/api/collab/git/branches/register", post(register_branch))
        .route("/api/collab/git/merge-history", get(merge_history))
        .route("/api/collab/presence", get(presence_route))
        .route("/api/collab/presence/heartbeat", post(heartbeat))
        .route("/api/collab/presence/editing", post(editing))
        .route("/api/collab/events", get(events))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use axum::http::{Method, Request};
    use std::path::PathBuf;
    use tower::ServiceExt;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("saarthi-collab-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fixture(name: &str) -> AppState {
        let dir = scratch(name);
        let state = AppState {
            config_path: dir.join("config.json"),
            database_path: dir.join("studio.db"),
            static_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("static"),
            workspace: crate::workspace::WorkspaceStore::load(dir.join("workspace.json")),
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(2))
                .build()
                .unwrap(),
            terminal: crate::terminal::hub(),
            events: crate::events::Hub::new(),
            models_cache: std::sync::Arc::new(std::sync::Mutex::new(HashMap::new())),
        };
        crate::ensure_setup(&state).expect("setup");
        state
    }

    fn workspace(root: &FsPath) {
        std::fs::create_dir_all(root).unwrap();
    }

    fn git(root: &FsPath, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .expect("git");
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn git_repo(root: &FsPath) -> (String, String) {
        git(root, &["init", "-q", "-b", "main"]);
        git(root, &["config", "user.email", "test@example.com"]);
        git(root, &["config", "user.name", "Test"]);
        std::fs::write(root.join("app.txt"), "one\n").unwrap();
        git(root, &["add", "app.txt"]);
        git(root, &["commit", "-q", "-m", "base"]);
        let base = git(root, &["rev-parse", "HEAD"]);
        std::fs::write(root.join("app.txt"), "one\ntwo\n").unwrap();
        git(root, &["add", "app.txt"]);
        git(root, &["commit", "-q", "-m", "change"]);
        let head = git(root, &["rev-parse", "HEAD"]);
        (base, head)
    }

    async fn call(
        state: &AppState,
        method: Method,
        uri: &str,
        token: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        if !token.is_empty() {
            builder = builder.header("x-saarthi-collab", token);
        }
        let request = builder
            .header("content-type", "application/json")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap();
        let response = router()
            .with_state(state.clone())
            .oneshot(request)
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024)
            .await
            .unwrap_or_default();
        let value = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!({"raw": String::from_utf8_lossy(&bytes)}));
        (status, value)
    }

    async fn get(state: &AppState, uri: &str, token: &str) -> (StatusCode, Value) {
        call(state, Method::GET, uri, token, Value::Null).await
    }

    async fn post(state: &AppState, uri: &str, token: &str, body: Value) -> (StatusCode, Value) {
        call(state, Method::POST, uri, token, body).await
    }

    async fn owner(state: &AppState) -> (String, Value) {
        let (status, value) = post(state, "/api/collab/bootstrap", "", json!({})).await;
        assert_eq!(status, StatusCode::OK, "bootstrap: {value}");
        (value["token"].as_str().unwrap().to_string(), value)
    }

    async fn join(
        state: &AppState,
        owner_token: &str,
        role: &str,
        handle: &str,
        team_id: &str,
    ) -> (String, String) {
        let (status, value) = post(
            state,
            "/api/collab/invitations",
            owner_token,
            json!({"email": format!("{handle}@example.com"), "role": role, "teamId": team_id}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "invite: {value}");
        let invite_token = value["invitation"]["token"].as_str().unwrap().to_string();
        let (status, value) = post(
            state,
            "/api/collab/invitations/accept",
            "",
            json!({"token": invite_token, "handle": handle, "displayName": handle}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "accept: {value}");
        (
            value["token"].as_str().unwrap().to_string(),
            value["memberId"].as_str().unwrap().to_string(),
        )
    }

    async fn shared_project(
        state: &AppState,
        owner_token: &str,
        reviewers: &[(&str, &str)],
    ) -> (String, String) {
        let conn = db(state).unwrap();
        let project_id = "local-project";
        conn.execute(
            "INSERT INTO projects(id,name,folder_path,created_at,updated_at) VALUES(?1,'Demo','',?2,?2)",
            params![project_id, now_seconds()],
        )
        .unwrap();
        drop(conn);
        let members: Vec<Value> = reviewers
            .iter()
            .map(|(member, role)| json!({"memberId": member, "role": role}))
            .collect();
        let (status, value) = post(
            state,
            "/api/collab/projects",
            owner_token,
            json!({"projectId": project_id, "name": "Demo", "members": members}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "share: {value}");
        (
            value["project"]["id"].as_str().unwrap().to_string(),
            project_id.to_string(),
        )
    }

    #[tokio::test]
    async fn bootstrap_creates_one_organization_and_a_real_session() {
        let state = fixture("bootstrap");
        let (token, value) = owner(&state).await;
        assert_eq!(value["member"]["role"], "owner");
        assert!(!token.is_empty());
        let (_, again) = owner(&state).await;
        assert_eq!(again["organization"]["id"], value["organization"]["id"]);
        let conn = db(&state).unwrap();
        let sessions: i64 = conn
            .query_row("SELECT COUNT(*) FROM collab_sessions", [], |row| row.get(0))
            .unwrap();
        assert_eq!(sessions, 2, "a session is a row, not a boolean");
        assert_eq!(session_member(&conn, &token).unwrap().role, "owner");
    }

    #[tokio::test]
    async fn an_invitation_token_is_single_use_and_creates_the_invited_role() {
        let state = fixture("invite");
        let (owner_token, _) = owner(&state).await;
        let (status, value) = post(
            &state,
            "/api/collab/invitations",
            &owner_token,
            json!({"email": "view@example.com", "role": "viewer"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let invite = value["invitation"]["token"].as_str().unwrap().to_string();
        let (status, accepted) = post(
            &state,
            "/api/collab/invitations/accept",
            "",
            json!({"token": invite, "handle": "viewer", "displayName": "Viewer"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{accepted}");
        assert_eq!(accepted["member"]["role"], "viewer");
        let (status, reused) = post(
            &state,
            "/api/collab/invitations/accept",
            "",
            json!({"token": invite, "handle": "other"}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(reused["error"]
            .as_str()
            .unwrap()
            .contains("already been used"));
    }

    #[tokio::test]
    async fn an_expired_invitation_is_refused() {
        let state = fixture("expired-invite");
        let (owner_token, value) = owner(&state).await;
        let org_id = value["organization"]["id"].as_str().unwrap();
        let invite = new_token();
        let conn = db(&state).unwrap();
        conn.execute(
            "INSERT INTO collab_invitations(id,org_id,email,role,token_hash,invited_by,status,expires_at,created_at)
             VALUES('invite-expired',?1,'late@example.com','viewer',?2,?3,'pending',?4,?5)",
            params![
                org_id,
                hash_token(&invite),
                value["member"]["id"].as_str().unwrap(),
                now_seconds() - 60.0,
                now_seconds() - 7200.0
            ],
        )
        .unwrap();
        let (status, body) = post(
            &state,
            "/api/collab/invitations/accept",
            "",
            json!({"token": invite, "handle": "late"}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body["error"].as_str().unwrap().contains("expired"));
        let _ = owner_token;
    }

    #[tokio::test]
    async fn roles_are_enforced_by_the_backend_not_the_view() {
        let state = fixture("roles");
        let (owner_token, _) = owner(&state).await;
        let (viewer_token, viewer_id) = join(&state, &owner_token, "viewer", "viewer", "").await;
        let (developer_token, developer_id) =
            join(&state, &owner_token, "developer", "developer", "").await;
        let (shared, _) = shared_project(
            &state,
            &owner_token,
            &[(&viewer_id, "viewer"), (&developer_id, "developer")],
        )
        .await;
        let (status, body) = post(
            &state,
            "/api/collab/tasks",
            &viewer_token,
            json!({"project": shared, "title": "Viewer task"}),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        let (status, body) = post(
            &state,
            "/api/collab/tasks",
            &developer_token,
            json!({"project": shared, "title": "Developer task"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let (status, body) = get(&state, "/api/collab/notifications", &viewer_token).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let (status, _) = post(
            &state,
            "/api/collab/teams",
            &viewer_token,
            json!({"name": "Nope"}),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn a_shared_project_is_invisible_until_the_member_is_added() {
        let state = fixture("project-access");
        let (owner_token, _) = owner(&state).await;
        let (developer_token, developer_id) =
            join(&state, &owner_token, "developer", "dev", "").await;
        let (shared, _) = shared_project(&state, &owner_token, &[]).await;
        let (status, _) = get(
            &state,
            &format!("/api/collab/tasks?project={shared}"),
            &developer_token,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, body) = post(
            &state,
            &format!("/api/collab/projects/{shared}/members"),
            &owner_token,
            json!({"memberId": developer_id, "role": "developer"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let (status, body) = get(
            &state,
            &format!("/api/collab/tasks?project={shared}"),
            &developer_token,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    #[tokio::test]
    async fn one_organization_cannot_read_anothers_project() {
        let state = fixture("org-isolation");
        let (owner_token, first) = owner(&state).await;
        let (shared, _) = shared_project(&state, &owner_token, &[]).await;
        let (status, second) = post(
            &state,
            "/api/collab/organizations",
            &owner_token,
            json!({"name": "Second org"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{second}");
        assert_ne!(second["organization"]["id"], first["organization"]["id"]);
        let second_token = second["token"].as_str().unwrap();
        let (status, body) = get(
            &state,
            &format!("/api/collab/tasks?project={shared}"),
            second_token,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        let (status, body) = get(&state, "/api/collab/members", second_token).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["members"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn task_updates_use_revisions_and_dependencies_reject_cycles() {
        let state = fixture("tasks");
        let (owner_token, _) = owner(&state).await;
        let (shared, _) = shared_project(&state, &owner_token, &[]).await;
        let (status, first) = post(
            &state,
            "/api/collab/tasks",
            &owner_token,
            json!({"project": shared, "title": "First", "priority": "high", "assigneeKind": "agent", "assigneeId": "coding"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{first}");
        let first_id = first["task"]["id"].as_str().unwrap();
        let (status, second) = post(
            &state,
            "/api/collab/tasks",
            &owner_token,
            json!({"project": shared, "title": "Second", "dependsOn": [first_id]}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{second}");
        let second_id = second["task"]["id"].as_str().unwrap();
        let (status, body) = post(
            &state,
            &format!("/api/collab/tasks/{first_id}/dependency"),
            &owner_token,
            json!({"dependsOn": second_id}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body["error"].as_str().unwrap().contains("cycle"));
        let (status, conflict) = post(
            &state,
            &format!("/api/collab/tasks/{first_id}/update"),
            &owner_token,
            json!({"expectedRevision": 99, "status": "in-progress"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(conflict["conflict"], true);
        let (status, updated) = post(
            &state,
            &format!("/api/collab/tasks/{first_id}/update"),
            &owner_token,
            json!({"expectedRevision": 1, "status": "in-progress"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        assert_eq!(updated["revision"], 2);
        let (_, detail) = get(
            &state,
            &format!("/api/collab/tasks/{first_id}"),
            &owner_token,
        )
        .await;
        assert_eq!(detail["task"]["status"], "in-progress");
        assert!(detail["history"].as_array().unwrap().len() >= 2);
    }

    #[tokio::test]
    async fn mentions_create_one_notification_and_read_state_persists() {
        let state = fixture("mentions");
        let (owner_token, _) = owner(&state).await;
        let (viewer_token, viewer_id) = join(&state, &owner_token, "viewer", "viewer", "").await;
        let (shared, _) = shared_project(&state, &owner_token, &[(&viewer_id, "viewer")]).await;
        let (_, task) = post(
            &state,
            "/api/collab/tasks",
            &owner_token,
            json!({"project": shared, "title": "Mention task"}),
        )
        .await;
        let task_id = task["task"]["id"].as_str().unwrap();
        let (status, body) = post(
            &state,
            &format!("/api/collab/tasks/{task_id}/comment"),
            &owner_token,
            json!({"body": "@viewer please check\n@viewer again"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["mentions"].as_array().unwrap().len(), 1);
        let (_, list) = get(&state, "/api/collab/notifications", &viewer_token).await;
        assert_eq!(
            list["notifications"].as_array().unwrap().len(),
            1,
            "deduplicated by mention key"
        );
        let notification_id = list["notifications"][0]["id"].as_str().unwrap();
        let (status, _) = post(
            &state,
            "/api/collab/notifications/read",
            &viewer_token,
            json!({"ids": [notification_id]}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (_, after) = get(&state, "/api/collab/notifications?unread=1", &viewer_token).await;
        assert!(after["notifications"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_review_records_a_real_git_diff_and_never_merges() {
        let state = fixture("review");
        let root = state.database_path.parent().unwrap().join("repo");
        workspace(&root);
        let (base, head) = git_repo(&root);
        state.workspace.open(root.to_str().unwrap()).unwrap();
        let (owner_token, _) = owner(&state).await;
        let (reviewer_token, reviewer_id) =
            join(&state, &owner_token, "reviewer", "reviewer", "").await;
        let (shared, _) = shared_project(&state, &owner_token, &[(&reviewer_id, "reviewer")]).await;
        let (status, review) = post(
            &state,
            "/api/collab/reviews",
            &owner_token,
            json!({
                "project": shared,
                "title": "Add a line",
                "branch": "main",
                "base": base,
                "head": head,
                "reviewers": [reviewer_id],
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{review}");
        let review_id = review["review"]["id"].as_str().unwrap();
        let (status, detail) = get(
            &state,
            &format!("/api/collab/reviews/{review_id}"),
            &reviewer_token,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{detail}");
        assert_eq!(detail["files"][0]["path"], "app.txt");
        assert!(detail["files"][0]["additions"].as_i64().unwrap() >= 1);
        let (status, comment) = post(
            &state,
            &format!("/api/collab/reviews/{review_id}/comment"),
            &reviewer_token,
            json!({"path": "app.txt", "line": 2, "body": "Line comment"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{comment}");
        let (status, own_decision) = post(
            &state,
            &format!("/api/collab/reviews/{review_id}/decide"),
            &owner_token,
            json!({"decision": "approved"}),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(own_decision["error"]
            .as_str()
            .unwrap()
            .contains("own review"));
        let (status, decision) = post(
            &state,
            &format!("/api/collab/reviews/{review_id}/decide"),
            &reviewer_token,
            json!({"decision": "approved", "note": "Looks right"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{decision}");
        assert_eq!(decision["status"], "approved");
        assert_eq!(decision["merged"], false);
    }

    #[tokio::test]
    async fn knowledge_versions_conflict_and_are_permission_scoped() {
        let state = fixture("knowledge");
        let (owner_token, _) = owner(&state).await;
        let (viewer_token, viewer_id) = join(&state, &owner_token, "viewer", "reader", "").await;
        let (shared, _) = shared_project(&state, &owner_token, &[(&viewer_id, "viewer")]).await;
        let (status, note) = post(
            &state,
            "/api/collab/knowledge",
            &owner_token,
            json!({"project": shared, "title": "Architecture", "body": "Use modules.", "category": "architecture"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{note}");
        let note_id = note["note"]["id"].as_str().unwrap();
        let (status, _) = post(
            &state,
            "/api/collab/knowledge",
            &viewer_token,
            json!({"project": shared, "title": "Nope", "body": "Nope"}),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, updated) = post(
            &state,
            &format!("/api/collab/knowledge/{note_id}/update"),
            &owner_token,
            json!({"expectedRevision": 1, "body": "Use modules and gates."}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        let (status, conflict) = post(
            &state,
            &format!("/api/collab/knowledge/{note_id}/update"),
            &owner_token,
            json!({"expectedRevision": 1, "body": "Stale edit"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(conflict["conflict"], true);
        let (_, detail) = get(
            &state,
            &format!("/api/collab/knowledge/{note_id}"),
            &viewer_token,
        )
        .await;
        assert_eq!(detail["note"]["revision"], 2);
        assert_eq!(detail["versions"].as_array().unwrap().len(), 2);
        let (_, searched) = get(
            &state,
            &format!("/api/collab/knowledge?project={shared}&q=gates"),
            &viewer_token,
        )
        .await;
        assert_eq!(searched["notes"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn activity_is_paginated_and_private_projects_are_hidden() {
        let state = fixture("activity");
        let (owner_token, _) = owner(&state).await;
        let (viewer_token, viewer_id) = join(&state, &owner_token, "viewer", "viewer", "").await;
        let (shared, _) = shared_project(&state, &owner_token, &[]).await;
        let (status, task) = post(
            &state,
            "/api/collab/tasks",
            &owner_token,
            json!({"project": shared, "title": "Private work"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let task_id = task["task"]["id"].as_str().unwrap();
        let (status, hidden) = get(&state, "/api/collab/activity", &viewer_token).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(hidden["activity"].as_array().unwrap().len(), 0);
        let (status, narrow) = get(
            &state,
            &format!("/api/collab/activity?project={shared}&type=task-created&limit=1"),
            &owner_token,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(narrow["activity"].as_array().unwrap().len(), 1);
        assert_eq!(narrow["activity"][0]["metadata"]["taskId"], task_id);
        let (status, _) = post(
            &state,
            &format!("/api/collab/projects/{shared}/members"),
            &owner_token,
            json!({"memberId": viewer_id, "role": "viewer"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (_, visible) = get(&state, "/api/collab/activity", &viewer_token).await;
        assert!(!visible["activity"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn git_collaboration_is_read_only_and_keeps_uncommitted_work() {
        let state = fixture("git");
        let root = state.database_path.parent().unwrap().join("repo");
        workspace(&root);
        let (_base, _head) = git_repo(&root);
        std::fs::write(root.join("app.txt"), "one\ntwo\nthree\n").unwrap();
        state.workspace.open(root.to_str().unwrap()).unwrap();
        let (owner_token, _) = owner(&state).await;
        let (shared, _) = shared_project(&state, &owner_token, &[]).await;
        let (status, branches) = get(
            &state,
            &format!("/api/collab/git/branches?project={shared}"),
            &owner_token,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{branches}");
        assert!(branches["branches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|branch| branch["name"] == "main"));
        let (status, status_body) = get(
            &state,
            &format!("/api/collab/git/status?project={shared}"),
            &owner_token,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{status_body}");
        assert_eq!(status_body["dirty"], true);
        assert!(status_body["pending"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["path"] == "app.txt"));
        assert_eq!(
            std::fs::read_to_string(root.join("app.txt")).unwrap(),
            "one\ntwo\nthree\n"
        );
        let (status, claimed) = post(
            &state,
            "/api/collab/git/branches/register",
            &owner_token,
            json!({"project": shared, "branch": "main"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{claimed}");
        let (status, _) = post(
            &state,
            "/api/collab/git/branches/register",
            &owner_token,
            json!({"project": shared, "branch": "--force"}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn only_a_developer_can_assign_an_agent_and_invalid_roles_are_refused() {
        let state = fixture("agent");
        let (owner_token, _) = owner(&state).await;
        let (viewer_token, viewer_id) = join(&state, &owner_token, "viewer", "viewer", "").await;
        let (developer_token, developer_id) =
            join(&state, &owner_token, "developer", "developer", "").await;
        let (shared, _) = shared_project(
            &state,
            &owner_token,
            &[(&viewer_id, "viewer"), (&developer_id, "developer")],
        )
        .await;
        let (_, task) = post(
            &state,
            "/api/collab/tasks",
            &owner_token,
            json!({"project": shared, "title": "Agent task"}),
        )
        .await;
        let task_id = task["task"]["id"].as_str().unwrap();
        let (status, _) = post(
            &state,
            &format!("/api/collab/tasks/{task_id}/agent"),
            &viewer_token,
            json!({"agent": "coding"}),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, body) = post(
            &state,
            &format!("/api/collab/tasks/{task_id}/agent"),
            &developer_token,
            json!({"agent": "not-a-role"}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body["error"].as_str().unwrap().contains("agent roles"));
        let (status, body) = post(
            &state,
            &format!("/api/collab/tasks/{task_id}/agent"),
            &developer_token,
            json!({"agent": "coding"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["started"], false);
        let (_, detail) = get(
            &state,
            &format!("/api/collab/tasks/{task_id}"),
            &developer_token,
        )
        .await;
        assert_eq!(detail["task"]["assigneeKind"], "agent");
        assert_eq!(detail["task"]["assigneeId"], "coding");
    }

    #[tokio::test]
    async fn an_ai_suggestion_needs_a_different_approver() {
        let state = fixture("changes");
        let (owner_token, _) = owner(&state).await;
        let (reviewer_token, reviewer_id) =
            join(&state, &owner_token, "reviewer", "reviewer", "").await;
        let (shared, _) = shared_project(&state, &owner_token, &[(&reviewer_id, "reviewer")]).await;
        let (_, task) = post(
            &state,
            "/api/collab/tasks",
            &owner_token,
            json!({"project": shared, "title": "AI change"}),
        )
        .await;
        let task_id = task["task"]["id"].as_str().unwrap();
        let (status, change) = post(
            &state,
            &format!("/api/collab/tasks/{task_id}/changes"),
            &owner_token,
            json!({"origin": "ai-suggested", "summary": "Agent edited app.txt", "files": ["app.txt"]}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{change}");
        let change_id = change["changeId"].as_str().unwrap();
        let (status, _) = post(
            &state,
            &format!("/api/collab/changes/{change_id}/decide"),
            &owner_token,
            json!({"approve": true}),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, approved) = post(
            &state,
            &format!("/api/collab/changes/{change_id}/decide"),
            &reviewer_token,
            json!({"approve": true, "note": "Verified"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{approved}");
        assert_eq!(approved["status"], "approved");
    }

    #[tokio::test]
    async fn dashboard_numbers_come_from_rows() {
        let state = fixture("dashboard");
        let (owner_token, _) = owner(&state).await;
        let (_, developer_id) = join(&state, &owner_token, "developer", "dev", "").await;
        let (shared, _) =
            shared_project(&state, &owner_token, &[(&developer_id, "developer")]).await;
        post(
            &state,
            "/api/collab/tasks",
            &owner_token,
            json!({"project": shared, "title": "Dashboard task", "assigneeKind": "agent", "assigneeId": "testing"}),
        )
        .await;
        let (status, report) = get(&state, "/api/collab/report", &owner_token).await;
        assert_eq!(status, StatusCode::OK, "{report}");
        assert_eq!(report["members"], 2);
        assert_eq!(report["projects"].as_array().unwrap().len(), 1);
        assert_eq!(report["agentAssignments"], 1);
        assert_eq!(report["tasks"]["byStatus"][0]["status"], "backlog");
        assert_eq!(report["tasks"]["byStatus"][0]["count"], 1);
        assert!(report["unavailable"].as_array().unwrap().len() >= 2);
    }

    #[tokio::test]
    async fn an_unknown_session_is_rejected_and_logout_is_expiry() {
        let state = fixture("session");
        let (status, _) = get(&state, "/api/collab/me", "not-a-token").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (token, _) = owner(&state).await;
        let conn = db(&state).unwrap();
        conn.execute(
            "UPDATE collab_sessions SET expires_at=?1 WHERE token_hash=?2",
            params![now_seconds() - 1.0, hash_token(&token)],
        )
        .unwrap();
        let (status, _) = get(&state, "/api/collab/me", &token).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn notification_preferences_suppress_a_kind() {
        let state = fixture("prefs");
        let (owner_token, _) = owner(&state).await;
        let (viewer_token, viewer_id) = join(&state, &owner_token, "viewer", "viewer", "").await;
        post(
            &state,
            "/api/collab/notifications/preferences",
            &viewer_token,
            json!({"mention": false}),
        )
        .await;
        let (shared, _) = shared_project(&state, &owner_token, &[(&viewer_id, "viewer")]).await;
        let (_, task) = post(
            &state,
            "/api/collab/tasks",
            &owner_token,
            json!({"project": shared, "title": "Quiet"}),
        )
        .await;
        let task_id = task["task"]["id"].as_str().unwrap();
        post(
            &state,
            &format!("/api/collab/tasks/{task_id}/comment"),
            &owner_token,
            json!({"body": "@viewer hello"}),
        )
        .await;
        let (_, list) = get(&state, "/api/collab/notifications", &viewer_token).await;
        assert_eq!(list["notifications"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn project_settings_conflict_instead_of_overwriting() {
        let state = fixture("settings");
        let (owner_token, _) = owner(&state).await;
        let (shared, _) = shared_project(&state, &owner_token, &[]).await;
        let (status, saved) = post(
            &state,
            &format!("/api/collab/projects/{shared}/settings"),
            &owner_token,
            json!({"expectedRevision": 1, "settings": {"branch": "main"}}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        assert_eq!(saved["revision"], 2);
        let (status, stale) = post(
            &state,
            &format!("/api/collab/projects/{shared}/settings"),
            &owner_token,
            json!({"expectedRevision": 1, "settings": {"branch": "other"}}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(stale["conflict"], true);
    }
}
