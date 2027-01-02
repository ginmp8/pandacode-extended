use super::harness_skills::{
    choose_link_target, classify, link_rejection, CandidateFacts, DiscoveredSkill, LibrarySkill,
};
use super::{create, get, set_capabilities, BotInput};
use crate::storage::Store;

fn facts() -> CandidateFacts {
    CandidateFacts {
        name: "Code review".into(),
        harness: "claude".into(),
        quarantined: false,
        has_clean_agent: true,
        missing: false,
        switchable: true,
        unswitchable_reason: None,
        off_in_panda_code: false,
        off_in_project: false,
    }
}

fn library_item(source_kind: &str, source_location: &str, sha256: &str) -> LibrarySkill {
    LibrarySkill {
        id: "code-review".into(),
        name: "Code review".into(),
        source_kind: source_kind.into(),
        source_location: source_location.into(),
        location_key: source_location.into(),
        sha256: sha256.into(),
    }
}

fn discovered(name: &str, scope: &str, status: &str, library_id: Option<&str>) -> DiscoveredSkill {
    DiscoveredSkill {
        name: name.into(),
        description: String::new(),
        harness: "claude".into(),
        scope: scope.into(),
        project_id: (scope == "project").then(|| "project-1".into()),
        location: format!("~/.claude/skills/{name}"),
        library_id: library_id.map(str::to_owned),
        status: status.into(),
        reason: None,
    }
}

#[test]
fn classification_reports_available_linked_assigned_changed_and_collisions() {
    let folder = "/skills/code-review";
    let available = classify(&facts(), &[], folder, None, &[]);
    assert_eq!((available.status, available.reason, available.library_id), ("available", None, None));

    let linked_item = library_item("link", folder, "hash-1");
    let linked = classify(&facts(), std::slice::from_ref(&linked_item), folder, Some("hash-1"), &[]);
    assert_eq!(linked.status, "linked");
    assert_eq!(linked.library_id.as_deref(), Some("code-review"));

    let assigned = classify(
        &facts(),
        std::slice::from_ref(&linked_item),
        folder,
        Some("hash-1"),
        &["code-review".into()],
    );
    assert_eq!(assigned.status, "assigned");

    let changed = classify(&facts(), std::slice::from_ref(&linked_item), folder, Some("hash-2"), &[]);
    assert_eq!(changed.status, "changed");
    assert!(changed.reason.unwrap().contains("Settings → Tools → Skills"));

    let collision = classify(
        &facts(),
        &[library_item("github", "owner/repo/code-review", "hash-9")],
        folder,
        None,
        &[],
    );
    assert_eq!(collision.status, "collision");
    assert_eq!(collision.library_id.as_deref(), Some("code-review"));
    let reason = collision.reason.unwrap();
    assert!(reason.contains("owner/repo/code-review"), "{reason}");

    let folder_collision = classify(
        &facts(),
        &[library_item("folder", folder, "hash-9")],
        folder,
        None,
        &[],
    );
    assert_eq!(folder_collision.status, "collision");
}

#[test]
fn classification_blocks_disabled_quarantined_and_unresolved_skills() {
    let disabled_everywhere = CandidateFacts { off_in_panda_code: true, ..facts() };
    let result = classify(&disabled_everywhere, &[], "/skills/code-review", None, &[]);
    assert_eq!(result.status, "disabled");
    assert!(result.reason.unwrap().contains("Settings → Tools → Skills first"));

    let disabled_project = CandidateFacts { off_in_project: true, ..facts() };
    assert_eq!(
        classify(&disabled_project, &[], "/skills/code-review", None, &[]).status,
        "disabled"
    );

    let quarantined = CandidateFacts { quarantined: true, ..facts() };
    assert_eq!(
        classify(&quarantined, &[], "/skills/code-review", None, &[]).status,
        "quarantined"
    );
    let no_clean_agent = CandidateFacts { has_clean_agent: false, ..facts() };
    assert_eq!(
        classify(&no_clean_agent, &[], "/skills/code-review", None, &[]).status,
        "quarantined"
    );

    let missing = CandidateFacts { missing: true, ..facts() };
    assert_eq!(
        classify(&missing, &[], "/skills/code-review", None, &[]).status,
        "unresolved"
    );
    let not_switchable = CandidateFacts { switchable: false, ..facts() };
    assert_eq!(
        classify(&not_switchable, &[], "/skills/code-review", None, &[]).status,
        "unresolved"
    );
    let unresolved_reason = CandidateFacts {
        unswitchable_reason: Some("Skill identity could not be resolved from SKILL.md; review its metadata before switching it.".into()),
        ..facts()
    };
    let result = classify(&unresolved_reason, &[], "/skills/code-review", None, &[]);
    assert_eq!(result.status, "unresolved");
    assert!(result.reason.unwrap().contains("identity could not be resolved"));
}

#[test]
fn link_choice_targets_exact_name_and_prefers_project_scope() {
    let candidates = vec![
        discovered("Code review", "user", "available", None),
        discovered("Code review", "project", "available", None),
        discovered("Other", "user", "available", None),
    ];
    assert_eq!(choose_link_target(&candidates, "Code review", None).unwrap(), 1);
    assert_eq!(choose_link_target(&candidates, "Code review", Some("user")).unwrap(), 0);
    assert_eq!(choose_link_target(&candidates, "Code review", Some("project")).unwrap(), 1);
    assert!(choose_link_target(&candidates, "Code Review", None).is_err());
    assert!(choose_link_target(&candidates, "Code review", Some("other")).is_err());
    assert!(choose_link_target(&candidates, "Absent", None).unwrap_err().contains("not installed"));
}

#[test]
fn link_rejection_matches_actionable_reasons() {
    for status in ["available", "linked", "assigned"] {
        assert!(link_rejection(&discovered("Code review", "user", status, None)).is_none());
    }
    for status in ["disabled", "quarantined", "unresolved", "changed", "collision"] {
        let mut candidate = discovered("Code review", "user", status, None);
        candidate.reason = Some(format!("Fix {status} in Settings → Tools → Skills."));
        assert_eq!(
            link_rejection(&candidate).as_deref(),
            Some(format!("Fix {status} in Settings → Tools → Skills.").as_str())
        );
    }
}

#[test]
fn capabilities_readback_keeps_two_reviewer_bots_distinct() {
    let root = std::env::temp_dir().join(format!(
        "pandacode-bot-harness-skills-{}",
        crate::storage::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let store = Store::open(std::path::Path::new(":memory:")).unwrap();
    let input = |name: &str, provider: &str| BotInput {
        name: name.into(),
        role: "Reviewer".into(),
        instructions: "Review.".into(),
        provider: provider.into(),
        model: "default".into(),
        mode: "ask".into(),
        ..Default::default()
    };
    let scout = create(&store, &input("Scout", "claude"), &root).unwrap();
    let writer = create(&store, &input("Writer", "opencode"), &root).unwrap();
    set_capabilities(&store, &scout.id, &["code-review".into()], &[]).unwrap();
    set_capabilities(&store, &writer.id, &["other-checks".into()], &[]).unwrap();
    let scout_after = get(&store, &scout.id).unwrap();
    let writer_after = get(&store, &writer.id).unwrap();
    assert_eq!(scout_after.skills, vec!["code-review"]);
    assert_eq!(writer_after.skills, vec!["other-checks"]);
    assert_eq!(scout_after.memory_version, 1);
    assert_eq!(writer_after.memory_version, 1);
    let _ = std::fs::remove_dir_all(&root);
}
