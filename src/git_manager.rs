use std::path::Path;
use tokio::process::Command;
use walkdir::WalkDir;

#[derive(Clone, Debug)]
pub struct GitFileStatus {
    pub rel_path: String,
    pub file_name: String,
    pub code: String,
    pub staged: bool,
    pub status_kind: i32, // 0=M (amber), 1=U/A (green), 2=D (red)
}

#[derive(Clone, Debug, Default)]
pub struct GitRepoState {
    pub is_repo: bool,
    pub branch: String,
    pub remote_url: String,
    pub ahead: i32,
    pub behind: i32,
    pub gh_user: String,
    pub files: Vec<GitFileStatus>,
}

#[derive(Clone, Debug)]
pub struct SearchMatch {
    pub file_name: String,
    pub file_path: String,
    pub line_no: i32,
    pub preview: String,
}

#[derive(Clone, Debug)]
pub struct TestCaseData {
    pub name: String,
    pub passed: bool,
    pub duration: String,
}

#[derive(Clone, Debug)]
pub struct RuntimeMetrics {
    pub agent_sim_status: String,
    pub xtool_status: String,
    pub ram_usage: String,
    pub active_device: String,
}

async fn run_cmd(cwd: &str, prog: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(prog)
        .args(args)
        .current_dir(cwd)
        .output()
        .await
        .map_err(|e| format!("Failed to run {prog}: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if out.status.success() {
        Ok(if stdout.is_empty() { stderr } else { stdout })
    } else {
        Err(if stderr.is_empty() { stdout } else { stderr })
    }
}

pub async fn get_repo_state(workspace: &str) -> GitRepoState {
    if workspace.is_empty() || !Path::new(workspace).exists() {
        return GitRepoState::default();
    }
    let is_repo = run_cmd(workspace, "git", &["rev-parse", "--is-inside-work-tree"])
        .await
        .map(|s| s == "true")
        .unwrap_or(false);

    let gh_user = Command::new("gh")
        .args(["api", "user", "-q", ".login"])
        .output()
        .await
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "4sakenme".to_string());

    if !is_repo {
        return GitRepoState {
            is_repo: false,
            branch: "none".into(),
            remote_url: String::new(),
            ahead: 0,
            behind: 0,
            gh_user,
            files: Vec::new(),
        };
    }

    let branch = run_cmd(workspace, "git", &["branch", "--show-current"])
        .await
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "main".into());

    let remote_url = run_cmd(workspace, "git", &["remote", "get-url", "origin"])
        .await
        .unwrap_or_default();

    let (ahead, behind) = run_cmd(
        workspace,
        "git",
        &["rev-list", "--left-right", "--count", "HEAD...@{u}"],
    )
    .await
    .ok()
    .and_then(|s| {
        let mut parts = s.split_whitespace();
        let a = parts.next()?.parse::<i32>().ok()?;
        let b = parts.next()?.parse::<i32>().ok()?;
        Some((a, b))
    })
    .unwrap_or((0, 0));

    let porcelain = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(workspace)
        .output()
        .await
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();

    let mut files = Vec::new();
    for line in porcelain.lines() {
        if line.len() < 4 {
            continue;
        }
        let x = line.chars().next().unwrap_or(' ');
        let y = line.chars().nth(1).unwrap_or(' ');
        let rel_path = line[3..].trim().trim_matches('"').to_string();
        let file_name = Path::new(&rel_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&rel_path)
            .to_string();

        let staged = x != ' ' && x != '?';
        let (code, status_kind) = if x == '?' && y == '?' {
            ("U".to_string(), 1)
        } else if x == 'A' || y == 'A' {
            ("A".to_string(), 1)
        } else if x == 'D' || y == 'D' {
            ("D".to_string(), 2)
        } else {
            ("M".to_string(), 0)
        };

        files.push(GitFileStatus {
            rel_path,
            file_name,
            code,
            staged,
            status_kind,
        });
    }

    GitRepoState {
        is_repo: true,
        branch,
        remote_url,
        ahead,
        behind,
        gh_user,
        files,
    }
}

