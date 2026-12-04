use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command};
use tokio::sync::Mutex;

#[derive(Debug, Clone)]
pub struct XtoolAuthInfo {
    pub logged_in: bool,
    pub auth_output: String,
    pub sdk_status: String,
}

pub struct AuthSession {
    stdin: Arc<Mutex<Option<ChildStdin>>>,
}

impl AuthSession {
    pub fn new() -> Self {
        Self {
            stdin: Arc::new(Mutex::new(None)),
        }
    }

    pub async fn submit_2fa_code(&self, code: &str) -> Result<(), String> {
        let mut guard = self.stdin.lock().await;
        let stdin = guard
            .as_mut()
            .ok_or_else(|| "No active Apple ID login session waiting for a 2FA code.".to_string())?;
        let line = format!("{}\n", code.trim());
        stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| format!("Failed to send 2FA code: {e}"))?;
        stdin.flush().await.map_err(|e| e.to_string())?;
        Ok(())
    }

    pub async fn start_login<F, D>(
        &self,
        username: String,
        password: String,
        mode: String,
        on_line: F,
        on_done: D,
    ) where
        F: Fn(String, bool) + Send + Sync + 'static,
        D: Fn(bool, String) + Send + Sync + 'static,
    {
        let mut cmd = Command::new("xtool");
        cmd.args([
            "auth",
            "login",
            "--mode",
            &mode,
            "--username",
            &username,
            "--password",
            &password,
        ])
        // Piped stdin avoids SwiftNIO epoll_ctl EPERM on /dev/null
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                on_done(false, format!("Failed to launch xtool: {e}"));
                return;
            }
        };

        *self.stdin.lock().await = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let on_line = Arc::new(on_line);

        let ol1 = Arc::clone(&on_line);
        let t_out = tokio::spawn(async move {
            let mut acc = Vec::new();
            if let Some(s) = stdout {
                let mut lines = BufReader::new(s).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let lower = line.to_lowercase();
                    let needs_2fa = lower.contains("code")
                        || lower.contains("2fa")
                        || lower.contains("verification")
                        || lower.contains("trusted")
                        || lower.contains("digits");
                    ol1(line.clone(), needs_2fa);
                    acc.push(line);
                }
            }
            acc
        });

        let ol2 = Arc::clone(&on_line);
        let t_err = tokio::spawn(async move {
            let mut acc = Vec::new();
            if let Some(s) = stderr {
                let mut lines = BufReader::new(s).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let lower = line.to_lowercase();
                    let needs_2fa = lower.contains("code")
                        || lower.contains("2fa")
                        || lower.contains("verification")
                        || lower.contains("trusted")
                        || lower.contains("digits");
                    ol2(line.clone(), needs_2fa);
                    acc.push(line);
                }
            }
            acc
        });

        let status = child.wait().await;
        *self.stdin.lock().await = None;

        let out_lines = t_out.await.unwrap_or_default();
        let err_lines = t_err.await.unwrap_or_default();
        let combined = [out_lines, err_lines].concat().join("\n").trim().to_string();

        match status {
            Ok(s) if s.success() => {
                let msg = if combined.is_empty() {
                    "Signed in to Apple Developer Services.".into()
                } else {
                    combined
                };
                on_done(true, msg);
            }
            Ok(s) => {
                let msg = if combined.is_empty() {
                    format!("xtool auth login exited with {s}")
                } else {
                    combined
                };
                on_done(false, msg);
            }
            Err(e) => on_done(false, format!("Wait error: {e}")),
        }
    }
}

