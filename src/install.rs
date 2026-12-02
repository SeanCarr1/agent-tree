//! `agent-tree install|uninstall`. Ticket T1. See docs/SPEC.md §2.4.
use anyhow::{Context, bail};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

const EVENTS: &[(&str, bool)] = &[
    ("SessionStart", false),
    ("SessionEnd", false),
    ("UserPromptSubmit", false),
    ("PreToolUse", true),
    ("PostToolUse", true),
    ("PostToolUseFailure", true),
    ("SubagentStart", true),
    ("SubagentStop", true),
    ("Stop", false),
];

/// Is this hook command ours: `<path>/agent-tree hook`?
fn is_ours(cmd: &str) -> bool {
    let Some(bin) = cmd.strip_suffix(" hook") else {
        return false;
    };
    let bin = bin.trim().trim_matches(|c| c == '"' || c == '\'');
    Path::new(bin)
        .file_name()
        .is_some_and(|n| n == "agent-tree" || n == "agent-tree.exe")
}

fn hook_command(binary: &Path) -> String {
    let b = binary.to_string_lossy();
    // On Windows always quote: Claude Code runs hooks through a shell where bare `\` is an escape.
    if cfg!(windows) || b.contains(char::is_whitespace) {
        format!("\"{b}\" hook")
    } else {
        format!("{b} hook")
    }
}

fn our_hook(command: &str) -> Value {
    json!({"type":"command","command":command,"async":true,"timeout":10})
}

fn load(settings: &Path) -> anyhow::Result<Value> {
    match std::fs::read_to_string(settings) {
        Ok(t) if t.trim().is_empty() => Ok(json!({})),
        Ok(t) => serde_json::from_str(&t)
            .with_context(|| format!("{} is not valid JSON", settings.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e.into()),
    }
}

fn root_obj(v: &mut Value) -> anyhow::Result<&mut Map<String, Value>> {
    match v.as_object_mut() {
        Some(o) => Ok(o),
        None => bail!("settings.json top level is not an object"),
    }
}

fn bak_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".bak");
    PathBuf::from(s)
}

