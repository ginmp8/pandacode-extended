//! OpenCode agents a skill deny must reach: built-ins plus agents defined in config files and
//! agent Markdown files. OpenCode (1.19) loads `{agent,agents}/**/*.md` (a nested file is the
//! agent `sub/name`) and `{mode,modes}/*.md` from every config directory, then merges
//! `OPENCODE_CONFIG_CONTENT` on top of all of them, so a deny written for each agent it could
//! run wins, including over an agent whose Markdown allows skills itself.
use super::*;

/// Primary and subagent built-ins (OpenCode 1.x: build, plan, general, explore).
const BUILTIN: [&str; 4] = ["build", "plan", "general", "explore"];
const MAX_AGENTS: usize = 256;
const MAX_LEVELS: usize = 32;
const CONFIG_FILES: [&str; 3] = ["opencode.json", "opencode.jsonc", "config.json"];
/// Agent folders are read recursively, mode folders only at their top level, like OpenCode.
const AGENT_FOLDERS: [(&str, bool); 4] = [
    ("agent", true),
    ("agents", true),
    ("mode", false),
    ("modes", false),
];
const MAX_DEPTH: usize = 8;

/// The agents found, and whether that is every agent OpenCode could run. It is not when the
/// agent limit or a folder's file budget ran out, or a defined agent's name could not be used.
pub(crate) struct Agents {
    pub(crate) names: BTreeSet<String>,
    pub(crate) complete: bool,
}

pub(super) fn agents(cwd: &Path, home: &Path, homes: &Homes) -> Agents {
    scan_agents(cwd, home, homes, true, None)
}

/// Native reviewer launches disable project config, so only scan config sources that remain
/// enabled in OpenCode. Project-local agents are intentionally excluded from this list.
#[cfg(test)]
pub(super) fn native_agents(home: &Path, homes: &Homes) -> Agents {
    let env = [("HOME".to_owned(), home.to_string_lossy().into_owned())];
    native_agents_with_env(home, homes, &env)
}

/// Scans the native reviewer's global config sources from its one frozen child environment.
/// It never falls back to the process environment or a different home.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn native_agents_from_frozen(env: &[(String, String)]) -> Agents {
    frozen_agents_checked(Path::new("/"), &Homes::default(), env, false)
}

/// Scans a reviewer's config sources from its frozen child environment, optionally including
/// the project configs OpenCode still reads for a non-native reviewer.
pub(crate) fn reviewer_agents_from_frozen(
    cwd: &Path,
    env: &[(String, String)],
    include_project: bool,
) -> Agents {
    frozen_agents_checked(cwd, &Homes::default(), env, include_project)
}

#[cfg(test)]
pub(crate) fn native_agents_with_env(_home: &Path, homes: &Homes, env: &[(String, String)]) -> Agents {
    frozen_agents_checked(Path::new("/"), homes, env, false)
}

fn native_env_value<'a>(env: &'a [(String, String)], key: &str) -> Option<&'a str> {
    env.iter()
        .rev()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

fn readable_dir(path: &Path) -> bool {
    fs::metadata(path).map(|meta| meta.is_dir()).unwrap_or(false) && fs::read_dir(path).is_ok()
}

fn native_env_valid(env: &[(String, String)], home: &Path) -> bool {
    for key in ["HOME", "USERPROFILE", "XDG_CONFIG_HOME", "OPENCODE_CONFIG_DIR", "OPENCODE_CONFIG"] {
        if let Some(value) = native_env_value(env, key) {
            if value.is_empty() || !Path::new(value).is_absolute() {
                return false;
            }
        }
    }
    // A reviewer must know the one home OpenCode will use; an unavailable or unreadable
    // home/config source cannot be proven free of agent definitions. Validate every present
    // HOME/USERPROFILE, including the platform's fallback home.
    if !readable_dir(home) {
        return false;
    }
    for key in ["HOME", "USERPROFILE", "XDG_CONFIG_HOME", "OPENCODE_CONFIG_DIR"] {
        if let Some(value) = native_env_value(env, key) {
            if !readable_dir(Path::new(value)) {
                return false;
            }
        }
    }
    if let Some(file) = native_env_value(env, "OPENCODE_CONFIG") {
        if read_text(Path::new(file)).is_none() {
            return false;
        }
    }
    true
}