pub async fn init_repo(workspace: &str) -> Result<String, String> {
    run_cmd(workspace, "git", &["init", "-b", "main"]).await
}

pub async fn publish_to_github(workspace: &str, repo_name: &str) -> Result<String, String> {
    let is_repo = run_cmd(workspace, "git", &["rev-parse", "--is-inside-work-tree"])
        .await
        .map(|s| s == "true")
        .unwrap_or(false);
    if !is_repo {
        run_cmd(workspace, "git", &["init", "-b", "main"]).await?;
    }
    if run_cmd(workspace, "git", &["rev-parse", "HEAD"]).await.is_err() {
        let _ = run_cmd(workspace, "git", &["add", "-A"]).await;
        run_cmd(workspace, "git", &["commit", "-m", "Initial commit"]).await?;
    }
    run_cmd(
        workspace,
        "gh",
        &[
            "repo",
            "create",
            repo_name,
            "--private",
            "--source=.",
            "--remote=origin",
            "--push",
        ],
    )
    .await
}

pub async fn clone_repo(url: &str, dest_parent: &str) -> Result<String, String> {
    let trimmed = url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Enter a GitHub repository URL first.".into());
    }
    let repo_name = trimmed
        .rsplit('/')
        .next()
        .unwrap_or("ClonedRepo")
        .trim_end_matches(".git");
    let dest = Path::new(dest_parent).join(repo_name);
    let dest_str = dest.to_string_lossy().to_string();
    let out = Command::new("git")
        .args(["clone", trimmed, &dest_str])
        .output()
        .await
        .map_err(|e| format!("Failed to run git clone: {e}"))?;
    if out.status.success() {
        Ok(dest_str)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub async fn link_remote(workspace: &str, url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err("Enter a remote URL first.".into());
    }
    if run_cmd(workspace, "git", &["remote", "get-url", "origin"])
        .await
        .is_ok()
    {
        run_cmd(workspace, "git", &["remote", "set-url", "origin", trimmed]).await?;
        Ok(format!("Updated origin -> {trimmed}"))
    } else {
        run_cmd(workspace, "git", &["remote", "add", "origin", trimmed]).await?;
        Ok(format!("Linked origin -> {trimmed}"))
    }
}

pub async fn stage_file(workspace: &str, rel_path: &str) -> Result<String, String> {
    run_cmd(workspace, "git", &["add", "--", rel_path]).await
}

pub async fn unstage_file(workspace: &str, rel_path: &str) -> Result<String, String> {
    run_cmd(workspace, "git", &["reset", "HEAD", "--", rel_path]).await
}

pub async fn discard_file(workspace: &str, rel_path: &str) -> Result<String, String> {
    if run_cmd(workspace, "git", &["checkout", "--", rel_path])
        .await
        .is_ok()
    {
        Ok(format!("Discarded changes in {rel_path}"))
    } else {
        run_cmd(workspace, "git", &["clean", "-fd", "--", rel_path]).await
    }
}

pub async fn get_file_diff(workspace: &str, rel_path: &str) -> String {
    if let Ok(d) = run_cmd(workspace, "git", &["diff", "--", rel_path]).await {
        if !d.is_empty() {
            return d;
        }
    }
    if let Ok(d) = run_cmd(workspace, "git", &["diff", "--cached", "--", rel_path]).await {
        if !d.is_empty() {
            return d;
        }
    }
    let full = Path::new(workspace).join(rel_path);
    if let Ok(content) = std::fs::read_to_string(full) {
        let mut out = format!("--- /dev/null\n+++ b/{rel_path}\n");
        for line in content.lines() {
            out.push_str("+ ");
            out.push_str(line);
            out.push('\n');
        }
        return out;
    }
    format!("No diff available for {rel_path}")
}

