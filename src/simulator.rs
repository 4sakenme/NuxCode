use std::path::PathBuf;
use tokio::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SimRuntimeState {
    Checking,
    NeedsSetup(String),
    SettingUp,
    Booting,
    Running,
    Error(String),
}

fn x86sim_runtime_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home/kuro".into());
    PathBuf::from(home).join(".local/share/x86sim")
}

fn agent_sim_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home/kuro".into());
    PathBuf::from(home).join(".local/share/agent-sim")
}

pub async fn check_runtime_status() -> SimRuntimeState {
    if let Ok(st) = Command::new("agent-sim").arg("status").output().await {
        let out = String::from_utf8_lossy(&st.stdout).to_lowercase();
        if out.contains("running") {
            return SimRuntimeState::Running;
        }
    }

    let runtime_exists = x86sim_runtime_dir().exists()
        && std::fs::read_dir(x86sim_runtime_dir())
            .map(|mut d| d.next().is_some())
            .unwrap_or(false);
    let x86sim_exists = std::fs::read_dir(agent_sim_dir())
        .map(|entries| {
            entries.flatten().any(|e| {
                e.file_name().to_string_lossy().starts_with("x86sim-")
            })
        })
        .unwrap_or(false);

    if !runtime_exists || !x86sim_exists {
        return SimRuntimeState::NeedsSetup(
            "Apple iOS runtime (~8 GB) & x86Sim are not provisioned yet.".into(),
        );
    }

    match Command::new("agent-sim").arg("doctor").output().await {
        Ok(o) if o.status.success() => SimRuntimeState::Booting,
        Ok(o) => {
            let txt = String::from_utf8_lossy(&o.stdout).to_string();
            if txt.contains("FAIL") {
                SimRuntimeState::NeedsSetup(txt)
            } else {
                SimRuntimeState::Booting
            }
        }
        Err(e) => SimRuntimeState::Error(format!("agent-sim not found: {e}")),
    }
}

pub async fn boot_simulator() -> Result<String, String> {
    let mut cmd = Command::new("agent-sim");
    cmd.arg("up").env("AGENT_SIM_HOST_MEMORY", "3584");
    if std::path::Path::new("/usr/share/vulkan/icd.d/intel_icd.json").exists() {
        cmd.env("VK_ICD_FILENAMES", "/usr/share/vulkan/icd.d/intel_icd.json");
    }
    let out = cmd
        .output()
        .await
        .map_err(|e| format!("Failed to run agent-sim up: {e}"))?;
    let txt = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
    .trim()
    .to_string();
    if out.status.success() {
        Ok(txt)
    } else {
        Err(txt)
    }
}

pub async fn run_setup_with_consent() -> Result<String, String> {
    let script = "AGENT_SIM_HOST_MEMORY=0 agent-sim setup --fidelity compact; echo ''; echo 'Press Enter to close...'; read -r";
    for term in ["kitty", "konsole", "alacritty", "xterm"] {
        let mut cmd = Command::new(term);
        match term {
            "kitty" | "alacritty" => {
                cmd.args(["bash", "-lc", script]);
            }
            "konsole" | "xterm" => {
                cmd.args(["-e", "bash", "-lc", script]);
            }
            _ => {}
        }
        if let Ok(mut child) = cmd.spawn() {
            let status = child.wait().await.map_err(|e| e.to_string())?;
            return if status.success() {
                Ok("agent-sim setup finished.".into())
            } else {
                Err(format!("Setup terminal exited with {status}"))
            };
        }
    }
    Err("No terminal emulator found. Run `AGENT_SIM_HOST_MEMORY=0 agent-sim setup --fidelity compact` in terminal.".into())
}

pub async fn capture_frame() -> Result<Vec<u8>, String> {
    let tmp = "/dev/shm/macstudio_sim_live.png";
    let out = Command::new("agent-sim")
        .args(["screenshot", "-o", tmp])
        .output()
        .await
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    tokio::fs::read(tmp).await.map_err(|e| e.to_string())
}

pub async fn tap(x: i32, y: i32) -> Result<String, String> {
    let out = Command::new("agent-sim")
        .args(["tap", &x.to_string(), &y.to_string()])
        .output()
        .await
        .map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub async fn swipe(x1: i32, y1: i32, x2: i32, y2: i32, ms: i32) -> Result<String, String> {
    let out = Command::new("agent-sim")
        .args([
            "swipe",
            &x1.to_string(),
            &y1.to_string(),
            &x2.to_string(),
            &y2.to_string(),
            "--ms",
            &ms.to_string(),
        ])
        .output()
        .await
        .map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub async fn press_home() -> Result<String, String> {
    let out = Command::new("agent-sim")
        .args(["press", "home"])
        .output()
        .await
        .map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub async fn set_appearance(dark: bool) -> Result<String, String> {
    let mode = if dark { "dark" } else { "light" };
    let out = Command::new("agent-sim")
        .args(["appearance", mode])
        .output()
        .await
        .map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub async fn install_and_launch(artifact: &str, bundle_id: &str) -> Result<String, String> {
    let ins = Command::new("agent-sim")
        .args(["install", artifact])
        .output()
        .await
        .map_err(|e| e.to_string())?;
    if !ins.status.success() {
        return Err(String::from_utf8_lossy(&ins.stderr).trim().to_string());
    }
    let lch = Command::new("agent-sim")
        .args(["launch", bundle_id])
        .output()
        .await
        .map_err(|e| e.to_string())?;
    if !lch.status.success() {
        return Err(String::from_utf8_lossy(&lch.stderr).trim().to_string());
    }
    Ok(format!("Launched {bundle_id} on agent-sim"))
}

pub async fn stop_simulator() {
    // Gracefully stop the iOS simulator VM so non-iOS workspaces stay lightweight
    let stopped = Command::new("agent-sim")
        .args(["stop"])
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !stopped {
        let _ = Command::new("systemctl")
            .args(["--user", "stop", "agent-sim-phone-p"])
            .output()
            .await;
    }
}
