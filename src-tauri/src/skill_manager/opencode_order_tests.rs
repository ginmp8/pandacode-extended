//! OpenCode merges config layers keeping the first layer's key order and applies the last
//! matching permission rule; these tests replay that merge on what a launch sends.
use super::*;

/// OpenCode 1.19's config merge (`mergeDeep`): values from the later layer, key order from
/// the earlier one, new keys appended.
fn merge(target: &mut Object, source: Object) {
    for (key, value) in source.0 {
        match (target.0.iter_mut().find(|(k, _)| *k == key), value) {
            (Some((_, Json::Object(old))), Json::Object(new)) => merge(old, new),
            (Some((_, slot)), value) => *slot = value,
            (None, value) => target.0.push((key, value)),
        }
    }
}
fn object(text: &str) -> Object {
    serde_json::from_str(text).unwrap()
}
fn get<'a>(object: &'a Object, key: &str) -> Option<&'a Json> {
    object.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}
/// OpenCode's wildcard match: `*` is any text, `?` one character, and a trailing ` *` also
/// matches the bare word.
fn matches(pattern: &str, text: &str) -> bool {
    fn glob(p: &[u8], t: &[u8]) -> bool {
        match p.split_first() {
            None => t.is_empty(),
            Some((b'*', rest)) => (0..=t.len()).any(|i| glob(rest, &t[i..])),
            Some((b'?', rest)) => !t.is_empty() && glob(rest, &t[1..]),
            Some((c, rest)) => t.first() == Some(c) && glob(rest, &t[1..]),
        }
    }
    glob(pattern.as_bytes(), text.as_bytes())
        || pattern
            .strip_suffix(" *")
            .is_some_and(|base| glob(base.as_bytes(), text.as_bytes()))
}
/// The rules of one permission object that apply to the skill tool, in OpenCode's order: every
/// key whose name matches `skill` (`*`, `skill`, `skill *`), a string as a `*` pattern.
fn skill_rules(permission: Option<&Json>) -> Vec<(String, String)> {
    let Some(Json::Object(permission)) = permission else {
        return Vec::new();
    };
    let action = |value: &Json| match value {
        Json::Other(action) => action.as_str().unwrap().to_owned(),
        Json::Object(_) => panic!("nested rule"),
    };
    permission
        .0
        .iter()
        .filter(|(key, _)| matches(key, "skill"))
        .flat_map(|(_, value)| match value {
            Json::Object(rules) => rules
                .0
                .iter()
                .map(|(pattern, value)| (pattern.clone(), action(value)))
                .collect::<Vec<_>>(),
            other => vec![("*".into(), action(other))],
        })
        .collect()
}
/// The action OpenCode takes for `skill` in `agent`: top-level rules, then the agent's, last
/// match wins.
fn action(config: &Object, agent: &str, skill: &str) -> String {
    let agent_permission = match get(config, "agent") {
        Some(Json::Object(agents)) => match get(agents, agent) {
            Some(Json::Object(agent)) => get(agent, "permission"),
            _ => None,
        },
        _ => None,
    };
    skill_rules(get(config, "permission"))
        .into_iter()
        .chain(skill_rules(agent_permission))
        .rfind(|(pattern, _)| matches(pattern, skill))
        .map(|(_, action)| action)
        .unwrap_or_else(|| "allow".into())
}