fn incomplete_native() -> Agents {
    Agents {
        names: BUILTIN.iter().map(|name| (*name).to_owned()).collect(),
        complete: false,
    }
}

fn native_home<'a>(env: &'a [(String, String)], windows: bool) -> Option<&'a str> {
    crate::providers::home_precedence(windows)
        .into_iter()
        .find_map(|key| native_env_value(env, key))
}

fn frozen_agents_checked(
    cwd: &Path,
    homes: &Homes,
    env: &[(String, String)],
    include_project: bool,
) -> Agents {
    let Some(home) = native_home(env, cfg!(windows)) else {
        return incomplete_native();
    };
    let home = Path::new(home);
    if !native_env_valid(env, home) {
        return incomplete_native();
    }
    scan_agents(cwd, home, homes, include_project, Some(env))
}

fn scan_agents(cwd: &Path, home: &Path, homes: &Homes, include_project: bool, env: Option<&[(String, String)]>) -> Agents {
    let mut names: BTreeSet<String> = BUILTIN.iter().map(|n| (*n).to_owned()).collect();
    let mut complete = true;
    let mut add = |name: Option<&str>| match name {
        Some(name) if names.contains(name) => {}
        Some(name) if names.len() < MAX_AGENTS && valid(name) => {
            names.insert(name.to_owned());
        }
        _ => complete = false,
    };
    let xdg = env.and_then(|env| env.iter().find(|(key, _)| key == "XDG_CONFIG_HOME").map(|(_, value)| PathBuf::from(value)))
        .or_else(|| homes.xdg_config.clone()).filter(|path| path.is_absolute());
    let configured_dir = env.and_then(|env| env.iter().find(|(key, _)| key == "OPENCODE_CONFIG_DIR").map(|(_, value)| PathBuf::from(value)))
        .or_else(|| env.is_none().then(|| std::env::var_os("OPENCODE_CONFIG_DIR").map(PathBuf::from)).flatten());
    let mut config_dirs = Vec::new();
    if let Some(dir) = configured_dir.filter(|p| p.is_absolute()) {
        // OpenCode 2.7.0 resolves one global config directory: OPENCODE_CONFIG_DIR replaces the
        // XDG/HOME default rather than adding to it.
        config_dirs.push(dir);
    } else {
        // Explicit XDG_CONFIG_HOME replaces the default HOME/.config/opencode directory.
        config_dirs.push(xdg.unwrap_or_else(|| home.join(".config")).join("opencode"));
    }
    if env.is_none() {
        config_dirs.extend(
            homes
                .configured
                .get("opencode")
                .into_iter()
                .flatten()
                .cloned(),
        );
    }
    // The home .opencode source is scanned separately from the resolved global config directory.
    config_dirs.push(home.join(".opencode"));
    for dir in &config_dirs {
        read_dir_agents(dir, &mut add);
    }
    let config_file = env.and_then(|env| env.iter().find(|(key, _)| key == "OPENCODE_CONFIG").map(|(_, value)| PathBuf::from(value)))
        .or_else(|| env.is_none().then(|| std::env::var_os("OPENCODE_CONFIG").map(PathBuf::from)).flatten());
    if let Some(file) = config_file {
        config_agents(&file, &mut add);
    }
    let inline = env.and_then(|env| env.iter().find(|(key, _)| key == "OPENCODE_CONFIG_CONTENT").map(|(_, value)| value.as_str().to_owned()))
        .or_else(|| env.is_none().then(|| std::env::var("OPENCODE_CONFIG_CONTENT").ok()).flatten());
    if let Some(text) = inline {
        config_text_agents(&text, &mut add);
    }
    if include_project {
        // Project configs from the task folder up to its repository root.
        for dir in cwd.ancestors().take(MAX_LEVELS) {
            for file in CONFIG_FILES.iter().take(2) {
                config_agents(&dir.join(file), &mut add);
            }
            read_dir_agents(&dir.join(".opencode"), &mut add);
            if dir.join(".git").exists() || dir == home {
                break;
            }
        }
    }
    Agents { names, complete }
}

