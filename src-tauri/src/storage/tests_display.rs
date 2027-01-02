use super::Store;
use rusqlite::params;
use serde_json::{json, to_value};
use std::path::Path;

fn store() -> Store {
    let store = Store::open(Path::new(":memory:")).unwrap();
    store
        .db
        .execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Healthy','/fixture/healthy')",
            [],
        )
        .unwrap();
    store
}

#[test]
fn display_projects_keeps_normal_wire_shape_and_marks_only_damaged_rows() {
    let store = store();
    store
        .db
        .execute(
            "INSERT INTO projects(id,name,path) VALUES('damaged','Damaged',X'FF')",
            [],
        )
        .unwrap();
    let listed = to_value(store.listed_projects().unwrap()).unwrap();
    let rows = listed.as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let healthy = rows.iter().find(|row| row["id"] == "project").unwrap();
    assert_eq!(
        healthy,
        &to_value(store.project("project").unwrap()).unwrap()
    );
    assert!(healthy.get("unreadableFields").is_none());
    let damaged = rows.iter().find(|row| row["id"] == "damaged").unwrap();
    assert_eq!(damaged["path"], "Unavailable");
    assert_eq!(damaged["unreadableFields"], json!(["path"]));
    assert!(store.project("damaged").is_err());
    assert!(store.projects().is_err());
}

#[test]
fn display_sessions_and_details_retain_healthy_tasks_and_damaged_link_markers() {
    let store = store();
    let damaged = store
        .create_session("project", "codex", "default", "ask")
        .unwrap();
    let healthy = store
        .create_session("project", "codex", "default", "ask")
        .unwrap();
    store
        .db
        .execute(
            "UPDATE sessions SET title=X'FF',remote_device=X'FE' WHERE id=?1",
            [&damaged.id],
        )
        .unwrap();
    store
        .db
        .execute(
            "INSERT INTO task_links(session_id,kind,number,url,title,state) VALUES
         (?1,'issue',7,'https://example.test/7',X'FF','open'),
         (?2,'pull',8,'https://example.test/8','Healthy link','open')",
            params![damaged.id, healthy.id],
        )
        .unwrap();

    let display = store.display_sessions().unwrap();
    assert_eq!(display.len(), 2);
    let affected = display.iter().find(|task| task.id == damaged.id).unwrap();
    for wire in [
        to_value(affected).unwrap(),
        to_value(store.display_session(&damaged.id).unwrap()).unwrap(),
    ] {
        assert_eq!(wire["title"], "Unavailable");
        assert_eq!(wire["remoteDevice"]["name"], "Unreadable device");
        assert_eq!(wire["issue"]["number"], 7);
        assert_eq!(wire["issue"]["title"], "Unavailable");
        let fields = wire["unreadableFields"].as_array().unwrap();
        assert_eq!(fields.len(), 3);
        for field in ["title", "remoteDevice", "issue"] {
            assert!(fields.contains(&json!(field)));
        }
    }
    let other = to_value(display.iter().find(|task| task.id == healthy.id).unwrap()).unwrap();
    assert_eq!(
        other,
        to_value(store.session(&healthy.id).unwrap()).unwrap()
    );
    assert!(other.get("unreadableFields").is_none());
    assert!(store.session(&damaged.id).is_err());
}

#[test]
fn display_identity_standin_cannot_recover_or_borrow_links_from_another_task() {
    let store = store();
    let real_id = "Unreadable ID ([FF])";
    store.db.execute(
        "INSERT INTO sessions(id,project_id,title,provider,model,mode,status,created_at,updated_at)
         VALUES(X'FF','project','Damaged ID','codex','default','ask','running',1,1),
               (?1,'project','Real ID','codex','default','ask','running',1,1)",
        [real_id],
    ).unwrap();
    store
        .db
        .execute(
            "INSERT INTO task_links(session_id,kind,number,url,title,state)
         VALUES(?1,'issue',7,'https://example.test/7','Real task link','open')",
            [real_id],
        )
        .unwrap();
    let shown = store.display_sessions().unwrap();
    let damaged = shown
        .iter()
        .find(|task| task.unreadable_fields.contains(&"id"))
        .unwrap();
    assert_eq!(damaged.id, real_id);
    assert!(
        damaged.issue.is_none(),
        "do not attach a real task's links to the stand-in"
    );
    assert!(shown
        .iter()
        .find(|task| task.title == "Real ID")
        .unwrap()
        .issue
        .is_some());
    let reconciled =
        super::super::reconcile_listed(&store, &Default::default(), vec![damaged.clone()]);
    assert_eq!(reconciled[0].status, "running");
    assert_eq!(store.session(real_id).unwrap().status, "running");
}
