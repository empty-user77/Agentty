//! The pull request of a branch, read through the GitHub CLI the user has already signed in to.
//!
//! Nothing here authenticates or stores a token: it shells out to `gh`, which keeps its own
//! credentials. A repository without `gh`, without a GitHub remote or without a pull request
//! simply has none, and the UI shows nothing.

use crate::sync::repo::gh_command;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Stdio;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequest {
    pub number: u64,
    /// `OPEN`, `MERGED` or `CLOSED`, as GitHub reports it.
    pub state: String,
    pub title: String,
    pub url: String,
    /// What stands between an open pull request and its merge, worst first; `None` when nothing
    /// was asked about (a list of pull requests) or nothing is known.
    #[serde(default)]
    pub needs: Option<Needs>,
}

/// What an open pull request waits for, the most pressing thing only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Needs {
    /// A check failed (or was cancelled, timed out, asks for an action).
    ChecksFailing,
    /// The branch cannot be merged as it is.
    Conflicts,
    /// A reviewer asked for changes.
    ChangesRequested,
    /// Checks are still running or queued.
    ChecksRunning,
    /// A review is required and not given yet.
    Review,
    /// Checks passed (or there are none), no conflicts, nothing asked: it can be merged.
    Nothing,
}

/// One entry of `statusCheckRollup`: a check run (`status` + `conclusion`) or a commit status (`state`).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Check {
    status: String,
    conclusion: String,
    state: String,
}

/// What `gh pr view --json …` prints, before it is boiled down.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Viewed {
    number: u64,
    state: String,
    title: String,
    url: String,
    #[serde(default)]
    status_check_rollup: Option<Vec<Check>>,
    #[serde(default)]
    review_decision: Option<String>,
    #[serde(default)]
    mergeable: Option<String>,
}

impl Viewed {
    fn needs(&self) -> Option<Needs> {
        if !self.state.eq_ignore_ascii_case("OPEN") {
            return None;
        }
        // Nothing of the three was in the answer: an older `gh`, or a list entry.
        if self.status_check_rollup.is_none() && self.review_decision.is_none() && self.mergeable.is_none() {
            return None;
        }
        let checks = self.status_check_rollup.as_deref().unwrap_or_default();
        let failed = |c: &Check| {
            matches!(c.conclusion.as_str(), "FAILURE" | "CANCELLED" | "TIMED_OUT" | "ACTION_REQUIRED" | "STARTUP_FAILURE")
                || matches!(c.state.as_str(), "FAILURE" | "ERROR")
        };
        let running = |c: &Check| (!c.status.is_empty() && c.status != "COMPLETED") || matches!(c.state.as_str(), "PENDING" | "EXPECTED");
        let review = self.review_decision.as_deref().unwrap_or_default();
        Some(if checks.iter().any(failed) {
            Needs::ChecksFailing
        } else if self.mergeable.as_deref() == Some("CONFLICTING") {
            Needs::Conflicts
        } else if review == "CHANGES_REQUESTED" {
            Needs::ChangesRequested
        } else if checks.iter().any(running) {
            Needs::ChecksRunning
        } else if review == "REVIEW_REQUIRED" {
            Needs::Review
        } else {
            Needs::Nothing
        })
    }
}

impl PullRequest {
    pub fn is_open(&self) -> bool {
        self.state.eq_ignore_ascii_case("OPEN")
    }

    pub fn is_merged(&self) -> bool {
        self.state.eq_ignore_ascii_case("MERGED")
    }
}

/// The pull request GitHub has for `branch` in `repo`, if any.
pub fn pull_request(repo: &Path, branch: &str) -> Option<PullRequest> {
    // A ref may be named `--web` or `--repo=someone/else`, and it would be read as a flag rather
    // than as the branch to ask about. `git::checkout` guards the same way before running `git`.
    if branch.is_empty() || branch.starts_with('-') || !repo.is_dir() {
        return None;
    }
    let output = gh_command()
        .current_dir(repo)
        .args(["pr", "view", branch, "--json", "number,state,title,url,statusCheckRollup,reviewDecision,mergeable"])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse(&String::from_utf8_lossy(&output.stdout))
}

/// A pull request in the list of a repository: [`PullRequest`] and the branch it is from.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchPullRequest {
    #[serde(flatten)]
    pub pr: PullRequest,
    pub head_ref_name: String,
    /// The commit GitHub has at the tip of the branch.
    #[serde(default)]
    pub head_ref_oid: String,
}

