use agent_tree::git::{GitWatcher, find_repo_root};
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn setup() -> (tempfile::TempDir, PathBuf) {
    let td = tempfile::tempdir().unwrap();
    let repo = td.path().canonicalize().unwrap().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
    (td, repo)
}

fn wt_add(repo: &Path, name: &str) -> PathBuf {
    let p = repo.parent().unwrap().join(name);
    git(
        repo,
        &["worktree", "add", "-q", "-b", name, p.to_str().unwrap()],
    );
    p
}

fn commit(dir: &Path, f: &str) {
    std::fs::write(dir.join(f), f).unwrap();
    git(dir, &["add", f]);
    git(dir, &["commit", "-q", "-m", f]);
}

#[test]
fn root_detection() {
    let (td, repo) = setup();
    assert_eq!(find_repo_root(&repo), Some(repo.clone()));
    let wt = wt_add(&repo, "feat");
    assert_eq!(find_repo_root(&wt), Some(repo.clone()));
    let outside = td.path().join("nothing");
    std::fs::create_dir(&outside).unwrap();
    assert_eq!(find_repo_root(&outside), None);
}

#[test]
fn quiet_poll_and_cost() {
    let (_td, repo) = setup();
    let mut w = GitWatcher::new(&repo);
    let o = w.poll(1.0).unwrap().unwrap();
    assert_eq!(o.main_branch, "main");
    assert_eq!(o.worktrees.len(), 1);
    let before = w.git_calls();
    assert!(w.poll(2.0).unwrap().is_none());
    assert!(w.git_calls() - before <= 2);
}

#[test]
fn merge_commit_once_and_fresh_branch_not_merged() {
    let (_td, repo) = setup();
    let mut w = GitWatcher::new(&repo);
    w.poll(1.0).unwrap();
    let wt = wt_add(&repo, "feat");
    let o = w.poll(2.0).unwrap().unwrap();
    assert_eq!(o.worktrees.len(), 2);
    assert!(o.merged.is_empty());
    commit(&wt, "a");
    commit(&repo, "m");
    assert!(w.poll(3.0).unwrap().unwrap().merged.is_empty());
    git(&repo, &["merge", "-q", "--no-ff", "-m", "merge", "feat"]);
    let o = w.poll(4.0).unwrap().unwrap();
    assert_eq!(o.merged.len(), 1);
    assert_eq!(o.merged[0].branch, "feat");
    assert!(w.poll(5.0).unwrap().is_none());
}

#[test]
fn fast_forward_then_worktree_removed_and_branch_deleted() {
    let (_td, repo) = setup();
    let mut w = GitWatcher::new(&repo);
    let wt = wt_add(&repo, "feat");
    w.poll(1.0).unwrap();
    commit(&wt, "a");
    w.poll(2.0).unwrap();
    git(&repo, &["merge", "-q", "--ff-only", "feat"]);
    git(
        &repo,
        &["worktree", "remove", "--force", wt.to_str().unwrap()],
    );
    git(&repo, &["branch", "-d", "feat"]);
    let o = w.poll(3.0).unwrap().unwrap();
    assert_eq!(o.merged.len(), 1);
    assert_eq!(o.worktrees.len(), 1);
    assert!(w.poll(4.0).unwrap().is_none());
}

#[test]
fn rebase_then_merge() {
    let (_td, repo) = setup();
    let mut w = GitWatcher::new(&repo);
    let wt = wt_add(&repo, "feat");
    w.poll(1.0).unwrap();
    commit(&wt, "a");
    commit(&repo, "m");
    w.poll(2.0).unwrap();
    git(&wt, &["rebase", "-q", "main"]);
    let o = w.poll(3.0).unwrap();
    assert!(o.is_none_or(|o| o.merged.is_empty()));
    git(&repo, &["merge", "-q", "--ff-only", "feat"]);
    let o = w.poll(4.0).unwrap().unwrap();
    assert_eq!(o.merged.len(), 1);
}

#[test]
fn worktree_prefixed_branch_without_worktree() {
    let (_td, repo) = setup();
    let mut w = GitWatcher::new(&repo);
    git(&repo, &["branch", "worktree-x"]);
    w.poll(1.0).unwrap();
    git(&repo, &["checkout", "-q", "worktree-x"]);
    commit(&repo, "a");
    git(&repo, &["checkout", "-q", "main"]);
    w.poll(2.0).unwrap();
    git(&repo, &["merge", "-q", "--ff-only", "worktree-x"]);
    let o = w.poll(3.0).unwrap().unwrap();
    assert_eq!(o.merged[0].branch, "worktree-x");
}
