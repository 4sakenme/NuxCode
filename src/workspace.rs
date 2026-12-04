use std::collections::HashSet;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

const IGNORED_DIRS: &[&str] = &[
    ".build",
    "target",
    "node_modules",
    ".git",
    ".swiftpm",
    "DerivedData",
    "__pycache__",
    ".venv",
];

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub rel_path: String,
    pub is_dir: bool,
    pub depth: usize,
    pub expanded: bool,
}

fn is_ignored_name(name: &str) -> bool {
    IGNORED_DIRS.contains(&name)
}

fn read_dir_sorted(dir: &Path, show_ignored: bool) -> Vec<(String, PathBuf, bool)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let is_dir = path.is_dir();
        if is_dir && !show_ignored && is_ignored_name(&name) {
            continue;
        }
        items.push((name, path, is_dir));
    }
    items.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    items
}

fn walk_lazy(
    root: &Path,
    dir: &Path,
    depth: usize,
    expanded_dirs: &HashSet<PathBuf>,
    show_ignored: bool,
    out: &mut Vec<FileEntry>,
) {
    for (name, path, is_dir) in read_dir_sorted(dir, show_ignored) {
        let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().to_string();
        let expanded = is_dir && expanded_dirs.contains(&path);
        out.push(FileEntry {
            name,
            path: path.to_string_lossy().to_string(),
            rel_path: rel,
            is_dir,
            depth,
            expanded,
        });
        if expanded {
            walk_lazy(root, &path, depth + 1, expanded_dirs, show_ignored, out);
        }
    }
}

pub fn list_workspace_tree_lazy(
    workspace: &str,
    expanded_dirs: &HashSet<PathBuf>,
    show_ignored: bool,
) -> Vec<FileEntry> {
    let root = Path::new(workspace);
    if !root.exists() {
        return Vec::new();
    }
    let mut out = Vec::new();
    walk_lazy(root, root, 0, expanded_dirs, show_ignored, &mut out);
    out
}

pub fn search_workspace_tree(workspace: &str, query: &str, show_ignored: bool) -> Vec<FileEntry> {
    let root = Path::new(workspace);
    if !root.exists() {
        return Vec::new();
    }
    let q = query.trim().to_lowercase();
    let mut auto_expanded = HashSet::new();

    for entry in WalkDir::new(root)
        .max_depth(8)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            show_ignored || !is_ignored_name(&name)
        })
        .flatten()
    {
        if entry.depth() == 0 {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if name.contains(&q) {
            let mut cur = entry.path().parent();
            while let Some(p) = cur {
                if p == root {
                    break;
                }
                auto_expanded.insert(p.to_path_buf());
                cur = p.parent();
            }
        }
    }

    let mut out = Vec::new();
    walk_lazy(root, root, 0, &auto_expanded, show_ignored, &mut out);
    out.retain(|e| {
        if e.is_dir {
            auto_expanded.contains(Path::new(&e.path)) || e.name.to_lowercase().contains(&q)
        } else {
            e.name.to_lowercase().contains(&q) || e.rel_path.to_lowercase().contains(&q)
        }
    });
    out
}

pub fn list_workspace_files(workspace: &str) -> Vec<FileEntry> {
    let root = Path::new(workspace);
    if !root.exists() {
        return Vec::new();
    }
    let mut expanded = HashSet::new();
    let sources = root.join("Sources");
    if sources.is_dir() {
        expanded.insert(sources);
    }
    list_workspace_tree_lazy(workspace, &expanded, false)
}

pub fn create_empty_item(workspace: &str, active_file: &str, is_dir: bool) -> Result<String, String> {
    let base = if !active_file.is_empty() {
        let p = Path::new(active_file);
        if p.is_dir() {
            p.to_path_buf()
        } else {
            p.parent().unwrap_or_else(|| Path::new(workspace)).to_path_buf()
        }
    } else {
        PathBuf::from(workspace)
    };
    let prefix = if is_dir { "NewFolder" } else { "NewFile" };
    let ext = if is_dir { "" } else { ".swift" };
    for idx in 1..100 {
        let name = if idx == 1 {
            format!("{prefix}{ext}")
        } else {
            format!("{prefix}{idx}{ext}")
        };
        let target = base.join(name);
        if !target.exists() {
            if is_dir {
                std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            } else {
                std::fs::write(&target, "import SwiftUI\n\n").map_err(|e| e.to_string())?;
            }
            return Ok(target.to_string_lossy().to_string());
        }
    }
    Err("Too many unnamed items".into())
}

