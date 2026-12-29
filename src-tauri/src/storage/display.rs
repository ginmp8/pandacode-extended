//! Decode each display column independently. SQL NULL is an ordinary optional field.
//! A value that fails decoding is named in the wire row's `unreadableFields`.

use super::sql::{SESSIONS_SQL, SESSION_SQL};
use super::{ContextUsage, Project, RemoteDevice, Result as StoreResult, Session, Store, TaskLink};
use rusqlite::types::{FromSql, ValueRef};
use rusqlite::{Result, Row};
use serde::Serialize;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Fields(pub(super) Vec<&'static str>);

impl Fields {
    pub(super) fn optional<T: FromSql>(
        &mut self,
        row: &Row<'_>,
        col: usize,
        name: &'static str,
    ) -> Result<Option<T>> {
        let raw = row.get_ref(col)?;
        if raw == ValueRef::Null {
            return Ok(None);
        }
        let value = T::column_result(raw).ok();
        if value.is_none() {
            self.0.push(name);
        }
        Ok(value)
    }

    fn required<T: FromSql>(
        &mut self,
        row: &Row<'_>,
        col: usize,
        name: &'static str,
        fallback: T,
    ) -> Result<T> {
        match T::column_result(row.get_ref(col)?) {
            Ok(value) => Ok(value),
            Err(_) => {
                self.0.push(name);
                Ok(fallback)
            }
        }
    }

    fn text(
        &mut self,
        row: &Row<'_>,
        col: usize,
        name: &'static str,
        fallback: &str,
    ) -> Result<String> {
        let raw = row.get_ref(col)?;
        match raw.as_str() {
            Ok(text) => Ok(text.to_owned()),
            Err(_) => {
                self.0.push(name);
                Ok(fallback.to_owned())
            }
        }
    }

    fn boolean(&mut self, row: &Row<'_>, col: usize, name: &'static str) -> Result<bool> {
        match row.get_ref(col)? {
            ValueRef::Integer(0) => Ok(false),
            ValueRef::Integer(1) => Ok(true),
            _ => {
                self.0.push(name);
                Ok(false)
            }
        }
    }

    fn json<T>(
        &mut self,
        row: &Row<'_>,
        col: usize,
        name: &'static str,
        parse: impl FnOnce(&str) -> Option<T>,
    ) -> Result<Option<T>> {
        let raw = row.get_ref(col)?;
        if raw == ValueRef::Null {
            return Ok(None);
        }
        let value = raw
            .as_bytes()
            .ok()
            .and_then(|v| std::str::from_utf8(v).ok())
            .and_then(parse);
        if value.is_none() {
            self.0.push(name);
        }
        Ok(value)
    }
}


#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum ProjectList {
    Details(Vec<ListedProject>),
    Ids(Vec<String>),
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ListedProject {
    #[serde(flatten)]
    pub(crate) project: Project,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) unreadable_fields: Vec<&'static str>,
}

pub(super) fn project(row: &Row<'_>) -> Result<ListedProject> {
    let mut fields = Fields::default();
    let project = Project {
        id: display_id(row, &mut fields)?,
        name: fields.text(row, 1, "name", "Unavailable")?,
        path: fields.text(row, 2, "path", "Unavailable")?,
        display_name: fields.optional(row, 3, "display_name")?,
        added_order: row.get(4)?,
    };
    Ok(ListedProject {
        project,
        unreadable_fields: fields.0,
    })
}

fn display_id(row: &Row<'_>, fields: &mut Fields) -> Result<String> {
    let raw = row.get_ref(0)?;
    if let Ok(id) = raw.as_str() {
        return Ok(id.to_owned());
    }
    fields.0.push("id");
    // Preserve the stored identity for inspection without interpreting arbitrary bytes as text.
    Ok(match raw {
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => format!("Unreadable ID ({bytes:02X?})"),
        _ => format!("Unreadable ID ({raw:?})"),
    })
}