pub async fn xtool_auth_status() -> XtoolAuthInfo {
    let auth_out = Command::new("xtool")
        .args(["auth", "status"])
        .stdin(Stdio::piped())
        .output()
        .await;
    let auth_text = match auth_out {
        Ok(o) => format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
        .trim()
        .to_string(),
        Err(e) => format!("xtool not found: {e}"),
    };

    let sdk_out = Command::new("xtool")
        .args(["sdk", "status"])
        .stdin(Stdio::piped())
        .output()
        .await;
    let sdk_text = match sdk_out {
        Ok(o) => format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
        .trim()
        .to_string(),
        Err(e) => format!("xtool sdk error: {e}"),
    };

    let lower = auth_text.to_lowercase();
    let logged_in = !lower.contains("logged out") && !lower.contains("not found");

    XtoolAuthInfo {
        logged_in,
        auth_output: if auth_text.is_empty() {
            "Logged out".into()
        } else {
            auth_text
        },
        sdk_status: if sdk_text.is_empty() {
            "Not installed".into()
        } else {
            sdk_text
        },
    }
}

pub async fn xtool_auth_logout() -> String {
    match Command::new("xtool")
        .args(["auth", "logout"])
        .stdin(Stdio::piped())
        .output()
        .await
    {
        Ok(o) => format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
        .trim()
        .to_string(),
        Err(e) => format!("Failed to run xtool auth logout: {e}"),
    }
}

pub async fn xtool_sdk_install(path: String) -> String {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home/kuro".into());
    let tmp_dir = format!("{home}/.xtool/tmp");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let _ = std::fs::remove_dir_all(format!("{home}/.swiftpm/swift-sdks/darwin.artifactbundle.tmp"));
    match Command::new("xtool")
        .args(["sdk", "install", &path])
        .env("TMPDIR", &tmp_dir)
        .stdin(Stdio::piped())
        .output()
        .await
    {
        Ok(o) => format!(
            "{}\n{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
        .trim()
        .to_string(),
        Err(e) => format!("Failed to run xtool sdk install: {e}"),
    }
}

pub fn mask_account_identifier(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let (local, domain) = match trimmed.find('@') {
        Some(idx) => (&trimmed[..idx], Some(&trimmed[idx..])),
        None => (trimmed, None),
    };

    let chars: Vec<char> = local.chars().collect();
    let len = chars.len();
    let masked_local = if len == 0 {
        String::new()
    } else if len <= 2 {
        "*".repeat(len)
    } else if len <= 5 {
        let keep = (len / 2).max(1);
        let head: String = chars[..keep].iter().collect();
        format!("{}{}", head, "*".repeat(len - keep))
    } else if len <= 8 {
        let keep_head = 3.min(len - 2);
        let head: String = chars[..keep_head].iter().collect();
        let tail: String = chars[len - 2..].iter().collect();
        format!("{}{}{}", head, "*".repeat(len - keep_head - 2), tail)
    } else {
        let head: String = chars[..5].iter().collect();
        let tail: String = chars[len - 2..].iter().collect();
        let mid = &chars[5..len - 2];
        let masked_mid = if mid.len() >= 5 {
            format!("*{}{}***", mid[1], mid[3])
        } else {
            "*".repeat(mid.len())
        };
        format!("{head}{masked_mid}{tail}")
    };

    match domain {
        Some(dom) => format!("{masked_local}{dom}"),
        None => masked_local,
    }
}

pub fn mask_auth_output(auth_output: &str) -> String {
    auth_output
        .lines()
        .map(|line| {
            let lower = line.to_lowercase();
            if let Some(pos) = lower.find("apple id:") {
                let prefix_end = pos + "apple id:".len();
                let prefix = &line[..prefix_end];
                let remainder = line[prefix_end..].trim();
                if remainder.is_empty() {
                    line.to_string()
                } else {
                    format!("{prefix} {}", mask_account_identifier(remainder))
                }
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::{mask_account_identifier, mask_auth_output};

    #[test]
    fn test_mask_account_identifier() {
        assert_eq!(
            mask_account_identifier("trinhphuc5112002@gmail.com"),
            "trinh*hc***02@gmail.com"
        );
        assert_eq!(mask_account_identifier("user@icloud.com"), "us**@icloud.com");
        assert_eq!(mask_account_identifier("trinhphuc5112002"), "trinh*hc***02");
        assert_eq!(
            mask_auth_output("- Apple ID: trinhphuc5112002@gmail.com\n- Team ID: ABC"),
            "- Apple ID: trinh*hc***02@gmail.com\n- Team ID: ABC"
        );
    }
}