pub fn create_swift_project(parent_dir: &str, name: &str) -> Result<String, String> {
    let clean_name: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if clean_name.is_empty() {
        return Err("Project name must not be empty".into());
    }
    let proj_dir = Path::new(parent_dir).join(&clean_name);
    let src_dir = proj_dir.join("Sources").join(&clean_name);
    std::fs::create_dir_all(&src_dir).map_err(|e| e.to_string())?;

    let pkg = format!(
        "// swift-tools-version: 6.0\nimport PackageDescription\n\nlet package = Package(\n    name: \"{clean_name}\",\n    platforms: [.iOS(.v17)],\n    products: [\n        .library(name: \"{clean_name}\", targets: [\"{clean_name}\"]),\n    ],\n    targets: [\n        .target(name: \"{clean_name}\"),\n    ]\n)\n"
    );
    let xtool_yml = format!("version: 1\nbundleID: dev.macstudio.{clean_name}\n");
    let app_swift = format!(
        "import SwiftUI\n\n@main\nstruct {clean_name}App: App {{\n    var body: some Scene {{\n        WindowGroup {{\n            ContentView()\n        }}\n    }}\n}}\n"
    );
    let content_swift = format!(
        "import SwiftUI\n\nstruct ContentView: View {{\n    @State private var count = 0\n\n    var body: some View {{\n        ZStack {{\n            LinearGradient(\n                colors: [.blue.opacity(0.16), .cyan.opacity(0.10)],\n                startPoint: .topLeading,\n                endPoint: .bottomTrailing\n            )\n            .ignoresSafeArea()\n\n            VStack(spacing: 16) {{\n                Text(\"Hello from {clean_name}!\")\n                    .font(.headline)\n                Button(\"Tap Count: \\(count)\") {{\n                    count += 1\n                }}\n                .buttonStyle(.borderedProminent)\n            }}\n            .padding(24)\n            .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 20))\n        }}\n    }}\n}}\n"
    );

    std::fs::write(proj_dir.join("Package.swift"), pkg).map_err(|e| e.to_string())?;
    std::fs::write(proj_dir.join("xtool.yml"), xtool_yml).map_err(|e| e.to_string())?;
    std::fs::write(src_dir.join(format!("{clean_name}App.swift")), app_swift)
        .map_err(|e| e.to_string())?;
    std::fs::write(src_dir.join("ContentView.swift"), content_swift)
        .map_err(|e| e.to_string())?;

    Ok(proj_dir.to_string_lossy().to_string())
}

pub fn target_dir_for_node(workspace: &str, selected_node: &str) -> PathBuf {
    if !selected_node.is_empty() {
        let p = Path::new(selected_node);
        if p.is_dir() {
            return p.to_path_buf();
        }
        if let Some(parent) = p.parent() {
            return parent.to_path_buf();
        }
    }
    PathBuf::from(workspace)
}

pub fn create_named_item(target_dir: &Path, name: &str, is_dir: bool) -> Result<String, String> {
    let clean = name.trim();
    if clean.is_empty() || clean.contains('/') || clean == "." || clean == ".." {
        return Err("Invalid file or folder name.".into());
    }
    std::fs::create_dir_all(target_dir).map_err(|e| e.to_string())?;
    let target = target_dir.join(clean);
    if target.exists() {
        return Err(format!("'{}' already exists.", clean));
    }
    if is_dir {
        std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
    } else {
        let initial = if clean.ends_with(".swift") {
            "import SwiftUI\n\n"
        } else {
            ""
        };
        std::fs::write(&target, initial).map_err(|e| e.to_string())?;
    }
    Ok(target.to_string_lossy().to_string())
}

pub fn rename_item(old_path: &str, new_name: &str) -> Result<String, String> {
    let clean = new_name.trim();
    if clean.is_empty() || clean.contains('/') || clean == "." || clean == ".." {
        return Err("Invalid name.".into());
    }
    let old = Path::new(old_path);
    let parent = old.parent().ok_or_else(|| "Cannot determine parent directory.".to_string())?;
    let dest = parent.join(clean);
    if dest.exists() {
        return Err(format!("'{}' already exists.", clean));
    }
    std::fs::rename(old, &dest).map_err(|e| e.to_string())?;
    Ok(dest.to_string_lossy().to_string())
}

pub fn delete_item(path: &str) -> Result<(), String> {
    let p = Path::new(path);
    if !p.exists() {
        return Ok(());
    }
    if p.is_dir() {
        std::fs::remove_dir_all(p).map_err(|e| e.to_string())
    } else {
        std::fs::remove_file(p).map_err(|e| e.to_string())
    }
}

