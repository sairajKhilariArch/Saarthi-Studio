# Team collaboration

Phase 19 adds organizations, teams, shared projects, tasks, reviews, project
discussion, shared knowledge, presence and an audit trail on top of the existing
local-first Studio install. One implementation lives in `app/src/collab.rs`; the
page is the Collaboration view in `app/static/`.

## Identity and sessions

Studio is still a single-install desktop application, so collaboration adds an
explicit identity layer instead of pretending a hosted account server exists.

- `POST /api/collab/bootstrap` is reachable only through Studio's loopback
  origin guard. It creates or reuses the local owner organization, team, member
  and project mirror, then returns a random session token. Only a SHA-256 hash
  of the token is stored in `collab_sessions`.
- Remote members join with an invitation token returned once by
  `POST /api/collab/invitations`. Tokens are stored as hashes, are single-use,
  and expire after 48 hours. `POST /api/collab/invitations/accept` consumes the
  token and creates a member plus their own session.
- Every other route requires `x-saarthi-collab: <token>` (the SSE route uses
  `?token=` because `EventSource` cannot set a header). The token resolves to a
  member; an unknown or expired token is a 401.
- Sessions expire after seven days; revoked invitations and removed members
  cannot authenticate. Tokens are never logged or returned by any read route.

The browser keeps the token in `sessionStorage`, sends it only to the local
backend, and discards it on a 401 before retrying the bootstrap once. A hosted
multi-user server, federated identity and OIDC are **not** implemented.

## Roles and permissions

Roles are ordered; each action requires that rank or higher. The backend checks
the action on every route before reading or writing project data. Project
membership is a second, independent check: an organization role does not grant
access to a project the member was not added to.

| Action | Owner | Administrator | Developer | Reviewer | Viewer |
|---|---|---|---|---|---|
| Read project, tasks, notes, discussions | yes | yes | yes | yes | yes |
| Comment, decide a review | yes | yes | yes | yes | no |
| Write tasks, notes, request reviews, assign agents | yes | yes | yes | no | no |
| Manage project members/settings, read full audit | yes | yes | no | no | no |
| Manage members, invitations, organization settings | yes | yes | no | no | no |
| Transfer organization ownership | yes | no | no | no | no |

Additional rules enforced in code:

- An owner cannot be demoted or removed, and nobody can change their own role.
- Only the owner may transfer organization ownership.
- Agent assignment needs `agent-assign` and a valid role from the existing
  multi-agent registry; agents never receive an API token of their own.
- Activity for a project is visible to project members. Organization-wide audit
  without a project filter needs `audit-read` (owner or administrator).
- Project health reuses `quality::status_of`; no second health engine exists.

## Shared projects and conflict handling

`POST /api/collab/projects` shares an existing local `projects` row; files are
not copied. `collab_projects` records the owner, revision and a JSON settings
document; `collab_project_members` records each member's project role.

Writes to projects, settings, tasks and knowledge carry a revision. A write with
a stale `expectedRevision` returns `409`/`conflict: true` and changes nothing, so
two people cannot silently overwrite each other. This is optimistic concurrency,
not CRDT or operational transformation: simultaneous text co-editing of a file
is **not** supported. The Collaboration page states that limitation.

## Tasks and AI agents

`collab_tasks` stores title, description, acceptance criteria, priority
(`low`, `medium`, `high`, `urgent`), deadline, status, assignee, files/references,
revision and creator. Statuses are `backlog`, `planned`, `in-progress`,
`in-review`, `testing`, `completed`, `blocked`. Dependencies live in
`collab_task_deps`; comments and every mutation are appended to
`collab_task_history`.

Assigning an agent records `assignee_kind='agent'` and calls the existing
multi-agent mission runner only when `approve: true`. Before doing so it checks
the actor's permission and the agent role. Agent proposals are recorded in
`collab_changes` with `origin` (`human`, `ai-generated`, `ai-suggested`) and a
`status`. A decision is recorded separately with the deciding human member;
the member who recorded an AI suggestion cannot approve it themselves. Nothing
in this flow bypasses the command permission or writes outside the mission's
normal sandbox.

