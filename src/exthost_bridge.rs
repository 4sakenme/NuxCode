use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command};
use tokio::sync::Mutex;

pub struct ExtHostBridge {
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    webview_url: Arc<Mutex<String>>,
}

impl ExtHostBridge {
    pub fn new() -> Self {
        Self {
            stdin: Arc::new(Mutex::new(None)),
            webview_url: Arc::new(Mutex::new(String::new())),
        }
    }

    pub async fn get_webview_url(&self) -> String {
        self.webview_url.lock().await.clone()
    }

    pub fn find_antigravity_extension() -> Option<(String, PathBuf)> {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/home/kuro".into());
        let roots = [
            crate::settings::config_dir().join("extensions"),
            PathBuf::from(&home).join(".vscode/extensions"),
        ];
        for root in &roots {
            let Ok(rd) = std::fs::read_dir(root) else {
                continue;
            };
            for entry in rd.flatten() {
                let p = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();
                if p.is_dir() && name.to_lowercase().contains("antigravity") && p.join("package.json").is_file() {
                    return Some((name, p));
                }
            }
        }
        None
    }

    fn resolve_host_script() -> Option<PathBuf> {
        let candidates = [
            PathBuf::from("/home/kuro/Projects/MacStudio/exthost/host.cjs"),
            PathBuf::from("/home/kuro/Documents/NuxCode/exthost/host.cjs"),
            crate::settings::config_dir().join("exthost/host.cjs"),
        ];
        candidates.into_iter().find(|p| p.is_file())
    }