pub async fn commit_changes(workspace: &str, message: &str) -> Result<String, String> {
    let msg = message.trim();
    if msg.is_empty() {
        return Err("Enter a commit message first.".into());
    }
    let staged = run_cmd(workspace, "git", &["diff", "--cached", "--name-only"])
        .await
        .unwrap_or_default();
    if staged.trim().is_empty() {
        run_cmd(workspace, "git", &["add", "-A"]).await?;
    }
    run_cmd(workspace, "git", &["commit", "-m", msg]).await
}

pub async fn git_push(workspace: &str) -> Result<String, String> {
    match run_cmd(workspace, "git", &["push"]).await {
        Ok(s) => Ok(if s.is_empty() { "Pushed to origin.".into() } else { s }),
        Err(_) => {
            let branch = run_cmd(workspace, "git", &["branch", "--show-current"])
                .await
                .unwrap_or_else(|_| "main".into());
            run_cmd(workspace, "git", &["push", "-u", "origin", &branch]).await
        }
    }
}

pub async fn git_pull(workspace: &str) -> Result<String, String> {
    run_cmd(workspace, "git", &["pull", "--rebase"]).await
}

pub async fn git_sync(workspace: &str) -> Result<String, String> {
    let pull_res = git_pull(workspace).await;
    let push_res = git_push(workspace).await;
    match (pull_res, push_res) {
        (Ok(p1), Ok(p2)) => Ok(format!("Synced: {p1} | {p2}")),
        (Err(e), _) | (_, Err(e)) => Err(e),
    }
}

pub async fn switch_or_create_branch(workspace: &str, branch: &str) -> Result<String, String> {
    let b = branch.trim();
    if b.is_empty() {
        return Err("Enter a branch name.".into());
    }
    if run_cmd(workspace, "git", &["checkout", b]).await.is_ok() {
        Ok(format!("Switched to branch {b}"))
    } else {
        run_cmd(workspace, "git", &["checkout", "-b", b]).await
    }
}

pub fn search_workspace(workspace: &str, query: &str) -> Vec<SearchMatch> {
    let q = query.trim();
    if q.is_empty() || workspace.is_empty() {
        return Vec::new();
    }
    let q_lower = q.to_lowercase();
    let mut results = Vec::new();

    for entry in WalkDir::new(workspace)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            name != ".git" && name != ".build" && name != "target"
        })
        .flatten()
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if !matches!(ext, "swift" | "yml" | "yaml" | "json" | "md") {
            continue;
        }
        if let Ok(content) = std::fs::read_to_string(path) {
            let file_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
                .to_string();
            let file_path = path.to_string_lossy().to_string();
            for (idx, line) in content.lines().enumerate() {
                if line.to_lowercase().contains(&q_lower) {
                    results.push(SearchMatch {
                        file_name: file_name.clone(),
                        file_path: file_path.clone(),
                        line_no: (idx + 1) as i32,
                        preview: line.trim().to_string(),
                    });
                    if results.len() >= 100 {
                        return results;
                    }
                }
            }
        }
    }
    results
}

pub fn replace_in_workspace(workspace: &str, find: &str, replace: &str) -> Result<usize, String> {
    if find.is_empty() || workspace.is_empty() {
        return Err("Find query cannot be empty.".into());
    }
    let mut count = 0usize;
    for entry in WalkDir::new(workspace)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            name != ".git" && name != ".build" && name != "target"
        })
        .flatten()
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if !matches!(ext, "swift" | "yml" | "yaml" | "json" | "md") {
            continue;
        }
        if let Ok(content) = std::fs::read_to_string(path) {
            if content.contains(find) {
                let occurrences = content.matches(find).count();
                let updated = content.replace(find, replace);
                std::fs::write(path, updated).map_err(|e| format!("Write error: {e}"))?;
                count += occurrences;
            }
        }
    }
    Ok(count)
}

