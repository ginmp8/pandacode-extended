//! Local navigation only. Never send the saved context blocks to the outline.
use super::{Message, Result, Store};
use crate::architect::internal_turns::LegacyScan;
use rusqlite::params;

#[derive(serde::Serialize)]
pub(crate) struct Prompt {
    id: i64,
    label: String,
}

// Match CONTEXT_BOUNDARY in the desktop transcript, including an empty typed prefix.
fn snippet(content: &str) -> String {
    let block = |s: &str| {
        [
            "File",
            "Document",
            "Folder",
            "GitHub",
            "Browser element",
            "Main thread",
        ]
        .iter()
        .any(|name| {
            s.strip_prefix(name)
                .and_then(|s| s.strip_prefix(" context"))
                .is_some_and(|s| s.starts_with([' ', ':', '(']))
        }) || [
            "Attached browser screenshot",
            "Attached image",
            "Attached mockup",
        ]
        .iter()
        .any(|name| {
            s.strip_prefix(name)
                .is_some_and(|s| s.starts_with([' ', ':']))
        }) || [
            "Bot brief:\n",
            "Your ongoing role is:",
            "Response style (PandaCode token saver",
            "Scheduled wake-up (PandaCode scheduler)",
        ]
        .iter()
        .any(|name| s.starts_with(name))
    };
    let typed = content
        .match_indices('\n')
        .find(|(i, _)| content[i + 1..].strip_prefix('\n').is_some_and(block))
        .map_or(content, |(i, _)| &content[..i]);
    let label: String = typed
        .split_whitespace()
        .flat_map(|word| word.chars().chain(std::iter::once(' ')))
        .take(96)
        .collect();
    if label.is_empty() {
        "Untitled prompt".into()
    } else {
        label.trim_end().into()
    }
}

impl Store {
    pub(crate) fn prompt_outline(&self, sid: &str, before: Option<i64>) -> Result<Vec<Prompt>> {
        self.require_session(sid)?;
        let mut scan = LegacyScan::new(&self.db, sid);
        let mut stmt = self.db.prepare_cached(
            "SELECT id,content FROM messages WHERE session_id=?1 AND role='user' AND id>0 AND id<?2 ORDER BY id DESC"
        ).map_err(|e| e.to_string())?;
        let mut rows = stmt
            .query(params![sid, before.unwrap_or(i64::MAX)])
            .map_err(|e| e.to_string())?;
        let mut prompts = Vec::new();
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            let id = row.get(0).map_err(|e| e.to_string())?;
            let Some(text) = super::helpers::json_text(row, 1).map_err(|e| e.to_string())? else {
                continue;
            };
            if scan.kind(id, text)?.is_some() {
                continue;
            }
            prompts.push(Prompt {
                id,
                label: snippet(text),
            });
            if prompts.len() == 100 {
                break;
            }
        }
        Ok(prompts)
    }

    pub(crate) fn prompt_window(&self, sid: &str, id: i64) -> Result<Vec<Message>> {
        // Find the exclusive cursor by rank within this task. IDs across tasks interleave.
        let (after, last) = self
            .db
            .query_row(
                "SELECT count(*),max(id) FROM
                 (SELECT id FROM messages WHERE session_id=?1 AND id>?2 ORDER BY id LIMIT 13)",
                params![sid, id],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<i64>>(1)?)),
            )
            .map_err(|e| e.to_string())?;
        let after = usize::try_from(after).map_err(|_| "Invalid prompt window count.")?;
        let before = if after == 13 { last } else { None };
        let mut page = self.listed_message_page_within(
            sid,
            before,
            13 + after.min(12),
            super::PAGE_MAX_BYTES,
        )?;
        // Large replies can exhaust the byte budget before the selected row.
        if page.messages.first().is_some_and(|m| m.message.id > id) {
            page =
                self.listed_message_page_within(sid, id.checked_add(1), 13, super::PAGE_MAX_BYTES)?;
        }
        if !page.messages.iter().any(|m| {
            m.message.id == id
                && m.message.role == "user"
                && !m.unreadable_fields.contains(&"content")
        }) {
            return Ok(Vec::new());
        }
        Ok(page.messages.into_iter().map(|row| row.message).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_only() {
        assert_eq!(snippet("Fix  it\n\nFile context: a\nprivate"), "Fix it");
        assert_eq!(snippet("Ask\n\n\nAttached mockup: private"), "Ask");
        assert_eq!(snippet("\n\nAttached image: private"), "Untitled prompt");
        assert_eq!(
            snippet("\n\nScheduled wake-up (PandaCode scheduler)\nprivate"),
            "Untitled prompt"
        );
        assert_eq!(snippet(&"🦀".repeat(200)).chars().count(), 96);
    }

    #[test]
    fn scoped_outline_and_window() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let task = || {
            store
                .create_session(&project.id, "codex", "default", "ask")
                .unwrap()
                .id
        };
        let (sid, other) = (task(), task());
        let mut ids = Vec::new();
        for _ in 0..110 {
            ids.push(
                store
                    .insert_message(&sid, "user", "ask\n\nAttached image: private")
                    .unwrap(),
            );
            store.insert_message(&other, "user", "elsewhere").unwrap();
            store.insert_message(&sid, "assistant", "reply").unwrap();
        }
        let prompts = store.prompt_outline(&sid, None).unwrap();
        assert_eq!(prompts.len(), 100);
        assert_eq!(prompts[0].id, ids[109]);
        assert!(prompts.iter().all(|p| p.label == "ask"));
        assert_eq!(store.prompt_outline(&sid, Some(ids[10])).unwrap().len(), 10);
        let rows = store.prompt_window(&sid, ids[30]).unwrap();
        assert_eq!(rows.len(), 25);
        assert_eq!(store.prompt_window(&sid, ids[109]).unwrap().len(), 14);
        assert_eq!(rows[12].id, ids[30]);
        assert!(rows.iter().all(|m| m.session_id == sid));
        assert!(store.prompt_window(&other, ids[30]).unwrap().is_empty());
        assert!(store.prompt_window(&sid, rows[13].id).unwrap().is_empty());
        store
            .db
            .execute("UPDATE messages SET content=x'ff' WHERE id=?1", [ids[31]])
            .unwrap();
        let prompts = store.prompt_outline(&sid, Some(ids[32])).unwrap();
        assert_eq!(prompts[0].id, ids[30]);
        assert!(store.prompt_window(&sid, ids[31]).unwrap().is_empty());
        assert_eq!(store.prompt_window(&sid, ids[30]).unwrap()[12].id, ids[30]);
        store
            .db
            .execute("DELETE FROM messages WHERE id=?1", [ids[30]])
            .unwrap();
        assert!(store.prompt_window(&sid, ids[30]).unwrap().is_empty());
    }
}
