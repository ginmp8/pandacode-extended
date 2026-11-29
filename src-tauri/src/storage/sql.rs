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