## Code review and Git

A review stores the shared project, title, branch, base and head commit.
`POST /api/collab/reviews` resolves the two revisions with read-only Git
commands and stores each changed file's status, additions, deletions and capped
diff in `collab_review_files`. Re-requesting files refreshes that snapshot.

Reviewers, line comments and decisions are separate tables. A decision is
`approved`, `changes-requested` or `commented`; it records the actor and note.
**No route merges, rebases, force-pushes or rewrites history.** Approval is
metadata only; the developer still performs any merge deliberately outside this
page. Diffs and branch listings never modify the working tree, and uncommitted
changes are reported by `git status` rather than stashed or discarded.

## Communication, notifications and activity

Project discussions are threads with messages (`collab_threads`,
`collab_messages`). Task comments and review comments remain attached to their
task or review; this is not a general-purpose chat server. Message bodies are
validated and length-capped, and `@handle` mentions resolve only inside the same
organization.

Notifications are written by the same transaction as the event that caused
them. The `dedupe_key` plus a unique index prevents duplicate delivery of the
same assignment, mention or invitation. Preferences are a per-member JSON map;
a disabled kind is not inserted. Read state is per member.

`collab_activity` is append-only through the API: there is no update or delete
route, and each row carries organization, optional project, actor member,
actor kind, event type, detail, JSON metadata and a timestamp. Reads are
paginated by `before` and filterable by project, event type and actor handle.
Secrets are never written: invitation and session tokens appear only as hashes,
and notification bodies are clipped.

## Real-time events and presence

`GET /api/collab/events` is a real Server-Sent Events stream backed by an
in-process `tokio::sync::broadcast` hub. Successful mutations publish a
`collab-changed` event with the organization, project, kind and row id. The
browser reloads the affected dashboard from the backend after the event; it does
not poll on a timer. Presence uses an explicit heartbeat and a 90-second TTL,
and editing indicators are ephemeral; neither is durable state.

The hub is per process. Multiple Studio processes do not share events, and an
event missed while disconnected is recovered by reloading the dashboard, not by
a replay log. Durable data always lives in SQLite.

## Database

New tables, all created by `collab::initialize`:

`collab_organizations`, `collab_teams`, `collab_members`, `collab_sessions`,
`collab_invitations`, `collab_projects`, `collab_project_members`,
`collab_tasks`, `collab_task_deps`, `collab_task_comments`,
`collab_task_history`, `collab_reviews`, `collab_review_files`,
`collab_review_reviewers`, `collab_review_comments`, `collab_review_decisions`,
`collab_threads`, `collab_messages`, `collab_activity`, `collab_notifications`,
`collab_knowledge`, `collab_knowledge_versions`, `collab_branches`,
`collab_changes`.

Indexes cover activity by organization/project and time, notifications by member
and time, tasks by project/status/update time, members by organization/status,
reviews by project/status, messages by thread/time, knowledge by project/update
time and sessions by member. FKs are logical ids; rows are scoped by
`org_id`/project membership on every query rather than trusted from input.

## API

All bodies are JSON. `project` is the shared project id unless stated. List
routes accept `limit` (bounded) and `before` where they are paginated.