pub(super) fn session(row: &Row<'_>) -> Result<Session> {
    let mut fields = Fields::default();
    let mode = match row.get_ref(5)?.as_str() {
        Ok(mode) if super::valid_permission_mode(mode) => mode,
        _ => {
            fields.0.push("mode");
            "unavailable"
        }
    };
    let used_tokens = fields
        .optional::<u32>(row, 14, "contextUsedTokens")?
        .map(u64::from);
    let context_window = fields
        .optional::<u32>(row, 15, "contextWindow")?
        .map(u64::from);
    let context_usage = used_tokens.and_then(|used_tokens| {
        if fields.0.contains(&"contextWindow") {
            return None;
        }
        let usage = ContextUsage {
            used_tokens,
            context_window,
        };
        if usage.is_valid() {
            Some(usage)
        } else {
            fields.0.push("contextUsage");
            None
        }
    });
    let remote_device = fields
        .optional::<String>(row, 29, "remoteDevice")?
        .map(|id| RemoteDevice {
            name: crate::remote::device_label(&id),
            id,
        });
    // A present but unknown device must also remain visibly nonlocal to older list consumers.
    let remote_device = remote_device.or_else(|| {
        fields.0.contains(&"remoteDevice").then(|| RemoteDevice {
            id: String::new(),
            name: "Unreadable device".into(),
        })
    });
    Ok(Session {
        id: display_id(row, &mut fields)?,
        project_id: fields.text(row, 1, "projectId", "")?,
        title: fields.text(row, 2, "title", "Unavailable")?,
        provider: fields.text(row, 3, "provider", "unavailable")?,
        model: fields.text(row, 4, "model", "Unavailable")?,
        mode: mode.to_owned(),
        status: fields.text(row, 6, "status", "unavailable")?,
        created_at: fields.required(row, 7, "createdAt", 0)?,
        updated_at: fields.required(row, 8, "updatedAt", 0)?,
        archived: fields.boolean(row, 9, "archived")?,
        pinned: fields.boolean(row, 23, "pinned")?,
        sidebar_order: fields.optional(row, 24, "sidebarOrder")?,
        draft: fields.boolean(row, 25, "draft")?,
        limited_at: fields.optional(row, 26, "limitedAt")?,
        limited_until: fields.optional(row, 27, "limitedUntil")?,
        resume_at_reset: fields.boolean(row, 28, "resumeAtReset")?,
        resume_id: fields.optional(row, 10, "resumeId")?,
        last_response_at: fields.optional(row, 11, "lastResponseAt")?,
        last_prompt_at: fields.optional(row, 22, "lastPromptAt")?,
        worktree_path: fields.optional(row, 12, "worktreePath")?,
        reasoning_effort: fields.optional(row, 13, "reasoningEffort")?,
        context_usage,
        task_stage: fields.text(row, 16, "taskStage", "unavailable")?,
        task_description: fields.text(row, 17, "taskDescription", "")?,
        completed_at: fields.optional(row, 18, "completedAt")?,
        goal_state: fields.json(row, 19, "goalState", |s| {
            crate::goal_state::GoalState::parse(Some(s))
        })?,
        codex_settings: fields.json(row, 20, "codexSettings", |s| serde_json::from_str(s).ok())?,
        worktree_branch: fields.optional(row, 21, "worktreeBranch")?,
        remote_device,
        cloud: fields.json(row, 30, "cloud", crate::cloud_agents::view)?,
        issue: None,
        pull_request: None,
        unreadable_fields: fields.0,
    })
}

struct ListedLink {
    link: Option<TaskLink>,
    unreadable_field: Option<&'static str>,
}

/// Preserve a link with a readable identity and number, but never invent either.
fn link(row: &Row<'_>, at: usize) -> Result<ListedLink> {
    let kind = match row.get_ref(at)?.as_str() {
        Ok("issue") => Some("issue"),
        Ok("pull") => Some("pull"),
        _ => None,
    };
    let number = row.get_ref(at + 1)?.as_i64().ok();
    let mut fields = Fields::default();
    let url = fields.text(row, at + 2, "url", "")?;
    let title = fields.text(row, at + 3, "title", "Unavailable")?;
    let state = fields.text(row, at + 4, "state", "unavailable")?;
    let checked_at = fields.required(row, at + 5, "checkedAt", 0)?;
    let origin = fields.optional(row, at + 6, "origin")?;
    let head_repository = fields.optional(row, at + 7, "headRepository")?;
    let head_branch = fields.optional(row, at + 8, "headBranch")?;
    let unreadable_field =
        (kind.is_none() || number.is_none() || !fields.0.is_empty()).then_some(match kind {
            Some("issue") => "issue",
            Some("pull") => "pullRequest",
            _ => "taskLinks",
        });
    let link = kind.zip(number).map(|(kind, number)| TaskLink {
        kind: kind.into(),
        number,
        url,
        title,
        state,
        checked_at,
        origin,
        head_repository,
        head_branch,
    });
    Ok(ListedLink {
        link,
        unreadable_field,
    })
}

