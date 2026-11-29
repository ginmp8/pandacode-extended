//! Shared query text for the reconciled storage modules. Other upstream queries land with the remaining schema/session split.

pub(super) const IMPORTED_TASK_SQL: &str = "SELECT id FROM sessions WHERE provider=?1 AND resume_id=?2 ORDER BY updated_at DESC LIMIT 1";

pub(super) const PROJECT_LINKS_SQL: &str = "SELECT l.session_id,l.kind,l.number,l.url,l.title,l.state,l.checked_at FROM task_links l JOIN sessions s ON s.id=l.session_id WHERE s.project_id=?1 ORDER BY l.number";

pub(super) const PROMPT_ACTIVITY_SQL: &str = "SELECT m.created_at/3600000,s.provider,COUNT(*) FROM messages m JOIN sessions s ON s.id=m.session_id WHERE m.role='user' AND m.created_at>=?1 GROUP BY 1,2 ORDER BY 1";

pub(super) const SEARCH_TASKS_SQL: &str = "SELECT id,title,updated_at,excerpt FROM (
      SELECT s.id,s.title,s.updated_at,
        (SELECT m.content FROM messages m WHERE m.session_id=s.id AND m.role IN ('user','assistant') AND m.content LIKE ?2 ESCAPE '\\' ORDER BY m.id DESC LIMIT 1) AS excerpt
      FROM sessions s
      WHERE s.project_id=?1 AND s.draft=0 AND s.id NOT IN (SELECT session_id FROM architect_workers)
      ORDER BY s.updated_at DESC LIMIT -1)
    WHERE excerpt IS NOT NULL OR title LIKE ?2 ESCAPE '\\'
    ORDER BY updated_at DESC LIMIT ?3";

pub(super) const USER_TURNS_SQL: &str = "SELECT COUNT(*) FROM messages WHERE session_id=?1 AND role IN ('user','assistant') AND role='user'";

pub(super) const DUE_LIMIT_RESUMES_SQL: &str = "SELECT id FROM sessions WHERE resume_at_reset=1 AND limited_until IS NOT NULL AND limited_until<=?1 AND archived=0 AND draft=0 ORDER BY limited_until LIMIT 50";

/// A macro so the order can be spliced into `concat!` constants (see `SESSIONS_SQL`).
macro_rules! sidebar_order {
    () => {
        "pinned DESC,sidebar_order IS NULL,sidebar_order,COALESCE(MAX(last_response_at,last_prompt_at),last_response_at,last_prompt_at,created_at) DESC,id"
    };
}
pub(super) const SIDEBAR_ORDER: &str = sidebar_order!();
/// The sidebar listing: card previews only, built once at compile time so `sessions` can use
/// the prepared statement cache.
pub(super) const SESSIONS_SQL: &str = concat!(
    "SELECT id,project_id,title,provider,model,mode,status,created_at,updated_at,archived,resume_id,last_response_at,worktree_path,reasoning_effort,context_used_tokens,context_window,task_stage,substr(task_description,1,512),completed_at,goal_state,codex_settings,worktree_branch,last_prompt_at,pinned,sidebar_order,draft,limited_at,limited_until,resume_at_reset,remote_device,cloud FROM sessions WHERE draft=0 AND id NOT IN (SELECT session_id FROM architect_workers) ORDER BY ",
    sidebar_order!(),
    " LIMIT 500"
);
/// The whole order `reorder_sessions` rewrites, with each row's current rank.
pub(super) const REORDER_SQL: &str = concat!(
    "SELECT id,pinned,sidebar_order FROM sessions WHERE draft=0 AND id NOT IN (SELECT session_id FROM architect_workers) ORDER BY ",
    sidebar_order!()
);

pub(super) const DISCARD_EMPTY_DRAFTS_SQL: &str = "DELETE FROM sessions WHERE draft=1 AND NOT EXISTS(SELECT 1 FROM messages WHERE session_id=sessions.id) AND id NOT IN (SELECT session_id FROM architect_workers) AND id NOT IN (SELECT parent_session_id FROM architect_workers)";

pub(super) const SETTLE_ARCHIVED_SQL: &str = "UPDATE sessions SET archived=0,task_stage='completed',completed_at=COALESCE(completed_at,updated_at) WHERE archived=1";

pub(super) const SESSION_SQL: &str = "SELECT id,project_id,title,provider,model,mode,status,created_at,updated_at,archived,resume_id,last_response_at,worktree_path,reasoning_effort,context_used_tokens,context_window,task_stage,task_description,completed_at,goal_state,codex_settings,worktree_branch,last_prompt_at,pinned,sidebar_order,draft,limited_at,limited_until,resume_at_reset,remote_device,cloud FROM sessions WHERE id=?1";

/// Upstream hot-query indexes; schedule creator is restored by the existing Extended path.
pub(super) const HOT_QUERY_INDEXES: &str = "
CREATE INDEX IF NOT EXISTS sessions_project ON sessions(project_id,updated_at DESC);
CREATE INDEX IF NOT EXISTS sessions_provider_resume ON sessions(provider,resume_id,updated_at DESC) WHERE resume_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS sessions_limit_resume ON sessions(limited_until) WHERE resume_at_reset=1 AND limited_until IS NOT NULL AND archived=0 AND draft=0;
CREATE INDEX IF NOT EXISTS sessions_active_status ON sessions(status) WHERE status IN ('running','waiting');
CREATE INDEX IF NOT EXISTS sessions_worktree ON sessions(worktree_path) WHERE worktree_path IS NOT NULL;
CREATE INDEX IF NOT EXISTS sessions_draft ON sessions(id) WHERE draft=1;
CREATE INDEX IF NOT EXISTS sessions_archived ON sessions(id) WHERE archived=1;
CREATE INDEX IF NOT EXISTS sessions_active_goal ON sessions(id) WHERE json_valid(goal_state) AND json_extract(goal_state,'$.status')='active';
CREATE INDEX IF NOT EXISTS sessions_remote_pending ON sessions(id) WHERE remote_device IS NOT NULL AND remote_session IS NULL;
CREATE INDEX IF NOT EXISTS messages_user_activity ON messages(created_at,session_id) WHERE role='user';
CREATE INDEX IF NOT EXISTS messages_session_conversation ON messages(session_id,id) WHERE role IN ('user','assistant');
CREATE INDEX IF NOT EXISTS messages_remote_cut ON messages(session_id,id) WHERE remote_cut IS NOT NULL;
CREATE INDEX IF NOT EXISTS architect_requests_worker ON architect_requests(worker_id);
CREATE INDEX IF NOT EXISTS turn_changes_retained_bytes ON turn_changes(created_at,id,diff_bytes) WHERE diff_bytes > 0;
CREATE INDEX IF NOT EXISTS message_attachments_moodboard ON message_attachments(moodboard_id) WHERE moodboard_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS message_attachments_moodboard_image ON message_attachments(moodboard_image_id) WHERE moodboard_image_id IS NOT NULL;";
