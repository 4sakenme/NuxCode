use tokio::process::Command;

#[derive(Debug, Clone)]
pub struct BuildResult {
    pub success: bool,
    pub log: String,
    pub artifact_path: Option<String>,
}

pub async fn run_xtool_build(workspace: String) -> BuildResult {
    let out = Command::new("xtool")
        .args(["dev", "build"])
        .current_dir(&workspace)
        .output()
        .await;

    match out {
        Ok(o) => {
            let raw_log = format!(
                "{}\n{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
            let log = raw_log
                .lines()
                .filter(|l| !l.contains("libxml2.so.2: no version information available"))
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_string();

            let artifact = find_built_app(&workspace);
            BuildResult {
                success: o.status.success(),
                log,
                artifact_path: artifact,
            }
        }
        Err(e) => BuildResult {
            success: false,
            log: format!("Failed to launch xtool: {e}"),
            artifact_path: None,
        },
    }
}

fn find_built_app(workspace: &str) -> Option<String> {
    for entry in walkdir::WalkDir::new(workspace).max_depth(5).into_iter().flatten() {
        let p = entry.path();
        if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
            if ext == "ipa" || ext == "app" {
                return Some(p.to_string_lossy().to_string());
            }
        }
    }
    None
}

pub async fn run_build_and_export(workspace: String, active_file: String) -> Result<String, String> {
    let exports_dir = std::path::Path::new(&workspace).join("Exports");
    std::fs::create_dir_all(&exports_dir).map_err(|e| e.to_string())?;

    if crate::runner::is_ios_project(&workspace) {
        let res = run_xtool_build(workspace.clone()).await;
        if !res.success {
            return Err(res.log);
        }
        if let Some(art) = res.artifact_path {
            let src = std::path::Path::new(&art);
            let name = src.file_name().and_then(|n| n.to_str()).unwrap_or("App.ipa");
            let dst = exports_dir.join(name);
            let _ = std::fs::copy(src, &dst);
        }
    } else if std::path::Path::new(&workspace).join("Cargo.toml").is_file() {
        let out = Command::new("cargo")
            .args(["build", "--release"])
            .current_dir(&workspace)
            .output()
            .await
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        let rel_dir = std::path::Path::new(&workspace).join("target/release");
        if let Ok(rd) = std::fs::read_dir(&rel_dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_file() && p.extension().is_none() {
                    if let Some(n) = p.file_name() {
                        let _ = std::fs::copy(&p, exports_dir.join(n));
                    }
                }
            }
        }
    } else if active_file.ends_with(".cpp") || active_file.ends_with(".cc") {
        let stem = std::path::Path::new(&active_file)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("app");
        let dst = exports_dir.join(stem);
        let out = Command::new("g++")
            .args(["-std=c++20", "-O3", &active_file, "-o", &dst.to_string_lossy()])
            .current_dir(&workspace)
            .output()
            .await
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
    } else if !active_file.is_empty() {
        let src = std::path::Path::new(&active_file);
        if let Some(n) = src.file_name() {
            let _ = std::fs::copy(src, exports_dir.join(n));
        }
    }

    let _ = std::process::Command::new("xdg-open").arg(&exports_dir).spawn();
    Ok(exports_dir.to_string_lossy().to_string())
}

pub fn grab_firefox_apple_cookies() -> Result<String, String> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home/kuro".into());
    let roots = [
        format!("{home}/.config/mozilla/firefox"),
        format!("{home}/.mozilla/firefox"),
    ];
    let mut best: Option<(std::time::SystemTime, std::path::PathBuf)> = None;
    for root in &roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !name.contains(".default") {
                continue;
            }
            let db = p.join("cookies.sqlite");
            if db.is_file() {
                if let Ok(meta) = db.metadata() {
                    if let Ok(mtime) = meta.modified() {
                        if best.as_ref().map(|(t, _)| mtime > *t).unwrap_or(true) {
                            best = Some((mtime, db));
                        }
                    }
                }
            }
        }
    }

    let Some((_, db_path)) = best else {
        return Err("No Firefox cookies.sqlite found in ~/.config/mozilla/firefox or ~/.mozilla/firefox.".into());
    };

    let tmp_db = std::path::PathBuf::from("/tmp/macstudio_ff_cookies.sqlite");
    std::fs::copy(&db_path, &tmp_db).map_err(|e| format!("Failed to copy cookies.sqlite: {e}"))?;
    for suffix in ["-wal", "-shm"] {
        let src_aux = std::path::PathBuf::from(format!("{}{suffix}", db_path.display()));
        let dst_aux = std::path::PathBuf::from(format!("{}{suffix}", tmp_db.display()));
        if src_aux.exists() {
            let _ = std::fs::copy(&src_aux, &dst_aux);
        }
    }

    let out = std::process::Command::new("sqlite3")
        .arg(&tmp_db)
        .arg("SELECT name || '=' || value FROM moz_cookies WHERE host LIKE '%apple.com%';")
        .output()
        .map_err(|e| format!("Failed to run sqlite3: {e}"))?;

    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let cookies: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    if cookies.is_empty() {
        return Err("No apple.com cookies found in Firefox. Sign in to developer.apple.com in Firefox first.".into());
    }
    Ok(cookies.join("; "))
}

pub fn find_partial_xip(downloads_dir: &str) -> Option<String> {
    let Ok(entries) = std::fs::read_dir(downloads_dir) else {
        return None;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if name.starts_with("Xcode") && name.ends_with(".xip.part") {
                    return Some(p.to_string_lossy().to_string());
                }
            }
        }
    }
    None
}

pub fn filename_from_url(url: &str) -> String {
    let base = url.split('?').next().unwrap_or(url).trim_end_matches('/');
    let name = base.rsplit('/').next().unwrap_or("Xcode.xip");
    if name.ends_with(".xip") {
        name.to_string()
    } else {
        "Xcode.xip".to_string()
    }
}

pub fn parse_aria2_progress(line: &str) -> Option<(f32, String)> {
    // Example: [#1a2b3c 1.2GiB/2.0GiB(60%) CN:16 DL:14MiB ETA:58s]
    let pct_pos = line.find("%)")?;
    let before = &line[..pct_pos];
    let open_paren = before.rfind('(')?;
    let pct_val: f32 = before[open_paren + 1..].trim().parse().ok()?;
    let pct = (pct_val / 100.0).clamp(0.0, 1.0);

    let mut summary_parts = vec![format!("{pct_val:.0}%")];
    for tok in line.split_whitespace() {
        if tok.starts_with("DL:") || tok.starts_with("ETA:") {
            summary_parts.push(tok.trim_end_matches(']').to_string());
        }
    }
    Some((pct, summary_parts.join(" • ")))
}