pub async fn run_swift_tests(workspace: &str) -> (Vec<TestCaseData>, String) {
    if workspace.is_empty() {
        return (Vec::new(), "Open a SwiftPM project first.".into());
    }
    let out = Command::new("swift")
        .args(["test"])
        .current_dir(workspace)
        .output()
        .await;

    let Ok(out) = out else {
        return (Vec::new(), "Failed to spawn `swift test`.".into());
    };

    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let mut cases = Vec::new();
    for line in combined.lines() {
        if line.contains("Test Case") && (line.contains("passed") || line.contains("failed")) {
            let passed = line.contains("passed");
            let name = line
                .split('\'')
                .nth(1)
                .unwrap_or("TestCase")
                .to_string();
            let duration = line
                .split('(')
                .nth(1)
                .and_then(|s| s.split(')').next())
                .unwrap_or("0.01s")
                .to_string();
            cases.push(TestCaseData {
                name,
                passed,
                duration,
            });
        }
    }
    if cases.is_empty() {
        cases.push(TestCaseData {
            name: if out.status.success() {
                "SwiftPM Test Suite".into()
            } else {
                "No XCTest target / Build check".into()
            },
            passed: out.status.success(),
            duration: "0.10s".into(),
        });
    }
    (cases, combined.trim().to_string())
}

pub async fn collect_runtime_metrics(device_name: &str) -> RuntimeMetrics {
    let sim_running = Command::new("pgrep")
        .args(["-f", "agent-sim"])
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);
    let xtool_running = Command::new("pgrep")
        .args(["-f", "xtool"])
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);

    let ram_usage = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|mem| {
            let mut total_kb = 0u64;
            let mut avail_kb = 0u64;
            for line in mem.lines() {
                if line.starts_with("MemTotal:") {
                    total_kb = line.split_whitespace().nth(1)?.parse().ok()?;
                } else if line.starts_with("MemAvailable:") {
                    avail_kb = line.split_whitespace().nth(1)?.parse().ok()?;
                }
            }
            let used_gb = (total_kb.saturating_sub(avail_kb)) as f64 / 1048576.0;
            let total_gb = total_kb as f64 / 1048576.0;
            Some(format!("{used_gb:.1} / {total_gb:.1} GB"))
        })
        .unwrap_or_else(|| "N/A".into());

    RuntimeMetrics {
        agent_sim_status: if sim_running { "Running (KVM/Vulkan)".into() } else { "Standby".into() },
        xtool_status: if xtool_running { "Building / Active".into() } else { "Ready (v1.24.0)".into() },
        ram_usage,
        active_device: device_name.to_string(),
    }
}

#[derive(Clone, Debug)]
pub struct SplitDiffRow {
    pub left_line_no: String,
    pub left_text: String,
    pub left_kind: i32,  // 0=unchanged, 1=removed, 2=spacer
    pub right_line_no: String,
    pub right_text: String,
    pub right_kind: i32, // 0=unchanged, 1=added, 2=spacer
}

pub fn load_original_for_diff(workspace: &str, file_path: &str) -> (String, String) {
    if !workspace.is_empty() && !file_path.is_empty() {
        let ws = Path::new(workspace);
        let fp = Path::new(file_path);
        if let Ok(rel) = fp.strip_prefix(ws) {
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            let spec = format!("HEAD:{rel_str}");
            if let Ok(out) = std::process::Command::new("git")
                .args(["-C", workspace, "show", &spec])
                .output()
            {
                if out.status.success() {
                    return (
                        "Original (HEAD)".into(),
                        String::from_utf8_lossy(&out.stdout).into_owned(),
                    );
                }
            }
        }
    }
    if !file_path.is_empty() {
        if let Ok(content) = std::fs::read_to_string(file_path) {
            return ("Saved on Disk".into(), content);
        }
    }
    ("Original (Empty)".into(), String::new())
}

