use tokio::process::Command;

pub async fn call_tool(tool: String, arg: String) -> String {
    let args: Vec<&str> = match tool.as_str() {
        "snapshot" => vec!["snapshot"],
        "screenshot" => vec!["screenshot", "-o", "/tmp/macstudio_mcp_snap.png"],
        "tap" => {
            if arg.is_empty() {
                vec!["tap", "200", "420"]
            } else {
                vec!["tap", arg.as_str()]
            }
        }
        "type" => vec!["type", arg.as_str()],
        other => vec![other],
    };

    match Command::new("agent-sim").args(&args).output().await {
        Ok(o) => {
            let txt = format!(
                "{}\n{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            )
            .trim()
            .to_string();
            if txt.is_empty() {
                format!("agent-sim {tool} completed.")
            } else {
                txt
            }
        }
        Err(e) => format!("agent-sim error: {e}"),
    }
}