pub fn move_item_to_dir(src_path: &str, dest_dir: &Path) -> Result<String, String> {
    let src = Path::new(src_path);
    if !src.exists() {
        return Err("Source does not exist.".into());
    }
    if !dest_dir.is_dir() {
        return Err("Destination is not a directory.".into());
    }
    if src.is_dir() && (dest_dir == src || dest_dir.starts_with(src)) {
        return Err("Cannot move a folder into itself.".into());
    }
    if src.parent() == Some(dest_dir) {
        return Ok(src_path.to_string());
    }
    let name = src.file_name().ok_or_else(|| "Invalid source name.".to_string())?;
    let dest = dest_dir.join(name);
    if dest.exists() {
        return Err(format!("Target '{}' already exists in destination.", name.to_string_lossy()));
    }
    std::fs::rename(src, &dest).map_err(|e| e.to_string())?;
    Ok(dest.to_string_lossy().to_string())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let p = entry.path();
        let target = dst.join(entry.file_name());
        if p.is_dir() {
            copy_dir_recursive(&p, &target)?;
        } else {
            std::fs::copy(&p, &target)?;
        }
    }
    Ok(())
}

pub fn copy_item_to_dir(src_path: &str, dest_dir: &Path) -> Result<String, String> {
    let src = Path::new(src_path);
    if !src.exists() {
        return Err("Source does not exist.".into());
    }
    std::fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let orig_name = src.file_name().and_then(|n| n.to_str()).unwrap_or("item");
    let mut dest = dest_dir.join(orig_name);
    if dest.exists() {
        let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or(orig_name);
        let ext = src.extension().and_then(|e| e.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
        for idx in 1..100 {
            let candidate_name = if idx == 1 {
                format!("{stem}_copy{ext}")
            } else {
                format!("{stem}_copy{idx}{ext}")
            };
            let cand = dest_dir.join(candidate_name);
            if !cand.exists() {
                dest = cand;
                break;
            }
        }
    }
    if src.is_dir() {
        copy_dir_recursive(src, &dest).map_err(|e| e.to_string())?;
    } else {
        std::fs::copy(src, &dest).map_err(|e| e.to_string())?;
    }
    Ok(dest.to_string_lossy().to_string())
}

pub fn create_template_project(parent_dir: &str, name: &str, template_idx: i32) -> Result<String, String> {
    if template_idx == 0 {
        return create_swift_project(parent_dir, name);
    }
    let clean: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if clean.is_empty() {
        return Err("Project name must contain letters or digits.".into());
    }
    let root = Path::new(parent_dir).join(&clean);
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;

    match template_idx {
        1 => {
            // Python
            std::fs::write(
                root.join("main.py"),
                format!(
                    "#!/usr/bin/env python3\n\ndef greet(name: str) -> str:\n    return f\"Hello from {{name}} in MacStudio!\"\n\n\nif __name__ == \"__main__\":\n    print(greet(\"{clean}\"))\n"
                ),
            )
            .map_err(|e| e.to_string())?;
        }
        2 => {
            // C++20
            std::fs::write(
                root.join("main.cpp"),
                format!(
                    "#include <iostream>\n#include <string>\n\nint main() {{\n    std::string app = \"{clean}\";\n    std::cout << \"Hello from \" << app << \" (C++20) in MacStudio!\\n\";\n    return 0;\n}}\n"
                ),
            )
            .map_err(|e| e.to_string())?;
        }
        3 => {
            // Rust
            let pkg = clean.to_lowercase().replace('-', "_");
            std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
            std::fs::write(
                root.join("Cargo.toml"),
                format!(
                    "[package]\nname = \"{pkg}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n"
                ),
            )
            .map_err(|e| e.to_string())?;
            std::fs::write(
                root.join("src/main.rs"),
                format!(
                    "fn main() {{\n    println!(\"Hello from {clean} (Rust) in MacStudio!\");\n}}\n"
                ),
            )
            .map_err(|e| e.to_string())?;
        }
        4 => {
            // TypeScript / JS
            std::fs::write(
                root.join("index.ts"),
                format!(
                    "function greet(name: string): string {{\n  return `Hello from ${{name}} (TypeScript) in MacStudio!`;\n}}\n\nconsole.log(greet(\"{clean}\"));\n"
                ),
            )
            .map_err(|e| e.to_string())?;
        }
        _ => {
            // Blank Folder
            std::fs::write(
                root.join("README.md"),
                format!("# {clean}\n\nCreated with MacStudio.\n"),
            )
            .map_err(|e| e.to_string())?;
        }
    }

    Ok(root.to_string_lossy().to_string())
}
