//! The pull request of a branch, read through the GitHub CLI the user has already signed in to.
//!
//! Nothing here authenticates or stores a token: it shells out to `gh`, which keeps its own
//! credentials. A repository without `gh`, without a GitHub remote or without a pull request
//! simply has none, and the UI shows nothing.

use crate::sync::repo::gh_command;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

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
    /// Other open pull requests of the repository that change files this one changes, the one
    /// sharing most first: whichever lands second may have conflicts to solve.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overlaps: Vec<Overlap>,
}

/// Another open pull request that changes files this one changes too.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Overlap {
    pub number: u64,
    pub title: String,
    pub url: String,
    /// How many files both change.
    pub count: usize,
    /// The first few of them, for a tooltip.
    pub files: Vec<String>,
}

/// Overlapping pull requests told of at most, and files named for each.
const OVERLAPS_SHOWN: usize = 5;
const OVERLAP_FILES_NAMED: usize = 4;
/// Open pull requests of a repository read for their files at most, and for how long that answer
/// is used: one more `gh` call per repository, not per branch.
const OPEN_LISTED: &str = "50";
const OPEN_LIST_AGE: Duration = Duration::from_secs(300);

/// A file a pull request changes, as `gh` lists it.
#[derive(Debug, Clone, Default, Deserialize)]
struct ChangedFile {
    #[serde(default)]
    path: String,
}

/// An open pull request of the repository with the files it changes.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenPullRequest {
    number: u64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    files: Vec<ChangedFile>,
    #[serde(default)]
    base_ref_name: String,
    #[serde(default)]
    head_ref_name: String,
}

/// The open pull requests that change files `mine` changes. One stacked on the other (its base is
/// the other's branch) is left out: sharing files is what a stack is.
fn overlapping(mine: &Viewed, others: &[OpenPullRequest]) -> Vec<Overlap> {
    let files: std::collections::HashSet<&str> = mine.files.iter().map(|f| f.path.as_str()).filter(|p| !p.is_empty()).collect();
    if files.is_empty() {
        return Vec::new();
    }
    let stacked = |other: &OpenPullRequest| {
        !mine.head_ref_name.is_empty() && other.base_ref_name == mine.head_ref_name
            || !mine.base_ref_name.is_empty() && other.head_ref_name == mine.base_ref_name
    };
    let mut found: Vec<Overlap> = others
        .iter()
        .filter(|other| other.number != mine.number && !stacked(other))
        .filter_map(|other| {
            let shared: Vec<&str> = other.files.iter().map(|f| f.path.as_str()).filter(|p| files.contains(p)).collect();
            (!shared.is_empty()).then(|| Overlap {
                number: other.number,
                title: other.title.clone(),
                url: other.url.clone(),
                count: shared.len(),
                files: shared.iter().take(OVERLAP_FILES_NAMED).map(|p| p.to_string()).collect(),
            })
        })
        .collect();
    found.sort_by(|a, b| b.count.cmp(&a.count).then(a.number.cmp(&b.number)));
    found.truncate(OVERLAPS_SHOWN);
    found
}

/// The last answer per repository, and when it came.
type OpenLists = HashMap<PathBuf, (Instant, Arc<Vec<OpenPullRequest>>)>;