/// The latest pull requests of the repository at `repo` (open, merged and closed), newest first.
/// `None` when `gh` is missing, signed out, or the repository is not on GitHub.
pub fn pull_requests(repo: &Path) -> Option<Vec<BranchPullRequest>> {
    if !repo.is_dir() {
        return None;
    }
    let output = gh_command()
        .current_dir(repo)
        .args(["pr", "list", "--state", "all", "--limit", "200", "--json", "number,state,title,url,headRefName,headRefOid"])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    serde_json::from_slice(&output.stdout).ok()
}

fn parse(json: &str) -> Option<PullRequest> {
    let viewed: Viewed = serde_json::from_str(json).ok()?;
    let needs = viewed.needs();
    Some(PullRequest { number: viewed.number, state: viewed.state, title: viewed.title, url: viewed.url, needs })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_gh_prints() {
        let json = r#"{"number":262,"state":"OPEN","title":"Add the thing","url":"https://github.com/o/r/pull/262"}"#;
        let pr = parse(json).unwrap();
        assert_eq!(pr.number, 262);
        assert!(pr.is_open());
        assert!(!pr.is_merged());
        assert_eq!(pr.url, "https://github.com/o/r/pull/262");
        assert!(parse("no pull requests found").is_none());
    }

    /// What an open pull request waits for is the worst of what `gh` reports.
    #[test]
    fn an_open_pull_request_says_what_it_waits_for() {
        let pr = |rest: &str| parse(&format!(r#"{{"number":1,"state":"OPEN","title":"t","url":"u"{rest}}}"#)).unwrap().needs;
        assert_eq!(pr(""), None);
        assert_eq!(pr(r#","statusCheckRollup":[],"reviewDecision":"","mergeable":"MERGEABLE""#), Some(Needs::Nothing));
        let passed = r#"{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SUCCESS"}"#;
        let skipped = r#"{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SKIPPED"}"#;
        let failed = r#"{"__typename":"CheckRun","status":"COMPLETED","conclusion":"FAILURE"}"#;
        let queued = r#"{"__typename":"CheckRun","status":"QUEUED","conclusion":""}"#;
        let status_pending = r#"{"__typename":"StatusContext","state":"PENDING"}"#;
        let status_error = r#"{"__typename":"StatusContext","state":"ERROR"}"#;
        let with = |checks: &[&str], review: &str, mergeable: &str| {
            pr(&format!(r#","statusCheckRollup":[{}],"reviewDecision":"{review}","mergeable":"{mergeable}""#, checks.join(",")))
        };
        assert_eq!(with(&[passed, skipped], "APPROVED", "MERGEABLE"), Some(Needs::Nothing));
        assert_eq!(with(&[passed, queued], "", "MERGEABLE"), Some(Needs::ChecksRunning));
        assert_eq!(with(&[status_pending], "", "UNKNOWN"), Some(Needs::ChecksRunning));
        assert_eq!(with(&[passed, queued, failed], "", "MERGEABLE"), Some(Needs::ChecksFailing));
        assert_eq!(with(&[status_error], "", "MERGEABLE"), Some(Needs::ChecksFailing));
        assert_eq!(with(&[passed], "", "CONFLICTING"), Some(Needs::Conflicts));
        assert_eq!(with(&[queued], "CHANGES_REQUESTED", "MERGEABLE"), Some(Needs::ChangesRequested));
        assert_eq!(with(&[passed], "REVIEW_REQUIRED", "MERGEABLE"), Some(Needs::Review));
        // Merged or closed: nothing to wait for.
        let merged = r#"{"number":1,"state":"MERGED","title":"t","url":"u","statusCheckRollup":[],"mergeable":"UNKNOWN"}"#;
        assert_eq!(parse(merged).unwrap().needs, None);
    }

    #[test]
    fn reads_the_list_gh_prints() {
        let json = r#"[{"number":7,"state":"MERGED","title":"Fix","url":"https://github.com/o/r/pull/7","headRefName":"agentty/fix","headRefOid":"abc123"}]"#;
        let list: Vec<BranchPullRequest> = serde_json::from_str(json).unwrap();
        assert_eq!(list[0].head_ref_name, "agentty/fix");
        assert!(list[0].pr.is_merged());
        assert_eq!(list[0].head_ref_oid, "abc123");
    }

    #[test]
    fn a_branch_without_a_repository_has_no_pull_request() {
        assert!(pull_request(Path::new("/definitely/not/a/repo"), "main").is_none());
        assert!(pull_request(Path::new("."), "").is_none());
    }

    /// A branch out of a repository someone else wrote is not allowed to turn into a flag.
    #[test]
    fn a_branch_that_looks_like_a_flag_is_refused() {
        for branch in ["--web", "--repo=someone/else", "-R"] {
            assert!(pull_request(Path::new("."), branch).is_none(), "{branch} must not reach gh");
        }
    }
}