/// Backup (if the file exists), then write via temp file + rename.
fn write(settings: &Path, v: &Value) -> anyhow::Result<()> {
    if let Some(dir) = settings.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if settings.exists() {
        std::fs::copy(settings, bak_path(settings))?;
    }
    let mut tmp = settings.as_os_str().to_owned();
    tmp.push(format!(".tmp{}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, serde_json::to_string_pretty(v)? + "\n")?;
    std::fs::rename(&tmp, settings).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(())
}

fn finish(
    settings: &Path,
    old: &Value,
    new: &Value,
    dry_run: bool,
    msg: &str,
) -> anyhow::Result<String> {
    if dry_run {
        return Ok(format!(
            "{}\n(dry run: nothing written)",
            serde_json::to_string_pretty(new)?
        ));
    }
    if old == new {
        return Ok(format!("{msg}: no changes needed ({})", settings.display()));
    }
    write(settings, new)?;
    Ok(format!("{msg} ({})", settings.display()))
}

/// Add the hook entries to a Claude Code settings.json. Idempotent. Returns a human summary.
pub fn install(settings: &Path, binary: &Path, dry_run: bool) -> anyhow::Result<String> {
    let old = load(settings)?;
    let mut new = old.clone();
    let cmd = hook_command(binary);
    let root = root_obj(&mut new)?;
    let hooks = root.entry("hooks").or_insert_with(|| json!({}));
    let Some(hooks) = hooks.as_object_mut() else {
        bail!("\"hooks\" in settings.json is not an object");
    };
    for (ev, matcher) in EVENTS {
        let arr = hooks.entry(*ev).or_insert_with(|| json!([]));
        let Some(arr) = arr.as_array_mut() else {
            bail!("hooks.{ev} in settings.json is not an array");
        };
        let mut found = false;
        for h in arr
            .iter_mut()
            .filter_map(|g| g.get_mut("hooks")?.as_array_mut())
            .flatten()
        {
            if h.get("command")
                .and_then(Value::as_str)
                .is_some_and(is_ours)
            {
                *h = our_hook(&cmd);
                found = true;
            }
        }
        if !found {
            let mut g = Map::new();
            if *matcher {
                g.insert("matcher".into(), json!("*"));
            }
            g.insert("hooks".into(), json!([our_hook(&cmd)]));
            arr.push(Value::Object(g));
        }
    }
    finish(
        settings,
        &old,
        &new,
        dry_run,
        &format!("Installed agent-tree hooks for {} events", EVENTS.len()),
    )
}

pub fn uninstall(settings: &Path, dry_run: bool) -> anyhow::Result<String> {
    let old = load(settings)?;
    let mut new = old.clone();
    let root = root_obj(&mut new)?;
    let mut removed = 0;
    if let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) {
        for (_, arr) in hooks.iter_mut() {
            let Some(arr) = arr.as_array_mut() else {
                continue;
            };
            for g in arr.iter_mut() {
                let Some(hs) = g.get_mut("hooks").and_then(Value::as_array_mut) else {
                    continue;
                };
                let before = hs.len();
                hs.retain(|h| {
                    !h.get("command")
                        .and_then(Value::as_str)
                        .is_some_and(is_ours)
                });
                if hs.len() != before {
                    removed += before - hs.len();
                    if hs.is_empty() {
                        *g = Value::Null; // mark for removal
                    }
                }
            }
            arr.retain(|g| !g.is_null());
        }
        hooks.retain(|_, v| v.as_array().is_none_or(|a| !a.is_empty()));
        if hooks.is_empty() && removed > 0 {
            root.remove("hooks");
        }
    }
    finish(
        settings,
        &old,
        &new,
        dry_run,
        &format!("Removed {removed} agent-tree hook entries"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bin() -> PathBuf {
        PathBuf::from("/opt/bin/agent-tree")
    }

    fn sample() -> Value {
        json!({
            "model": "opus",
            "permissions": {"allow": ["Bash(ls)"]},
            "hooks": {
                "PreToolUse": [{"matcher":"Bash","hooks":[{"type":"command","command":"/x/lint hook"}]}],
                "Notification": [{"hooks":[{"type":"command","command":"notify"}]}]
            }
        })
    }

    fn setup(v: &Value) -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("settings.json");
        std::fs::write(&p, serde_json::to_string_pretty(v).unwrap()).unwrap();
        (d, p)
    }

    fn read(p: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    #[test]
    fn install_preserves_and_adds() {
        let (_d, p) = setup(&sample());
        install(&p, &bin(), false).unwrap();
        let v = read(&p);
        assert_eq!(v["model"], "opus");
        assert_eq!(v["permissions"], sample()["permissions"]);
        assert_eq!(
            v["hooks"]["Notification"],
            sample()["hooks"]["Notification"]
        );
        let pre = v["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(pre.len(), 2);
        assert_eq!(pre[0], sample()["hooks"]["PreToolUse"][0]);
        assert_eq!(pre[1]["matcher"], "*");
        assert_eq!(pre[1]["hooks"][0], our_hook("/opt/bin/agent-tree hook"));
        for (ev, m) in EVENTS {
            let g = &v["hooks"][*ev].as_array().unwrap().last().unwrap().clone();
            assert_eq!(g.get("matcher").is_some(), *m, "{ev}");
        }
        assert_eq!(read(&bak_path(&p)), sample());
    }

    #[test]
    fn idempotent_and_updates_in_place() {
        let (_d, p) = setup(&sample());
        install(&p, &bin(), false).unwrap();
        let once = read(&p);
        let msg = install(&p, &bin(), false).unwrap();
        assert!(msg.contains("no changes"));
        assert_eq!(read(&p), once);
        // The pristine backup survives the no-op re-install.
        assert_eq!(read(&bak_path(&p)), sample());
        // Moved binary: updated in place, no duplicates.
        install(&p, Path::new("/new/agent-tree"), false).unwrap();
        let v = read(&p);
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 1);
        assert_eq!(
            v["hooks"]["Stop"][0]["hooks"][0]["command"],
            "/new/agent-tree hook"
        );
    }

    #[test]
    fn uninstall_restores() {
        let (_d, p) = setup(&sample());
        install(&p, &bin(), false).unwrap();
        uninstall(&p, false).unwrap();
        assert_eq!(read(&p), sample());
    }

    #[test]
    fn uninstall_drops_empty_and_handles_missing() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("sub/settings.json");
        install(&p, &bin(), false).unwrap();
        assert!(read(&p)["hooks"]["Stop"].is_array());
        uninstall(&p, false).unwrap();
        assert_eq!(read(&p), json!({}));
        let q = d.path().join("none.json");
        uninstall(&q, false).unwrap();
        assert!(!q.exists());
    }

    #[test]
    fn dry_run_writes_nothing() {
        let (d, p) = setup(&sample());
        let out = install(&p, &bin(), true).unwrap();
        assert!(out.contains("agent-tree hook"));
        assert_eq!(read(&p), sample());
        assert!(!bak_path(&p).exists());
        let n = d.path().join("new.json");
        install(&n, &bin(), true).unwrap();
        assert!(!n.exists());
        install(&p, &bin(), false).unwrap();
        let before = read(&p);
        uninstall(&p, true).unwrap();
        assert_eq!(read(&p), before);
    }

    #[test]
    fn rejects_bad_json_without_clobbering() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("settings.json");
        std::fs::write(&p, "{ not json").unwrap();
        assert!(install(&p, &bin(), false).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{ not json");
    }

    #[test]
    fn detection() {
        assert!(is_ours("/a/b/agent-tree hook"));
        assert!(is_ours("\"/a b/agent-tree\" hook"));
        assert!(!is_ours("/a/b/agent-tree serve"));
        assert!(!is_ours("/a/b/other hook"));
        assert!(!is_ours("/a/b/agent-tree-x hook"));
    }
}
