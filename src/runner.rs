use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command};
use tokio::sync::Mutex;

fn runners_config_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home/kuro".into());
    PathBuf::from(home).join(".config/macstudio/runners.json")
}

pub fn ensure_runners_config() -> BTreeMap<String, String> {
    let path = runners_config_path();
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(parsed) = serde_json::from_str::<BTreeMap<String, String>>(&raw) {
            return parsed;
        }
    }

    let mut defaults = BTreeMap::new();
    defaults.insert("swift".into(), "swift {file}".into());
    defaults.insert("py".into(), "python3 -u {file}".into());
    defaults.insert(
        "cpp".into(),
        "g++ -std=c++20 -O2 -Wall {file} -o /tmp/macstudio_run_cpp && /tmp/macstudio_run_cpp".into(),
    );
    defaults.insert(
        "cc".into(),
        "g++ -std=c++20 -O2 -Wall {file} -o /tmp/macstudio_run_cpp && /tmp/macstudio_run_cpp".into(),
    );
    defaults.insert(
        "c".into(),
        "gcc -O2 -Wall {file} -o /tmp/macstudio_run_c && /tmp/macstudio_run_c".into(),
    );
    defaults.insert(
        "rs".into(),
        "rustc {file} -o /tmp/macstudio_run_rs && /tmp/macstudio_run_rs".into(),
    );
    defaults.insert("js".into(), "bun run {file}".into());
    defaults.insert("ts".into(), "bun run {file}".into());
    defaults.insert("go".into(), "go run {file}".into());
    defaults.insert("java".into(), "java {file}".into());
    defaults.insert("lua".into(), "lua {file}".into());
    defaults.insert("sh".into(), "bash {file}".into());

    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(&defaults) {
        let _ = std::fs::write(&path, json);
    }
    defaults
}

pub fn is_ios_project(workspace: &str) -> bool {
    if workspace.trim().is_empty() {
        return false;
    }
    Path::new(workspace).join("xtool.yml").is_file()
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn has_binary(bin: &str) -> bool {
    std::process::Command::new("sh")
        .args(["-c", &format!("command -v {bin} >/dev/null 2>&1")])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn resolve_run_command(workspace: &str, active_file: &str) -> Result<(String, String), String> {
    let ext = Path::new(active_file)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    // Rust Cargo project takes precedence over standalone rustc
    if ext == "rs" && !workspace.is_empty() && Path::new(workspace).join("Cargo.toml").is_file() {
        return Ok(("Cargo Run (Rust)".into(), "cargo run".into()));
    }

    let runners = ensure_runners_config();
    let template = runners
        .get(&ext)
        .cloned()
        .ok_or_else(|| format!("No runner configured for '.{ext}' in ~/.config/macstudio/runners.json"))?;

    let mut cmd = template.replace("{file}", &shell_quote(active_file));

    // Graceful fallback from bun -> node if bun is not installed
    if (ext == "js" || ext == "ts") && cmd.starts_with("bun ") && !has_binary("bun") {
        cmd = format!("node {}", shell_quote(active_file));
    }

    let label = match ext.as_str() {
        "py" => "Python 3",
        "cpp" | "cc" => "C++20 (g++)",
        "c" => "C (gcc)",
        "rs" => "Rust (rustc)",
        "js" => "JavaScript",
        "ts" => "TypeScript",
        "go" => "Go",
        "java" => "Java",
        "lua" => "Lua",
        "sh" => "Bash",
        "swift" => "Swift",
        _ => "Code Runner",
    };

    Ok((label.into(), cmd))
}

pub struct ActiveRunner {
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    pid: Arc<Mutex<Option<u32>>>,
}

impl ActiveRunner {
    pub fn new() -> Self {
        Self {
            stdin: Arc::new(Mutex::new(None)),
            pid: Arc::new(Mutex::new(None)),
        }
    }

    pub fn is_running_sync(&self) -> bool {
        self.pid.try_lock().map(|g| g.is_some()).unwrap_or(false)
    }

    pub async fn send_stdin(&self, line: &str) -> Result<(), String> {
        let mut guard = self.stdin.lock().await;
        let stdin = guard
            .as_mut()
            .ok_or_else(|| "No running program accepting stdin.".to_string())?;
        let data = format!("{line}\n");
        stdin
            .write_all(data.as_bytes())
            .await
            .map_err(|e| format!("Failed writing stdin: {e}"))?;
        stdin.flush().await.map_err(|e| e.to_string())?;
        Ok(())
    }

    pub async fn stop(&self) {
        if let Some(pid) = self.pid.lock().await.take() {
            let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).status().await;
        }
        *self.stdin.lock().await = None;
    }

    pub async fn run_command<F, D>(
        &self,
        workspace: String,
        shell_cmd: String,
        on_line: F,
        on_done: D,
    ) where
        F: Fn(String, bool) + Send + Sync + 'static,
        D: Fn(bool, i32) + Send + Sync + 'static,
    {
        self.stop().await;

        let mut cmd = Command::new("bash");
        cmd.args(["-lc", &shell_cmd])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if !workspace.is_empty() && Path::new(&workspace).is_dir() {
            cmd.current_dir(&workspace);
        }

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                on_line(format!("Failed to start runner: {e}"), true);
                on_done(false, -1);
                return;
            }
        };

        *self.pid.lock().await = child.id();
        *self.stdin.lock().await = child.stdin.take();

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let on_line = Arc::new(on_line);

        let ol1 = Arc::clone(&on_line);
        let t_out = tokio::spawn(async move {
            if let Some(s) = stdout {
                let mut lines = BufReader::new(s).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    ol1(line, false);
                }
            }
        });

        let ol2 = Arc::clone(&on_line);
        let t_err = tokio::spawn(async move {
            if let Some(s) = stderr {
                let mut lines = BufReader::new(s).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    ol2(line, true);
                }
            }
        });

        let status = child.wait().await;
        let _ = t_out.await;
        let _ = t_err.await;

        *self.pid.lock().await = None;
        *self.stdin.lock().await = None;

        match status {
            Ok(s) => on_done(s.success(), s.code().unwrap_or(-1)),
            Err(_) => on_done(false, -1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_run_command;

    #[test]
    fn test_resolve_multi_language_runners() {
        let (lbl_py, cmd_py) = resolve_run_command("/tmp", "/tmp/hello.py").unwrap();
        assert_eq!(lbl_py, "Python 3");
        assert!(cmd_py.contains("python3"));

        let (lbl_cpp, cmd_cpp) = resolve_run_command("/tmp", "/tmp/hello.cpp").unwrap();
        assert_eq!(lbl_cpp, "C++20 (g++)");
        assert!(cmd_cpp.contains("g++"));

        let (lbl_sw, cmd_sw) = resolve_run_command("/tmp", "/tmp/hello.swift").unwrap();
        assert_eq!(lbl_sw, "Swift");
        assert!(cmd_sw.contains("swift "));
    }
}