fn read_dir_agents(dir: &Path, add: &mut impl FnMut(Option<&str>)) {
    for file in CONFIG_FILES {
        config_agents(&dir.join(file), add);
    }
    for (folder, nested) in AGENT_FOLDERS {
        let mut budget = MAX_AGENTS;
        markdown_agents(&dir.join(folder), "", nested, 0, &mut budget, add);
    }
}

/// Agent names from Markdown files: the path below the folder without `.md`, `/`-separated.
fn markdown_agents(
    dir: &Path,
    prefix: &str,
    nested: bool,
    depth: usize,
    budget: &mut usize,
    add: &mut impl FnMut(Option<&str>),
) {
    let metadata = match fs::symlink_metadata(dir) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(_) => { add(None); return; }
    };
    if !metadata.is_dir() { add(None); return; }
    let Ok(entries) = fs::read_dir(dir) else {
        add(None);
        return;
    };
    for entry in entries {
        let Ok(entry) = entry else { add(None); continue; };
        if *budget == 0 {
            // Files left unread may define agents: the denies can't be known to reach them.
            add(None);
            return;
        }
        *budget -= 1;
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            // A name that isn't UTF-8 may still be an agent (`*.md`) OpenCode loads.
            add(None);
            continue;
        };
        // OpenCode follows links, so a linked folder or file counts as what it points at.
        if path.is_dir() {
            if nested && depth < MAX_DEPTH {
                markdown_agents(
                    &path,
                    &format!("{prefix}{name}/"),
                    nested,
                    depth + 1,
                    budget,
                    add,
                );
            } else if nested && depth >= MAX_DEPTH { add(None); }
        } else if let Some(stem) = name.strip_suffix(".md") {
            add(Some(&format!("{prefix}{stem}")));
        }
    }
}

fn config_agents(file: &Path, add: &mut impl FnMut(Option<&str>)) {
    let Some(text) = read_text(file) else {
        if fs::symlink_metadata(file).is_ok() { add(None); }
        return;
    };
    config_text_agents(&text, add);
}

fn config_text_agents(text: &str, add: &mut impl FnMut(Option<&str>)) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&crate::vsix_themes::strip_jsonc(text)) else {
        add(None);
        return;
    };
    for key in ["agent", "agents", "mode"] {
        if let Some(entry) = value.get(key) {
            let Some(entries) = entry.as_object() else { add(None); continue; };
            for name in entries.keys() { add(Some(name)); }
        }
    }
}