| Method and path | Purpose |
|---|---|
| `POST /api/collab/bootstrap` | Create/reuse the local owner session (loopback only) |
| `GET /api/collab/me` | Member, organization, team and effective permissions |
| `GET /api/collab/report` | Dashboard counts, projects, presence, health, limits |
| `GET/POST /api/collab/organizations` | Read or create an organization |
| `GET/POST /api/collab/teams` | List or create teams |
| `GET /api/collab/members` | Organization members |
| `POST /api/collab/members/:id/role` | Change a role |
| `POST /api/collab/members/:id/remove` | Remove a member and revoke sessions |
| `POST /api/collab/organization/transfer` | Transfer ownership |
| `GET/POST /api/collab/invitations` | List or create invitations (token returned once) |
| `POST /api/collab/invitations/accept` | Accept a one-time token |
| `POST /api/collab/invitations/:id/revoke` | Revoke an invitation |
| `GET/POST /api/collab/projects` | List or share projects |
| `GET/POST /api/collab/projects/:id/members` | Read or set project membership |
| `POST /api/collab/projects/:id/settings` | Update shared settings (revision) |
| `POST /api/collab/projects/:id/transfer` | Transfer project ownership |
| `GET/POST /api/collab/tasks` | List or create tasks |
| `GET /api/collab/tasks/:id` | Task, comments, history, dependencies, changes |
| `POST /api/collab/tasks/:id/update` | Update with `expectedRevision` |
| `POST /api/collab/tasks/:id/comment` | Comment and mention |
| `POST /api/collab/tasks/:id/dependency` | Add a dependency |
| `POST /api/collab/tasks/:id/agent` | Assign an agent (mission needs `approve: true`) |
| `POST /api/collab/tasks/:id/changes` | Record a change and its origin |
| `POST /api/collab/changes/:id/decide` | Human approval/rejection of a change |
| `GET/POST /api/collab/reviews` | List or create reviews from a real diff |
| `GET /api/collab/reviews/:id` | Review, files, reviewers, comments, decisions |
| `POST /api/collab/reviews/:id/comment` | Line-level comment |
| `POST /api/collab/reviews/:id/decide` | Record a reviewer decision |
| `POST /api/collab/reviews/:id/files` | Refresh the diff snapshot |
| `GET/POST /api/collab/threads` | List or create project threads |
| `GET /api/collab/threads/:id` | Thread and messages |
| `POST /api/collab/threads/:id/messages` | Post a message |
| `GET /api/collab/notifications` | Notification history and unread count |
| `POST /api/collab/notifications/read` | Mark ids or all read |
| `POST /api/collab/notifications/preferences` | Per-kind preferences |
| `GET /api/collab/activity` | Paginated, filterable audit trail |
| `GET/POST /api/collab/knowledge` | Search/list or create notes |
| `GET /api/collab/knowledge/:id` | Note and version history |
| `POST /api/collab/knowledge/:id/update` | Update with `expectedRevision` |
| `GET /api/collab/git/branches` | Branches, commit, author, ownership |
| `GET /api/collab/git/status` | Pending changes and conflicts (read-only) |
| `POST /api/collab/git/branches/register` | Claim a branch for a task/review |
| `GET /api/collab/git/merge-history` | Recent merges and contributors |
| `GET /api/collab/presence` | Live presence |
| `POST /api/collab/presence/heartbeat` | Heartbeat with optional project |
| `POST /api/collab/presence/editing` | Ephemeral editing indicator |
| `GET /api/collab/events` | SSE `collab-changed` stream |

Rate limiting applies to bootstrap, invitations, review creation and other
sensitive endpoints. Origin checks remain in `main.rs`; cross-organization ids
are rejected by scoping every query to the authenticated member's organization.

## Knowledge base

Notes are project-scoped and categorized (`note`, `architecture`, `decision`,
`guideline`, `discussion`, `task-doc`). Every update writes a version row with
the prior body, and search filters on the project before matching text. When a
project maps to a code folder, matching indexed code paths are returned beside
the notes; no content from another project is included.

## Testing

```bash
cd app && RUSTFLAGS="" cargo test --locked collab::
scripts/ci/test-frontend.sh
```

The 18 backend tests cover organization/team creation, invitations and expiry,
role enforcement, project isolation, task revisions, mentions, review diffs from
temporary Git repositories, knowledge versions, audit visibility, branch-safety
(no destructive Git), agent assignment permissions and dashboard counts. The two
frontend tests cover view registration and dashboard card rendering.

Not covered by an automated test: a second human account on a different machine,
co-edited text, multi-process event delivery, and a real merge (none exists by
design).
