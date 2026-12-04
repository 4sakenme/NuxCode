use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct SkillInfo {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub scope: String, // "User" or "Project"
    pub enabled: bool,
    pub path: String, // full path to SKILL.md
}

pub fn user_skills_dir() -> PathBuf {
    let dir = crate::settings::config_dir().join("skills");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn project_skills_dir(workspace: &str) -> Option<PathBuf> {
    if workspace.trim().is_empty() {
        return None;
    }
    Some(PathBuf::from(workspace).join(".nuxcode/skills"))
}

fn skills_state_path() -> PathBuf {
    crate::settings::config_dir().join("skills_state.json")
}

fn load_state() -> BTreeMap<String, bool> {
    if let Ok(raw) = std::fs::read_to_string(skills_state_path()) {
        if let Ok(map) = serde_json::from_str::<BTreeMap<String, bool>>(&raw) {
            return map;
        }
    }
    BTreeMap::new()
}

fn save_state(map: &BTreeMap<String, bool>) {
    if let Ok(json) = serde_json::to_string_pretty(map) {
        let _ = std::fs::write(skills_state_path(), json);
    }
}

pub fn ensure_starter_skills() {
    let root = user_skills_dir();
    let starters: &[(&str, &str)] = &[
        (
            "swift-xtool-ios",
            "---\nname: swift-xtool-ios\ndescription: Cross-compiling SwiftUI iOS apps on Linux via xtool dev build and running on agent-sim.\nenabled: true\ntags: [swift, ios, xtool, simulator]\n---\n\n# SwiftUI & iOS via xtool + agent-sim\n\n- Always build iOS packages containing `xtool.yml` with `xtool dev build` (never Linux `swift build`).\n- Install and launch built `.app`/`.ipa` artifacts using `agent-sim install <path>` and `agent-sim launch <bundle_id>`.\n- Use `@Observable final class` and `.background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 20))` for Liquid Glass views.\n",
        ),
        (
            "universal-code-runner",
            "---\nname: universal-code-runner\ndescription: Configuring ~/.config/nuxcode/runners.json and stdio LSP servers for any programming language.\nenabled: true\ntags: [runner, lsp, python, cpp, rust]\n---\n\n# Universal Code Runner & Stdio LSP\n\n- Edit `~/.config/nuxcode/runners.json` to customize execution commands per file extension using `{file}`.\n- Edit `~/.config/nuxcode/languages.json` to register custom stdio Language Servers.\n- Non-iOS workspaces automatically collapse the Simulator pane and stop the iOS VM to save RAM.\n",
        ),
        (
            "slint-liquid-glass",
            "---\nname: slint-liquid-glass\ndescription: NuxCode UI & Slint 1.19 GPU Liquid Glass layout conventions, frosted popovers, and focus handling.\nenabled: true\ntags: [slint, rust, ui, liquid-glass]\n---\n\n# Slint Liquid Glass Conventions\n\n- Use `Theme.popover-bg` (92% frosted opacity) and `height: layout.preferred-height` for auto-hugging dropdown menus.\n- Intercept editor shortcuts via `FocusScope { capture-key-pressed(event) => ... }` and restore caret via `set-selection-offsets`.\n- Always match `JetBrainsMono Nerd Font` and `letter-spacing: 0px` across stacked syntax layers.\n",
        ),
        (
            "stitch-icon-workflow",
            "---\nname: stitch-icon-workflow\ndescription: Generating unified 16x16 rounded Liquid Glass SVG vector icons via Stitch MCP.\nenabled: true\ntags: [stitch, svg, icons, design]\n---\n\n# Stitch MCP Icon Workflow\n\n- Generate a cohesive 16x16 squircle icon sheet (`rx=\"4\"`, `1.3px` stroke, 16% tinted fill) via Stitch MCP.\n- Export optimized `<svg viewBox=\"0 0 16 16\">` files to `ui/icons/lang/` and map them in `ui/file_icon.slint`.\n",
        ),
    ];

    for (slug, content) in starters {
        let dir = root.join(slug);
        let file = dir.join("SKILL.md");
        if !file.exists() {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(&file, content);
        }
    }
}

fn parse_frontmatter(raw: &str) -> (Option<String>, Option<String>) {
    let mut name = None;
    let mut desc = None;
    let mut lines = raw.lines();
    if lines.next().map(|l| l.trim()) != Some("---") {
        return (None, None);
    }
    for line in lines {
        let trimmed = line.trim();
        if trimmed == "---" {
            break;
        }
        if let Some(rest) = trimmed.strip_prefix("name:") {
            let v = rest.trim().trim_matches('"').trim_matches('\'').to_string();
            if !v.is_empty() {
                name = Some(v);
            }
        } else if let Some(rest) = trimmed.strip_prefix("description:") {
            let v = rest.trim().trim_matches('"').trim_matches('\'').to_string();
            if !v.is_empty() {
                desc = Some(v);
            }
        }
    }
    (name, desc)
}

fn scan_skills_dir(dir: &Path, scope: &str, state: &BTreeMap<String, bool>) -> Vec<SkillInfo> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let skill_md = p.join("SKILL.md");
        if !skill_md.is_file() {
            continue;
        }
        let slug = entry.file_name().to_string_lossy().to_string();
        let raw = std::fs::read_to_string(&skill_md).unwrap_or_default();
        let (fm_name, fm_desc) = parse_frontmatter(&raw);
        let enabled = *state.get(&slug).unwrap_or(&true);
        out.push(SkillInfo {
            name: fm_name.unwrap_or_else(|| slug.clone()),
            description: fm_desc.unwrap_or_else(|| "Custom NuxCode skill".into()),
            slug,
            scope: scope.to_string(),
            enabled,
            path: skill_md.to_string_lossy().to_string(),
        });
    }
    out.sort_by(|a, b| a.slug.cmp(&b.slug));
    out
}

