//! Pure helpers: slice kind/label classification, path and command parsing, test summaries.
use crate::protocol::SliceKind;
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

static TEST_CMD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(test|pytest|jest|vitest|mocha|rspec|go test|cargo test|cargo nextest|npm (run )?test|pnpm (run )?test|yarn test|make test)\b").unwrap()
});
static PASSED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+) (passed|passing)").unwrap());
static FAILED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+) (failed|failing)").unwrap());
static CD_CMD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^\s*cd\s+(?:"([^"]+)"|'([^']+)'|(\S+))\s*(?:&&|;)"#).unwrap());
static MERGE_CONFLICT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"CONFLICT \([^)]*\): Merge conflict in (\S+)").unwrap());

pub fn truncate_chars(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) {
        Some((i, _)) => s[..i].to_string(),
        None => s.to_string(),
    }
}

pub fn str_field<'a>(v: Option<&'a Value>, key: &str) -> Option<&'a str> {
    v?.get(key)?.as_str()
}

pub fn command(input: Option<&Value>) -> Option<&str> {
    str_field(input, "command")
}

pub fn file_path(input: Option<&Value>) -> Option<&str> {
    ["file_path", "path", "notebook_path"]
        .iter()
        .find_map(|k| str_field(input, k))
}

pub fn basename(p: &str) -> &str {
    p.trim_end_matches('/').rsplit('/').next().unwrap_or(p)
}

pub fn is_agent_tool(tool: &str) -> bool {
    tool == "Agent" || tool == "Task"
}

pub fn slice_kind(tool: &str, input: Option<&Value>) -> SliceKind {
    match tool {
        "Read" | "NotebookRead" => SliceKind::Read,
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => SliceKind::Edit,
        "Bash" => match command(input) {
            Some(c) if TEST_CMD.is_match(c) => SliceKind::Test,
            _ => SliceKind::Bash,
        },
        "Grep" | "Glob" | "LS" => SliceKind::Search,
        "WebFetch" | "WebSearch" => SliceKind::Web,
        t if is_agent_tool(t) => SliceKind::Agent,
        _ => SliceKind::Other,
    }
}

pub fn slice_label(tool: &str, input: Option<&Value>) -> String {
    match tool {
        "Read" | "NotebookRead" | "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            match file_path(input) {
                Some(p) => format!("{tool} {}", basename(p)),
                None => tool.to_string(),
            }
        }
        "Bash" => match command(input) {
            Some(c) => format!("Bash {}", truncate_chars(c, 40)),
            None => tool.to_string(),
        },
        "Grep" => match str_field(input, "pattern") {
            Some(p) => format!("Grep {p}"),
            None => tool.to_string(),
        },
        t if is_agent_tool(t) => match str_field(input, "description") {
            Some(d) => format!("Agent {d}"),
            None => "Agent".to_string(),
        },
        _ => tool.to_string(),
    }
}

/// Output tails of a Bash response joined with a newline.
pub fn output_text(resp: Option<&Value>) -> String {
    let a = str_field(resp, "stdout_tail").unwrap_or("");
    let b = str_field(resp, "stderr_tail").unwrap_or("");
    format!("{a}\n{b}")
}

/// "41 passed, 2 failed" from the output, else the command truncated to 60 chars.
pub fn test_summary(cmd: &str, resp: Option<&Value>) -> String {
    let out = output_text(resp);
    let mut parts = Vec::new();
    if let Some(c) = PASSED.captures(&out) {
        parts.push(format!("{} passed", &c[1]));
    }
    if let Some(c) = FAILED.captures(&out) {
        parts.push(format!("{} failed", &c[1]));
    }
    if parts.is_empty() {
        truncate_chars(cmd, 60)
    } else {
        parts.join(", ")
    }
}

/// Target path of a leading `cd <path> &&` (or `;`).
pub fn cd_target(cmd: &str) -> Option<String> {
    let c = CD_CMD.captures(cmd)?;
    (1..=3)
        .find_map(|i| c.get(i))
        .map(|m| m.as_str().to_string())
}

/// Paths named in `CONFLICT (...): Merge conflict in <path>` lines.
pub fn conflict_paths(out: &str) -> Vec<String> {
    MERGE_CONFLICT
        .captures_iter(out)
        .map(|c| c[1].trim_start_matches("./").to_string())
        .collect()
}

/// Non-flag tokens following `git merge`, quotes stripped.
pub fn merge_args(cmd: &str) -> Vec<String> {
    let Some(i) = cmd.find("git merge") else {
        return vec![];
    };
    let rest = &cmd[i + 9..];
    let rest = &rest[..rest.find([';', '&', '|']).unwrap_or(rest.len())];
    rest.split_whitespace()
        .filter(|t| !t.starts_with('-'))
        .map(|t| t.trim_matches(|c| c == '"' || c == '\'').to_string())
        .collect()
}
