use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtensionInfo {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub description: String,
    pub enabled: bool,
    pub path: String,
}

#[derive(Debug, Clone)]
pub struct OpenVsxResult {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub description: String,
    pub downloads: String,
    pub download_url: String,
}

pub fn extensions_dir() -> PathBuf {
    let dir = crate::settings::config_dir().join("extensions");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn disabled_file() -> PathBuf {
    crate::settings::config_dir().join("extensions_disabled.json")
}

fn load_disabled() -> HashSet<String> {
    if let Ok(raw) = std::fs::read_to_string(disabled_file()) {
        if let Ok(list) = serde_json::from_str::<Vec<String>>(&raw) {
            return list.into_iter().collect();
        }
    }
    HashSet::new()
}

fn save_disabled(set: &HashSet<String>) {
    let list: Vec<&String> = set.iter().collect();
    if let Ok(json) = serde_json::to_string_pretty(&list) {
        let _ = std::fs::write(disabled_file(), json);
    }
}

fn read_extension_manifest(dir: &Path, disabled: &HashSet<String>) -> Option<ExtensionInfo> {
    let pkg_path = dir.join("package.json");
    let raw = std::fs::read_to_string(&pkg_path).ok()?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let publisher = v.get("publisher").and_then(|s| s.as_str()).unwrap_or("local").to_string();
    let name = v.get("name").and_then(|s| s.as_str())?.to_string();
    let display_name = v
        .get("displayName")
        .and_then(|s| s.as_str())
        .filter(|s| !s.starts_with('%'))
        .unwrap_or(&name)
        .to_string();
    let version = v.get("version").and_then(|s| s.as_str()).unwrap_or("0.1.0").to_string();
    let description = v
        .get("description")
        .and_then(|s| s.as_str())
        .filter(|s| !s.starts_with('%'))
        .unwrap_or("")
        .to_string();
    let id = format!("{publisher}.{name}");
    Some(ExtensionInfo {
        enabled: !disabled.contains(&id),
        id,
        name: display_name,
        publisher,
        version,
        description,
        path: dir.to_string_lossy().to_string(),
    })
}

pub fn list_installed_extensions() -> Vec<ExtensionInfo> {
    let dir = extensions_dir();
    let disabled = load_disabled();
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if let Some(info) = read_extension_manifest(&p, &disabled) {
                    out.push(info);
                }
            }
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

pub fn import_from_vscode() -> Result<usize, String> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home/kuro".into());
    let sources = [
        PathBuf::from(&home).join(".vscode/extensions"),
        PathBuf::from(&home).join(".antigravity/extensions"),
    ];
    let dst_root = extensions_dir();
    let mut count = 0usize;

    for src_root in &sources {
        let Ok(rd) = std::fs::read_dir(src_root) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if !p.is_dir() || name.starts_with('.') || !p.join("package.json").is_file() {
                continue;
            }
            let target = dst_root.join(&name);
            if !target.exists() {
                #[cfg(unix)]
                {
                    if std::os::unix::fs::symlink(&p, &target).is_ok() {
                        count += 1;
                    }
                }
            }
        }
    }
    Ok(count)
}

pub fn install_vsix(vsix_path: &str) -> Result<String, String> {
    let tmp = PathBuf::from("/tmp/nuxcode_vsix_extract");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;

    let out = Command::new("unzip")
        .args(["-oq", vsix_path, "-d", &tmp.to_string_lossy()])
        .output()
        .map_err(|e| format!("Failed to run unzip: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }

    let ext_src = tmp.join("extension");
    if !ext_src.join("package.json").is_file() {
        return Err("Invalid .vsix: missing extension/package.json".into());
    }
    let disabled = load_disabled();
    let info = read_extension_manifest(&ext_src, &disabled)
        .ok_or_else(|| "Failed to parse extension/package.json".to_string())?;
    let folder_name = format!("{}-{}", info.id, info.version);
    let dst = extensions_dir().join(&folder_name);
    let _ = std::fs::remove_dir_all(&dst);
    let mv = Command::new("mv")
        .args([&ext_src.to_string_lossy().to_string(), &dst.to_string_lossy().to_string()])
        .status()
        .map_err(|e| e.to_string())?;
    if !mv.success() {
        return Err("Failed to move extracted extension into ~/.config/nuxcode/extensions".into());
    }
    Ok(format!("Installed {} v{}", info.name, info.version))
}

pub fn toggle_extension(id: &str) -> bool {
    let mut set = load_disabled();
    let now_enabled = if set.contains(id) {
        set.remove(id);
        true
    } else {
        set.insert(id.to_string());
        false
    };
    save_disabled(&set);
    now_enabled
}

pub fn uninstall_extension(id: &str) -> Result<(), String> {
    for ext in list_installed_extensions() {
        if ext.id == id {
            let p = Path::new(&ext.path);
            if p.symlink_metadata().map(|m| m.file_type().is_symlink()).unwrap_or(false) {
                std::fs::remove_file(p).map_err(|e| e.to_string())?;
            } else if p.is_dir() {
                std::fs::remove_dir_all(p).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

pub async fn search_openvsx(query: String) -> Result<Vec<OpenVsxResult>, String> {
    let q: String = query
        .trim()
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    let url = format!("https://open-vsx.org/api/-/search?query={q}&size=25");
    let out = tokio::process::Command::new("curl")
        .args(["-fsSL", "--max-time", "10", &url])
        .output()
        .await
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("Open VSX search failed.".into());
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let mut results = Vec::new();
    if let Some(arr) = v.get("extensions").and_then(|e| e.as_array()) {
        for item in arr {
            let ns = item.get("namespace").and_then(|s| s.as_str()).unwrap_or("");
            let name = item.get("name").and_then(|s| s.as_str()).unwrap_or("");
            let display = item.get("displayName").and_then(|s| s.as_str()).unwrap_or(name);
            let ver = item.get("version").and_then(|s| s.as_str()).unwrap_or("latest");
            let desc = item.get("description").and_then(|s| s.as_str()).unwrap_or("");
            let dl = item
                .get("files")
                .and_then(|f| f.get("download"))
                .and_then(|s| s.as_str())
                .unwrap_or("");
            let dl_count = item.get("downloadCount").and_then(|n| n.as_u64()).unwrap_or(0);
            let downloads = if dl_count >= 1_000_000 {
                format!("{:.1}M", dl_count as f64 / 1_000_000.0)
            } else if dl_count >= 1_000 {
                format!("{:.1}K", dl_count as f64 / 1_000.0)
            } else {
                dl_count.to_string()
            };
            if !ns.is_empty() && !name.is_empty() {
                results.push(OpenVsxResult {
                    id: format!("{ns}.{name}"),
                    name: display.to_string(),
                    publisher: ns.to_string(),
                    version: ver.to_string(),
                    description: desc.to_string(),
                    downloads,
                    download_url: dl.to_string(),
                });
            }
        }
    }
    Ok(results)
}

pub async fn install_from_openvsx(download_url: String, id: String) -> Result<String, String> {
    if download_url.trim().is_empty() {
        return Err("Missing download URL from Open VSX.".into());
    }
    let tmp_vsix = format!("/tmp/nuxcode_{}.vsix", id.replace('.', "_"));
    let out = tokio::process::Command::new("curl")
        .args(["-fsSL", "-o", &tmp_vsix, &download_url])
        .output()
        .await
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("Failed to download .vsix from Open VSX.".into());
    }
    install_vsix(&tmp_vsix)
}