pub fn compute_split_diff(original: &str, modified: &str) -> (Vec<SplitDiffRow>, i32, i32) {
    let left: Vec<&str> = if original.is_empty() {
        Vec::new()
    } else {
        original.lines().collect()
    };
    let right: Vec<&str> = if modified.is_empty() {
        Vec::new()
    } else {
        modified.lines().collect()
    };

    let n = left.len();
    let m = right.len();

    #[derive(Clone, Copy)]
    enum Op {
        Eq(usize, usize),
        Del(usize),
        Add(usize),
    }

    let mut ops: Vec<Op> = Vec::new();
    if n.saturating_mul(m) <= 2_000_000 {
        let cols = m + 1;
        let mut dp = vec![0u32; (n + 1) * cols];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                dp[i * cols + j] = if left[i] == right[j] {
                    dp[(i + 1) * cols + (j + 1)] + 1
                } else {
                    dp[(i + 1) * cols + j].max(dp[i * cols + (j + 1)])
                };
            }
        }
        let mut i = 0;
        let mut j = 0;
        while i < n && j < m {
            if left[i] == right[j] {
                ops.push(Op::Eq(i, j));
                i += 1;
                j += 1;
            } else if dp[(i + 1) * cols + j] >= dp[i * cols + (j + 1)] {
                ops.push(Op::Del(i));
                i += 1;
            } else {
                ops.push(Op::Add(j));
                j += 1;
            }
        }
        while i < n {
            ops.push(Op::Del(i));
            i += 1;
        }
        while j < m {
            ops.push(Op::Add(j));
            j += 1;
        }
    } else {
        // Fast fallback for very large files
        let min_len = n.min(m);
        for k in 0..min_len {
            if left[k] == right[k] {
                ops.push(Op::Eq(k, k));
            } else {
                ops.push(Op::Del(k));
                ops.push(Op::Add(k));
            }
        }
        for i in min_len..n {
            ops.push(Op::Del(i));
        }
        for j in min_len..m {
            ops.push(Op::Add(j));
        }
    }

    let mut rows = Vec::with_capacity(ops.len());
    let mut added_count = 0i32;
    let mut removed_count = 0i32;
    let mut dels: Vec<usize> = Vec::new();
    let mut adds: Vec<usize> = Vec::new();

    let flush_hunk = |dels: &mut Vec<usize>,
                      adds: &mut Vec<usize>,
                      rows: &mut Vec<SplitDiffRow>,
                      added_count: &mut i32,
                      removed_count: &mut i32| {
        let count = dels.len().max(adds.len());
        for k in 0..count {
            let (l_no, l_txt, l_kind) = if let Some(&li) = dels.get(k) {
                *removed_count += 1;
                ((li + 1).to_string(), left[li].to_string(), 1)
            } else {
                (String::new(), String::new(), 2)
            };
            let (r_no, r_txt, r_kind) = if let Some(&rj) = adds.get(k) {
                *added_count += 1;
                ((rj + 1).to_string(), right[rj].to_string(), 1)
            } else {
                (String::new(), String::new(), 2)
            };
            rows.push(SplitDiffRow {
                left_line_no: l_no,
                left_text: l_txt,
                left_kind: l_kind,
                right_line_no: r_no,
                right_text: r_txt,
                right_kind: r_kind,
            });
        }
        dels.clear();
        adds.clear();
    };

    for op in ops {
        match op {
            Op::Eq(i, j) => {
                flush_hunk(&mut dels, &mut adds, &mut rows, &mut added_count, &mut removed_count);
                rows.push(SplitDiffRow {
                    left_line_no: (i + 1).to_string(),
                    left_text: left[i].to_string(),
                    left_kind: 0,
                    right_line_no: (j + 1).to_string(),
                    right_text: right[j].to_string(),
                    right_kind: 0,
                });
            }
            Op::Del(i) => dels.push(i),
            Op::Add(j) => adds.push(j),
        }
    }
    flush_hunk(&mut dels, &mut adds, &mut rows, &mut added_count, &mut removed_count);

    (rows, added_count, removed_count)
}