fn place_link(task: &mut Session, listed: ListedLink) {
    if let Some(field) = listed.unreadable_field {
        if !task.unreadable_fields.contains(&field) {
            task.unreadable_fields.push(field);
        }
    }
    if let Some(link) = listed.link {
        if link.kind == "pull" {
            task.pull_request = Some(link);
        } else {
            task.issue = Some(link);
        }
    }
}

impl Store {
    /// The desktop project list keeps healthy rows available if a saved field is unreadable.
    pub(crate) fn listed_projects(&self) -> StoreResult<Vec<ListedProject>> {
        let mut stmt = self
            .db
            .prepare_cached("SELECT id,name,path,display_name,rowid FROM projects ORDER BY name COLLATE NOCASE")
            .map_err(|error| error.to_string())?;
        let rows = stmt.query_map([], project).map_err(|error| error.to_string())?;
        rows.collect::<Result<_>>().map_err(|error| error.to_string())
    }

    /// Sidebar card previews, not an authoritative source for execution or mutation.
    pub(crate) fn display_sessions(&self) -> StoreResult<Vec<Session>> {
        let mut stmt = self
            .db
            .prepare_cached(SESSIONS_SQL)
            .map_err(|error| error.to_string())?;
        let rows = stmt.query_map([], session).map_err(|error| error.to_string())?;
        let mut tasks = rows.collect::<Result<Vec<_>>>().map_err(|error| error.to_string())?;
        self.attach_display_links(&mut tasks)?;
        Ok(tasks)
    }

    /// The selected desktop task, with display fallbacks kept separate from Store::session.
    pub(crate) fn display_session(&self, id: &str) -> StoreResult<Session> {
        let mut task = self.session_columns(SESSION_SQL, id, session)?;
        self.attach_display_links(std::slice::from_mut(&mut task))?;
        Ok(task)
    }

    fn attach_display_links(&self, tasks: &mut [Session]) -> StoreResult<()> {
        if let [task] = tasks {
            if !task.unreadable_fields.contains(&"id") {
                let mut stmt = self.prepare_link_read("SELECT kind,number,url,title,state,checked_at,origin,head_repository,head_branch FROM task_links WHERE session_id=?1")
                    .map_err(|error| error.to_string())?;
                let links = stmt.query_map([&task.id], |row| link(row, 0))
                    .map_err(|error| error.to_string())?;
                for listed in links {
                    place_link(task, listed.map_err(|error| error.to_string())?);
                }
            }
            return Ok(());
        }
        let links = {
            let mut by_id = HashMap::with_capacity(tasks.len());
            for (at, task) in tasks.iter().enumerate() {
                // A stand-in may equal a real ID. Never join or act on it.
                if !task.unreadable_fields.contains(&"id") {
                    by_id.entry(task.id.as_str()).or_insert(at);
                }
            }
            if by_id.is_empty() {
                return Ok(());
            }
            let mut stmt = self.prepare_link_read("SELECT session_id,kind,number,url,title,state,checked_at,origin,head_repository,head_branch FROM task_links")
                .map_err(|error| error.to_string())?;
            let mut rows = stmt.query([]).map_err(|error| error.to_string())?;
            let mut links = Vec::new();
            while let Some(row) = rows.next().map_err(|error| error.to_string())? {
                let id = row.get_ref(0).map_err(|error| error.to_string())?;
                if let Some(&at) = id.as_str().ok().and_then(|id| by_id.get(id)) {
                    links.push((at, link(row, 1).map_err(|error| error.to_string())?));
                }
            }
            links
        };
        for (at, listed) in links {
            place_link(&mut tasks[at], listed);
        }
        Ok(())
    }
}