pub fn list_skills(workspace: &str, scope_filter: i32) -> Vec<SkillInfo> {
    ensure_starter_skills();
    let state = load_state();
    let mut merged: BTreeMap<String, SkillInfo> = BTreeMap::new();

    if scope_filter == 0 || scope_filter == 1 {
        for s in scan_skills_dir(&user_skills_dir(), "User", &state) {
            merged.insert(s.slug.clone(), s);
        }
    }
    if scope_filter == 0 || scope_filter == 2 {
        if let Some(pdir) = project_skills_dir(workspace) {
            for s in scan_skills_dir(&pdir, "Project", &state) {
                merged.insert(s.slug.clone(), s);
            }
        }
    }
    merged.into_values().collect()
}

pub fn create_skill(workspace: &str, slug_raw: &str, is_project: bool) -> Result<String, String> {
    let slug: String = slug_raw
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    if slug.is_empty() {
        return Err("Skill slug cannot be empty.".into());
    }
    let base = if is_project {
        project_skills_dir(workspace).ok_or_else(|| "No active project workspace open.".to_string())?
    } else {
        user_skills_dir()
    };
    let dir = base.join(&slug);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join("SKILL.md");
    if !file.exists() {
        let template = format!(
            "---\nname: {slug}\ndescription: Describe when and how NuxCode AI should use this skill.\nenabled: true\ntags: [custom]\n---\n\n# {slug}\n\nWrite clear, actionable instructions here.\n"
        );
        std::fs::write(&file, template).map_err(|e| e.to_string())?;
    }
    Ok(file.to_string_lossy().to_string())
}

pub fn toggle_skill(slug: &str) -> bool {
    let mut state = load_state();
    let cur = *state.get(slug).unwrap_or(&true);
    let next = !cur;
    state.insert(slug.to_string(), next);
    save_state(&state);
    next
}

pub fn delete_skill(skill_md_path: &str) -> Result<(), String> {
    let p = Path::new(skill_md_path);
    let dir = p.parent().ok_or_else(|| "Invalid skill path".to_string())?;
    if dir.is_dir() && dir.join("SKILL.md").is_file() {
        std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn import_skill_folder(src_path: &str) -> Result<String, String> {
    let src = Path::new(src_path);
    if !src.is_dir() {
        return Err("Selected path is not a folder.".into());
    }
    if !src.join("SKILL.md").is_file() {
        return Err("Folder must contain a SKILL.md file.".into());
    }
    let slug = src
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("imported-skill");
    let dst = user_skills_dir().join(slug);
    let _ = std::fs::remove_dir_all(&dst);
    let status = std::process::Command::new("cp")
        .args(["-r", &src.to_string_lossy(), &dst.to_string_lossy()])
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("Failed to copy skill folder into ~/.config/nuxcode/skills/".into());
    }
    Ok(format!("Imported skill '{slug}'"))
}

pub fn read_enabled_skill(workspace: &str, name_or_slug: &str) -> Result<String, String> {
    let target = name_or_slug.trim().to_lowercase();
    let enabled = list_skills(workspace, 0)
        .into_iter()
        .filter(|s| s.enabled)
        .find(|s| s.slug.to_lowercase() == target || s.name.to_lowercase() == target)
        .ok_or_else(|| format!("Enabled skill '{name_or_slug}' not found."))?;

    let content = std::fs::read_to_string(&enabled.path).map_err(|e| e.to_string())?;
    let mut extras = Vec::new();
    if let Some(dir) = Path::new(&enabled.path).parent() {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let fname = e.file_name().to_string_lossy().to_string();
                if fname != "SKILL.md" {
                    extras.push(fname);
                }
            }
        }
    }
    if extras.is_empty() {
        Ok(content)
    } else {
        Ok(format!("{content}\n\n---\nHelper files in skill folder: {}", extras.join(", ")))
    }
}