    pub async fn start_and_activate_antigravity<F>(&self, workspace: String, on_event: F) -> Result<String, String>
    where
        F: Fn(String) + Send + Sync + 'static,
    {
        let script = Self::resolve_host_script()
            .ok_or_else(|| "exthost/host.cjs not found.".to_string())?;

        // Prefer bun if installed, fall back to node
        let runtime = if std::process::Command::new("sh")
            .args(["-c", "command -v bun >/dev/null 2>&1"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
        {
            "bun"
        } else {
            "node"
        };

        let mut cmd = Command::new(runtime);
        cmd.arg(&script)
            .env("NUXCODE_WORKSPACE", &workspace)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn {runtime} extension host: {e}"))?;

        let mut stdin = child.stdin.take().ok_or("No stdin")?;
        let stdout = child.stdout.take().ok_or("No stdout")?;
        let stderr = child.stderr.take();

        let ext_found = Self::find_antigravity_extension();
        if let Some((ref ext_name, ref ext_path)) = ext_found {
            let req = serde_json::json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "activateExtension",
                "params": { "dir": ext_path.to_string_lossy() }
            });
            let line = format!("{req}\n");
            let _ = stdin.write_all(line.as_bytes()).await;
            let _ = stdin.flush().await;
            on_event(format!("Activating {ext_name} via {runtime} Extension Host..."));
        } else {
            on_event("Antigravity extension not found in ~/.vscode/extensions or ~/.config/nuxcode/extensions".into());
        }

        *self.stdin.lock().await = Some(stdin);

        let wv_url_ref = Arc::clone(&self.webview_url);
        let on_ev = Arc::new(on_event);
        let on_ev2 = Arc::clone(&on_ev);

        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) {
                    if let Some(method) = v.get("method").and_then(|m| m.as_str()) {
                        if method == "exthost/ready" || method == "exthost/webviewReady" {
                            if let Some(url) = v
                                .get("params")
                                .and_then(|p| p.get("webviewUrl").or_else(|| p.get("url")))
                                .and_then(|u| u.as_str())
                            {
                                *wv_url_ref.lock().await = url.to_string();
                                on_ev(format!("Antigravity Webview Bridge live at {url}"));
                                let html_bytes = v
                                    .get("params")
                                    .and_then(|p| p.get("htmlBytes"))
                                    .and_then(|b| b.as_u64())
                                    .unwrap_or(0);
                                if method == "exthost/webviewReady" && html_bytes > 500 {
                                    on_ev(format!("__NUXCODE_WEBVIEW_READY__|{url}"));
                                }
                            }
                        } else if method == "exthost/hubReady" {
                            if let Some(url) = v
                                .get("params")
                                .and_then(|p| p.get("url").or_else(|| p.get("webviewUrl")))
                                .and_then(|u| u.as_str())
                            {
                                on_ev(format!("✓ Antigravity Live Hub ready: {url}"));
                            }
                        } else if method == "exthost/openExternal" {
                            if let Some(url) = v.get("params").and_then(|p| p.get("url")).and_then(|u| u.as_str()) {
                                let _ = std::process::Command::new("xdg-open").arg(url).spawn();
                                on_ev(format!("Opened external login/URL in browser: {url}"));
                            }
                        } else if method == "exthost/log" {
                            if let Some(msg) = v.get("params").and_then(|p| p.get("message")).and_then(|m| m.as_str()) {
                                on_ev(msg.to_string());
                            }
                        }
                    } else if let Some(res) = v.get("result") {
                        if let Some(id) = res.get("id").and_then(|s| s.as_str()) {
                            let ok = res.get("ok").and_then(|b| b.as_bool()).unwrap_or(false);
                            let cmds = res.get("commands").and_then(|c| c.as_u64()).unwrap_or(0);
                            if ok {
                                on_ev(format!("✓ Loaded {id} ({cmds} commands registered)"));
                            } else if let Some(err) = res.get("error").and_then(|e| e.as_str()) {
                                on_ev(format!("ExtHost note ({id}): {err}"));
                            }
                        }
                    }
                }
            }
            let _ = child.wait().await;
        });

        if let Some(se) = stderr {
            tokio::spawn(async move {
                let mut lines = BufReader::new(se).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    if !l.trim().is_empty() {
                        on_ev2(format!("[exthost] {l}"));
                    }
                }
            });
        }

        let summary = match ext_found {
            Some((name, _)) => format!("Connected: {name} ({runtime})"),
            None => format!("ExtHost Ready ({runtime})"),
        };
        Ok(summary)
    }

    pub async fn send_message(&self, msg: &str) {
        if let Some(stdin) = self.stdin.lock().await.as_mut() {
            let req = serde_json::json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "postToWebview",
                "params": { "msg": { "type": "userMessage", "text": msg } }
            });
            let _ = stdin.write_all(format!("{req}\n").as_bytes()).await;
            let _ = stdin.flush().await;
        }
    }

    pub fn write_dock_state(ai_width: i32, ag_height: i32, visible: bool) {
        let payload = serde_json::json!({
            "ai_width": ai_width,
            "ag_height": ag_height,
            "visible": visible,
        });
        let _ = std::fs::write("/tmp/nuxcode_ag_dock.json", payload.to_string());
    }

    pub fn open_docked_webview(url: &str, ai_width: i32, ag_height: i32) {
        Self::write_dock_state(ai_width, ag_height, true);
        let candidates = [
            PathBuf::from("/home/kuro/Projects/MacStudio/scripts/webview_pane.py"),
            PathBuf::from("/home/kuro/Documents/NuxCode/scripts/webview_pane.py"),
            crate::settings::config_dir().join("scripts/webview_pane.py"),
        ];
        if let Some(script) = candidates.into_iter().find(|p| p.is_file()) {
            if std::process::Command::new("python3")
                .arg(&script)
                .arg(url)
                .arg("--dock")
                .arg(ai_width.to_string())
                .arg(ag_height.to_string())
                .spawn()
                .is_ok()
            {
                return;
            }
        }
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }

    pub fn open_webkit_webview(url: &str) {
        let candidates = [
            PathBuf::from("/home/kuro/Projects/MacStudio/scripts/webview_pane.py"),
            PathBuf::from("/home/kuro/Documents/NuxCode/scripts/webview_pane.py"),
            crate::settings::config_dir().join("scripts/webview_pane.py"),
        ];
        if let Some(script) = candidates.into_iter().find(|p| p.is_file()) {
            if std::process::Command::new("python3")
                .arg(&script)
                .arg(url)
                .spawn()
                .is_ok()
            {
                return;
            }
        }
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }

    pub async fn trigger_google_login<F>(on_event: F)
    where
        F: Fn(String) + Send + Sync + 'static,
    {
        let agy_bin = [
            "/home/kuro/.gemini/bin/agy",
            "agy",
        ]
        .into_iter()
        .find(|b| {
            b.starts_with('/') && std::path::Path::new(b).is_file()
                || std::process::Command::new("sh")
                    .args(["-c", &format!("command -v {b} >/dev/null 2>&1")])
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false)
        });

        let Some(bin) = agy_bin else {
            let _ = std::process::Command::new("xdg-open")
                .arg("https://accounts.google.com")
                .spawn();
            on_event("Opened Google Sign-In in browser (agy CLI not found).".into());
            return;
        };

        let mut opened_url = false;
        if let Ok(mut child) = Command::new(bin)
            .args(["usage"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            if let Some(stdout) = child.stdout.take() {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Some(idx) = line.find("https://") {
                        let url: String = line[idx..]
                            .chars()
                            .take_while(|c| !c.is_whitespace() && *c != '"' && *c != '\'' && *c != ')')
                            .collect();
                        if !url.is_empty() {
                            let _ = std::process::Command::new("xdg-open").arg(&url).spawn();
                            opened_url = true;
                        }
                    }
                    if !line.trim().is_empty() {
                        on_event(line);
                    }
                }
            }
            let _ = child.wait().await;
        }

        if !opened_url {
            let _ = std::process::Command::new("xdg-open")
                .arg("https://accounts.google.com")
                .spawn();
            on_event("Opened Google Sign-In popup in your web browser.".into());
        }
    }
}
