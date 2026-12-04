use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::process::Command;

pub fn run_stdio_mcp_server() {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());

    for line in stdin.lock().lines().map_while(Result::ok) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };

        let id = req.get("id").cloned();
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");

        let resp = match method {
            "initialize" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "nuxcode-mcp", "version": "0.6.0" }
                }
            })),
            "notifications/initialized" => None,
            "tools/list" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tool_definitions() }
            })),
            "tools/call" => {
                let params = req.get("params").cloned().unwrap_or(json!({}));
                let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                let text = execute_tool(name, &args);
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": text }]
                    }
                }))
            }
            _ => id.map(|i| {
                json!({
                    "jsonrpc": "2.0",
                    "id": i,
                    "error": { "code": -32601, "message": format!("Unknown method: {method}") }
                })
            }),
        };

        if let Some(r) = resp {
            let _ = serde_json::to_writer(&mut out, &r);
            let _ = out.write_all(b"\n");
            let _ = out.flush();
        }
    }
}

fn tool_definitions() -> Value {
    json!([
        { "name": "list_project_files", "description": "List SwiftPM files in a workspace directory", "inputSchema": { "type": "object", "properties": { "workspace": { "type": "string" } }, "required": ["workspace"] } },
        { "name": "read_file", "description": "Read a Swift or config file from disk", "inputSchema": { "type": "object", "properties": { "path": { "type": "string" } }, "required": ["path"] } },
        { "name": "write_file", "description": "Write or update a Swift file on disk", "inputSchema": { "type": "object", "properties": { "path": { "type": "string" }, "content": { "type": "string" } }, "required": ["path", "content"] } },
        { "name": "xtool_build", "description": "Build a SwiftPM iOS project using xtool", "inputSchema": { "type": "object", "properties": { "workspace": { "type": "string" } }, "required": ["workspace"] } },
        { "name": "sim_boot", "description": "Boot the real iOS Simulator via agent-sim up", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "sim_snapshot", "description": "Read the iOS Simulator accessibility tree", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "sim_screenshot", "description": "Capture the iOS Simulator screen to a PNG path", "inputSchema": { "type": "object", "properties": { "output": { "type": "string" } } } },
        { "name": "sim_tap", "description": "Tap coordinates (x, y) on the iOS Simulator", "inputSchema": { "type": "object", "properties": { "x": { "type": "integer" }, "y": { "type": "integer" } }, "required": ["x", "y"] } },
        { "name": "sim_type", "description": "Type text into the focused iOS Simulator field", "inputSchema": { "type": "object", "properties": { "text": { "type": "string" } }, "required": ["text"] } },
        { "name": "get_swiftui_skill", "description": "Get curated SwiftUI Liquid Glass, @Observable, and iOS 18+/26 architecture patterns", "inputSchema": { "type": "object", "properties": { "topic": { "type": "string" } } } },
        { "name": "skills_list", "description": "List all enabled NuxCode skills (user ~/.config/nuxcode/skills and project .nuxcode/skills)", "inputSchema": { "type": "object", "properties": { "workspace": { "type": "string" } } } },
        { "name": "skills_read", "description": "Read the full SKILL.md content and helper files of an enabled NuxCode skill", "inputSchema": { "type": "object", "properties": { "name": { "type": "string" }, "workspace": { "type": "string" } }, "required": ["name"] } }
    ])
}

fn execute_tool(name: &str, args: &Value) -> String {
    match name {
        "list_project_files" => {
            let ws = args.get("workspace").and_then(|v| v.as_str()).unwrap_or("/tmp/HelloWorldMacStudio");
            let list = crate::workspace::list_workspace_files(ws);
            list.into_iter().map(|f| f.rel_path).collect::<Vec<_>>().join("\n")
        }
        "read_file" => {
            let p = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
            std::fs::read_to_string(p).unwrap_or_else(|e| format!("Error: {e}"))
        }
        "write_file" => {
            let p = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let c = args.get("content").and_then(|v| v.as_str()).unwrap_or("");
            match std::fs::write(p, c) {
                Ok(_) => format!("Wrote {p}"),
                Err(e) => format!("Error: {e}"),
            }
        }
        "xtool_build" => {
            let ws = args.get("workspace").and_then(|v| v.as_str()).unwrap_or("/tmp/HelloWorldMacStudio");
            run_cmd("xtool", &["dev", "build"], Some(ws))
        }
        "sim_boot" => run_cmd("agent-sim", &["up"], None),
        "sim_snapshot" => run_cmd("agent-sim", &["snapshot"], None),
        "sim_screenshot" => {
            let out = args.get("output").and_then(|v| v.as_str()).unwrap_or("/tmp/macstudio_mcp_sim.png");
            run_cmd("agent-sim", &["screenshot", "-o", out], None)
        }
        "sim_tap" => {
            let x = args.get("x").and_then(|v| v.as_i64()).unwrap_or(200).to_string();
            let y = args.get("y").and_then(|v| v.as_i64()).unwrap_or(420).to_string();
            run_cmd("agent-sim", &["tap", &x, &y], None)
        }
        "sim_type" => {
            let txt = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
            run_cmd("agent-sim", &["type", txt], None)
        }
        "get_swiftui_skill" => {
            let topic = args.get("topic").and_then(|v| v.as_str()).unwrap_or("liquid-glass");
            format!(
                "SwiftUI Skill ({topic}):\n\
                 1. Use `@Observable final class` for state models (avoid legacy `ObservableObject` unless targeting < iOS 17).\n\
                 2. Liquid Glass surfaces: `.background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 20))` + `.overlay(RoundedRectangle(cornerRadius: 20).stroke(.white.opacity(0.28), lineWidth: 1))`.\n\
                 3. Navigation: `NavigationStack` with typed `NavigationPath` and `.navigationDestination(for:)`.\n\
                 4. Cross-platform Linux SwiftPM: keep `Package.swift` with `.library` + `xtool.yml` bundleID and build via `xtool dev`."
            )
        }
        "skills_list" => {
            let ws = args.get("workspace").and_then(|v| v.as_str()).unwrap_or("");
            let enabled: Vec<Value> = crate::skills::list_skills(ws, 0)
                .into_iter()
                .filter(|s| s.enabled)
                .map(|s| {
                    json!({
                        "slug": s.slug,
                        "name": s.name,
                        "description": s.description,
                        "scope": s.scope
                    })
                })
                .collect();
            serde_json::to_string_pretty(&enabled).unwrap_or_else(|_| "[]".into())
        }
        "skills_read" => {
            let skill_name = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let ws = args.get("workspace").and_then(|v| v.as_str()).unwrap_or("");
            crate::skills::read_enabled_skill(ws, skill_name).unwrap_or_else(|e| format!("Error: {e}"))
        }
        _ => format!("Unknown tool: {name}"),
    }
}

fn run_cmd(bin: &str, args: &[&str], cwd: Option<&str>) -> String {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    match cmd.output() {
        Ok(o) => format!(
            "{}\n{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
        .trim()
        .to_string(),
        Err(e) => format!("Failed to run {bin}: {e}"),
    }
}