fn valid(name: &str) -> bool {
    !name.is_empty() && name.len() <= 128 && !name.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skill_manager::tests::Fixture;
    #[test]
    fn skill_manager_opencode_agents_include_builtins_config_and_nested_markdown_agents() {
        let f = Fixture::new();
        let home = f.0.join("home");
        let repo = f.0.join("repo");
        let cwd = repo.join("packages/app");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::create_dir_all(cwd.join(".opencode/agent")).unwrap();
        fs::create_dir_all(home.join(".config/opencode/agents")).unwrap();
        fs::write(cwd.join(".opencode/agent/reviewer.md"), "---\n---").unwrap();
        fs::create_dir_all(cwd.join(".opencode/agents/team/deep")).unwrap();
        fs::write(cwd.join(".opencode/agents/team/deep/auditor.md"), "x").unwrap();
        fs::create_dir_all(cwd.join(".opencode/mode/nested")).unwrap();
        fs::write(cwd.join(".opencode/mode/nested/ignored.md"), "x").unwrap();
        fs::write(home.join(".config/opencode/agents/global-writer.md"), "x").unwrap();
        fs::write(
            home.join(".config/opencode/opencode.json"),
            r#"{"agent":{"from-global":{}}}"#,
        )
        .unwrap();
        fs::write(
            repo.join("opencode.jsonc"),
            "{ // comment\n \"agent\": {\"from-project\": {}}, \"mode\": {\"legacy\": {}} }",
        )
        .unwrap();
        let found = agents(&cwd, &home, &Homes::default());
        assert!(found.complete);
        let names = found.names;
        for name in [
            "build",
            "plan",
            "general",
            "explore",
            "reviewer",
            "global-writer",
            "from-global",
            "from-project",
            "legacy",
            "team/deep/auditor",
        ] {
            assert!(names.contains(name), "{name}: {names:?}");
        }
        // Like OpenCode, mode folders are not nested.
        assert!(!names.contains("nested/ignored"), "{names:?}");
    }

    #[test]
    fn skill_manager_opencode_agents_report_incomplete_past_the_limit_or_for_unusable_names() {
        let f = Fixture::new();
        let home = f.0.join("home");
        let cwd = f.0.join("repo");
        fs::create_dir_all(cwd.join(".git")).unwrap();
        fs::create_dir_all(cwd.join(".opencode/agents")).unwrap();
        assert!(agents(&cwd, &home, &Homes::default()).complete);
        // A defined agent whose name can't carry a deny.
        fs::write(
            cwd.join("opencode.json"),
            r#"{"agent":{"fine":{},"bad\u0001name":{}}}"#,
        )
        .unwrap();
        let found = agents(&cwd, &home, &Homes::default());
        assert!(found.names.contains("fine"));
        assert!(!found.complete);
        fs::remove_file(cwd.join("opencode.json")).unwrap();
        // More agent files than one folder's budget.
        for index in 0..=MAX_AGENTS {
            fs::write(cwd.join(format!(".opencode/agents/a{index}.md")), "x").unwrap();
        }
        let found = agents(&cwd, &home, &Homes::default());
        assert!(!found.complete);
        assert!(found.names.len() <= MAX_AGENTS);
    }

    #[test]
    fn skill_manager_opencode_agent_scan_marks_bad_configs_and_depth_incomplete() {
        let f = Fixture::new();
        let home = f.0.join("home");
        let repo = f.0.join("repo");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::create_dir_all(home.join(".config/opencode")).unwrap();
        fs::write(home.join(".config/opencode/opencode.json"), "not json").unwrap();
        assert!(!agents(&repo, &home, &Homes::default()).complete);
        fs::remove_file(home.join(".config/opencode/opencode.json")).unwrap();
        fs::create_dir(home.join(".config/opencode/opencode.json")).unwrap();
        assert!(!agents(&repo, &home, &Homes::default()).complete, "an existing unreadable config path is incomplete");
        fs::remove_dir(home.join(".config/opencode/opencode.json")).unwrap();
        fs::create_dir_all(home.join(".config/opencode/agents/a/b/c/d/e/f/g/h/i")).unwrap();
        assert!(!agents(&repo, &home, &Homes::default()).complete, "a child beyond MAX_DEPTH may define an agent");
    }

    #[test]
    fn skill_manager_native_agent_scan_uses_global_configs_and_ignores_project_sources() {
        let f = Fixture::new();
        let home = f.0.join("home");
        let repo = f.0.join("repo");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::create_dir_all(home.join(".config/opencode/agents")).unwrap();
        fs::create_dir_all(home.join(".opencode/agents")).unwrap();
        fs::write(home.join(".opencode/agents/home-dot-opencode-agent.md"), "x").unwrap();
        fs::write(repo.join("opencode.json"), "invalid project config").unwrap();
        fs::write(home.join(".config/opencode/opencode.json"), r#"{"agents":{"global-map":{}},"mode":{"global-plan":{}}}"#).unwrap();
        let native = native_agents(&home, &Homes::default());
        assert!(native.complete);
        assert!(native.names.contains("global-map"));
        assert!(native.names.contains("global-plan"));
        assert!(native.names.contains("home-dot-opencode-agent"));
        assert!(!native.names.contains("project-only"));
        let saved_config = home.join("saved-opencode.json");
        fs::write(&saved_config, r#"{"agent":{"saved-file-agent":{}}}"#).unwrap();
        let home_value = home.to_string_lossy().into_owned();
        let saved_path_env = vec![
            ("HOME".to_owned(), home_value.clone()),
            ("OPENCODE_CONFIG".to_owned(), saved_config.to_string_lossy().into_owned()),
        ];
        let path_scan = native_agents_with_env(&home, &Homes::default(), &saved_path_env);
        assert!(path_scan.complete && path_scan.names.contains("saved-file-agent"));
        let saved_home = f.0.join("saved-home");
        fs::create_dir_all(saved_home.join(".config/opencode")).unwrap();
        fs::write(saved_home.join(".config/opencode/opencode.json"), r#"{"agent":{"saved-home-agent":{}}}"#).unwrap();
        fs::create_dir_all(saved_home.join(".opencode/agents")).unwrap();
        fs::write(saved_home.join(".opencode/agents/saved-dot-opencode-agent.md"), "x").unwrap();
        let home_env = vec![("HOME".to_owned(), saved_home.to_string_lossy().into_owned())];
        let home_scan = native_agents_with_env(&home, &Homes::default(), &home_env);
        assert!(home_scan.complete && home_scan.names.contains("saved-home-agent"));
        assert!(home_scan.names.contains("saved-dot-opencode-agent"));
        let saved_xdg = f.0.join("saved-xdg");
        fs::create_dir_all(saved_xdg.join("opencode/agents")).unwrap();
        fs::write(saved_xdg.join("opencode/agents/saved-xdg-agent.md"), "x").unwrap();
        let xdg_env = vec![
            ("HOME".to_owned(), home_value.clone()),
            ("XDG_CONFIG_HOME".to_owned(), saved_xdg.to_string_lossy().into_owned()),
        ];
        let xdg_scan = native_agents_with_env(&home, &Homes::default(), &xdg_env);
        assert!(xdg_scan.complete && xdg_scan.names.contains("saved-xdg-agent"));
        assert!(xdg_scan.names.contains("home-dot-opencode-agent"), "home .opencode is scanned separately");
        assert!(!xdg_scan.names.contains("global-map") && !xdg_scan.names.contains("global-plan"),
            "explicit XDG_CONFIG_HOME excludes default HOME/.config/opencode");
        let saved_dir = f.0.join("saved-dir");
        fs::create_dir_all(saved_dir.join("agents")).unwrap();
        fs::write(saved_dir.join("agents/saved-dir-agent.md"), "x").unwrap();
        let dir_env = vec![
            ("HOME".to_owned(), home_value.clone()),
            ("XDG_CONFIG_HOME".to_owned(), saved_xdg.to_string_lossy().into_owned()),
            ("OPENCODE_CONFIG_DIR".to_owned(), saved_dir.to_string_lossy().into_owned()),
        ];
        let dir_scan = native_agents_with_env(&home, &Homes::default(), &dir_env);
        assert!(dir_scan.complete && dir_scan.names.contains("saved-dir-agent"));
        assert!(dir_scan.names.contains("home-dot-opencode-agent"));
        assert!(!dir_scan.names.contains("saved-xdg-agent"), "OPENCODE_CONFIG_DIR replaces XDG global directory");
        assert!(!dir_scan.names.contains("global-map"), "OPENCODE_CONFIG_DIR replaces HOME/.config too");
        let saved_content_env = vec![
            ("HOME".to_owned(), home_value.clone()),
            ("OPENCODE_CONFIG_CONTENT".to_owned(), r#"{"agents":{"saved-content-agent":{}}}"#.into()),
        ];
        let content_scan = native_agents_with_env(&home, &Homes::default(), &saved_content_env);
        assert!(content_scan.complete && content_scan.names.contains("saved-content-agent"));
        let invalid_content_env = vec![
            ("HOME".to_owned(), home_value.clone()),
            ("OPENCODE_CONFIG_CONTENT".to_owned(), "invalid json".into()),
        ];
        assert!(!native_agents_with_env(&home, &Homes::default(), &invalid_content_env).complete);
        let missing_config_env = vec![
            ("HOME".to_owned(), home_value.clone()),
            ("OPENCODE_CONFIG".to_owned(), home.join("missing.json").to_string_lossy().into_owned()),
        ];
        assert!(!native_agents_with_env(&home, &Homes::default(), &missing_config_env).complete,
            "missing configured OPENCODE_CONFIG must fail closed");
        for key in ["HOME", "USERPROFILE", "XDG_CONFIG_HOME", "OPENCODE_CONFIG_DIR", "OPENCODE_CONFIG"] {
            let relative = vec![(key.to_owned(), "relative/path".to_owned())];
            assert!(!native_agents_with_env(&home, &Homes::default(), &relative).complete, "relative saved {key} must fail closed");
        }
        let mut env_names = BTreeSet::new();
        config_text_agents(r#"{"agent":{"from-env-content":{}}}"#, &mut |name| if let Some(name) = name { env_names.insert(name.to_owned()); });
        assert!(env_names.contains("from-env-content"), "OPENCODE_CONFIG_CONTENT agent maps are parsed");
        let mut complete = true;
        config_text_agents("not json", &mut |name| if name.is_none() { complete = false });
        assert!(!complete, "invalid inline agent config makes native scan incomplete");
    }

    #[test]
    fn skill_manager_native_agent_scan_from_frozen_env_never_falls_back_to_another_home() {
        let f = Fixture::new();
        let home = f.0.join("home");
        fs::create_dir_all(home.join(".config/opencode/agents")).unwrap();
        fs::write(home.join(".config/opencode/agents/real-home-agent.md"), "x").unwrap();
        let content = vec![("OPENCODE_CONFIG_CONTENT".to_owned(), r#"{"agents":{"inline-agent":{}}}"#.into())];
        // No HOME/USERPROFILE in the frozen env: never fall back to the process or fixture home.
        assert!(!native_agents_from_frozen(&content).complete);
        let valid = vec![
            ("HOME".to_owned(), home.to_string_lossy().into_owned()),
            ("OPENCODE_CONFIG_CONTENT".to_owned(), r#"{"agents":{"inline-agent":{}}}"#.into()),
        ];
        let scan = native_agents_from_frozen(&valid);
        assert!(scan.complete && scan.names.contains("real-home-agent") && scan.names.contains("inline-agent"));
        for invalid in ["", "relative/home"] {
            let bad_home = vec![("HOME".to_owned(), invalid.to_owned())];
            assert!(!native_agents_from_frozen(&bad_home).complete, "HOME={invalid:?} must fail closed");
        }
        let missing = vec![("HOME".to_owned(), f.0.join("missing-home").to_string_lossy().into_owned())];
        assert!(!native_agents_from_frozen(&missing).complete, "missing HOME must fail closed");
        let missing_home = vec![
            ("HOME".to_owned(), f.0.join("missing-home").to_string_lossy().into_owned()),
            ("USERPROFILE".to_owned(), home.to_string_lossy().into_owned()),
        ];
        assert!(!native_agents_from_frozen(&missing_home).complete,
            "a present unreadable HOME must fail closed even when USERPROFILE is readable");
        let missing_profile = vec![
            ("HOME".to_owned(), home.to_string_lossy().into_owned()),
            ("USERPROFILE".to_owned(), f.0.join("missing-profile").to_string_lossy().into_owned()),
        ];
        assert!(!native_agents_from_frozen(&missing_profile).complete,
            "a present unreadable USERPROFILE must fail closed even when HOME is readable");
    }

    #[test]
    fn skill_manager_native_reviewer_home_precedence_matches_platform_order() {
        let env = vec![
            ("HOME".to_owned(), "/home/unix".to_owned()),
            ("USERPROFILE".to_owned(), r"C:\Users\win".to_owned()),
        ];
        assert_eq!(native_home(&env, false), Some("/home/unix"), "Unix prefers HOME");
        assert_eq!(native_home(&env, true), Some(r"C:\Users\win"), "Windows prefers USERPROFILE");
        let only_profile = vec![("USERPROFILE".to_owned(), r"C:\Users\win".to_owned())];
        assert_eq!(native_home(&only_profile, false), Some(r"C:\Users\win"));
        let only_home = vec![("HOME".to_owned(), "/home/unix".to_owned())];
        assert_eq!(native_home(&only_home, true), Some("/home/unix"));
        assert_eq!(native_home(&[], true), None);
    }
}