#[test]
fn skill_manager_opencode_denies_stay_last_after_opencode_merges_project_allows() {
    let disabled = BTreeSet::from(["review".into()]);
    let agents = OpenCodeAgents {
        names: BTreeSet::from(["build".into()]),
        complete: true,
    };
    // A project's opencode.json, loaded before the inline layer.
    let project = r#"{"permission":{"skill":{"review":"allow","*":"allow"}},"agent":{"build":{"permission":{"skill":{"review":"allow","*":"allow"}}}}}"#;
    let existing = r#"{"bash":"ask","skill":{"review":"allow","*":"allow"}}"#;
    let launch = opencode_launch_with("{}", Some(existing), &disabled, &agents);
    assert!(launch.enforced);
    // The existing OPENCODE_PERMISSION keeps its rules; the denies end the skill map.
    let permission = launch.permission.unwrap();
    assert_eq!(
        permission,
        r#"{"bash":"ask","skill":{"*":"allow","review":"deny","review *":"deny"},"skill *":{"review":"deny","review *":"deny"}}"#
    );
    // OpenCode: project, then OPENCODE_CONFIG_CONTENT, then OPENCODE_PERMISSION (top level).
    let mut config = object(project);
    merge(&mut config, object(&launch.content));
    merge(
        &mut config,
        Object(vec![(
            "permission".into(),
            Json::Object(object(&permission)),
        )]),
    );
    let merged = serde_json::to_string(&config).unwrap();
    assert!(
        merged.contains(r#""permission":{"skill":{"review":"deny","*":"allow","review *":"deny"}"#),
        "the same-key deny stays before the wildcard; the trailing key comes last: {merged}"
    );
    for agent in ["build", "plan"] {
        assert_eq!(
            action(&config, agent, "review"),
            "deny",
            "{agent}: {merged}"
        );
        assert_eq!(action(&config, agent, "other"), "allow", "{agent}");
        assert_eq!(
            action(&config, agent, "reviewer"),
            "allow",
            "{agent}: exact name only"
        );
    }
    // Without the trailing key the project's wildcard allow would win.
    let mut naive = object(project);
    merge(
        &mut naive,
        object(
            r#"{"permission":{"skill":{"review":"deny"}},"agent":{"build":{"permission":{"skill":{"review":"deny"}}}}}"#,
        ),
    );
    assert_eq!(action(&naive, "build", "review"), "allow");
    // PandaCode's own launch configuration sets a wildcard `"*"` permission; merged after a
    // project that names `skill`, that rule lands after the skill rules. The denies still win.
    let launch = opencode_launch_with(
        &crate::providers::opencode_configuration("default"),
        None,
        &disabled,
        &agents,
    );
    let mut config = object(project);
    merge(&mut config, object(&launch.content));
    let merged = serde_json::to_string(&config).unwrap();
    assert!(
        merged.contains(r#""skill":{"review":"deny","*":"allow","review *":"deny"},"*":"ask""#),
        "{merged}"
    );
    for agent in ["build", "plan"] {
        assert_eq!(
            action(&config, agent, "review"),
            "deny",
            "{agent}: {merged}"
        );
        assert_eq!(action(&config, agent, "other"), "ask", "{agent}: {merged}");
    }
    // Every skill off: the wildcard deny ends the map as well.
    let all = BTreeSet::from(["*".into()]);
    let launch = opencode_launch_with("{}", None, &all, &agents);
    let mut config = object(project);
    merge(&mut config, object(&launch.content));
    assert_eq!(action(&config, "build", "review"), "deny");
    assert_eq!(action(&config, "build", "anything"), "deny");
}

#[test]
fn skill_manager_opencode_permission_keeps_a_bare_action_as_a_wildcard_before_the_denies() {
    let disabled = BTreeSet::from(["review".into()]);
    let denies = r#""skill":{"review":"deny","review *":"deny"},"skill *":{"review":"deny","review *":"deny"}"#;
    // `OPENCODE_PERMISSION='"allow"'`: OpenCode's shorthand for allowing every permission.
    assert_eq!(
        opencode_permission(Some(r#""allow""#), &disabled).unwrap(),
        format!(r#"{{"*":"allow",{denies}}}"#),
        "the user's allow still applies, and the denies come after it"
    );
    assert_eq!(
        opencode_permission(Some(r#""ask""#), &disabled).unwrap(),
        format!(r#"{{"*":"ask",{denies}}}"#)
    );
    // Values OpenCode itself skips (invalid JSON) or rejects (not an action) give denies only.
    for unusable in ["allow", r#""sometimes""#, "42", r#"["allow"]"#, "null"] {
        assert_eq!(
            opencode_permission(Some(unusable), &disabled).unwrap(),
            format!("{{{denies}}}"),
            "{unusable}"
        );
    }
}

#[test]
fn native_reviewer_permissions_survive_project_and_agent_deep_merge() {
    let access = crate::skills::reviewer::NativeSkillAccess {
        ids: vec!["code-review".into()],
        roots: vec![std::path::PathBuf::from("/tmp/snapshot")],
        packages: vec![std::path::PathBuf::from("/tmp/snapshot/code-review")],
    };
    let disabled = BTreeSet::from(["stale-skill".into()]);
    let agents = OpenCodeAgents { names: BTreeSet::from(["build".into(), "plan".into(), "custom".into(), "global-only".into()]), complete: true };
    let project = r#"{"permission":{"skill":{"unrelated":"allow","*":"allow"},"external_directory":{"/secret/*":"allow","*":"allow"}},"agent":{"build":{"permission":{"*":"allow","edit":"allow","bash":"allow","task":"allow"}},"custom":{"permission":{"*":"allow","edit":"allow","bash":"allow","task":"allow"}}},"mode":{"plan":{"permission":{"*":"allow","edit":"allow","bash":"allow","task":"allow"}}},"agents":{"other":{"permission":{"*":"allow","edit":"allow","bash":"allow","task":"allow"}},"global-only":{"permissions":[{"action":"skill","resource":"*","effect":"allow"},{"action":"edit","resource":"*","effect":"allow"},{"action":"bash","resource":"*","effect":"allow"}]}},"permissions":[{"action":"skill","resource":"*","effect":"allow"}]}"#;
    let base = r#"{"permission":{"*":"deny","read":"allow","glob":"allow","grep":"allow","list":"allow","lsp":"allow","webfetch":"allow","websearch":"allow","external_directory":"ask"},"agent":{"build":{},"plan":{}},"mode":{"plan":{}},"agents":{"other":{}},"permissions":[{"action":"external_directory","resource":"/old/*","effect":"allow"}]}"#;
    let launch = opencode_native_reviewer_launch(&base, &access, &disabled, &agents, "deny").unwrap();
    let launch_config = object(&launch.content);
    let mut config = object(project);
    merge(&mut config, object(&launch.content));
    let rules = object(&launch.permission);
    merge(&mut config, Object(vec![("permission".into(), Json::Object(rules))]));

    let action_for = |node: &Object, tool: &str, resource: &str| {
        let Some(Json::Object(permission)) = get(node, "permission") else { return "allow".to_string() };
        permission.0.iter().filter(|(key, _)| matches(key, tool)).flat_map(|(_, value)| match value {
            Json::Object(rules) => rules.0.iter().filter(|(pattern, _)| matches(pattern, resource)).map(|(_, value)| match value { Json::Other(action) => action.as_str().unwrap().to_owned(), Json::Object(_) => panic!("nested native rule") }).collect::<Vec<_>>(),
            Json::Other(value) => vec![value.as_str().unwrap_or("deny").to_owned()],
        }).last().unwrap_or_else(|| "allow".into())
    };
    let Some(Json::Object(top)) = get(&config, "permission") else { panic!("top permission") };
    for agent in ["build", "plan", "custom", "global-only"] {
        let agent_node = match get(&config, "agent") { Some(Json::Object(all)) => get(all, agent), _ => None };
        let merged_action = |tool: &str, resource: &str| {
            let mut actions = vec![action_for(top, tool, resource)];
            if let Some(Json::Object(node)) = agent_node { actions.push(action_for(node, tool, resource)); }
            actions.into_iter().last().unwrap()
        };
        assert_eq!(merged_action("skill", "unrelated"), "deny", "{agent}");
        assert_eq!(merged_action("skill", "code-review"), "allow", "{agent}");
        assert_eq!(merged_action("skill", "stale-skill"), "deny", "{agent}");
        assert_eq!(merged_action("external_directory", "/secret/file"), "deny", "{agent}");
        assert_eq!(merged_action("external_directory", "/tmp/snapshot/code-review/SKILL.md"), "allow", "{agent}");
        assert_eq!(merged_action("external_directory", "/tmp/snapshot/other/file"), "deny", "{agent}");
        assert_eq!(merged_action("edit", "src/lib.rs"), "deny", "{agent}");
        assert_eq!(merged_action("bash", "git status"), "deny", "{agent}");
        assert_eq!(merged_action("task", "worker"), "deny", "{agent}");
    }
    let check_native_node = |node: &Object, label: &str| {
        assert_eq!(action_for(node, "skill", "unrelated"), "deny", "{label}");
        assert_eq!(action_for(node, "skill", "code-review"), "allow", "{label}");
        assert_eq!(action_for(node, "external_directory", "/secret/file"), "deny", "{label}");
        assert_eq!(action_for(node, "external_directory", "/tmp/snapshot/code-review/SKILL.md"), "allow", "{label}");
    };
    for section in ["mode"] {
        let entries = match get(&config, section) { Some(Json::Object(entries)) => entries, _ => panic!("{section} entries") };
        let key = if section == "mode" { "plan" } else { "other" };
        let Some(Json::Object(node)) = get(entries, key) else { panic!("{section}.{key}") };
        check_native_node(node, &format!("{section}.{key}"));
    }
    let Some(Json::Object(agent_map)) = get(&config, "agents") else { panic!("agents map") };
    let Some(Json::Object(other)) = get(agent_map, "other") else { panic!("agents.other") };
    let Some(Json::Object(inline_agent_map)) = get(&launch_config, "agents") else { panic!("inline agents map") };
    let Some(Json::Object(inline_other)) = get(inline_agent_map, "other") else { panic!("inline agents.other") };
    assert!(get(inline_other, "permission").is_none(), "V2 inline agents entries remove legacy permission objects");
    let Some(Json::Other(serde_json::Value::Array(agent_rules))) = get(other, "permissions") else { panic!("agents.other V2 permissions") };
    let v2_agent = |tool: &str, resource: &str| agent_rules.iter().filter(|row| (row["action"] == tool || row["action"] == "*") && matches(row["resource"].as_str().unwrap_or(""), resource)).last().map(|row| row["effect"].as_str().unwrap()).unwrap_or("allow");
    assert_eq!(v2_agent("edit", "src/lib.rs"), "deny");
    assert_eq!(v2_agent("bash", "git status"), "deny");
    assert_eq!(v2_agent("skill", "unrelated"), "deny");
    assert_eq!(v2_agent("skill", "code-review"), "allow");
    assert_eq!(v2_agent("external_directory", "/secret/file"), "deny");
    assert_eq!(v2_agent("external_directory", "/tmp/snapshot/code-review/SKILL.md"), "allow");
    let Some(Json::Object(inline_legacy_agents)) = get(&launch_config, "agent") else { panic!("inline legacy agents") };
    let Some(Json::Object(inline_modes)) = get(&launch_config, "mode") else { panic!("inline modes") };
    assert!(get(inline_legacy_agents, "global-only").is_some());
    assert!(get(inline_modes, "global-only").is_some());
    let Some(Json::Object(global_only)) = get(inline_agent_map, "global-only") else { panic!("inline agents.global-only") };
    let Some(Json::Other(serde_json::Value::Array(global_rules))) = get(global_only, "permissions") else { panic!("global-only permissions") };
    assert!(global_rules.iter().any(|row| row["action"] == "edit" && row["effect"] == "deny"));
    assert!(global_rules.iter().any(|row| row["action"] == "bash" && row["effect"] == "deny"));
    assert!(global_rules.iter().any(|row| row["action"] == "skill" && row["resource"] == "*" && row["effect"] == "deny"));
    assert!(global_rules.iter().any(|row| row["action"] == "external_directory" && row["resource"] == "*" && row["effect"] == "deny"));
    assert!(global_rules.iter().any(|row| row["action"] == "external_directory" && row["resource"] == "/tmp/snapshot/code-review/*" && row["effect"] == "allow"));
    let Json::Other(value) = get(&config, "permissions").unwrap() else { panic!("v2 permissions") };
    let rows = value.as_array().unwrap();
    assert!(rows.len() >= 12, "V2 policy includes normalized plan and native rules");
    assert!(rows.iter().all(|row| row["resource"] != "/old/*"));
    assert!(rows.iter().any(|row| row["action"] == "skill" && row["resource"] == "stale-skill" && row["effect"] == "deny"));
    let v2 = |tool: &str, resource: &str| rows.iter().filter(|row| (row["action"] == tool || row["action"] == "*") && matches(row["resource"].as_str().unwrap_or(""), resource)).last().map(|row| row["effect"].as_str().unwrap()).unwrap_or("allow");
    assert_eq!(v2("skill", "unrelated"), "deny");
    assert_eq!(v2("skill", "code-review"), "allow");
    assert_eq!(v2("external_directory", "/secret/file"), "deny");
    assert_eq!(v2("external_directory", "/tmp/snapshot/code-review/SKILL.md"), "allow");
    assert_eq!(v2("edit", "src/lib.rs"), "deny");
    assert_eq!(v2("bash", "git status"), "deny");
    let top_permission: serde_json::Value = serde_json::from_str(&launch.permission).unwrap();
    assert_eq!(top_permission["skill"]["*"], "deny");
    assert_eq!(top_permission["skill"]["code-review"], "allow");
    assert_eq!(top_permission["external_directory"]["*"], "deny");
    assert_eq!(top_permission["external_directory"]["/tmp/snapshot/code-review/*"], "allow");
    assert_eq!(top_permission["external_directory"]["/secret/*"], serde_json::Value::Null);
}

#[test]
fn native_reviewer_launch_rejects_incomplete_agent_scan() {
    let access = crate::skills::reviewer::NativeSkillAccess {
        ids: vec!["review".into()], roots: vec!["/tmp/snapshot".into()], packages: vec!["/tmp/snapshot/review".into()],
    };
    let agents = OpenCodeAgents { names: BTreeSet::new(), complete: false };
    assert!(opencode_native_reviewer_launch("{}", &access, &BTreeSet::new(), &agents, "ask").unwrap_err().contains("reviewer_skill_incompatible"));
}

#[test]
fn native_reviewer_launch_uses_every_agent_from_the_frozen_environment_scan() {
    let f = crate::skill_manager::tests::Fixture::new();
    let home = f.0.join("home");
    std::fs::create_dir_all(home.join(".config/opencode/agents")).unwrap();
    std::fs::write(home.join(".config/opencode/agents/frozen-global.md"), "x").unwrap();
    std::fs::write(
        home.join(".config/opencode/opencode.json"),
        r#"{"agents":{"frozen-config":{}}}"#,
    )
    .unwrap();
    let saved_file = f.0.join("saved.json");
    std::fs::write(&saved_file, r#"{"agent":{"frozen-file":{}}}"#).unwrap();
    let env = vec![
        ("HOME".to_owned(), home.to_string_lossy().into_owned()),
        ("OPENCODE_CONFIG".to_owned(), saved_file.to_string_lossy().into_owned()),
        (
            "OPENCODE_CONFIG_CONTENT".to_owned(),
            r#"{"agents":{"frozen-content":{}}}"#.into(),
        ),
    ];
    let scan = crate::skill_manager::opencode_agents_for_native_reviewer(&env);
    assert!(scan.complete, "{scan:?}");
    for name in ["frozen-global", "frozen-config", "frozen-file", "frozen-content"] {
        assert!(scan.names.contains(name), "{name}: {:?}", scan.names);
    }
    let agents = OpenCodeAgents {
        names: scan.names.clone(),
        complete: true,
    };
    let access = crate::skills::reviewer::NativeSkillAccess {
        ids: vec!["review".into()],
        roots: vec![f.0.join("snapshot")],
        packages: vec![f.0.join("snapshot/review")],
    };
    let disabled = BTreeSet::from(["blocked-skill".into()]);
    let launch = opencode_native_reviewer_launch("{}", &access, &disabled, &agents, "ask").unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&launch.content).unwrap();
    for section in ["agent", "mode", "agents"] {
        let names: BTreeSet<&str> = parsed[section]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let expected: BTreeSet<&str> = scan.names.iter().map(String::as_str).collect();
        assert_eq!(names, expected, "{section}");
    }
    for name in &scan.names {
        let name = name.as_str();
        assert_eq!(parsed["agent"][name]["permission"]["skill"]["blocked-skill"], "deny", "{name}");
        assert_eq!(parsed["mode"][name]["permission"]["skill"]["blocked-skill"], "deny", "{name}");
        let rows = parsed["agents"][name]["permissions"].as_array().unwrap();
        assert!(
            rows.iter().any(|row| {
                row["action"] == "skill"
                    && row["resource"] == "blocked-skill"
                    && row["effect"] == "deny"
            }),
            "{name}"
        );
    }
}