/// The open pull requests of the repository at `repo` with their files, read again once the last
/// answer is older than [`OPEN_LIST_AGE`]. Empty when `gh` can't say.
fn open_pull_requests(repo: &Path) -> Arc<Vec<OpenPullRequest>> {
    static LISTS: OnceLock<Mutex<OpenLists>> = OnceLock::new();
    let lists = LISTS.get_or_init(Default::default);
    if let Some((at, list)) = lists.lock().unwrap_or_else(|e| e.into_inner()).get(repo) {
        if at.elapsed() < OPEN_LIST_AGE {
            return list.clone();
        }
    }
    let list: Vec<OpenPullRequest> = gh_command()
        .current_dir(repo)
        .args(["pr", "list", "--state", "open", "--limit", OPEN_LISTED, "--json", "number,title,url,files,baseRefName,headRefName"])
        .stdin(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| serde_json::from_slice(&output.stdout).ok())
        .unwrap_or_default();
    let list = Arc::new(list);
    let mut lists = lists.lock().unwrap_or_else(|e| e.into_inner());
    // Repositories nobody asked about lately are forgotten.
    lists.retain(|_, (at, _)| at.elapsed() < OPEN_LIST_AGE);
    lists.insert(repo.to_path_buf(), (Instant::now(), list.clone()));
    list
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
    #[serde(default)]
    files: Vec<ChangedFile>,
    #[serde(default)]
    base_ref_name: String,
    #[serde(default)]
    head_ref_name: String,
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
        .args([
            "pr",
            "view",
            branch,
            "--json",
            "number,state,title,url,statusCheckRollup,reviewDecision,mergeable,files,baseRefName,headRefName",
        ])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let viewed: Viewed = serde_json::from_slice(&output.stdout).ok()?;
    // Only an open one can still collide with another, and only one that changes files.
    let overlaps = if viewed.state.eq_ignore_ascii_case("OPEN") && !viewed.files.is_empty() {
        overlapping(&viewed, &open_pull_requests(repo))
    } else {
        Vec::new()
    };
    Some(PullRequest { overlaps, ..viewed.into_pull_request() })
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

impl Viewed {
    fn into_pull_request(self) -> PullRequest {
        let needs = self.needs();
        PullRequest { number: self.number, state: self.state, title: self.title, url: self.url, needs, overlaps: Vec::new() }
    }
}

#[cfg(test)]
fn parse(json: &str) -> Option<PullRequest> {
    serde_json::from_str::<Viewed>(json).ok().map(Viewed::into_pull_request)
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

    /// Open pull requests that change the same files are told of, most shared first; this one
    /// itself and the ones it is stacked with are not.
    #[test]
    fn other_open_pull_requests_on_the_same_files_are_found() {
        let mine: Viewed = serde_json::from_str(
            r#"{"number":10,"state":"OPEN","title":"mine","url":"u","baseRefName":"feat/base","headRefName":"feat/mine",
                "files":[{"path":"src/a.rs","additions":1,"deletions":0},{"path":"src/b.rs"},{"path":"README.md"}]}"#,
        )
        .unwrap();
        let others: Vec<OpenPullRequest> = serde_json::from_str(
            r#"[
              {"number":10,"title":"mine","url":"u10","baseRefName":"feat/base","headRefName":"feat/mine","files":[{"path":"src/a.rs"}]},
              {"number":11,"title":"one file","url":"u11","baseRefName":"main","headRefName":"x","files":[{"path":"README.md"},{"path":"other.rs"}]},
              {"number":12,"title":"two files","url":"u12","baseRefName":"main","headRefName":"y","files":[{"path":"src/a.rs"},{"path":"src/b.rs"}]},
              {"number":13,"title":"my parent","url":"u13","baseRefName":"main","headRefName":"feat/base","files":[{"path":"src/a.rs"}]},
              {"number":14,"title":"my child","url":"u14","baseRefName":"feat/mine","headRefName":"z","files":[{"path":"src/b.rs"}]},
              {"number":15,"title":"elsewhere","url":"u15","baseRefName":"main","headRefName":"w","files":[{"path":"docs/x.md"}]}
            ]"#,
        )
        .unwrap();
        let found = overlapping(&mine, &others);
        assert_eq!(found.iter().map(|o| (o.number, o.count)).collect::<Vec<_>>(), vec![(12, 2), (11, 1)]);
        assert_eq!(found[0].files, vec!["src/a.rs", "src/b.rs"]);
        assert_eq!(found[1].url, "u11");
        // Nothing changed (or an older `gh` that lists no files): nothing to compare.
        let empty: Viewed = serde_json::from_str(r#"{"number":10,"state":"OPEN","title":"t","url":"u"}"#).unwrap();
        assert!(overlapping(&empty, &others).is_empty());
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
