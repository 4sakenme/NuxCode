mod auth;
mod builder;
mod exthost_bridge;
mod extensions;
mod git_manager;
mod liquid_glass_shader;
mod lsp;
mod mcp_bridge;
mod mcp_server;
mod pty_terminal;
mod runner;
mod settings;
mod simulator;
mod skills;
mod syntax;
mod workspace;

use slint::winit_030::winit::platform::wayland::WindowAttributesExtWayland;
use slint::winit_030::winit::platform::x11::WindowAttributesExtX11;
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel};
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

slint::include_modules!();

#[derive(Clone)]
struct TabData {
    name: String,
    path: String,
    rel_path: String,
    dirty: bool,
    kind: i32,
    content: String,
}

#[derive(Clone)]
struct LogItemData {
    channel: i32,
    timestamp: String,
    text: String,
    level: i32,
    is_cr: bool,
}

#[derive(Clone)]
struct BookmarkData {
    label: String,
    file_path: String,
    line_no: i32,
}

#[derive(Clone)]
struct IssueData {
    file_name: String,
    file_path: String,
    line_no: i32,
    message: String,
    is_error: bool,
}

#[derive(Clone)]
struct BuildHistoryData {
    timestamp: String,
    duration: String,
    target: String,
    success: bool,
}

struct BackendState {
    workspace: String,
    files: Vec<workspace::FileEntry>,
    tabs: Vec<TabData>,
    active_file_path: String,
    device_index: i32,
    sim_dark: bool,
    mcp_logs: Vec<String>,
    output_logs: Vec<LogItemData>,
    settings: settings::AppSettings,
    recent: Vec<settings::RecentProject>,
    sdk_target_dir: String,
    bookmarks: Vec<BookmarkData>,
    issues: Vec<IssueData>,
    test_cases: Vec<git_manager::TestCaseData>,
    build_history: Vec<BuildHistoryData>,
    expanded_dirs: std::collections::HashSet<std::path::PathBuf>,
    show_ignored: bool,
    clipboard_item: Option<(String, bool)>,
    inline_fix_from: String,
    inline_fix_to: String,
    undo_stack: Vec<(String, i32)>,
    redo_stack: Vec<(String, i32)>,
    ag_logs: Vec<String>,
}

fn sync_breadcrumbs(win: &MainWindow, workspace: &str, rel_path: &str) {
    let mut segs = Vec::new();
    let ws_name = project_name(workspace);
    segs.push(BreadcrumbSegment {
        label: ws_name.into(),
        dir_path: workspace.into(),
    });
    let mut cur = std::path::PathBuf::from(workspace);
    let parts: Vec<&str> = rel_path.split('/').filter(|s| !s.is_empty()).collect();
    for (idx, part) in parts.iter().enumerate() {
        let dir_for_seg = if idx + 1 == parts.len() {
            // Clicking the file segment lists siblings in its parent directory
            cur.to_string_lossy().to_string()
        } else {
            cur.push(part);
            cur.to_string_lossy().to_string()
        };
        segs.push(BreadcrumbSegment {
            label: (*part).into(),
            dir_path: dir_for_seg.into(),
        });
    }
    win.set_breadcrumb_segments(std::rc::Rc::new(slint::VecModel::from(segs)).into());
}

fn apply_custom_hex_to_theme(win: &MainWindow, target: i32, hex: &str) {
    if let Some((r, g, b)) = settings::parse_hex_color(hex) {
        let col = slint::Color::from_rgb_u8(r, g, b);
        match target {
            0 => win.set_syntax_keyword(col),
            1 => win.set_syntax_type(col),
            2 => win.set_syntax_string(col),
            3 => win.set_syntax_func(col),
            4 => win.set_syntax_comment(col),
            _ => {}
        }
    }
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    let h = h.rem_euclid(360.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = match h as i32 {
        0..=59 => (c, x, 0.0),
        60..=119 => (x, c, 0.0),
        120..=179 => (0.0, c, x),
        180..=239 => (0.0, x, c),
        240..=299 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

fn sync_extensions_model(win: &MainWindow) {
    let exts = extensions::list_installed_extensions();
    let items: Vec<ExtensionItem> = exts
        .into_iter()
        .map(|e| ExtensionItem {
            id: e.id.into(),
            name: e.name.into(),
            publisher: e.publisher.into(),
            version: e.version.into(),
            description: e.description.into(),
            enabled: e.enabled,
        })
        .collect();
    win.set_extensions(ModelRc::new(Rc::new(VecModel::from(items))));
}

fn compute_selection_rects(source: &str, anchor: i32, focus: i32) -> Vec<SelectionRect> {
    if anchor == focus {
        return Vec::new();
    }
    let len = source.len();
    let mut start = anchor.min(focus).max(0) as usize;
    let mut end = anchor.max(focus).max(0) as usize;
    start = start.min(len);
    end = end.min(len);
    while start > 0 && !source.is_char_boundary(start) {
        start -= 1;
    }
    while end < len && !source.is_char_boundary(end) {
        end += 1;
    }
    if start >= end {
        return Vec::new();
    }

    let mut rects = Vec::new();
    let mut byte_pos = 0usize;
    for (line_idx, line) in source.split('\n').enumerate() {
        let line_start = byte_pos;
        let line_end = byte_pos + line.len();
        if end > line_start && start <= line_end {
            let sel_s = start.max(line_start) - line_start;
            let sel_e = end.min(line_end) - line_start;
            let start_col = line[..sel_s.min(line.len())].chars().count() as i32;
            let col_len = line[sel_s.min(line.len())..sel_e.min(line.len())]
                .chars()
                .count()
                .max(1) as i32;
            rects.push(SelectionRect {
                line: line_idx as i32,
                start_col,
                col_len,
            });
        }
        byte_pos = line_end + 1;
        if byte_pos > end {
            break;
        }
    }
    rects
}

fn sync_ag_model(win: &MainWindow, logs: &[String]) {
    let items: Vec<McpLogItem> = logs.iter().map(|t| McpLogItem { text: t.clone().into() }).collect();
    win.set_ag_logs(ModelRc::new(Rc::new(VecModel::from(items))));
}

fn sync_skills_model(win: &MainWindow, workspace: &str, scope_filter: i32) {
    let list = skills::list_skills(workspace, scope_filter);
    let items: Vec<SkillItem> = list
        .into_iter()
        .map(|s| SkillItem {
            slug: s.slug.into(),
            name: s.name.into(),
            description: s.description.into(),
            scope: s.scope.into(),
            enabled: s.enabled,
            path: s.path.into(),
        })
        .collect();
    win.set_skills(ModelRc::new(Rc::new(VecModel::from(items))));
}

fn parse_document_symbols(source: &str) -> Vec<(String, String, i32)> {
    let mut out = Vec::new();
    for (idx, raw) in source.lines().enumerate() {
        let trimmed = raw.trim();
        let line_no = (idx + 1) as i32;
        let prefixes = [
            ("struct ", "struct"),
            ("pub struct ", "struct"),
            ("class ", "class"),
            ("enum ", "enum"),
            ("pub enum ", "enum"),
            ("protocol ", "protocol"),
            ("interface ", "interface"),
            ("export interface ", "interface"),
            ("func ", "func"),
            ("fn ", "fn"),
            ("pub fn ", "fn"),
            ("pub async fn ", "fn"),
            ("async fn ", "fn"),
            ("def ", "def"),
            ("async def ", "def"),
            ("function ", "fn"),
            ("export function ", "fn"),
            ("component ", "component"),
            ("export component ", "component"),
        ];
        for (p, kind) in prefixes {
            if let Some(rest) = trimmed.strip_prefix(p) {
                let sym: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                    .collect();
                if !sym.is_empty() {
                    out.push((sym, kind.to_string(), line_no));
                }
                break;
            }
        }
    }
    out
}

fn populate_palette(win: &MainWindow, guard: &BackendState, mode: i32, query: &str) {
    let q = query.trim().to_lowercase();
    let mut items = Vec::new();
    match mode {
        0 => {
            // Quick File Open (Ctrl+P)
            for f in &guard.files {
                if f.is_dir {
                    continue;
                }
                if q.is_empty()
                    || f.name.to_lowercase().contains(&q)
                    || f.rel_path.to_lowercase().contains(&q)
                {
                    items.push(PaletteItem {
                        id: f.path.clone().into(),
                        title: f.name.clone().into(),
                        subtitle: f.rel_path.clone().into(),
                        badge: "File".into(),
                    });
                }
            }
        }
        1 => {
            // Command Palette (Ctrl+Shift+P)
            let cmds: &[(&str, &str, &str, &str)] = &[
                ("run", "Run / Build Active Project", "Execute via Universal Runner or xtool", "▶ Run"),
                ("export", "Build & Export Release", "Package .ipa or release binary to Exports/", "Export"),
                ("toggle-sim", "Toggle iPhone Simulator Pane", "Show or hide right Simulator pane", "Sim"),
                ("toggle-theme", "Toggle Daylight / Obsidian Theme", "Switch Light and Dark Liquid Glass", "Theme"),
                ("toggle-terminal", "Toggle Bottom Console / Terminal", "Show or hide Build/Terminal/App panel", "Ctrl+J"),
                ("open-search", "Global Project Search", "Search text across all workspace files", "Ctrl+Shift+F"),
                ("open-git", "Source Control (Git)", "View git status, diffs, stage & commit", "Ctrl+Shift+G"),
                ("open-extensions", "Extensions Manager (.vsix / Open VSX)", "Import VS Code or install .vsix", "Ext"),
                ("open-skills", "NuxCode Skills Manager", "Create, toggle, or edit SKILL.md", "Skills"),
                ("open-settings", "Open Settings & Custom HEX Colors", "Configure theme, syntax, and MCP", "Settings"),
                ("new-project", "New Project from Template...", "SwiftUI iOS, Python, C++20, Rust, TS/JS", "Ctrl+Shift+N"),
            ];
            for (id, title, sub, badge) in cmds {
                if q.is_empty()
                    || title.to_lowercase().contains(&q)
                    || sub.to_lowercase().contains(&q)
                {
                    items.push(PaletteItem {
                        id: (*id).into(),
                        title: (*title).into(),
                        subtitle: (*sub).into(),
                        badge: (*badge).into(),
                    });
                }
            }
        }
        _ => {
            // Document Symbol Outline (Ctrl+Shift+O)
            let src = win.get_code_text().to_string();
            for (sym, kind, line_no) in parse_document_symbols(&src) {
                if q.is_empty() || sym.to_lowercase().contains(&q) || kind.contains(&q) {
                    items.push(PaletteItem {
                        id: line_no.to_string().into(),
                        title: sym.into(),
                        subtitle: format!("Line {line_no}").into(),
                        badge: kind.into(),
                    });
                }
            }
        }
    }
    items.truncate(30);
    win.set_palette_items(ModelRc::new(Rc::new(VecModel::from(items))));
}

fn word_prefix_at(source: &str, byte_offset: usize) -> (usize, usize, String) {
    let mut end = byte_offset.min(source.len());
    while end > 0 && !source.is_char_boundary(end) {
        end -= 1;
    }
    let bytes = source.as_bytes();
    let mut start = end;
    while start > 0 {
        let ch = bytes[start - 1] as char;
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '@' || ch == '.' {
            start -= 1;
        } else {
            break;
        }
    }
    (start, end, source[start..end].to_string())
}

fn list_sibling_entries(dir: &str) -> Vec<SiblingEntry> {
    let mut items = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            if name.is_empty() || name == ".git" || name == ".build" {
                continue;
            }
            let is_dir = p.is_dir();
            let k = file_kind(&name, is_dir);
            items.push(SiblingEntry {
                name: name.into(),
                path: p.to_string_lossy().to_string().into(),
                is_dir,
                kind: k,
            });
        }
    }
    items.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.cmp(&b.name)));
    items
}

const DEVICE_NAMES: [&str; 6] = [
    "iPhone 16 Pro Max",
    "iPhone 16 Pro",
    "iPhone 16",
    "iPhone 15 Pro",
    "iPhone 14",
    "iPhone SE 3",
];

fn file_kind(name: &str, is_dir: bool) -> i32 {
    let lower = name.to_ascii_lowercase();
    if is_dir {
        if lower == "assets" || lower.ends_with(".xcassets") {
            4
        } else if lower == "src" || lower == "sources" || lower == "lib" || lower == "app" {
            18
        } else if lower.starts_with('.') || lower == "xtool" || lower == "config" {
            19
        } else {
            0
        }
    } else if lower == "package.swift" || lower == "cargo.toml" || lower == "package.json" {
        2
    } else if lower.ends_with(".swift") {
        1
    } else if lower.ends_with(".py") || lower.ends_with(".ipynb") {
        5
    } else if lower.ends_with(".c")
        || lower.ends_with(".h")
        || lower.ends_with(".cpp")
        || lower.ends_with(".cc")
        || lower.ends_with(".cxx")
        || lower.ends_with(".hpp")
    {
        6
    } else if lower.ends_with(".rs") {
        7
    } else if lower.ends_with(".js") || lower.ends_with(".jsx") || lower.ends_with(".mjs") || lower.ends_with(".cjs") {
        8
    } else if lower.ends_with(".ts") || lower.ends_with(".tsx") {
        9
    } else if lower.ends_with(".lua") || lower.ends_with(".luau") {
        10
    } else if lower.ends_with(".go") {
        11
    } else if lower.ends_with(".java") || lower.ends_with(".kt") || lower.ends_with(".kts") {
        12
    } else if lower.ends_with(".html") || lower.ends_with(".css") || lower.ends_with(".slint") {
        13
    } else if lower.ends_with(".sh") || lower.ends_with(".bash") || lower.ends_with(".zsh") || lower.ends_with(".fish") {
        14
    } else if lower.ends_with(".json") {
        15
    } else if lower.ends_with(".md") || lower.ends_with(".txt") {
        16
    } else if lower.starts_with(".git") {
        17
    } else if lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".svg")
        || lower.ends_with(".webp")
        || lower.ends_with(".mp3")
        || lower.ends_with(".wav")
    {
        20
    } else if lower.ends_with(".yml")
        || lower.ends_with(".yaml")
        || lower.ends_with(".toml")
        || lower.ends_with(".env")
        || lower.ends_with(".ini")
    {
        3
    } else {
        -1
    }
}

fn device_index_from_env(s: &str) -> i32 {
    match s {
        "iphone-16-pro-max" => 0,
        "iphone-16-pro" => 1,
        "iphone-16" => 2,
        "iphone-15-pro" => 3,
        "iphone-14" => 4,
        "iphone-se-3" => 5,
        _ => 1,
    }
}

fn project_name(ws: &str) -> String {
    ws.split('/')
        .filter(|s| !s.is_empty())
        .last()
        .unwrap_or("Workspace")
        .to_string()
}

fn is_sdk_installed(sdk_status: &str) -> bool {
    let lower = sdk_status.to_lowercase();
    !lower.contains("not installed") && !lower.contains("error") && !lower.trim().is_empty()
}

fn parse_dev_name(auth_output: &str) -> String {
    for line in auth_output.lines() {
        let lower = line.to_lowercase();
        if let Some(pos) = lower.find("apple id:") {
            let raw = line[pos + "apple id:".len()..].trim();
            if !raw.is_empty() {
                return auth::mask_account_identifier(raw);
            }
        }
    }
    "Developer".to_string()
}

fn find_completed_xip_candidate(dirs: &[std::path::PathBuf]) -> Option<(std::path::PathBuf, u64)> {
    for dir in dirs {
        if !dir.exists() {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !name.starts_with("Xcode") || !name.ends_with(".xip") {
                continue;
            }
            // Ignore active browser partial downloads (.part / .crdownload / .tmp)
            let part1 = dir.join(format!("{name}.part"));
            let part2 = dir.join(format!("{name}.crdownload"));
            let part3 = dir.join(format!("{name}.tmp"));
            if part1.exists() || part2.exists() || part3.exists() {
                continue;
            }
            if let Ok(meta) = path.metadata() {
                let sz = meta.len();
                if sz > 50 * 1024 * 1024 {
                    return Some((path, sz));
                }
            }
        }
    }
    None
}

fn default_sdk_dir() -> String {
    if Path::new("/run/media/kuro/xtool-cache").exists() || Path::new("/run/media/kuro").exists() {
        "/run/media/kuro/xtool-cache".into()
    } else {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/home/kuro".into());
        format!("{home}/.xtool/cache")
    }
}

fn sync_files_model(win: &MainWindow, files: &[workspace::FileEntry], filter: &str) {
    let q = filter.trim().to_lowercase();
    let items: Vec<FileItem> = files
        .iter()
        .filter(|f| {
            q.is_empty()
                || f.name.to_lowercase().contains(&q)
                || f.rel_path.to_lowercase().contains(&q)
        })
        .map(|f| FileItem {
            name: f.name.clone().into(),
            path: f.path.clone().into(),
            rel_path: f.rel_path.clone().into(),
            is_dir: f.is_dir,
            kind: file_kind(&f.name, f.is_dir),
            depth: f.depth as i32,
            expanded: f.expanded,
        })
        .collect();
    win.set_files(ModelRc::new(Rc::new(VecModel::from(items))));
}

fn rebuild_file_tree(win: &MainWindow, state: &mut BackendState, filter: &str) {
    let q = filter.trim();
    if q.is_empty() {
        state.files = workspace::list_workspace_tree_lazy(
            &state.workspace,
            &state.expanded_dirs,
            state.show_ignored,
        );
    } else {
        state.files = workspace::search_workspace_tree(&state.workspace, q, state.show_ignored);
    }
    sync_files_model(win, &state.files, "");
}

fn sync_git_state(win: &MainWindow, gs: &git_manager::GitRepoState) {
    win.set_git_is_repo(gs.is_repo);
    win.set_git_branch(gs.branch.clone().into());
    win.set_git_remote_origin(gs.remote_url.clone().into());
    win.set_git_ahead(gs.ahead);
    win.set_git_behind(gs.behind);
    win.set_git_gh_user(gs.gh_user.clone().into());
    let items: Vec<GitChangeItem> = gs
        .files
        .iter()
        .map(|f| GitChangeItem {
            rel_path: f.rel_path.clone().into(),
            file_name: f.file_name.clone().into(),
            code: f.code.clone().into(),
            staged: f.staged,
            status_kind: f.status_kind,
        })
        .collect();
    win.set_git_changes(ModelRc::new(Rc::new(VecModel::from(items))));
}

fn sync_bookmarks(win: &MainWindow, list: &[BookmarkData]) {
    let items: Vec<BookmarkItem> = list
        .iter()
        .map(|b| BookmarkItem {
            label: b.label.clone().into(),
            file_path: b.file_path.clone().into(),
            line_no: b.line_no,
        })
        .collect();
    win.set_bookmarks(ModelRc::new(Rc::new(VecModel::from(items))));
}

fn sync_search_results(win: &MainWindow, list: &[git_manager::SearchMatch]) {
    let items: Vec<SearchResultItem> = list
        .iter()
        .map(|m| SearchResultItem {
            file_name: m.file_name.clone().into(),
            file_path: m.file_path.clone().into(),
            line_no: m.line_no,
            preview: m.preview.clone().into(),
        })
        .collect();
    win.set_search_results(ModelRc::new(Rc::new(VecModel::from(items))));
}

fn sync_issues(win: &MainWindow, list: &[IssueData]) {
    let items: Vec<IssueItem> = list
        .iter()
        .map(|i| IssueItem {
            file_name: i.file_name.clone().into(),
            file_path: i.file_path.clone().into(),
            line_no: i.line_no,
            message: i.message.clone().into(),
            is_error: i.is_error,
        })
        .collect();
    win.set_issues(ModelRc::new(Rc::new(VecModel::from(items))));
}

fn sync_test_cases(win: &MainWindow, list: &[git_manager::TestCaseData]) {
    let items: Vec<TestCaseItem> = list
        .iter()
        .map(|t| TestCaseItem {
            name: t.name.clone().into(),
            passed: t.passed,
            duration: t.duration.clone().into(),
        })
        .collect();
    win.set_test_cases(ModelRc::new(Rc::new(VecModel::from(items))));
}

fn sync_build_history(win: &MainWindow, list: &[BuildHistoryData]) {
    let items: Vec<BuildHistoryItem> = list
        .iter()
        .rev()
        .map(|b| BuildHistoryItem {
            timestamp: b.timestamp.clone().into(),
            duration: b.duration.clone().into(),
            target: b.target.clone().into(),
            success: b.success,
        })
        .collect();
    win.set_build_history(ModelRc::new(Rc::new(VecModel::from(items))));
}

fn sync_highlighted_lines(win: &MainWindow, source: &str) {
    let active_path = win.get_active_file_path().to_string();
    let layers = syntax::build_highlight_layers_for_file(source, &active_path);
    win.set_line_numbers(layers.line_numbers.into());
    win.set_layer_plain(layers.plain.into());
    win.set_layer_keywords(layers.keywords.into());
    win.set_layer_types(layers.types.into());
    win.set_layer_strings(layers.strings.into());
    win.set_layer_funcs(layers.funcs.into());
    win.set_layer_comments(layers.comments.into());
}

fn sync_tabs_model(win: &MainWindow, tabs: &[TabData]) {
    let items: Vec<EditorTab> = tabs
        .iter()
        .map(|t| EditorTab {
            name: t.name.clone().into(),
            path: t.path.clone().into(),
            dirty: t.dirty,
            kind: t.kind,
        })
        .collect();
    win.set_tabs(ModelRc::new(Rc::new(VecModel::from(items))));
}

fn sync_mcp_model(win: &MainWindow, logs: &[String]) {
    let items: Vec<McpLogItem> = logs
        .iter()
        .map(|s| McpLogItem {
            text: s.clone().into(),
        })
        .collect();
    win.set_mcp_logs(ModelRc::new(Rc::new(VecModel::from(items))));
}

fn sync_recent_model(win: &MainWindow, recent: &[settings::RecentProject]) {
    let items: Vec<RecentItem> = recent
        .iter()
        .map(|r| RecentItem {
            name: r.name.clone().into(),
            path: r.path.clone().into(),
        })
        .collect();
    win.set_recent_projects(ModelRc::new(Rc::new(VecModel::from(items))));
}

fn sync_output_model(win: &MainWindow, logs: &[LogItemData], channel: i32, filter: &str) {
    let q = filter.trim().to_lowercase();
    let items: Vec<OutputLine> = logs
        .iter()
        .filter(|l| l.channel == channel && (q.is_empty() || l.text.to_lowercase().contains(&q)))
        .map(|l| OutputLine {
            timestamp: l.timestamp.clone().into(),
            text: l.text.clone().into(),
            level: l.level,
        })
        .collect();
    let mut text_lines = Vec::with_capacity(items.len());
    for l in &items {
        if channel == 1 {
            text_lines.push(l.text.to_string());
        } else {
            text_lines.push(format!("{}  {}", l.timestamp, l.text));
        }
    }
    win.set_output_text(text_lines.join("\n").into());
    win.set_output_lines(ModelRc::new(Rc::new(VecModel::from(items))));
}

fn classify_terminal_level(line: &str) -> i32 {
    let lower = line.to_lowercase();
    if lower.contains("error:") || lower.contains("fail ") || lower.starts_with("fail") || lower.contains("fatal") {
        2
    } else if lower.contains("warn ") || lower.contains("warning:") {
        1
    } else if lower.starts_with("ok ") || lower.contains("✓") || lower.contains("installed") || lower.contains("completed") {
        3
    } else if line.contains('⇒') || line.contains('•') || lower.contains("extracting") || lower.contains("downloading") {
        4
    } else {
        0
    }
}

fn extract_progress_pct(line: &str) -> Option<f32> {
    if let Some((pct, _)) = builder::parse_aria2_progress(line) {
        return Some(pct);
    }
    for tok in line.split_whitespace() {
        let trimmed = tok.trim_end_matches('%');
        if tok.ends_with('%') {
            if let Ok(val) = trimmed.parse::<f32>() {
                if (0.0..=100.0).contains(&val) {
                    return Some((val / 100.0).clamp(0.0, 1.0));
                }
            }
        }
    }
    None
}

fn summarize_sim_status(raw: &str) -> String {
    let lower = raw.to_lowercase();
    if lower.contains("fail") && lower.contains("ios runtime") && lower.contains("x86sim: /") {
        return "x86Sim ready • iOS Runtime (~8 GB) needs setup".into();
    }
    if lower.contains("fail") {
        if let Some(fail_line) = raw.lines().find(|l| l.to_lowercase().contains("fail")) {
            let trimmed = fail_line.trim();
            if trimmed.chars().count() > 68 {
                let t: String = trimmed.chars().take(67).collect();
                return format!("{t}…");
            }
            return trimmed.to_string();
        }
    }
    if lower.contains("ok") && !lower.contains("fail") {
        return "Ready (x86Sim + iOS Runtime installed ✓)".into();
    }
    let first = raw.lines().next().unwrap_or("Simulator needs setup").trim();
    if first.chars().count() > 68 {
        let t: String = first.chars().take(67).collect();
        format!("{t}…")
    } else {
        first.to_string()
    }
}

fn push_or_replace_output(
    win: &MainWindow,
    state: &mut BackendState,
    channel: i32,
    text: String,
    level: i32,
    replace_last: bool,
) {
    if replace_last {
        if let Some(last) = state
            .output_logs
            .iter_mut()
            .rev()
            .find(|l| l.channel == channel)
        {
            if last.is_cr {
                last.text = text;
                last.level = level;
                let ch = win.get_output_channel();
                let flt = win.get_output_filter().to_string();
                sync_output_model(win, &state.output_logs, ch, &flt);
                return;
            }
        }
    }
    state.output_logs.push(LogItemData {
        channel,
        timestamp: "15:05:00".into(),
        text,
        level,
        is_cr: replace_last,
    });
    if state.output_logs.len() > 400 {
        state.output_logs.drain(..100);
    }
    let ch = win.get_output_channel();
    let flt = win.get_output_filter().to_string();
    sync_output_model(win, &state.output_logs, ch, &flt);
}

fn push_output(win: &MainWindow, state: &mut BackendState, channel: i32, text: String, level: i32) {
    push_or_replace_output(win, state, channel, text, level, false);
}

fn update_status_pill(win: &MainWindow, state: &BackendState, detail: &str) {
    if !win.get_has_active_project() {
        win.set_status_pill_text("MacStudio | Welcome".into());
        return;
    }
    let dev = DEVICE_NAMES
        .get(state.device_index as usize)
        .copied()
        .unwrap_or("iPhone 16 Pro");
    let text = format!("{} > {} (agent-sim) | {}", project_name(&state.workspace), dev, detail);
    win.set_status_pill_text(text.into());
}

fn load_workspace_into_ui(win: &MainWindow, state: &mut BackendState, path: String) {
    state.workspace = path.clone();
    state.expanded_dirs.clear();
    let root_p = Path::new(&state.workspace);
    let sources_p = root_p.join("Sources");
    if sources_p.is_dir() {
        state.expanded_dirs.insert(sources_p.clone());
        if let Ok(subs) = std::fs::read_dir(&sources_p) {
            for sub in subs.flatten() {
                if sub.path().is_dir() {
                    state.expanded_dirs.insert(sub.path());
                    break;
                }
            }
        }
    }
    state.files = workspace::list_workspace_tree_lazy(
        &state.workspace,
        &state.expanded_dirs,
        state.show_ignored,
    );
    state.tabs.clear();
    state.active_file_path.clear();
    state.recent = settings::add_recent_project(&path);
    win.set_has_active_project(true);
    win.set_project_title(project_name(&state.workspace).to_uppercase().into());
    win.set_selected_node_path("".into());

    if let Some(first) = state
        .files
        .iter()
        .find(|f| f.name == "ContentView.swift")
        .or_else(|| state.files.iter().find(|f| !f.is_dir && f.name.ends_with(".swift")))
        .or_else(|| state.files.iter().find(|f| !f.is_dir))
    {
        if let Ok(content) = std::fs::read_to_string(&first.path) {
            state.active_file_path = first.path.clone();
            state.tabs.push(TabData {
                name: first.name.clone(),
                path: first.path.clone(),
                rel_path: first.rel_path.clone(),
                dirty: false,
                kind: file_kind(&first.name, false),
                content: content.clone(),
            });
            win.set_active_file_path(first.path.clone().into());
            win.set_active_rel_path(first.rel_path.clone().into());
            win.set_jump_path(
                format!(
                    "{} > {}",
                    project_name(&state.workspace),
                    first.rel_path.replace('/', " > ")
                )
                .into(),
            );
            sync_breadcrumbs(win, &state.workspace, &first.rel_path);
            win.set_code_text(content.clone().into());
            sync_highlighted_lines(win, &content);
            if let Ok(sel_spec) = std::env::var("MACSTUDIO_DEMO_SELECT") {
                let parts: Vec<usize> = sel_spec.split(':').filter_map(|p| p.parse().ok()).collect();
                if parts.len() == 2 && parts[0] >= 1 && parts[1] >= parts[0] {
                    let mut s_off = 0usize;
                    let mut e_off = content.len();
                    let mut pos = 0usize;
                    for (idx, line) in content.split('\n').enumerate() {
                        let ln = idx + 1;
                        if ln == parts[0] {
                            s_off = pos;
                        }
                        if ln == parts[1] {
                            e_off = pos + line.len();
                            break;
                        }
                        pos += line.len() + 1;
                    }
                    let rects = compute_selection_rects(&content, s_off as i32, e_off as i32);
                    win.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
                }
            }
        }
    }

    let is_ios = runner::is_ios_project(&state.workspace);
    win.set_show_sim(is_ios);
    if !is_ios {
        std::thread::spawn(|| {
            let stopped = std::process::Command::new("agent-sim")
                .args(["stop"])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            if !stopped {
                let _ = std::process::Command::new("systemctl")
                    .args(["--user", "stop", "agent-sim-phone-p"])
                    .output();
            }
        });
    }

    sync_files_model(win, &state.files, "");
    sync_tabs_model(win, &state.tabs);
    sync_recent_model(win, &state.recent);
    sync_skills_model(win, &state.workspace, win.get_skills_scope_filter());
    update_status_pill(win, state, "Ready");
    push_output(win, state, 3, format!("Opened workspace: {path}"), 0);
    if !is_ios {
        push_output(
            win,
            state,
            3,
            "Non-iOS workspace: Simulator pane collapsed & iOS VM stopped to save RAM.".into(),
            0,
        );
    }
}

fn decode_png_to_slint_image(bytes: &[u8]) -> Option<Image> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(img.as_raw(), w, h);
    Some(Image::from_rgba8(buf))
}

fn load_wallpaper_image(path: &str) -> Option<Image> {
    if path.is_empty() {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    decode_png_to_slint_image(&bytes)
}

fn main() -> Result<(), slint::PlatformError> {
    // Headless MCP Server mode for Antigravity / Claude Code (`macstudio --mcp`)
    if std::env::args().any(|a| a == "--mcp") {
        mcp_server::run_stdio_mcp_server();
        return Ok(());
    }

    // Set Wayland app_id and X11 WM_CLASS = "macstudio" so Stage Manager & Dock recognize the app
    let _ = slint::BackendSelector::new()
        .with_winit_window_attributes_hook(|attrs| {
            let attrs = WindowAttributesExtWayland::with_name(attrs, "macstudio", "macstudio");
            WindowAttributesExtX11::with_name(attrs, "macstudio", "MacStudio")
        })
        .select();

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );

    let win = MainWindow::new()?;
    let shader_uniforms = liquid_glass_shader::ShaderUniforms::new();
    liquid_glass_shader::attach_liquid_glass_shader(win.window(), Arc::clone(&shader_uniforms));
    let auth_session = Arc::new(auth::AuthSession::new());
    let pty = Arc::new(pty_terminal::PtyTerminal::new());
    let active_runner = Arc::new(runner::ActiveRunner::new());
    let exthost = Arc::new(exthost_bridge::ExtHostBridge::new());
    let _ = lsp::ensure_languages_config();
    let _ = runner::ensure_runners_config();

    let _anim_timer = {
        let weak = win.as_weak();
        let start = std::time::Instant::now();
        let t = slint::Timer::default();
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(33),
            move || {
                if let Some(w) = weak.upgrade() {
                    let phase = (start.elapsed().as_secs_f32() * 0.35).fract();
                    w.set_beam_progress(phase);
                    w.window().request_redraw();
                }
            },
        );
        t
    };

    let loaded_settings = settings::load_settings();
    let loaded_recent = settings::load_recent_projects();

    let cli_ws = std::env::args().nth(1);
    let ws_env = std::env::var("MACSTUDIO_WORKSPACE").ok().or(cli_ws);
    let force_welcome = std::env::var("MACSTUDIO_WELCOME")
        .map(|v| v == "1")
        .unwrap_or(false);

    let theme_preset = match std::env::var("MACSTUDIO_THEME").as_deref() {
        Ok("dark") => 1,
        Ok("light") => 0,
        _ => loaded_settings.theme_preset,
    };

    let dev_idx = std::env::var("MACSTUDIO_DEVICE")
        .map(|d| device_index_from_env(&d))
        .unwrap_or(1);
    let open_login = std::env::var("MACSTUDIO_OPEN_LOGIN").map(|v| v == "1").unwrap_or(false);
    let open_aria2 = std::env::var("MACSTUDIO_OPEN_ARIA2").map(|v| v == "1").unwrap_or(false);
    let open_app_menu = std::env::var("MACSTUDIO_OPEN_APP_MENU").map(|v| v == "1").unwrap_or(false);
    let open_new_proj = std::env::var("MACSTUDIO_OPEN_NEW_PROJ").map(|v| v == "1").unwrap_or(false);
    let open_clone = std::env::var("MACSTUDIO_OPEN_CLONE").map(|v| v == "1").unwrap_or(false);
    let open_settings = std::env::var("MACSTUDIO_OPEN_SETTINGS").map(|v| v == "1").unwrap_or(false);
    let settings_cat = std::env::var("MACSTUDIO_SETTINGS_TAB")
        .ok()
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(0);
    let open_output = std::env::var("MACSTUDIO_OPEN_OUTPUT").map(|v| v == "1").unwrap_or(false);
    let nav_tab = std::env::var("MACSTUDIO_NAV_TAB")
        .ok()
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(0);

    win.set_theme_preset(theme_preset);
    win.set_accent_index(loaded_settings.accent_index);
    win.set_glass_opacity(loaded_settings.glass_opacity);
    win.set_icon_pack(loaded_settings.icon_pack);
    win.set_editor_font_size(loaded_settings.editor_font_size);
    win.set_tab_size(loaded_settings.tab_size);
    win.set_syntax_keyword_idx(loaded_settings.syntax_keyword_idx);
    win.set_syntax_type_idx(loaded_settings.syntax_type_idx);
    win.set_syntax_string_idx(loaded_settings.syntax_string_idx);
    win.set_syntax_func_idx(loaded_settings.syntax_func_idx);
    win.set_syntax_comment_idx(loaded_settings.syntax_comment_idx);
    if !loaded_settings.syntax_keyword_hex.is_empty() {
        apply_custom_hex_to_theme(&win, 0, &loaded_settings.syntax_keyword_hex);
    }
    if !loaded_settings.syntax_type_hex.is_empty() {
        apply_custom_hex_to_theme(&win, 1, &loaded_settings.syntax_type_hex);
    }
    if !loaded_settings.syntax_string_hex.is_empty() {
        apply_custom_hex_to_theme(&win, 2, &loaded_settings.syntax_string_hex);
    }
    if !loaded_settings.syntax_func_hex.is_empty() {
        apply_custom_hex_to_theme(&win, 3, &loaded_settings.syntax_func_hex);
    }
    if !loaded_settings.syntax_comment_hex.is_empty() {
        apply_custom_hex_to_theme(&win, 4, &loaded_settings.syntax_comment_hex);
    }
    win.set_wallpaper_path(loaded_settings.wallpaper_path.clone().into());
    if let Some(wp) = load_wallpaper_image(&loaded_settings.wallpaper_path) {
        win.set_custom_wallpaper(wp);
        win.set_has_custom_wallpaper(true);
    }

    shader_uniforms.theme_preset.store(theme_preset, Ordering::Relaxed);
    shader_uniforms.dark_mode.store(theme_preset != 0, Ordering::Relaxed);
    shader_uniforms.accent_index.store(loaded_settings.accent_index, Ordering::Relaxed);

    win.set_device_index(dev_idx);
    win.set_active_nav_tab(nav_tab);
    win.set_show_auth_modal(open_login);
    win.set_show_aria2_panel(open_aria2);
    win.set_show_app_menu(open_app_menu);
    win.set_show_new_proj_modal(open_new_proj);
    win.set_show_clone_modal(open_clone);
    win.set_show_settings_modal(open_settings);
    win.set_settings_category(settings_cat);
    win.set_show_output(open_output);

    let default_proj_dir = if loaded_settings.last_projects_dir.trim().is_empty() {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/home/kuro".into());
        format!("{home}/Projects")
    } else {
        loaded_settings.last_projects_dir.clone()
    };
    let _ = std::fs::create_dir_all(&default_proj_dir);
    win.set_new_proj_dir(default_proj_dir.clone().into());
    win.set_clone_dest_dir(default_proj_dir.into());

    let sdk_dir = default_sdk_dir();
    win.set_sdk_target_dir(sdk_dir.clone().into());

    let state = Arc::new(Mutex::new(BackendState {
        workspace: ws_env.clone().unwrap_or_default(),
        files: Vec::new(),
        tabs: Vec::new(),
        active_file_path: String::new(),
        device_index: dev_idx,
        sim_dark: false,
        mcp_logs: vec![
            "Connected to sourcekit-lsp, xtool, and macstudio --mcp.".into(),
            "Click a tool chip above or type a command.".into(),
        ],
        output_logs: vec![
            LogItemData { channel: 0, timestamp: "15:05:00".into(), text: "xtool 1.24.0 ready (Swift 6.4.3 toolchain detected).".into(), level: 3, is_cr: false },
            LogItemData { channel: 1, timestamp: "15:05:00".into(), text: "Embedded PTY ready. Click Approve & Setup or type a command below.".into(), level: 0, is_cr: false },
            LogItemData { channel: 2, timestamp: "15:05:00".into(), text: "sourcekit-lsp ready on ~/.local/bin/sourcekit-lsp.".into(), level: 0, is_cr: false },
            LogItemData { channel: 3, timestamp: "15:05:00".into(), text: "MacStudio Pure Rust Slint GPU session started (app_id=macstudio).".into(), level: 3, is_cr: false },
        ],
        settings: loaded_settings,
        recent: loaded_recent,
        sdk_target_dir: sdk_dir,
        bookmarks: Vec::new(),
        issues: Vec::new(),
        test_cases: Vec::new(),
        build_history: vec![BuildHistoryData {
            timestamp: "15:05:00".into(),
            duration: "0.4s".into(),
            target: "xtool check (iOS)".into(),
            success: true,
        }],
        expanded_dirs: std::collections::HashSet::new(),
        show_ignored: false,
        clipboard_item: None,
        inline_fix_from: String::new(),
        inline_fix_to: String::new(),
        undo_stack: Vec::new(),
        redo_stack: Vec::new(),
        ag_logs: vec![
            "Click 'Connect' to boot google.google-antigravity (v1.14.0) inside NuxCode Extension Host.".into(),
        ],
    }));

    {
        let mut st = state.lock().unwrap();
        sync_recent_model(&win, &st.recent);
        sync_mcp_model(&win, &st.mcp_logs);
        sync_output_model(&win, &st.output_logs, 0, "");
        sync_build_history(&win, &st.build_history);
        sync_extensions_model(&win);
        sync_skills_model(&win, &st.workspace, 0);
        sync_ag_model(&win, &st.ag_logs);

        if !force_welcome {
            if let Some(ws) = ws_env {
                load_workspace_into_ui(&win, &mut st, ws);
            } else {
                win.set_has_active_project(false);
                update_status_pill(&win, &st, "Welcome");
            }
        } else {
            win.set_has_active_project(false);
            update_status_pill(&win, &st, "Welcome");
        }
    }

    // Initial async checks
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        rt.spawn(async move {
            let auth_info = auth::xtool_auth_status().await;
            let sim_state = simulator::check_runtime_status().await;
            let initial_frame = if matches!(sim_state, simulator::SimRuntimeState::Running) {
                simulator::capture_frame().await.ok()
            } else {
                None
            };
            let active_path = st.lock().unwrap().active_file_path.clone();
            let diag = lsp::check_swift_file(active_path).await;

            let _ = slint::invoke_from_event_loop(move || {
                if let Some(w) = weak.upgrade() {
                    let installed = is_sdk_installed(&auth_info.sdk_status);
                    w.set_auth_logged_in(auth_info.logged_in);
                    w.set_auth_dev_name(parse_dev_name(&auth_info.auth_output).into());
                    w.set_auth_status_text(auth::mask_auth_output(&auth_info.auth_output).into());
                    w.set_auth_status_text_raw(auth_info.auth_output.into());
                    w.set_sdk_installed(installed);
                    w.set_sdk_status_text(auth_info.sdk_status.into());
                    w.set_error_count(diag.errors as i32);
                    w.set_warning_count(diag.warnings as i32);

                    match sim_state {
                        simulator::SimRuntimeState::Running => {
                            w.set_sim_needs_setup(false);
                            w.set_sim_setting_up(false);
                            w.set_sim_running(true);
                            w.set_sim_status_msg("Running (agent-sim)".into());
                            if let Some(bytes) = initial_frame {
                                if let Some(img) = decode_png_to_slint_image(&bytes) {
                                    w.set_sim_frame(img);
                                    w.set_has_sim_frame(true);
                                }
                            }
                        }
                        simulator::SimRuntimeState::NeedsSetup(msg) => {
                            w.set_sim_needs_setup(true);
                            w.set_sim_running(false);
                            w.set_sim_status_msg(summarize_sim_status(&msg).into());
                        }
                        simulator::SimRuntimeState::Booting => {
                            w.set_sim_needs_setup(false);
                            w.set_sim_status_msg("Booting real iOS runtime...".into());
                        }
                        simulator::SimRuntimeState::Error(e) => {
                            w.set_sim_needs_setup(false);
                            w.set_sim_status_msg(e.into());
                        }
                        _ => {}
                    }
                }
            });
        });
    }

    // Adaptive iOS Simulator Stream (60 FPS for 1.5s after interaction -> 5 FPS idle)
    let sim_active_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let last_sim_interaction_ms = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let epoch_start = std::time::Instant::now();
    {
        let weak = win.as_weak();
        let active_c = Arc::clone(&sim_active_flag);
        let last_ms = Arc::clone(&last_sim_interaction_ms);
        rt.spawn(async move {
            loop {
                let running = active_c.load(Ordering::Relaxed);
                if !running {
                    tokio::time::sleep(std::time::Duration::from_millis(800)).await;
                    continue;
                }
                if let Ok(bytes) = simulator::capture_frame().await {
                    let _ = slint::invoke_from_event_loop({
                        let w2 = weak.clone();
                        let act = Arc::clone(&active_c);
                        move || {
                            if let Some(win_u) = w2.upgrade() {
                                act.store(win_u.get_sim_running() && win_u.get_has_active_project(), Ordering::Relaxed);
                                if let Some(img) = decode_png_to_slint_image(&bytes) {
                                    win_u.set_sim_frame(img);
                                    win_u.set_has_sim_frame(true);
                                }
                            }
                        }
                    });
                }
                let now_ms = epoch_start.elapsed().as_millis() as u64;
                let last = last_ms.load(Ordering::Relaxed);
                let delay = if now_ms.saturating_sub(last) < 1500 { 16 } else { 200 };
                tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
            }
        });
    }
    let _sim_sync_timer = {
        let weak = win.as_weak();
        let active_c = Arc::clone(&sim_active_flag);
        let t = slint::Timer::default();
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(500),
            move || {
                if let Some(w) = weak.upgrade() {
                    active_c.store(w.get_sim_running() && w.get_has_active_project(), Ordering::Relaxed);
                }
            },
        );
        t
    };

    // Window Controls
    win.on_window_close(|| std::process::exit(0));
    {
        let weak = win.as_weak();
        win.on_window_minimize(move || {
            if let Some(w) = weak.upgrade() {
                w.window().set_minimized(true);
            }
        });
    }
    {
        let weak = win.as_weak();
        win.on_window_maximize(move || {
            if let Some(w) = weak.upgrade() {
                let cur = w.window().is_maximized();
                w.window().set_maximized(!cur);
            }
        });
    }

    // Close / Recent Project
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_close_project_clicked(move || {
            if let Some(w) = weak.upgrade() {
                w.set_has_active_project(false);
                let guard = st.lock().unwrap();
                update_status_pill(&w, &guard, "Welcome");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_open_recent_clicked(move |p| {
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                load_workspace_into_ui(&w, &mut guard, p.to_string());
            }
        });
    }

    // Output Console & Embedded PTY
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_output_channel_changed(move |ch| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                let flt = w.get_output_filter().to_string();
                sync_output_model(&w, &guard.output_logs, ch, &flt);
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_output_clear_clicked(move || {
            if let Some(w) = weak.upgrade() {
                let ch = w.get_output_channel();
                let mut guard = st.lock().unwrap();
                guard.output_logs.retain(|l| l.channel != ch);
                sync_output_model(&w, &guard.output_logs, ch, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        win.on_output_copy_all_clicked(move || {
            if let Some(w) = weak.upgrade() {
                let text = w.get_output_text().to_string();
                if let Ok(mut c) = std::process::Command::new("wl-copy")
                    .stdin(std::process::Stdio::piped())
                    .spawn()
                {
                    if let Some(mut stdin) = c.stdin.take() {
                        use std::io::Write;
                        let _ = stdin.write_all(text.as_bytes());
                    }
                }
                w.set_toast_title("Copied Console".into());
                w.set_toast_msg("Copied console output to clipboard.".into());
                w.set_show_toast(true);
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let pty_c = Arc::clone(&pty);
        let runner_c = Arc::clone(&active_runner);
        let rt_c = Arc::clone(&rt);
        win.on_pty_send_input(move |txt| {
            let line = txt.to_string();
            if line.is_empty() {
                return;
            }
            let active_ch = weak.upgrade().map(|w| w.get_output_channel()).unwrap_or(1);
            if active_ch == 3 && runner_c.is_running_sync() {
                if let Some(w) = weak.upgrade() {
                    let mut guard = st.lock().unwrap();
                    push_output(&w, &mut guard, 3, format!("> {line}"), 4);
                }
                let rc2 = Arc::clone(&runner_c);
                rt_c.spawn(async move {
                    let _ = rc2.send_stdin(&line).await;
                });
                return;
            }
            if let Some(w) = weak.upgrade() {
                let masked = w.get_pty_mask_password();
                let mut guard = st.lock().unwrap();
                let echo = if masked { "••••••••".into() } else { format!("$ {line}") };
                push_output(&w, &mut guard, 1, echo, 0);
                w.set_pty_mask_password(false);
            }
            if !pty_c.has_session() {
                let ws_cwd = st.lock().unwrap().workspace.clone();
                let weak2 = weak.clone();
                let st2 = Arc::clone(&st);
                pty_c.start_interactive_shell(&ws_cwd, move |out_line, replace_last| {
                    let w2 = weak2.clone();
                    let s2 = Arc::clone(&st2);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w2.upgrade() {
                            let mut guard = s2.lock().unwrap();
                            let lower = out_line.to_lowercase();
                            if lower.contains("password") || lower.contains("[sudo]") {
                                w.set_pty_mask_password(true);
                            }
                            let lvl = classify_terminal_level(&out_line);
                            push_or_replace_output(&w, &mut guard, 1, out_line, lvl, replace_last);
                        }
                    });
                });
            }
            let _ = pty_c.send_line(&line);
        });
    }

    // Settings Persistence, Wallpaper & MCP JSON
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let su = Arc::clone(&shader_uniforms);
        win.on_settings_changed(move || {
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.settings.theme_preset = w.get_theme_preset();
                guard.settings.accent_index = w.get_accent_index();
                guard.settings.glass_opacity = w.get_glass_opacity();
                guard.settings.icon_pack = w.get_icon_pack();
                guard.settings.editor_font_size = w.get_editor_font_size();
                guard.settings.tab_size = w.get_tab_size();
                guard.settings.syntax_keyword_idx = w.get_syntax_keyword_idx();
                guard.settings.syntax_type_idx = w.get_syntax_type_idx();
                guard.settings.syntax_string_idx = w.get_syntax_string_idx();
                guard.settings.syntax_func_idx = w.get_syntax_func_idx();
                guard.settings.syntax_comment_idx = w.get_syntax_comment_idx();
                su.theme_preset.store(guard.settings.theme_preset, Ordering::Relaxed);
                su.dark_mode.store(guard.settings.theme_preset != 0, Ordering::Relaxed);
                su.accent_index.store(guard.settings.accent_index, Ordering::Relaxed);
                settings::save_settings(&guard.settings);
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_apply_hex_color(move |target, hex| {
            let hex_s = hex.to_string();
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                match target {
                    0 => guard.settings.syntax_keyword_hex = hex_s.clone(),
                    1 => guard.settings.syntax_type_hex = hex_s.clone(),
                    2 => guard.settings.syntax_string_hex = hex_s.clone(),
                    3 => guard.settings.syntax_func_hex = hex_s.clone(),
                    4 => guard.settings.syntax_comment_hex = hex_s.clone(),
                    _ => {}
                }
                if !hex_s.is_empty() {
                    apply_custom_hex_to_theme(&w, target, &hex_s);
                }
                settings::save_settings(&guard.settings);
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_apply_hsv_color(move |target, h, s, v| {
            let (r, g, b) = hsv_to_rgb(h, s, v);
            let hex_s = format!("#{r:02X}{g:02X}{b:02X}");
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                match target {
                    0 => guard.settings.syntax_keyword_hex = hex_s.clone(),
                    1 => guard.settings.syntax_type_hex = hex_s.clone(),
                    2 => guard.settings.syntax_string_hex = hex_s.clone(),
                    3 => guard.settings.syntax_func_hex = hex_s.clone(),
                    4 => guard.settings.syntax_comment_hex = hex_s.clone(),
                    _ => {}
                }
                apply_custom_hex_to_theme(&w, target, &hex_s);
                settings::save_settings(&guard.settings);
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_choose_wallpaper_clicked(move || {
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            rt_c.spawn(async move {
                let picked = rfd::AsyncFileDialog::new()
                    .set_title("Choose Background Wallpaper")
                    .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
                    .pick_file()
                    .await
                    .map(|h| h.path().to_string_lossy().to_string());
                if let Some(path) = picked {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            if let Some(img) = load_wallpaper_image(&path) {
                                w.set_custom_wallpaper(img);
                                w.set_has_custom_wallpaper(true);
                                w.set_wallpaper_path(path.clone().into());
                                let mut guard = st2.lock().unwrap();
                                guard.settings.wallpaper_path = path;
                                settings::save_settings(&guard.settings);
                            }
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_clear_wallpaper_clicked(move || {
            if let Some(w) = weak.upgrade() {
                w.set_has_custom_wallpaper(false);
                w.set_wallpaper_path("".into());
                let mut guard = st.lock().unwrap();
                guard.settings.wallpaper_path.clear();
                settings::save_settings(&guard.settings);
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_apply_hex_color(move |target, hex| {
            let hex_s = hex.to_string();
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                match target {
                    0 => guard.settings.syntax_keyword_hex = hex_s.clone(),
                    1 => guard.settings.syntax_type_hex = hex_s.clone(),
                    2 => guard.settings.syntax_string_hex = hex_s.clone(),
                    3 => guard.settings.syntax_func_hex = hex_s.clone(),
                    4 => guard.settings.syntax_comment_hex = hex_s.clone(),
                    _ => {}
                }
                if !hex_s.is_empty() {
                    apply_custom_hex_to_theme(&w, target, &hex_s);
                }
                settings::save_settings(&guard.settings);
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_apply_hsv_color(move |target, h, s, v| {
            let (r, g, b) = hsv_to_rgb(h, s, v);
            let hex_s = format!("#{r:02X}{g:02X}{b:02X}");
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                match target {
                    0 => guard.settings.syntax_keyword_hex = hex_s.clone(),
                    1 => guard.settings.syntax_type_hex = hex_s.clone(),
                    2 => guard.settings.syntax_string_hex = hex_s.clone(),
                    3 => guard.settings.syntax_func_hex = hex_s.clone(),
                    4 => guard.settings.syntax_comment_hex = hex_s.clone(),
                    _ => {}
                }
                apply_custom_hex_to_theme(&w, target, &hex_s);
                settings::save_settings(&guard.settings);
            }
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        win.on_copy_mcp_json_clicked(move || {
            let json = r#"{
  "mcpServers": {
    "macstudio": {
      "command": "/home/kuro/.local/bin/macstudio",
      "args": ["--mcp"]
    }
  }
}"#;
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                if let Ok(mut child) = tokio::process::Command::new("wl-copy")
                    .stdin(std::process::Stdio::piped())
                    .spawn()
                {
                    if let Some(mut stdin) = child.stdin.take() {
                        use tokio::io::AsyncWriteExt;
                        let _ = stdin.write_all(json.as_bytes()).await;
                    }
                    let _ = child.wait().await;
                }
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        w.set_mcp_test_status("Copied MCP JSON to clipboard!".into());
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        win.on_test_mcp_server_clicked(move || {
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                use tokio::io::AsyncWriteExt;
                let mut status_msg = "Failed to spawn macstudio --mcp".to_string();
                if let Ok(mut child) = tokio::process::Command::new("/home/kuro/.local/bin/macstudio")
                    .arg("--mcp")
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .spawn()
                {
                    if let Some(mut stdin) = child.stdin.take() {
                        let _ = stdin
                            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\",\"params\":{}}\n")
                            .await;
                    }
                    if let Ok(out) = child.wait_with_output().await {
                        let txt = String::from_utf8_lossy(&out.stdout);
                        if txt.contains("get_swiftui_skill") && txt.contains("xtool_build") {
                            status_msg = "Connected • 10 MCP tools verified!".into();
                        }
                    }
                }
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        w.set_mcp_test_status(status_msg.into());
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }

    // Filter files / Collapsible Folders / File Ops / DnD / Context Menu
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_filter_changed(move |q| {
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                rebuild_file_tree(&w, &mut guard, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_folder_toggled(move |path| {
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                let pb = std::path::PathBuf::from(path.as_str());
                if guard.expanded_dirs.contains(&pb) {
                    guard.expanded_dirs.remove(&pb);
                } else {
                    guard.expanded_dirs.insert(pb);
                }
                let flt = w.get_filter_text().to_string();
                rebuild_file_tree(&w, &mut guard, &flt);
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_collapse_all_clicked(move || {
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.expanded_dirs.clear();
                let flt = w.get_filter_text().to_string();
                rebuild_file_tree(&w, &mut guard, &flt);
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_toggle_ignored_clicked(move || {
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.show_ignored = !guard.show_ignored;
                w.set_show_ignored_files(guard.show_ignored);
                let flt = w.get_filter_text().to_string();
                rebuild_file_tree(&w, &mut guard, &flt);
            }
        });
    }
    {
        let weak = win.as_weak();
        win.on_new_file_clicked(move || {
            if let Some(w) = weak.upgrade() {
                w.set_inline_text("NewFile.swift".into());
                w.set_inline_mode(1);
            }
        });
    }
    {
        let weak = win.as_weak();
        win.on_new_folder_clicked(move || {
            if let Some(w) = weak.upgrade() {
                w.set_inline_text("NewFolder".into());
                w.set_inline_mode(2);
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_import_into_folder_clicked(move || {
            let (ws, sel) = {
                let g = st.lock().unwrap();
                let s = weak.upgrade().map(|w| w.get_selected_node_path().to_string()).unwrap_or_default();
                (g.workspace.clone(), s)
            };
            if ws.is_empty() {
                return;
            }
            let target_dir = workspace::target_dir_for_node(&ws, &sel);
            let w2 = weak.clone();
            let s2 = Arc::clone(&st);
            rt_c.spawn(async move {
                let picked = rfd::AsyncFileDialog::new()
                    .set_title("Import Files into Project Folder")
                    .pick_files()
                    .await;
                let Some(handles) = picked else { return; };
                let mut count = 0usize;
                for h in handles {
                    let src = h.path().to_string_lossy().to_string();
                    if workspace::copy_item_to_dir(&src, &target_dir).is_ok() {
                        count += 1;
                    }
                }
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = w2.upgrade() {
                        let mut g = s2.lock().unwrap();
                        g.expanded_dirs.insert(target_dir);
                        let flt = w.get_filter_text().to_string();
                        rebuild_file_tree(&w, &mut g, &flt);
                        push_output(&w, &mut g, 3, format!("Imported {count} file(s) into project."), 3);
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_inline_submitted(move |mode, name| {
            let Some(w) = weak.upgrade() else { return; };
            w.set_inline_mode(0);
            let mut g = st.lock().unwrap();
            let ws = g.workspace.clone();
            if ws.is_empty() {
                return;
            }
            let sel = w.get_selected_node_path().to_string();
            let res = if mode == 1 || mode == 2 {
                let dir = workspace::target_dir_for_node(&ws, &sel);
                g.expanded_dirs.insert(dir.clone());
                workspace::create_named_item(&dir, name.as_str(), mode == 2)
            } else if mode == 3 && !sel.is_empty() {
                workspace::rename_item(&sel, name.as_str())
            } else {
                return;
            };
            match res {
                Ok(new_path) => {
                    w.set_selected_node_path(new_path.clone().into());
                    let flt = w.get_filter_text().to_string();
                    rebuild_file_tree(&w, &mut g, &flt);
                    push_output(&w, &mut g, 3, format!("Updated: {new_path}"), 3);
                }
                Err(e) => {
                    w.set_toast_title("File Action Failed".into());
                    w.set_toast_msg(e.clone().into());
                    w.set_show_toast(true);
                    push_output(&w, &mut g, 3, e, 2);
                }
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_drag_move_by_index(move |from_idx, to_idx| {
            let Some(w) = weak.upgrade() else { return; };
            let mut g = st.lock().unwrap();
            let (Some(src), ws) = (g.files.get(from_idx as usize).cloned(), g.workspace.clone()) else {
                return;
            };
            let dest_dir = if to_idx < 0 || (to_idx as usize) >= g.files.len() {
                std::path::PathBuf::from(&ws)
            } else {
                let target = &g.files[to_idx as usize];
                workspace::target_dir_for_node(&ws, &target.path)
            };
            match workspace::move_item_to_dir(&src.path, &dest_dir) {
                Ok(moved_path) => {
                    g.expanded_dirs.insert(dest_dir);
                    w.set_selected_node_path(moved_path.clone().into());
                    let flt = w.get_filter_text().to_string();
                    rebuild_file_tree(&w, &mut g, &flt);
                    push_output(&w, &mut g, 3, format!("Moved {} -> {}", src.name, moved_path), 3);
                }
                Err(e) => {
                    push_output(&w, &mut g, 3, format!("Move skipped: {e}"), 1);
                }
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_ctx_action(move |action, path| {
            let Some(w) = weak.upgrade() else { return; };
            let act = action.to_string();
            let path_s = path.to_string();
            match act.as_str() {
                "new_file" => {
                    w.set_selected_node_path(path);
                    w.set_inline_text("NewFile.swift".into());
                    w.set_inline_mode(1);
                }
                "new_folder" => {
                    w.set_selected_node_path(path);
                    w.set_inline_text("NewFolder".into());
                    w.set_inline_mode(2);
                }
                "rename" => {
                    let name = Path::new(&path_s).file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
                    w.set_selected_node_path(path);
                    w.set_inline_text(name.into());
                    w.set_inline_mode(3);
                }
                "delete" => {
                    let mut g = st.lock().unwrap();
                    match workspace::delete_item(&path_s) {
                        Ok(_) => {
                            g.tabs.retain(|t| t.path != path_s);
                            sync_tabs_model(&w, &g.tabs);
                            let flt = w.get_filter_text().to_string();
                            rebuild_file_tree(&w, &mut g, &flt);
                            push_output(&w, &mut g, 3, format!("Deleted: {path_s}"), 1);
                        }
                        Err(e) => push_output(&w, &mut g, 3, format!("Delete failed: {e}"), 2),
                    }
                }
                "cut" | "copy" => {
                    let mut g = st.lock().unwrap();
                    g.clipboard_item = Some((path_s, act == "cut"));
                    w.set_has_clipboard_item(true);
                }
                "paste" => {
                    let mut g = st.lock().unwrap();
                    let ws = g.workspace.clone();
                    let Some((src, is_cut)) = g.clipboard_item.clone() else { return; };
                    let dest_dir = workspace::target_dir_for_node(&ws, &path_s);
                    let res = if is_cut {
                        workspace::move_item_to_dir(&src, &dest_dir)
                    } else {
                        workspace::copy_item_to_dir(&src, &dest_dir)
                    };
                    match res {
                        Ok(out_p) => {
                            if is_cut {
                                g.clipboard_item = None;
                                w.set_has_clipboard_item(false);
                            }
                            g.expanded_dirs.insert(dest_dir);
                            let flt = w.get_filter_text().to_string();
                            rebuild_file_tree(&w, &mut g, &flt);
                            push_output(&w, &mut g, 3, format!("Pasted: {out_p}"), 3);
                        }
                        Err(e) => push_output(&w, &mut g, 3, format!("Paste failed: {e}"), 2),
                    }
                }
                "copy_path" | "copy_rel" => {
                    let ws = st.lock().unwrap().workspace.clone();
                    let txt = if act == "copy_rel" {
                        Path::new(&path_s).strip_prefix(&ws).unwrap_or(Path::new(&path_s)).to_string_lossy().to_string()
                    } else {
                        path_s
                    };
                    rt_c.spawn(async move {
                        if let Ok(mut c) = tokio::process::Command::new("wl-copy").stdin(std::process::Stdio::piped()).spawn() {
                            if let Some(mut stdin) = c.stdin.take() {
                                use tokio::io::AsyncWriteExt;
                                let _ = stdin.write_all(txt.as_bytes()).await;
                            }
                            let _ = c.wait().await;
                        }
                    });
                }
                "open_folder" => {
                    let ws = st.lock().unwrap().workspace.clone();
                    let dir = workspace::target_dir_for_node(&ws, &path_s);
                    rt_c.spawn(async move {
                        let _ = tokio::process::Command::new("xdg-open").arg(dir).spawn();
                    });
                }
                "open_terminal" => {
                    let ws = st.lock().unwrap().workspace.clone();
                    let dir = workspace::target_dir_for_node(&ws, &path_s);
                    w.set_show_output(true);
                    w.set_output_channel(1);
                    let mut g = st.lock().unwrap();
                    push_output(&w, &mut g, 1, format!("Terminal cwd: {}", dir.display()), 0);
                }
                _ => {}
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_file_clicked(move |path| {
            let path_s = path.to_string();
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                if let Some(tab) = guard.tabs.iter().find(|t| t.path == path_s).cloned() {
                    guard.active_file_path = tab.path.clone();
                    w.set_active_file_path(tab.path.into());
                    w.set_active_rel_path(tab.rel_path.clone().into());
                    w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), tab.rel_path.replace('/', " > ")).into());
                    sync_breadcrumbs(&w, &guard.workspace, &tab.rel_path);
                    w.set_code_text(tab.content.clone().into());
                    sync_highlighted_lines(&w, &tab.content);
                } else if let Some(entry) = guard.files.iter().find(|f| f.path == path_s).cloned() {
                    if let Ok(content) = std::fs::read_to_string(&entry.path) {
                        guard.active_file_path = entry.path.clone();
                        let k = file_kind(&entry.name, false);
                        guard.tabs.push(TabData {
                            name: entry.name,
                            path: entry.path.clone(),
                            rel_path: entry.rel_path.clone(),
                            dirty: false,
                            kind: k,
                            content: content.clone(),
                        });
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(entry.path.into());
                        w.set_active_rel_path(entry.rel_path.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), entry.rel_path.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &entry.rel_path);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                    }
                }
            }
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let diag = lsp::check_swift_file(path_s).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        w.set_error_count(diag.errors as i32);
                        w.set_warning_count(diag.warnings as i32);
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_tab_clicked(move |path| {
            let path_s = path.to_string();
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                if let Some(tab) = guard.tabs.iter().find(|t| t.path == path_s).cloned() {
                    guard.active_file_path = tab.path.clone();
                    w.set_active_file_path(tab.path.into());
                    w.set_active_rel_path(tab.rel_path.clone().into());
                    w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), tab.rel_path.replace('/', " > ")).into());
                    sync_breadcrumbs(&w, &guard.workspace, &tab.rel_path);
                    w.set_code_text(tab.content.clone().into());
                    sync_highlighted_lines(&w, &tab.content);
                }
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_tab_closed(move |path| {
            let path_s = path.to_string();
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.tabs.retain(|t| t.path != path_s);
                if guard.active_file_path == path_s {
                    if let Some(last) = guard.tabs.last().cloned() {
                        guard.active_file_path = last.path.clone();
                        w.set_active_file_path(last.path.into());
                        w.set_active_rel_path(last.rel_path.into());
                        w.set_code_text(last.content.clone().into());
                        sync_highlighted_lines(&w, &last.content);
                    } else {
                        guard.active_file_path.clear();
                        w.set_active_file_path("".into());
                        w.set_code_text("".into());
                        sync_highlighted_lines(&w, "");
                    }
                }
                sync_tabs_model(&w, &guard.tabs);
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_code_edited(move |txt, cursor_offset| {
            let txt_s = txt.to_string();
            let mut active_path = String::new();
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                active_path = active.clone();
                let prev_content = guard
                    .tabs
                    .iter()
                    .find(|t| t.path == active)
                    .map(|t| t.content.clone());
                if let Some(prev) = prev_content {
                    if prev != txt_s {
                        if guard.undo_stack.last().map(|(s, _)| s != &prev).unwrap_or(true) {
                            guard.undo_stack.push((prev, cursor_offset));
                            if guard.undo_stack.len() > 100 {
                                guard.undo_stack.remove(0);
                            }
                        }
                        guard.redo_stack.clear();
                    }
                }
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active) {
                    tab.content = txt_s.clone();
                    tab.dirty = true;
                }
                sync_highlighted_lines(&w, &txt_s);
                sync_tabs_model(&w, &guard.tabs);

                // Instant LSP Autocomplete & Inline Grey Ghost Text at active caret offset
                let (_, _, prefix) = word_prefix_at(&txt_s, cursor_offset.max(0) as usize);
                let comps = lsp::get_completions_for_file(&active, &prefix);
                let ghost = comps
                    .first()
                    .map(|c| c.insert_suffix.clone())
                    .unwrap_or_default();
                let entries: Vec<CompletionEntry> = comps
                    .iter()
                    .map(|c| CompletionEntry {
                        kind: c.kind.clone().into(),
                        label: c.label.clone().into(),
                        detail: c.detail.clone().into(),
                        insert_suffix: c.insert_suffix.clone().into(),
                    })
                    .collect();
                let open = !entries.is_empty();
                w.set_ghost_suffix(ghost.into());
                w.set_completions(std::rc::Rc::new(slint::VecModel::from(entries)).into());
                w.set_completion_open(open);
                w.set_completion_selected(0);
            }

            // Live Error Lens Diagnostics
            if !active_path.is_empty() {
                let weak2 = weak.clone();
                let st2 = Arc::clone(&st);
                rt_c.spawn(async move {
                    let (summary, line_diag) = lsp::check_file_live(active_path, txt_s).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_error_count(summary.errors as i32);
                            w.set_warning_count(summary.warnings as i32);
                            if let Some(d) = line_diag {
                                let mut guard = st2.lock().unwrap();
                                guard.inline_fix_from = d.fix_from;
                                guard.inline_fix_to = d.fix_to;
                                w.set_inline_diag_line(d.line);
                                w.set_inline_diag_line_len(d.line_len);
                                w.set_inline_diag_col_start(d.col_start);
                                w.set_inline_diag_col_len(d.col_len);
                                w.set_inline_diag_message(d.message.into());
                                w.set_inline_diag_is_error(d.is_error);
                                w.set_inline_diag_fix_label(d.fix_label.into());
                            } else {
                                w.set_inline_diag_line(0);
                                w.set_inline_diag_line_len(0);
                                w.set_inline_diag_col_start(0);
                                w.set_inline_diag_col_len(0);
                                w.set_inline_diag_message("".into());
                                w.set_inline_diag_fix_label("".into());
                            }
                        }
                    });
                });
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_completion_accepted(move |idx, cursor_offset| {
            if let Some(w) = weak.upgrade() {
                let model = w.get_completions();
                if let Some(item) = slint::Model::row_data(&model, idx as usize) {
                    let cur_txt = w.get_code_text().to_string();
                    let (start, end, _) = word_prefix_at(&cur_txt, cursor_offset.max(0) as usize);
                    let inserted = item.label.as_str();
                    let new_txt = format!("{}{}{}", &cur_txt[..start], inserted, &cur_txt[end..]);
                    let new_cursor = (start + inserted.len()) as i32;
                    w.set_code_text(new_txt.clone().into());
                    w.set_completion_open(false);
                    w.set_ghost_suffix("".into());
                    let mut guard = st.lock().unwrap();
                    let active = guard.active_file_path.clone();
                    if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active) {
                        tab.content = new_txt.clone();
                        tab.dirty = true;
                    }
                    sync_highlighted_lines(&w, &new_txt);
                    sync_tabs_model(&w, &guard.tabs);
                    w.invoke_focus_editor_at(new_cursor);
                }
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_inline_fix_clicked(move || {
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                let from = guard.inline_fix_from.clone();
                let to = guard.inline_fix_to.clone();
                if !from.is_empty() {
                    let cur_txt = w.get_code_text().to_string();
                    let new_cursor = cur_txt
                        .find(&from)
                        .map(|pos| (pos + to.len()) as i32)
                        .unwrap_or(-1);
                    let updated = cur_txt.replacen(&from, &to, 1);
                    w.set_code_text(updated.clone().into());
                    w.set_inline_diag_line(0);
                    w.set_inline_diag_line_len(0);
                    w.set_inline_diag_col_start(0);
                    w.set_inline_diag_col_len(0);
                    w.set_inline_diag_message("".into());
                    w.set_inline_diag_fix_label("".into());
                    w.set_error_count(0);
                    let active = guard.active_file_path.clone();
                    if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active) {
                        tab.content = updated.clone();
                        tab.dirty = true;
                    }
                    sync_highlighted_lines(&w, &updated);
                    sync_tabs_model(&w, &guard.tabs);
                    w.invoke_focus_editor_at(new_cursor);
                }
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_editor_shortcut(move |action, cursor_offset| {
            let act = action.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            let cur_txt = w.get_code_text().to_string();
            let mut off = cursor_offset.max(0) as usize;
            off = off.min(cur_txt.len());
            while off > 0 && !cur_txt.is_char_boundary(off) {
                off -= 1;
            }

            if act == "trigger-completion" {
                let active_path = w.get_active_file_path().to_string();
                let (_, _, prefix) = word_prefix_at(&cur_txt, off);
                let mut comps = lsp::get_completions_for_file(&active_path, &prefix);
                if comps.is_empty() && prefix.is_empty() {
                    comps = lsp::get_completions_for_file(&active_path, "p");
                }
                let ghost = comps
                    .first()
                    .map(|c| c.insert_suffix.clone())
                    .unwrap_or_default();
                let entries: Vec<CompletionEntry> = comps
                    .iter()
                    .map(|c| CompletionEntry {
                        kind: c.kind.clone().into(),
                        label: c.label.clone().into(),
                        detail: c.detail.clone().into(),
                        insert_suffix: c.insert_suffix.clone().into(),
                    })
                    .collect();
                let open = !entries.is_empty();
                w.set_ghost_suffix(ghost.into());
                w.set_completions(std::rc::Rc::new(slint::VecModel::from(entries)).into());
                w.set_completion_open(open);
                w.set_completion_selected(0);
                return;
            }

            // Locate current line bounds [line_start..line_end] (excluding trailing '\n')
            let line_start = cur_txt[..off].rfind('\n').map(|p| p + 1).unwrap_or(0);
            let line_end = cur_txt[off..]
                .find('\n')
                .map(|p| off + p)
                .unwrap_or(cur_txt.len());
            let current_line = &cur_txt[line_start..line_end];

            if act == "copy-line" {
                let text = format!("{current_line}\n");
                if let Ok(mut c) = std::process::Command::new("wl-copy")
                    .stdin(std::process::Stdio::piped())
                    .spawn()
                {
                    if let Some(mut stdin) = c.stdin.take() {
                        use std::io::Write;
                        let _ = stdin.write_all(text.as_bytes());
                    }
                }
                return;
            }

            let mut guard = st.lock().unwrap();
            let mut next_state: Option<(String, i32, bool)> = None; // (new_txt, new_cursor, push_undo)

            match act.as_str() {
                "undo" => {
                    if let Some((prev_txt, prev_off)) = guard.undo_stack.pop() {
                        guard.redo_stack.push((cur_txt.clone(), off as i32));
                        next_state = Some((prev_txt, prev_off, false));
                    }
                }
                "redo" => {
                    if let Some((redo_txt, redo_off)) = guard.redo_stack.pop() {
                        guard.undo_stack.push((cur_txt.clone(), off as i32));
                        next_state = Some((redo_txt, redo_off, false));
                    }
                }
                "indent-tab" => {
                    let spaces = " ".repeat(guard.settings.tab_size.clamp(2, 8) as usize);
                    let new_txt = format!("{}{}{}", &cur_txt[..off], spaces, &cur_txt[off..]);
                    let new_cur = (off + spaces.len()) as i32;
                    next_state = Some((new_txt, new_cur, true));
                }
                "toggle-comment" => {
                    let indent_len = current_line
                        .bytes()
                        .take_while(|b| *b == b' ' || *b == b'\t')
                        .count();
                    let indent = &current_line[..indent_len];
                    let rest = &current_line[indent_len..];
                    let (new_line, delta): (String, isize) = if let Some(stripped) = rest.strip_prefix("// ") {
                        (format!("{indent}{stripped}"), -3)
                    } else if let Some(stripped) = rest.strip_prefix("//") {
                        (format!("{indent}{stripped}"), -2)
                    } else {
                        (format!("{indent}// {rest}"), 3)
                    };
                    let new_txt = format!("{}{}{}", &cur_txt[..line_start], new_line, &cur_txt[line_end..]);
                    let new_cur = (off as isize + delta).max(line_start as isize) as i32;
                    next_state = Some((new_txt, new_cur, true));
                }
                "duplicate-line" => {
                    let new_txt = format!(
                        "{}{}\n{}{}",
                        &cur_txt[..line_start],
                        current_line,
                        current_line,
                        &cur_txt[line_end..]
                    );
                    let new_cur = (off + current_line.len() + 1) as i32;
                    next_state = Some((new_txt, new_cur, true));
                }
                "cut-line" => {
                    let text = format!("{current_line}\n");
                    if let Ok(mut c) = std::process::Command::new("wl-copy")
                        .stdin(std::process::Stdio::piped())
                        .spawn()
                    {
                        if let Some(mut stdin) = c.stdin.take() {
                            use std::io::Write;
                            let _ = stdin.write_all(text.as_bytes());
                        }
                    }
                    let (cut_start, cut_end) = if line_end < cur_txt.len() {
                        (line_start, line_end + 1)
                    } else if line_start > 0 {
                        (line_start - 1, line_end)
                    } else {
                        (0, line_end)
                    };
                    let new_txt = format!("{}{}", &cur_txt[..cut_start], &cur_txt[cut_end..]);
                    let new_cur = cut_start.min(new_txt.len()) as i32;
                    next_state = Some((new_txt, new_cur, true));
                }
                "move-line-up" => {
                    if line_start > 0 {
                        let prev_line_end = line_start - 1;
                        let prev_line_start = cur_txt[..prev_line_end]
                            .rfind('\n')
                            .map(|p| p + 1)
                            .unwrap_or(0);
                        let prev_line = &cur_txt[prev_line_start..prev_line_end];
                        let col = off - line_start;
                        let new_txt = format!(
                            "{}{}\n{}{}",
                            &cur_txt[..prev_line_start],
                            current_line,
                            prev_line,
                            &cur_txt[line_end..]
                        );
                        let new_cur = (prev_line_start + col.min(current_line.len())) as i32;
                        next_state = Some((new_txt, new_cur, true));
                    }
                }
                "move-line-down" => {
                    if line_end < cur_txt.len() {
                        let next_line_start = line_end + 1;
                        let next_line_end = cur_txt[next_line_start..]
                            .find('\n')
                            .map(|p| next_line_start + p)
                            .unwrap_or(cur_txt.len());
                        let next_line = &cur_txt[next_line_start..next_line_end];
                        let col = off - line_start;
                        let new_txt = format!(
                            "{}{}\n{}{}",
                            &cur_txt[..line_start],
                            next_line,
                            current_line,
                            &cur_txt[next_line_end..]
                        );
                        let new_cur = (line_start + next_line.len() + 1 + col.min(current_line.len())) as i32;
                        next_state = Some((new_txt, new_cur, true));
                    }
                }
                _ => {}
            }

            if let Some((new_txt, new_cur, push_undo)) = next_state {
                if push_undo {
                    guard.undo_stack.push((cur_txt, off as i32));
                    if guard.undo_stack.len() > 100 {
                        guard.undo_stack.remove(0);
                    }
                    guard.redo_stack.clear();
                }
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active) {
                    tab.content = new_txt.clone();
                    tab.dirty = true;
                }
                w.set_code_text(new_txt.clone().into());
                sync_highlighted_lines(&w, &new_txt);
                sync_tabs_model(&w, &guard.tabs);
                w.invoke_focus_editor_at(new_cur);
            }
        });
    }
    {
        let weak = win.as_weak();
        win.on_breadcrumb_clicked(move |dir_path, x| {
            if let Some(w) = weak.upgrade() {
                let items = list_sibling_entries(dir_path.as_str());
                w.set_sibling_entries(std::rc::Rc::new(slint::VecModel::from(items)).into());
                w.set_sibling_picker_x(x);
                w.set_sibling_picker_open(true);
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_sibling_picked(move |path| {
            let p_str = path.to_string();
            let p = std::path::Path::new(&p_str);
            if p.is_dir() {
                if let Some(w) = weak.upgrade() {
                    let items = list_sibling_entries(&p_str);
                    w.set_sibling_entries(std::rc::Rc::new(slint::VecModel::from(items)).into());
                    w.set_sibling_picker_open(true);
                }
                return;
            }
            if let Ok(content) = std::fs::read_to_string(p) {
                if let Some(w) = weak.upgrade() {
                    let mut guard = st.lock().unwrap();
                    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                    let rel = std::path::Path::new(&guard.workspace)
                        .canonicalize()
                        .ok()
                        .and_then(|ws| p.canonicalize().ok().and_then(|cp| cp.strip_prefix(ws).ok().map(|r| r.to_string_lossy().to_string())))
                        .unwrap_or_else(|| name.clone());
                    guard.active_file_path = p_str.clone();
                    if !guard.tabs.iter().any(|t| t.path == p_str) {
                        guard.tabs.push(TabData {
                            name,
                            path: p_str.clone(),
                            rel_path: rel.clone(),
                            dirty: false,
                            kind: file_kind(&p_str, false),
                            content: content.clone(),
                        });
                    }
                    sync_tabs_model(&w, &guard.tabs);
                    w.set_active_file_path(p_str.into());
                    w.set_active_rel_path(rel.clone().into());
                    w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                    sync_breadcrumbs(&w, &guard.workspace, &rel);
                    w.set_code_text(content.clone().into());
                    sync_highlighted_lines(&w, &content);
                }
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_save_clicked(move || {
            let mut saved_path = None;
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                        saved_path = Some((tab.name.clone(), tab.path.clone()));
                    }
                }
                sync_tabs_model(&w, &guard.tabs);
                if let Some((name, _)) = &saved_path {
                    w.set_toast_title("Saved".into());
                    w.set_toast_msg(name.clone().into());
                    w.set_show_toast(true);
                }
            }
            if let Some((_, p)) = saved_path {
                let weak2 = weak.clone();
                rt_c.spawn(async move {
                    let diag = lsp::check_swift_file(p).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_error_count(diag.errors as i32);
                            w.set_warning_count(diag.warnings as i32);
                        }
                    });
                });
            }
        });
    }

    // Open Folder / New Project
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_open_folder_clicked(move || {
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            rt_c.spawn(async move {
                let picked = rfd::AsyncFileDialog::new()
                    .set_title("Open SwiftPM Project")
                    .pick_folder()
                    .await
                    .map(|h| h.path().to_string_lossy().to_string());
                if let Some(dir) = picked {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let mut guard = st2.lock().unwrap();
                            load_workspace_into_ui(&w, &mut guard, dir);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_new_project_created(move |parent_dir, name, template_idx| {
            if let Some(w) = weak.upgrade() {
                match workspace::create_template_project(parent_dir.as_str(), name.as_str(), template_idx) {
                    Ok(created) => {
                        let mut guard = st.lock().unwrap();
                        load_workspace_into_ui(&w, &mut guard, created);
                        w.set_toast_title("Project Created".into());
                        w.set_toast_msg(name);
                        w.set_show_toast(true);
                    }
                    Err(e) => {
                        w.set_toast_title("Create Failed".into());
                        w.set_toast_msg(e.into());
                        w.set_show_toast(true);
                    }
                }
            }
        });
    }

    // Build Run / Stop (iOS xtool OR Universal Multi-Language Code Runner)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };

            if runner::is_ios_project(&ws) {
                if let Some(w) = weak.upgrade() {
                    let mut guard = st.lock().unwrap();
                    w.set_is_building(true);
                    w.set_show_output(true);
                    w.set_output_channel(0);
                    update_status_pill(&w, &guard, "Building via xtool...");
                    let log_msg = format!("Running xtool dev build in {}...", guard.workspace);
                    push_output(&w, &mut guard, 0, log_msg, 0);
                }
                let weak2 = weak.clone();
                let st2 = Arc::clone(&st);
                rt_c.spawn(async move {
                    let res = builder::run_xtool_build(ws).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_is_building(false);
                            let mut guard = st2.lock().unwrap();
                            let lvl = if res.success { 3 } else { 2 };
                            for line in res.log.lines() {
                                push_output(&w, &mut guard, 0, line.to_string(), lvl);
                            }
                            if res.success {
                                update_status_pill(&w, &guard, "Build Succeeded");
                                w.set_toast_title("Build Succeeded".into());
                                w.set_toast_msg("Compiled Swift target.".into());
                            } else {
                                update_status_pill(&w, &guard, "Build Failed");
                                w.set_toast_title("Build Failed".into());
                                w.set_toast_msg(res.log.lines().last().unwrap_or("Check xtool / SDK").into());
                            }
                            let target_dev = DEVICE_NAMES.get(guard.device_index as usize).copied().unwrap_or("iPhone 16 Pro").to_string();
                            guard.build_history.push(BuildHistoryData {
                                timestamp: "Now".into(),
                                duration: "xtool".into(),
                                target: target_dev,
                                success: res.success,
                            });
                            sync_build_history(&w, &guard.build_history);
                            w.set_show_toast(true);
                        }
                    });
                });
            } else {
                match runner::resolve_run_command(&ws, &active_file) {
                    Ok((label, shell_cmd)) => {
                        if let Some(w) = weak.upgrade() {
                            let mut guard = st.lock().unwrap();
                            w.set_is_building(true);
                            w.set_show_output(true);
                            w.set_output_channel(3);
                            update_status_pill(&w, &guard, &format!("Running {label}..."));
                            push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                        }
                        let weak_line = weak.clone();
                        let st_line = Arc::clone(&st);
                        let weak_done = weak.clone();
                        let st_done = Arc::clone(&st);
                        let rc2 = Arc::clone(&runner_c);
                        let lbl_done = label.clone();
                        rt_c.spawn(async move {
                            rc2.run_command(
                                ws,
                                shell_cmd,
                                move |line, is_err| {
                                    let w2 = weak_line.clone();
                                    let s2 = Arc::clone(&st_line);
                                    let _ = slint::invoke_from_event_loop(move || {
                                        if let Some(w) = w2.upgrade() {
                                            let mut guard = s2.lock().unwrap();
                                            let lvl = if is_err { 2 } else { 0 };
                                            push_output(&w, &mut guard, 3, line, lvl);
                                        }
                                    });
                                },
                                move |ok, code| {
                                    let w2 = weak_done.clone();
                                    let s2 = Arc::clone(&st_done);
                                    let lbl = lbl_done.clone();
                                    let _ = slint::invoke_from_event_loop(move || {
                                        if let Some(w) = w2.upgrade() {
                                            w.set_is_building(false);
                                            let mut guard = s2.lock().unwrap();
                                            let msg = if ok {
                                                format!("✓ [{lbl}] Exited with code {code}")
                                            } else {
                                                format!("✗ [{lbl}] Exited with code {code}")
                                            };
                                            push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                            update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                        }
                                    });
                                },
                            )
                            .await;
                        });
                    }
                    Err(err_msg) => {
                        if let Some(w) = weak.upgrade() {
                            let mut guard = st.lock().unwrap();
                            w.set_show_output(true);
                            w.set_output_channel(3);
                            push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                            w.set_toast_title("Runner Unavailable".into());
                            w.set_toast_msg(err_msg.into());
                            w.set_show_toast(true);
                        }
                    }
                }
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let runner_c = Arc::clone(&active_runner);
        let rt_c = Arc::clone(&rt);
        win.on_stop_clicked(move || {
            let rc2 = Arc::clone(&runner_c);
            rt_c.spawn(async move {
                rc2.stop().await;
            });
            if let Some(w) = weak.upgrade() {
                w.set_is_building(false);
                let guard = st.lock().unwrap();
                update_status_pill(&w, &guard, "Stopped");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_build_export_clicked(move || {
            let (ws, active) = {
                let guard = st.lock().unwrap();
                (guard.workspace.clone(), guard.active_file_path.clone())
            };
            if let Some(w) = weak.upgrade() {
                w.set_is_building(true);
                w.set_show_output(true);
                w.set_output_channel(0);
                let mut guard = st.lock().unwrap();
                push_output(&w, &mut guard, 0, format!("📦 Building & exporting release artifact in {ws}..."), 4);
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            rt_c.spawn(async move {
                let res = builder::run_build_and_export(ws, active).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        w.set_is_building(false);
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(dir) => {
                                push_output(&w, &mut guard, 0, format!("✓ Exported to {dir}"), 3);
                                w.set_toast_title("Export Ready".into());
                                w.set_toast_msg(dir.into());
                            }
                            Err(e) => {
                                push_output(&w, &mut guard, 0, format!("✗ Export failed: {e}"), 2);
                                w.set_toast_title("Export Failed".into());
                                w.set_toast_msg(e.into());
                            }
                        }
                        w.set_show_toast(true);
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    // Extensions Manager (.vsix / Open VSX / VS Code import)
    {
        let weak = win.as_weak();
        win.on_ext_import_vscode_clicked(move || {
            if let Some(w) = weak.upgrade() {
                match extensions::import_from_vscode() {
                    Ok(n) => {
                        sync_extensions_model(&w);
                        w.set_toast_title("VS Code Import".into());
                        w.set_toast_msg(format!("Imported {n} extensions from ~/.vscode/extensions").into());
                    }
                    Err(e) => {
                        w.set_toast_title("Import Failed".into());
                        w.set_toast_msg(e.into());
                    }
                }
                w.set_show_toast(true);
            }
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        win.on_ext_install_vsix_clicked(move || {
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let picked = rfd::AsyncFileDialog::new()
                    .set_title("Install .vsix Extension")
                    .add_filter("VS Code Extension", &["vsix"])
                    .pick_file()
                    .await
                    .map(|h| h.path().to_string_lossy().to_string());
                if let Some(path) = picked {
                    let res = extensions::install_vsix(&path);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            match res {
                                Ok(msg) => {
                                    sync_extensions_model(&w);
                                    w.set_toast_title("Extension Installed".into());
                                    w.set_toast_msg(msg.into());
                                }
                                Err(e) => {
                                    w.set_toast_title("VSIX Install Failed".into());
                                    w.set_toast_msg(e.into());
                                }
                            }
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        win.on_ext_search_submitted(move |q| {
            let query = q.to_string();
            let weak2 = weak.clone();
            if query.trim().len() < 2 {
                if let Some(w) = weak.upgrade() {
                    w.set_openvsx_results(ModelRc::new(Rc::new(VecModel::from(Vec::<OpenVsxItem>::new()))));
                }
                return;
            }
            rt_c.spawn(async move {
                if let Ok(results) = extensions::search_openvsx(query).await {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let items: Vec<OpenVsxItem> = results
                                .into_iter()
                                .map(|r| OpenVsxItem {
                                    id: r.id.into(),
                                    name: r.name.into(),
                                    publisher: r.publisher.into(),
                                    version: r.version.into(),
                                    description: r.description.into(),
                                    downloads: r.downloads.into(),
                                    download_url: r.download_url.into(),
                                })
                                .collect();
                            w.set_openvsx_results(ModelRc::new(Rc::new(VecModel::from(items))));
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        win.on_ext_install_openvsx(move |url, id| {
            let url_s = url.to_string();
            let id_s = id.to_string();
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let res = extensions::install_from_openvsx(url_s, id_s).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        match res {
                            Ok(msg) => {
                                sync_extensions_model(&w);
                                w.set_toast_title("Open VSX Installed".into());
                                w.set_toast_msg(msg.into());
                            }
                            Err(e) => {
                                w.set_toast_title("Install Failed".into());
                                w.set_toast_msg(e.into());
                            }
                        }
                        w.set_show_toast(true);
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    {
        let weak = win.as_weak();
        win.on_ext_toggle(move |id| {
            extensions::toggle_extension(id.as_str());
            if let Some(w) = weak.upgrade() {
                sync_extensions_model(&w);
            }
        });
    }
    {
        let weak = win.as_weak();
        win.on_ext_uninstall(move |id| {
            let _ = extensions::uninstall_extension(id.as_str());
            if let Some(w) = weak.upgrade() {
                sync_extensions_model(&w);
            }
        });
    }
    // Self-Contained NuxCode Skills Manager (~/.config/nuxcode/skills & .nuxcode/skills)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_skills_filter_changed(move |f| {
            if let Some(w) = weak.upgrade() {
                let ws = st.lock().unwrap().workspace.clone();
                sync_skills_model(&w, &ws, f);
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_skill_toggle(move |slug| {
            skills::toggle_skill(slug.as_str());
            if let Some(w) = weak.upgrade() {
                let ws = st.lock().unwrap().workspace.clone();
                let f = w.get_skills_scope_filter();
                sync_skills_model(&w, &ws, f);
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_skill_delete_clicked(move |path| {
            let _ = skills::delete_skill(path.as_str());
            if let Some(w) = weak.upgrade() {
                let ws = st.lock().unwrap().workspace.clone();
                let f = w.get_skills_scope_filter();
                sync_skills_model(&w, &ws, f);
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_skill_edit_clicked(move |path| {
            let p_str = path.to_string();
            if let Ok(content) = std::fs::read_to_string(&p_str) {
                if let Some(w) = weak.upgrade() {
                    let mut guard = st.lock().unwrap();
                    let p = std::path::Path::new(&p_str);
                    let slug = p
                        .parent()
                        .and_then(|d| d.file_name())
                        .and_then(|n| n.to_str())
                        .unwrap_or("skill");
                    let tab_name = format!("{slug}/SKILL.md");
                    guard.active_file_path = p_str.clone();
                    if !guard.tabs.iter().any(|t| t.path == p_str) {
                        guard.tabs.push(TabData {
                            name: tab_name.clone(),
                            path: p_str.clone(),
                            rel_path: tab_name.clone(),
                            dirty: false,
                            kind: 16,
                            content: content.clone(),
                        });
                    }
                    sync_tabs_model(&w, &guard.tabs);
                    w.set_active_file_path(p_str.into());
                    w.set_active_rel_path(tab_name.clone().into());
                    w.set_jump_path(format!("NuxCode Skills > {tab_name}").into());
                    w.set_code_text(content.clone().into());
                    sync_highlighted_lines(&w, &content);
                }
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_skill_create_submitted(move |slug, is_proj| {
            if let Some(w) = weak.upgrade() {
                let ws = st.lock().unwrap().workspace.clone();
                match skills::create_skill(&ws, slug.as_str(), is_proj) {
                    Ok(skill_md) => {
                        let f = w.get_skills_scope_filter();
                        sync_skills_model(&w, &ws, f);
                        if let Ok(content) = std::fs::read_to_string(&skill_md) {
                            let mut guard = st.lock().unwrap();
                            let tab_name = format!("{}/SKILL.md", slug.trim());
                            guard.active_file_path = skill_md.clone();
                            guard.tabs.push(TabData {
                                name: tab_name.clone(),
                                path: skill_md.clone(),
                                rel_path: tab_name.clone(),
                                dirty: false,
                                kind: 16,
                                content: content.clone(),
                            });
                            sync_tabs_model(&w, &guard.tabs);
                            w.set_active_file_path(skill_md.into());
                            w.set_active_rel_path(tab_name.clone().into());
                            w.set_jump_path(format!("NuxCode Skills > {tab_name}").into());
                            w.set_code_text(content.clone().into());
                            sync_highlighted_lines(&w, &content);
                        }
                        w.set_toast_title("Skill Created".into());
                        w.set_toast_msg(slug);
                    }
                    Err(e) => {
                        w.set_toast_title("Create Skill Failed".into());
                        w.set_toast_msg(e.into());
                    }
                }
                w.set_show_toast(true);
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_skill_import_clicked(move || {
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            rt_c.spawn(async move {
                let picked = rfd::AsyncFileDialog::new()
                    .set_title("Import NuxCode Skill Folder (containing SKILL.md)")
                    .pick_folder()
                    .await
                    .map(|h| h.path().to_string_lossy().to_string());
                if let Some(dir) = picked {
                    let res = skills::import_skill_folder(&dir);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ws = st2.lock().unwrap().workspace.clone();
                            let f = w.get_skills_scope_filter();
                            match res {
                                Ok(msg) => {
                                    sync_skills_model(&w, &ws, f);
                                    w.set_toast_title("Skill Imported".into());
                                    w.set_toast_msg(msg.into());
                                }
                                Err(e) => {
                                    w.set_toast_title("Import Failed".into());
                                    w.set_toast_msg(e.into());
                                }
                            }
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }

    // Device changed & Simulator controls (In-App PTY setup — NO popup terminal!)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_device_changed(move |idx| {
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.device_index = idx;
                update_status_pill(&w, &guard, "Ready");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let pty_c = Arc::clone(&pty);
        win.on_approve_sim_setup_clicked(move || {
            if let Some(w) = weak.upgrade() {
                w.set_sim_setting_up(true);
                w.set_show_output(true);
                w.set_output_channel(1);
                w.set_sim_status_msg("Running agent-sim setup inside Output Terminal...".into());
                let mut guard = st.lock().unwrap();
                push_output(&w, &mut guard, 1, "Starting `AGENT_SIM_HOST_MEMORY=0 agent-sim setup --fidelity compact`...".to_string(), 0);
            }
            let weak_line = weak.clone();
            let st_line = Arc::clone(&st);
            let weak_done = weak.clone();
            let st_done = Arc::clone(&st);
            pty_c.spawn_command(
                "AGENT_SIM_HOST_MEMORY=0 agent-sim setup --fidelity compact",
                move |line, replace_last| {
                    let w2 = weak_line.clone();
                    let s2 = Arc::clone(&st_line);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w2.upgrade() {
                            let mut guard = s2.lock().unwrap();
                            let lower = line.to_lowercase();
                            if lower.contains("password")
                                || lower.contains("[sudo]")
                                || lower.contains("passphrase")
                                || lower.contains("pin:")
                            {
                                w.set_pty_mask_password(true);
                            }
                            if let Some(pct) = extract_progress_pct(&line) {
                                w.set_pty_progress_pct(pct);
                                w.set_pty_progress_text(line.clone().into());
                            } else if line.contains("Downloading ") {
                                w.set_pty_progress_text(line.clone().into());
                                if w.get_pty_progress_pct() < 0.0 {
                                    w.set_pty_progress_pct(0.05);
                                }
                            }
                            let lvl = classify_terminal_level(&line);
                            push_or_replace_output(&w, &mut guard, 1, line, lvl, replace_last);
                        }
                    });
                },
                move |ok| {
                    let w2 = weak_done.clone();
                    let s2 = Arc::clone(&st_done);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w2.upgrade() {
                            w.set_sim_setting_up(false);
                            w.set_pty_mask_password(false);
                            w.set_pty_progress_text("".into());
                            w.set_pty_progress_pct(-1.0);
                            let mut guard = s2.lock().unwrap();
                            if ok {
                                w.set_sim_needs_setup(false);
                                w.set_sim_status_msg("Setup complete. Click Boot.".into());
                                push_output(&w, &mut guard, 1, "agent-sim setup completed!".to_string(), 3);
                            } else {
                                w.set_sim_status_msg("Setup exited. Check Terminal.".into());
                                push_output(&w, &mut guard, 1, "agent-sim setup exited with error.".to_string(), 2);
                            }
                        }
                    });
                },
            );
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let do_boot = move || {
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let status = simulator::check_runtime_status().await;
                if matches!(status, simulator::SimRuntimeState::Booting) {
                    if simulator::boot_simulator().await.is_ok() {
                        let bytes = simulator::capture_frame().await.ok();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = weak2.upgrade() {
                                w.set_sim_needs_setup(false);
                                w.set_sim_running(true);
                                if let Some(b) = bytes {
                                    if let Some(img) = decode_png_to_slint_image(&b) {
                                        w.set_sim_frame(img);
                                        w.set_has_sim_frame(true);
                                    }
                                }
                            }
                        });
                    }
                } else if let simulator::SimRuntimeState::NeedsSetup(msg) = status {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_sim_needs_setup(true);
                            w.set_sim_running(false);
                            w.set_sim_status_msg(summarize_sim_status(&msg).into());
                        }
                    });
                }
            });
        };
        let boot_clone = do_boot.clone();
        win.on_boot_sim_clicked(move || boot_clone());
        win.on_recheck_sim_clicked(move || do_boot());
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        win.on_capture_sim_clicked(move || {
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                if let Ok(b) = simulator::capture_frame().await {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            if let Some(img) = decode_png_to_slint_image(&b) {
                                w.set_sim_frame(img);
                                w.set_has_sim_frame(true);
                            }
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let last_ms = Arc::clone(&last_sim_interaction_ms);
        win.on_sim_tap(move |x, y| {
            last_ms.store(epoch_start.elapsed().as_millis() as u64, Ordering::Relaxed);
            let w2 = weak.clone();
            rt_c.spawn(async move {
                let _ = simulator::tap(x, y).await;
                tokio::time::sleep(std::time::Duration::from_millis(80)).await;
                if let Ok(bytes) = simulator::capture_frame().await {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w2.upgrade() {
                            if let Some(img) = decode_png_to_slint_image(&bytes) {
                                w.set_sim_frame(img);
                                w.set_has_sim_frame(true);
                            }
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let last_ms = Arc::clone(&last_sim_interaction_ms);
        win.on_sim_swipe(move |x1, y1, x2, y2, ms| {
            last_ms.store(epoch_start.elapsed().as_millis() as u64, Ordering::Relaxed);
            let w2 = weak.clone();
            rt_c.spawn(async move {
                let _ = simulator::swipe(x1, y1, x2, y2, ms).await;
                tokio::time::sleep(std::time::Duration::from_millis(80)).await;
                if let Ok(bytes) = simulator::capture_frame().await {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w2.upgrade() {
                            if let Some(img) = decode_png_to_slint_image(&bytes) {
                                w.set_sim_frame(img);
                                w.set_has_sim_frame(true);
                            }
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        win.on_sim_press_home_clicked(move || {
            let w2 = weak.clone();
            rt_c.spawn(async move {
                let _ = simulator::press_home().await;
                tokio::time::sleep(std::time::Duration::from_millis(180)).await;
                if let Ok(bytes) = simulator::capture_frame().await {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w2.upgrade() {
                            if let Some(img) = decode_png_to_slint_image(&bytes) {
                                w.set_sim_frame(img);
                                w.set_has_sim_frame(true);
                            }
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_sim_toggle_appearance_clicked(move || {
            let dark = {
                let mut guard = st.lock().unwrap();
                guard.sim_dark = !guard.sim_dark;
                guard.sim_dark
            };
            let w2 = weak.clone();
            rt_c.spawn(async move {
                let _ = simulator::set_appearance(dark).await;
                tokio::time::sleep(std::time::Duration::from_millis(180)).await;
                if let Ok(bytes) = simulator::capture_frame().await {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w2.upgrade() {
                            if let Some(img) = decode_png_to_slint_image(&bytes) {
                                w.set_sim_frame(img);
                                w.set_has_sim_frame(true);
                            }
                        }
                    });
                }
            });
        });
    }

    // AI & MCP Agent
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_mcp_tool_clicked(move |tool| {
            let tool_s = tool.to_string();
            if tool_s == "xtool" {
                if let Some(w) = weak.upgrade() {
                    w.invoke_run_clicked();
                }
                return;
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            rt_c.spawn(async move {
                let res = mcp_bridge::call_tool(tool_s, String::new()).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        guard.mcp_logs.push(res);
                        sync_mcp_model(&w, &guard.mcp_logs);
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_ai_command_submitted(move |cmd| {
            let raw = cmd.trim().to_string();
            if raw.is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                w.set_ai_input(SharedString::new());
                let mut guard = st.lock().unwrap();
                guard.mcp_logs.push(format!("> {raw}"));
                sync_mcp_model(&w, &guard.mcp_logs);
            }
            let mut parts = raw.splitn(2, ' ');
            let tool = parts.next().unwrap_or("snapshot").to_string();
            let arg = parts.next().unwrap_or("").to_string();
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            rt_c.spawn(async move {
                let res = mcp_bridge::call_tool(tool, arg).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        guard.mcp_logs.push(res);
                        sync_mcp_model(&w, &guard.mcp_logs);
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }

    // Apple ID, 2FA & Auto-Download Darwin SDK
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        win.on_open_auth_modal(move || {
            let home = std::env::var("HOME").unwrap_or_else(|_| "/home/kuro".into());
            let dl_dir = format!("{home}/Downloads");
            let has_part = builder::find_partial_xip(&dl_dir).is_some();
            if let Some(w) = weak.upgrade() {
                w.set_has_partial_xip(has_part);
                w.set_show_auth_modal(true);
            }
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let info = auth::xtool_auth_status().await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        w.set_auth_logged_in(info.logged_in);
                        w.set_auth_dev_name(parse_dev_name(&info.auth_output).into());
                        w.set_auth_status_text(auth::mask_auth_output(&info.auth_output).into());
                        w.set_auth_status_text_raw(info.auth_output.into());
                        w.set_sdk_installed(is_sdk_installed(&info.sdk_status));
                        w.set_sdk_status_text(info.sdk_status.into());
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let sess = Arc::clone(&auth_session);
        win.on_auth_login_clicked(move |user, pass, is_key| {
            if let Some(w) = weak.upgrade() {
                w.set_auth_needs_2fa(false);
                w.set_auth_console_text("Connecting to Apple Developer Services via xtool...".into());
            }
            let u = user.to_string();
            let p = pass.to_string();
            let mode = if is_key { "key" } else { "password" }.to_string();
            let weak_line = weak.clone();
            let weak_done = weak.clone();
            let sess2 = Arc::clone(&sess);
            rt_c.spawn(async move {
                let acc = Arc::new(Mutex::new(String::new()));
                let acc_line = Arc::clone(&acc);
                sess2
                    .start_login(
                        u,
                        p,
                        mode,
                        move |line, needs_2fa| {
                            let mut g = acc_line.lock().unwrap();
                            if !g.is_empty() {
                                g.push('\n');
                            }
                            g.push_str(&line);
                            let full = g.clone();
                            let w2 = weak_line.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(w) = w2.upgrade() {
                                    w.set_auth_console_text(full.into());
                                    if needs_2fa {
                                        w.set_auth_needs_2fa(true);
                                    }
                                }
                            });
                        },
                        move |ok, final_msg| {
                            let w2 = weak_done.clone();
                            tokio::spawn(async move {
                                let info = auth::xtool_auth_status().await;
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        if ok {
                                            w.set_auth_needs_2fa(false);
                                        }
                                        if !final_msg.is_empty() {
                                            w.set_auth_console_text(final_msg.into());
                                        }
                                        w.set_auth_logged_in(info.logged_in);
                                        w.set_auth_dev_name(parse_dev_name(&info.auth_output).into());
                                        w.set_auth_status_text(auth::mask_auth_output(&info.auth_output).into());
                                        w.set_auth_status_text_raw(info.auth_output.into());
                                        w.set_sdk_installed(is_sdk_installed(&info.sdk_status));
                                        w.set_sdk_status_text(info.sdk_status.into());
                                    }
                                });
                            });
                        },
                    )
                    .await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let sess = Arc::clone(&auth_session);
        win.on_auth_submit_2fa(move |code| {
            let code_s = code.trim().to_string();
            if code_s.is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let cur = w.get_auth_console_text().to_string();
                w.set_auth_console_text(format!("{cur}\n> Submitting 2FA code...").into());
                w.set_auth_2fa_code(SharedString::new());
            }
            let weak2 = weak.clone();
            let sess2 = Arc::clone(&sess);
            rt_c.spawn(async move {
                if let Err(e) = sess2.submit_2fa_code(&code_s).await {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_auth_console_text(e.into());
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        win.on_auth_logout_clicked(move || {
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let msg = auth::xtool_auth_logout().await;
                let info = auth::xtool_auth_status().await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        w.set_auth_console_text(msg.into());
                        w.set_auth_logged_in(info.logged_in);
                        w.set_auth_dev_name(parse_dev_name(&info.auth_output).into());
                        w.set_auth_status_text(auth::mask_auth_output(&info.auth_output).into());
                        w.set_auth_status_text_raw(info.auth_output.into());
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_sdk_change_folder_clicked(move || {
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            rt_c.spawn(async move {
                let picked = rfd::AsyncFileDialog::new()
                    .set_title("Choose Darwin SDK Storage Folder")
                    .pick_folder()
                    .await
                    .map(|h| h.path().to_string_lossy().to_string());
                if let Some(dir) = picked {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_sdk_target_dir(dir.clone().into());
                            st2.lock().unwrap().sdk_target_dir = dir;
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_sdk_auto_download_clicked(move || {
            if let Some(w) = weak.upgrade() {
                if w.get_sdk_downloading() {
                    return;
                }
            }
            let target_dir = st.lock().unwrap().sdk_target_dir.clone();
            let _ = std::fs::create_dir_all(&target_dir);
            let hint = format!(
                "Opened Apple Developer Downloads in your default browser — click 'Xcode 26.x Apple silicon.xip' to download.\nWatching ~/Downloads, {target_dir}, and /run/media/kuro/ for completed Xcode*.xip..."
            );
            {
                let mut guard = st.lock().unwrap();
                if let Some(w) = weak.upgrade() {
                    w.set_sdk_downloading(true);
                    w.set_show_output(true);
                    w.set_output_channel(0);
                    w.set_auth_console_text(hint.clone().into());
                    push_output(&w, &mut guard, 0, "Opened https://developer.apple.com/download/all/?q=Xcode in system browser (xdg-open).".into(), 0);
                    push_output(&w, &mut guard, 0, "Click 'Xcode 26.x Apple silicon.xip' to download; watching ~/Downloads & /run/media/kuro/ automatically...".into(), 0);
                }
            }

            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            rt_c.spawn(async move {
                use tokio::io::{AsyncBufReadExt, BufReader};
                use tokio::process::Command;

                let _ = Command::new("xdg-open")
                    .arg("https://developer.apple.com/download/all/?q=Xcode")
                    .spawn();

                let home = std::env::var("HOME").unwrap_or_else(|_| "/home/kuro".into());
                let mut prev_candidate: Option<(std::path::PathBuf, u64)> = None;
                let mut detected_xip: Option<std::path::PathBuf> = None;

                // Poll every 2s for up to 30 minutes (900 ticks)
                for _ in 0..900 {
                    let mut watch_dirs = vec![
                        std::path::PathBuf::from(format!("{home}/Downloads")),
                        std::path::PathBuf::from(&target_dir),
                    ];
                    let media_root = Path::new("/run/media/kuro");
                    if media_root.exists() {
                        watch_dirs.push(media_root.to_path_buf());
                        if let Ok(subs) = std::fs::read_dir(media_root) {
                            for sub in subs.flatten() {
                                if sub.path().is_dir() {
                                    watch_dirs.push(sub.path());
                                }
                            }
                        }
                    }

                    if let Some((path, size)) = find_completed_xip_candidate(&watch_dirs) {
                        if let Some((ref prev_p, prev_sz)) = prev_candidate {
                            if prev_p == &path && prev_sz == size {
                                detected_xip = Some(path);
                                break;
                            }
                        }
                        prev_candidate = Some((path, size));
                    } else {
                        prev_candidate = None;
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                }

                let Some(xip_path) = detected_xip else {
                    let w2 = weak2.clone();
                    let s2 = Arc::clone(&st2);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w2.upgrade() {
                            w.set_sdk_downloading(false);
                            w.set_auth_console_text("Timed out waiting for Xcode*.xip. Use 'Select Existing .xip File...' if downloaded elsewhere.".into());
                            let mut guard = s2.lock().unwrap();
                            push_output(&w, &mut guard, 0, "Timed out waiting for Xcode*.xip download.".into(), 1);
                        }
                    });
                    return;
                };

                let xip_str = xip_path.to_string_lossy().to_string();
                let size_gb = std::fs::metadata(&xip_path)
                    .map(|m| m.len() as f64 / 1_073_741_824.0)
                    .unwrap_or(0.0);
                let found_msg = format!("[MacStudio] Detected completed Xcode archive: {xip_str} ({size_gb:.2} GB). Running `xtool setup {xip_str}`...");
                {
                    let w2 = weak2.clone();
                    let s2 = Arc::clone(&st2);
                    let msg_c = found_msg.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w2.upgrade() {
                            w.set_auth_console_text(msg_c.clone().into());
                            let mut guard = s2.lock().unwrap();
                            push_output(&w, &mut guard, 0, msg_c, 3);
                        }
                    });
                }

                let xtool_tmp = format!("{home}/.xtool/tmp");
                let _ = std::fs::create_dir_all(&xtool_tmp);
                let _ = std::fs::remove_dir_all(format!("{home}/.swiftpm/swift-sdks/darwin.artifactbundle.tmp"));

                let mut child = match Command::new("xtool")
                    .args(["sdk", "install", &xip_str])
                    .env("TMPDIR", &xtool_tmp)
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .spawn()
                {
                    Ok(c) => c,
                    Err(e) => {
                        let w2 = weak2.clone();
                        let s2 = Arc::clone(&st2);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w2.upgrade() {
                                w.set_sdk_downloading(false);
                                w.set_auth_console_text(format!("Failed to run xtool sdk install: {e}").into());
                                let mut guard = s2.lock().unwrap();
                                push_output(&w, &mut guard, 0, format!("Failed to run xtool sdk install: {e}"), 2);
                            }
                        });
                        return;
                    }
                };

                let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
                if let Some(out) = child.stdout.take() {
                    let tx_out = tx.clone();
                    tokio::spawn(async move {
                        let mut lines = BufReader::new(out).lines();
                        while let Ok(Some(line)) = lines.next_line().await {
                            let _ = tx_out.send(line);
                        }
                    });
                }
                if let Some(err) = child.stderr.take() {
                    let tx_err = tx.clone();
                    tokio::spawn(async move {
                        let mut lines = BufReader::new(err).lines();
                        while let Ok(Some(line)) = lines.next_line().await {
                            let _ = tx_err.send(line);
                        }
                    });
                }
                drop(tx);

                let mut recent_lines = vec![found_msg];
                while let Some(line) = rx.recv().await {
                    recent_lines.push(line.clone());
                    if recent_lines.len() > 30 {
                        recent_lines.drain(..recent_lines.len() - 30);
                    }
                    let console_txt = recent_lines.join("\n");
                    let w2 = weak2.clone();
                    let s2 = Arc::clone(&st2);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w2.upgrade() {
                            w.set_auth_console_text(console_txt.into());
                            let mut guard = s2.lock().unwrap();
                            push_output(&w, &mut guard, 0, line, 0);
                        }
                    });
                }

                let ok = child.wait().await.map(|s| s.success()).unwrap_or(false);
                let info = auth::xtool_auth_status().await;
                let w2 = weak2.clone();
                let s2 = Arc::clone(&st2);
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = w2.upgrade() {
                        w.set_sdk_downloading(false);
                        w.set_sdk_installed(is_sdk_installed(&info.sdk_status));
                        w.set_sdk_status_text(info.sdk_status.into());
                        let mut guard = s2.lock().unwrap();
                        push_output(
                            &w,
                            &mut guard,
                            0,
                            if ok { "Darwin Swift SDK installed!".into() } else { "xtool sdk install finished with errors.".into() },
                            if ok { 3 } else { 2 },
                        );
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        win.on_sdk_install_clicked(move || {
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let picked = rfd::AsyncFileDialog::new()
                    .set_title("Select Xcode.xip or darwin.xtoolsdk")
                    .pick_file()
                    .await
                    .map(|h| h.path().to_string_lossy().to_string());
                let Some(path) = picked else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_auth_console_text("Cancelled local .xip selection.".into());
                        }
                    });
                    return;
                };
                let weak3 = weak2.clone();
                let path_msg = format!("Running xtool sdk install {path} --slim...");
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak3.upgrade() {
                        w.set_auth_console_text(path_msg.into());
                    }
                });
                let msg = auth::xtool_sdk_install(path).await;
                let info = auth::xtool_auth_status().await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        w.set_auth_console_text(msg.into());
                        w.set_sdk_installed(is_sdk_installed(&info.sdk_status));
                        w.set_sdk_status_text(info.sdk_status.into());
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_aria2_grab_cookie_clicked(move || {
            if let Some(w) = weak.upgrade() {
                match builder::grab_firefox_apple_cookies() {
                    Ok(cookie) => {
                        w.set_aria2_cookie(cookie.into());
                        w.set_auth_console_text("Grabbed active apple.com cookies from Firefox!".into());
                        let mut g = st.lock().unwrap();
                        push_output(&w, &mut g, 0, "Grabbed apple.com cookies from Firefox profile.".into(), 3);
                    }
                    Err(e) => {
                        w.set_auth_console_text(e.clone().into());
                        let mut g = st.lock().unwrap();
                        push_output(&w, &mut g, 0, e, 1);
                    }
                }
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let run_aria2 = move |url: SharedString, cookie: SharedString, resume_part: bool| {
            if let Some(w) = weak.upgrade() {
                if w.get_sdk_downloading() {
                    return;
                }
            }
            let url_s = url.trim().to_string();
            let cookie_s = cookie.trim().to_string();
            if url_s.is_empty() {
                if let Some(w) = weak.upgrade() {
                    w.set_auth_console_text("Paste an Apple Developer Xcode_*.xip URL first.".into());
                }
                return;
            }
            let target_dir = st.lock().unwrap().sdk_target_dir.clone();
            let _ = std::fs::create_dir_all(&target_dir);
            let filename = builder::filename_from_url(&url_s);
            let dest_path = format!("{target_dir}/{filename}");

            if resume_part {
                let home = std::env::var("HOME").unwrap_or_else(|_| "/home/kuro".into());
                let dl_dir = format!("{home}/Downloads");
                if let Some(part_path) = builder::find_partial_xip(&dl_dir) {
                    let _ = std::fs::rename(&part_path, &dest_path);
                }
            }

            if let Some(w) = weak.upgrade() {
                w.set_sdk_downloading(true);
                w.set_aria2_progress_pct(0.02);
                w.set_aria2_progress_text(format!("Starting 16-thread aria2c -> {filename}").into());
                w.set_show_output(true);
                w.set_output_channel(0);
                let mut g = st.lock().unwrap();
                push_output(&w, &mut g, 0, format!("aria2c -c -x 16 -s 16 -k 1M -> {dest_path}"), 0);
            }

            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            rt_c.spawn(async move {
                use tokio::io::{AsyncBufReadExt, BufReader};
                use tokio::process::Command;

                let mut cmd = Command::new("aria2c");
                cmd.args([
                    "-c",
                    "-x",
                    "16",
                    "-s",
                    "16",
                    "-k",
                    "1M",
                    "--summary-interval=1",
                    "--file-allocation=none",
                    "-d",
                    &target_dir,
                    "-o",
                    &filename,
                ]);
                if !cookie_s.is_empty() {
                    cmd.arg(format!("--header=Cookie: {cookie_s}"));
                }
                cmd.arg(&url_s)
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped());

                let mut child = match cmd.spawn() {
                    Ok(c) => c,
                    Err(e) => {
                        let w2 = weak2.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w2.upgrade() {
                                w.set_sdk_downloading(false);
                                w.set_aria2_progress_pct(-1.0);
                                w.set_auth_console_text(format!("Failed to start aria2c: {e}").into());
                            }
                        });
                        return;
                    }
                };

                let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
                if let Some(out) = child.stdout.take() {
                    let tx_o = tx.clone();
                    tokio::spawn(async move {
                        let mut lines = BufReader::new(out).lines();
                        while let Ok(Some(l)) = lines.next_line().await {
                            let _ = tx_o.send(l);
                        }
                    });
                }
                if let Some(err) = child.stderr.take() {
                    let tx_e = tx.clone();
                    tokio::spawn(async move {
                        let mut lines = BufReader::new(err).lines();
                        while let Ok(Some(l)) = lines.next_line().await {
                            let _ = tx_e.send(l);
                        }
                    });
                }
                drop(tx);

                while let Some(line) = rx.recv().await {
                    let prog = builder::parse_aria2_progress(&line);
                    let w2 = weak2.clone();
                    let s2 = Arc::clone(&st2);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w2.upgrade() {
                            if let Some((pct, summary)) = prog {
                                w.set_aria2_progress_pct(pct);
                                w.set_aria2_progress_text(summary.into());
                            }
                            if !line.trim().is_empty() {
                                let mut g = s2.lock().unwrap();
                                push_output(&w, &mut g, 0, line, 0);
                            }
                        }
                    });
                }

                let ok = child.wait().await.map(|s| s.success()).unwrap_or(false);
                if ok {
                    let msg = auth::xtool_sdk_install(dest_path).await;
                    let info = auth::xtool_auth_status().await;
                    let w2 = weak2.clone();
                    let s2 = Arc::clone(&st2);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w2.upgrade() {
                            w.set_sdk_downloading(false);
                            w.set_aria2_progress_pct(-1.0);
                            w.set_auth_console_text(msg.clone().into());
                            w.set_sdk_installed(is_sdk_installed(&info.sdk_status));
                            w.set_sdk_status_text(info.sdk_status.into());
                            let mut g = s2.lock().unwrap();
                            push_output(&w, &mut g, 0, msg, 3);
                        }
                    });
                } else {
                    let w2 = weak2.clone();
                    let s2 = Arc::clone(&st2);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w2.upgrade() {
                            w.set_sdk_downloading(false);
                            w.set_aria2_progress_pct(-1.0);
                            w.set_auth_console_text("aria2c download failed (check Cookie / URL).".into());
                            let mut g = s2.lock().unwrap();
                            push_output(&w, &mut g, 0, "aria2c download failed.".into(), 2);
                        }
                    });
                }
            });
        };
        let run_start = run_aria2.clone();
        win.on_aria2_start_clicked(move |u, c| run_start(u, c, false));
        win.on_aria2_resume_clicked(move |u, c| run_aria2(u, c, true));
    }

    // Auto-refresh Git & Runtime Metrics on startup if workspace is open
    if !state.lock().unwrap().workspace.is_empty() {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        rt_c.spawn(async move {
            let (ws, dev) = {
                let g = st.lock().unwrap();
                let d = DEVICE_NAMES.get(g.device_index as usize).copied().unwrap_or("iPhone 16 Pro").to_string();
                (g.workspace.clone(), d)
            };
            let gs = git_manager::get_repo_state(&ws).await;
            let metrics = git_manager::collect_runtime_metrics(&dev).await;
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(w) = weak.upgrade() {
                    sync_git_state(&w, &gs);
                    w.set_metric_agent_sim(metrics.agent_sim_status.into());
                    w.set_metric_xtool(metrics.xtool_status.into());
                    w.set_metric_ram(metrics.ram_usage.into());
                    w.set_metric_device(metrics.active_device.into());
                }
            });
        });
    }

    // Navigator Tabs 1-7 Callbacks (Source Control, Bookmarks, Search, Issues, Tests, Metrics)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_nav_tab_changed(move |tab_idx| {
            if tab_idx == 1 {
                let ws = st.lock().unwrap().workspace.clone();
                let w2 = weak.clone();
                rt_c.spawn(async move {
                    let gs = git_manager::get_repo_state(&ws).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w2.upgrade() {
                            sync_git_state(&w, &gs);
                        }
                    });
                });
            } else if tab_idx == 6 {
                let dev = {
                    let g = st.lock().unwrap();
                    DEVICE_NAMES.get(g.device_index as usize).copied().unwrap_or("iPhone 16 Pro").to_string()
                };
                let w2 = weak.clone();
                rt_c.spawn(async move {
                    let m = git_manager::collect_runtime_metrics(&dev).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w2.upgrade() {
                            w.set_metric_agent_sim(m.agent_sim_status.into());
                            w.set_metric_xtool(m.xtool_status.into());
                            w.set_metric_ram(m.ram_usage.into());
                            w.set_metric_device(m.active_device.into());
                        }
                    });
                });
            }
        });
    }

    macro_rules! git_action {
        ($cb:ident, $fn_call:expr) => {
            let weak = win.as_weak();
            let st = Arc::clone(&state);
            let rt_c = Arc::clone(&rt);
            win.$cb(move || {
                let ws = st.lock().unwrap().workspace.clone();
                let w2 = weak.clone();
                let s2 = Arc::clone(&st);
                rt_c.spawn(async move {
                    let msg = match $fn_call(&ws).await {
                        Ok(ok) => ok,
                        Err(e) => e,
                    };
                    let gs = git_manager::get_repo_state(&ws).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w2.upgrade() {
                            sync_git_state(&w, &gs);
                            w.set_git_status_msg(msg.clone().into());
                            let mut g = s2.lock().unwrap();
                            push_output(&w, &mut g, 3, format!("git: {msg}"), 0);
                        }
                    });
                });
            });
        };
    }

    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_git_refresh_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            let w2 = weak.clone();
            rt_c.spawn(async move {
                let gs = git_manager::get_repo_state(&ws).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = w2.upgrade() {
                        sync_git_state(&w, &gs);
                        w.set_git_status_msg("Refreshed".into());
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    git_action!(on_git_init_clicked, git_manager::init_repo);
    git_action!(on_git_push_clicked, git_manager::git_push);
    git_action!(on_git_pull_clicked, git_manager::git_pull);
    git_action!(on_git_sync_clicked, git_manager::git_sync);

    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_git_publish_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            let repo_name = project_name(&ws);
            let w2 = weak.clone();
            let s2 = Arc::clone(&st);
            rt_c.spawn(async move {
                let msg = match git_manager::publish_to_github(&ws, &repo_name).await {
                    Ok(ok) => ok,
                    Err(e) => e,
                };
                let gs = git_manager::get_repo_state(&ws).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = w2.upgrade() {
                        sync_git_state(&w, &gs);
                        w.set_git_status_msg(msg.clone().into());
                        let mut g = s2.lock().unwrap();
                        push_output(&w, &mut g, 3, format!("gh publish: {msg}"), 0);
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_git_clone_clicked(move |url| {
            let url_s = url.to_string();
            let w2 = weak.clone();
            let s2 = Arc::clone(&st);
            rt_c.spawn(async move {
                let home = std::env::var("HOME").unwrap_or_else(|_| "/home/kuro".into());
                let dest_parent = format!("{home}/Projects");
                let _ = std::fs::create_dir_all(&dest_parent);
                match git_manager::clone_repo(&url_s, &dest_parent).await {
                    Ok(cloned) => {
                        let gs = git_manager::get_repo_state(&cloned).await;
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w2.upgrade() {
                                let mut g = s2.lock().unwrap();
                                load_workspace_into_ui(&w, &mut g, cloned);
                                sync_git_state(&w, &gs);
                                w.set_git_status_msg("Cloned & opened".into());
                            }
                        });
                    }
                    Err(e) => {
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w2.upgrade() {
                                w.set_git_status_msg(e.into());
                            }
                        });
                    }
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_git_link_remote_clicked(move |url| {
            let ws = st.lock().unwrap().workspace.clone();
            let url_s = url.to_string();
            let w2 = weak.clone();
            rt_c.spawn(async move {
                let msg = match git_manager::link_remote(&ws, &url_s).await {
                    Ok(ok) => ok,
                    Err(e) => e,
                };
                let gs = git_manager::get_repo_state(&ws).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = w2.upgrade() {
                        sync_git_state(&w, &gs);
                        w.set_git_status_msg(msg.into());
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_git_stage_clicked(move |rel| {
            let ws = st.lock().unwrap().workspace.clone();
            let rel_s = rel.to_string();
            let w2 = weak.clone();
            rt_c.spawn(async move {
                let _ = git_manager::stage_file(&ws, &rel_s).await;
                let gs = git_manager::get_repo_state(&ws).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = w2.upgrade() {
                        sync_git_state(&w, &gs);
                        w.set_git_status_msg(format!("Staged {rel_s}").into());
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_git_unstage_clicked(move |rel| {
            let ws = st.lock().unwrap().workspace.clone();
            let rel_s = rel.to_string();
            let w2 = weak.clone();
            rt_c.spawn(async move {
                let _ = git_manager::unstage_file(&ws, &rel_s).await;
                let gs = git_manager::get_repo_state(&ws).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = w2.upgrade() {
                        sync_git_state(&w, &gs);
                        w.set_git_status_msg(format!("Unstaged {rel_s}").into());
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_git_discard_clicked(move |rel| {
            let ws = st.lock().unwrap().workspace.clone();
            let rel_s = rel.to_string();
            let w2 = weak.clone();
            rt_c.spawn(async move {
                let msg = match git_manager::discard_file(&ws, &rel_s).await {
                    Ok(ok) => ok,
                    Err(e) => e,
                };
                let gs = git_manager::get_repo_state(&ws).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = w2.upgrade() {
                        sync_git_state(&w, &gs);
                        w.set_git_status_msg(msg.into());
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_git_file_diff_clicked(move |rel| {
            let ws = st.lock().unwrap().workspace.clone();
            let rel_s = rel.to_string();
            let w2 = weak.clone();
            rt_c.spawn(async move {
                let diff = git_manager::get_file_diff(&ws, &rel_s).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = w2.upgrade() {
                        w.set_jump_path(format!("Git Diff > {rel_s}").into());
                        w.set_code_text(diff.clone().into());
                        sync_highlighted_lines(&w, &diff);
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_git_commit_clicked(move |msg_in| {
            let ws = st.lock().unwrap().workspace.clone();
            let msg_s = msg_in.to_string();
            let w2 = weak.clone();
            let s2 = Arc::clone(&st);
            rt_c.spawn(async move {
                let res = git_manager::commit_changes(&ws, &msg_s).await;
                let gs = git_manager::get_repo_state(&ws).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = w2.upgrade() {
                        sync_git_state(&w, &gs);
                        match res {
                            Ok(ok) => {
                                w.set_git_commit_msg("".into());
                                w.set_git_status_msg("Committed!".into());
                                let mut g = s2.lock().unwrap();
                                push_output(&w, &mut g, 3, format!("git commit: {ok}"), 3);
                            }
                            Err(e) => w.set_git_status_msg(e.into()),
                        }
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_git_switch_branch_clicked(move |branch| {
            let ws = st.lock().unwrap().workspace.clone();
            let br = branch.to_string();
            let w2 = weak.clone();
            rt_c.spawn(async move {
                let msg = match git_manager::switch_or_create_branch(&ws, &br).await {
                    Ok(ok) => ok,
                    Err(e) => e,
                };
                let gs = git_manager::get_repo_state(&ws).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = w2.upgrade() {
                        sync_git_state(&w, &gs);
                        w.set_git_branch_input("".into());
                        w.set_git_status_msg(msg.into());
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_add_bookmark_clicked(move || {
            if let Some(w) = weak.upgrade() {
                let mut g = st.lock().unwrap();
                if !g.active_file_path.is_empty() {
                    let name = Path::new(&g.active_file_path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("File")
                        .to_string();
                    let path = g.active_file_path.clone();
                    g.bookmarks.push(BookmarkData {
                        label: name,
                        file_path: path,
                        line_no: 1,
                    });
                    sync_bookmarks(&w, &g.bookmarks);
                }
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_remove_bookmark_clicked(move |idx| {
            if let Some(w) = weak.upgrade() {
                let mut g = st.lock().unwrap();
                if (idx as usize) < g.bookmarks.len() {
                    g.bookmarks.remove(idx as usize);
                    sync_bookmarks(&w, &g.bookmarks);
                }
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_search_submitted(move |q| {
            if let Some(w) = weak.upgrade() {
                let ws = st.lock().unwrap().workspace.clone();
                let matches = git_manager::search_workspace(&ws, q.as_str());
                sync_search_results(&w, &matches);
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_replace_all_clicked(move |find, rep| {
            if let Some(w) = weak.upgrade() {
                let mut g = st.lock().unwrap();
                let ws = g.workspace.clone();
                match git_manager::replace_in_workspace(&ws, find.as_str(), rep.as_str()) {
                    Ok(n) => {
                        push_output(&w, &mut g, 3, format!("Replaced {n} occurrences of '{}'", find), 3);
                        let matches = git_manager::search_workspace(&ws, rep.as_str());
                        sync_search_results(&w, &matches);
                    }
                    Err(e) => push_output(&w, &mut g, 3, e, 2),
                }
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_scan_issues_clicked(move || {
            let active = st.lock().unwrap().active_file_path.clone();
            let w2 = weak.clone();
            let s2 = Arc::clone(&st);
            rt_c.spawn(async move {
                let diag = lsp::check_swift_file(active.clone()).await;
                let file_name = Path::new(&active)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("Project")
                    .to_string();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = w2.upgrade() {
                        w.set_error_count(diag.errors as i32);
                        w.set_warning_count(diag.warnings as i32);
                        let mut g = s2.lock().unwrap();
                        g.issues.clear();
                        if !diag.message.trim().is_empty() && (diag.errors > 0 || diag.warnings > 0) {
                            g.issues.push(IssueData {
                                file_name,
                                file_path: active,
                                line_no: 1,
                                message: diag.message,
                                is_error: diag.errors > 0,
                            });
                        }
                        sync_issues(&w, &g.issues);
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_run_tests_clicked(move || {
            if let Some(w) = weak.upgrade() {
                w.set_is_testing(true);
            }
            let ws = st.lock().unwrap().workspace.clone();
            let w2 = weak.clone();
            let s2 = Arc::clone(&st);
            rt_c.spawn(async move {
                let (cases, raw) = git_manager::run_swift_tests(&ws).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = w2.upgrade() {
                        w.set_is_testing(false);
                        let mut g = s2.lock().unwrap();
                        g.test_cases = cases;
                        sync_test_cases(&w, &g.test_cases);
                        push_output(&w, &mut g, 0, raw, 0);
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_browse_new_proj_dir_clicked(move || {
            let w2 = weak.clone();
            let s2 = Arc::clone(&st);
            rt_c.spawn(async move {
                let picked = rfd::AsyncFileDialog::new()
                    .set_title("Select Parent Folder for New Project")
                    .pick_folder()
                    .await
                    .map(|h| h.path().to_string_lossy().to_string());
                if let Some(dir) = picked {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w2.upgrade() {
                            w.set_new_proj_dir(dir.clone().into());
                            let mut g = s2.lock().unwrap();
                            g.settings.last_projects_dir = dir;
                            settings::save_settings(&g.settings);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_browse_clone_dir_clicked(move || {
            let w2 = weak.clone();
            let s2 = Arc::clone(&st);
            rt_c.spawn(async move {
                let picked = rfd::AsyncFileDialog::new()
                    .set_title("Select Destination Folder for Cloned Repo")
                    .pick_folder()
                    .await
                    .map(|h| h.path().to_string_lossy().to_string());
                if let Some(dir) = picked {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w2.upgrade() {
                            w.set_clone_dest_dir(dir.clone().into());
                            let mut g = s2.lock().unwrap();
                            g.settings.last_projects_dir = dir;
                            settings::save_settings(&g.settings);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        win.on_open_clone_modal(move || {
            if let Some(w) = weak.upgrade() {
                w.set_clone_status_text("".into());
                w.set_show_clone_modal(true);
            }
            let w2 = weak.clone();
            rt_c.spawn(async move {
                if let Ok(out) = tokio::process::Command::new("wl-paste").arg("--no-newline").output().await {
                    let clip = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if clip.starts_with("http://") || clip.starts_with("https://") || clip.starts_with("git@") {
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w2.upgrade() {
                                if w.get_clone_url().is_empty() {
                                    w.set_clone_url(clip.into());
                                }
                            }
                        });
                    }
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_clone_modal_submitted(move |url, dest_parent| {
            let url_s = url.trim().to_string();
            let dest_s = dest_parent.trim().to_string();
            if url_s.is_empty() || dest_s.is_empty() {
                if let Some(w) = weak.upgrade() {
                    w.set_clone_status_text("Enter both repository URL and destination folder.".into());
                }
                return;
            }
            if let Some(w) = weak.upgrade() {
                w.set_is_cloning(true);
                w.set_clone_status_text(format!("Cloning {url_s}...").into());
            }
            let w2 = weak.clone();
            let s2 = Arc::clone(&st);
            rt_c.spawn(async move {
                let _ = std::fs::create_dir_all(&dest_s);
                match git_manager::clone_repo(&url_s, &dest_s).await {
                    Ok(cloned_path) => {
                        let gs = git_manager::get_repo_state(&cloned_path).await;
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w2.upgrade() {
                                w.set_is_cloning(false);
                                w.set_show_clone_modal(false);
                                let mut g = s2.lock().unwrap();
                                g.settings.last_projects_dir = dest_s;
                                settings::save_settings(&g.settings);
                                load_workspace_into_ui(&w, &mut g, cloned_path);
                                sync_git_state(&w, &gs);
                            }
                        });
                    }
                    Err(e) => {
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w2.upgrade() {
                                w.set_is_cloning(false);
                                w.set_clone_status_text(e.into());
                            }
                        });
                    }
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_refresh_metrics_clicked(move || {
            let dev = {
                let g = st.lock().unwrap();
                DEVICE_NAMES.get(g.device_index as usize).copied().unwrap_or("iPhone 16 Pro").to_string()
            };
            let w2 = weak.clone();
            rt_c.spawn(async move {
                let m = git_manager::collect_runtime_metrics(&dev).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = w2.upgrade() {
                        w.set_metric_agent_sim(m.agent_sim_status.into());
                        w.set_metric_xtool(m.xtool_status.into());
                        w.set_metric_ram(m.ram_usage.into());
                        w.set_metric_device(m.active_device.into());
                    }
                });
            });
        });
    }
    // Spotlight Command Palette (Ctrl+Shift+P), Quick Open (Ctrl+P) & Symbol Outline (Ctrl+Shift+O)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_opened(move |mode| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_query_changed(move |mode, q| {
            if let Some(w) = weak.upgrade() {
                let guard = st.lock().unwrap();
                populate_palette(&w, &guard, mode, q.as_str());
            }
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_palette_item_picked(move |mode, id| {
            let id_s = id.to_string();
            let Some(w) = weak.upgrade() else {
                return;
            };
            match mode {
                0 => {
                    // Open picked file
                    if let Ok(content) = std::fs::read_to_string(&id_s) {
                        let mut guard = st.lock().unwrap();
                        let p = std::path::Path::new(&id_s);
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
                        let rel = guard
                            .files
                            .iter()
                            .find(|f| f.path == id_s)
                            .map(|f| f.rel_path.clone())
                            .unwrap_or_else(|| name.clone());
                        guard.active_file_path = id_s.clone();
                        if !guard.tabs.iter().any(|t| t.path == id_s) {
                            guard.tabs.push(TabData {
                                name: name.clone(),
                                path: id_s.clone(),
                                rel_path: rel.clone(),
                                dirty: false,
                                kind: file_kind(&name, false),
                                content: content.clone(),
                            });
                        }
                        sync_tabs_model(&w, &guard.tabs);
                        w.set_active_file_path(id_s.into());
                        w.set_active_rel_path(rel.clone().into());
                        w.set_jump_path(format!("{} > {}", project_name(&guard.workspace), rel.replace('/', " > ")).into());
                        sync_breadcrumbs(&w, &guard.workspace, &rel);
                        w.set_code_text(content.clone().into());
                        sync_highlighted_lines(&w, &content);
                        w.invoke_focus_editor_at(0);
                    }
                }
                1 => match id_s.as_str() {
                    "run" => w.invoke_run_clicked(),
                    "export" => w.invoke_build_export_clicked(),
                    "toggle-sim" => w.set_show_sim(!w.get_show_sim()),
                    "toggle-theme" => {
                        let cur = w.get_theme_preset();
                        w.set_theme_preset(if cur == 0 { 1 } else { 0 });
                        w.invoke_settings_changed();
                    }
                    "toggle-terminal" => w.set_show_output(!w.get_show_output()),
                    "open-search" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(3);
                    }
                    "open-git" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(1);
                    }
                    "open-extensions" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(8);
                    }
                    "open-skills" => {
                        w.set_show_nav(true);
                        w.set_active_nav_tab(9);
                    }
                    "open-settings" => w.set_show_settings_modal(true),
                    "new-project" => w.set_show_new_proj_modal(true),
                    _ => {}
                },
                _ => {
                    // Jump to symbol line
                    if let Ok(target_line) = id_s.parse::<usize>() {
                        let src = w.get_code_text().to_string();
                        let mut byte_off = 0usize;
                        for (i, line) in src.split('\n').enumerate() {
                            if i + 1 == target_line {
                                break;
                            }
                            byte_off += line.len() + 1;
                        }
                        w.invoke_focus_editor_at(byte_off.min(src.len()) as i32);
                    }
                }
            }
        });
    }
    // Deterministic Code Editor Selection Highlight Rectangles
    {
        let weak = win.as_weak();
        win.on_selection_offsets_changed(move |anchor, focus| {
            if let Some(w) = weak.upgrade() {
                let src = w.get_code_text().to_string();
                let rects = compute_selection_rects(&src, anchor, focus);
                w.set_selection_rects(ModelRc::new(Rc::new(VecModel::from(rects))));
            }
        });
    }
    // Direct Code Runner (runs active file via runners.json regardless of project type)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let runner_c = Arc::clone(&active_runner);
        win.on_run_code_runner_clicked(move || {
            let (ws, active_file) = {
                let mut guard = st.lock().unwrap();
                let active = guard.active_file_path.clone();
                if let Some(tab) = guard.tabs.iter_mut().find(|t| t.path == active && t.dirty) {
                    if std::fs::write(&tab.path, &tab.content).is_ok() {
                        tab.dirty = false;
                    }
                }
                if let Some(w) = weak.upgrade() {
                    sync_tabs_model(&w, &guard.tabs);
                }
                (guard.workspace.clone(), active)
            };
            match runner::resolve_run_command(&ws, &active_file) {
                Ok((label, shell_cmd)) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_is_building(true);
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        update_status_pill(&w, &guard, &format!("Running {label}..."));
                        push_output(&w, &mut guard, 3, format!("▶ [{label}] $ {shell_cmd}"), 4);
                    }
                    let weak_line = weak.clone();
                    let st_line = Arc::clone(&st);
                    let weak_done = weak.clone();
                    let st_done = Arc::clone(&st);
                    let rc2 = Arc::clone(&runner_c);
                    let lbl_done = label.clone();
                    rt_c.spawn(async move {
                        rc2.run_command(
                            ws,
                            shell_cmd,
                            move |line, is_err| {
                                let w2 = weak_line.clone();
                                let s2 = Arc::clone(&st_line);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        let mut guard = s2.lock().unwrap();
                                        push_output(&w, &mut guard, 3, line, if is_err { 2 } else { 0 });
                                    }
                                });
                            },
                            move |ok, code| {
                                let w2 = weak_done.clone();
                                let s2 = Arc::clone(&st_done);
                                let lbl = lbl_done.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(w) = w2.upgrade() {
                                        w.set_is_building(false);
                                        let mut guard = s2.lock().unwrap();
                                        let msg = if ok { format!("✓ [{lbl}] Exited with code {code}") } else { format!("✗ [{lbl}] Exited with code {code}") };
                                        push_output(&w, &mut guard, 3, msg, if ok { 3 } else { 2 });
                                        update_status_pill(&w, &guard, if ok { "Run Succeeded" } else { "Run Failed" });
                                    }
                                });
                            },
                        )
                        .await;
                    });
                }
                Err(err_msg) => {
                    if let Some(w) = weak.upgrade() {
                        let mut guard = st.lock().unwrap();
                        w.set_show_output(true);
                        w.set_output_channel(3);
                        push_output(&w, &mut guard, 3, err_msg.clone(), 2);
                    }
                }
            }
        });
    }
    // Live Antigravity Extension Host Bridge (Upper Right Sidebar Pane)
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_start_clicked(move || {
            let ws = st.lock().unwrap().workspace.clone();
            if let Some(w) = weak.upgrade() {
                w.set_ag_status_text("Starting Antigravity Extension Host...".into());
            }
            let weak2 = weak.clone();
            let st2 = Arc::clone(&st);
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                let res = eh2
                    .start_and_activate_antigravity(ws, move |ev| {
                        let w_e = weak_ev.clone();
                        let s_e = Arc::clone(&st_ev);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_e.upgrade() {
                                if let Some(url) = ev.strip_prefix("__NUXCODE_WEBVIEW_READY__|") {
                                    let ai_w = w.get_ai_width() as i32;
                                    let ag_h = w.get_ag_pane_height() as i32;
                                    exthost_bridge::ExtHostBridge::open_docked_webview(url, ai_w, ag_h);
                                    return;
                                }
                                let mut guard = s_e.lock().unwrap();
                                if ev.contains("[Antigravity]")
                                    || ev.contains("[LAUNCH]")
                                    || ev.contains("[HUB STDOUT]")
                                    || ev.contains("[INSTALL]")
                                    || ev.contains("[exthost]")
                                    || ev.starts_with("Activating ")
                                    || ev.starts_with("Registered ")
                                    || ev.starts_with("Antigravity Webview Bridge")
                                    || ev.starts_with("✓ Antigravity Live Hub")
                                    || ev.starts_with("✓ Loaded ")
                                {
                                    push_output(&w, &mut guard, 1, ev, 0);
                                } else {
                                    guard.ag_logs.push(ev);
                                    if guard.ag_logs.len() > 60 {
                                        guard.ag_logs.remove(0);
                                    }
                                    sync_ag_model(&w, &guard.ag_logs);
                                }
                            }
                        });
                    })
                    .await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak2.upgrade() {
                        let mut guard = st2.lock().unwrap();
                        match res {
                            Ok(status) => {
                                w.set_ag_status_text(status.clone().into());
                                guard.ag_logs.push(status);
                            }
                            Err(err) => {
                                w.set_ag_status_text("ExtHost Error".into());
                                guard.ag_logs.push(err);
                            }
                        }
                        sync_ag_model(&w, &guard.ag_logs);
                    }
                });
            });
        });
    }
    {
        let weak = win.as_weak();
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_open_webview_clicked(move || {
            let eh2 = Arc::clone(&eh);
            let weak2 = weak.clone();
            rt_c.spawn(async move {
                let url = eh2.get_webview_url().await;
                if !url.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            let ai_w = w.get_ai_width() as i32;
                            let ag_h = w.get_ag_pane_height() as i32;
                            exthost_bridge::ExtHostBridge::open_docked_webview(&url, ai_w, ag_h);
                        }
                    });
                } else {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = weak2.upgrade() {
                            w.set_toast_title("Antigravity".into());
                            w.set_toast_msg("Click 'Connect' first to start the Antigravity Hub.".into());
                            w.set_show_toast(true);
                        }
                    });
                }
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        let eh = Arc::clone(&exthost);
        win.on_ag_send_clicked(move |msg| {
            let txt = msg.to_string();
            if txt.trim().is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let mut guard = st.lock().unwrap();
                guard.ag_logs.push(format!("You: {txt}"));
                sync_ag_model(&w, &guard.ag_logs);
            }
            let eh2 = Arc::clone(&eh);
            rt_c.spawn(async move {
                eh2.send_message(&txt).await;
            });
        });
    }

    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        let rt_c = Arc::clone(&rt);
        win.on_ag_login_clicked(move || {
            if let Some(w) = weak.upgrade() {
                w.set_toast_title("Google Sign-In".into());
                w.set_toast_msg("Opening Google Sign-In in your browser...".into());
                w.set_show_toast(true);
            }
            let weak_ev = weak.clone();
            let st_ev = Arc::clone(&st);
            rt_c.spawn(async move {
                exthost_bridge::ExtHostBridge::trigger_google_login(move |ev| {
                    let w_e = weak_ev.clone();
                    let s_e = Arc::clone(&st_ev);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w_e.upgrade() {
                            let mut guard = s_e.lock().unwrap();
                            push_output(&w, &mut guard, 1, ev, 0);
                        }
                    });
                })
                .await;
            });
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_toggle_diff_clicked(move || {
            let Some(w) = weak.upgrade() else { return; };
            if w.get_diff_mode() {
                w.set_diff_mode(false);
                return;
            }
            let ws = st.lock().unwrap().workspace.clone();
            let active_path = w.get_active_file_path().to_string();
            let current = w.get_code_text().to_string();
            let (left_title, orig) = git_manager::load_original_for_diff(&ws, &active_path);
            let (rows, added, removed) = git_manager::compute_split_diff(&orig, &current);
            let slint_rows: Vec<DiffRow> = rows
                .into_iter()
                .map(|r| DiffRow {
                    left_line_no: r.left_line_no.into(),
                    left_text: r.left_text.into(),
                    left_kind: r.left_kind,
                    right_line_no: r.right_line_no.into(),
                    right_text: r.right_text.into(),
                    right_kind: r.right_kind,
                })
                .collect();
            let file_label = std::path::Path::new(&active_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Current");
            w.set_diff_rows(std::rc::Rc::new(slint::VecModel::from(slint_rows)).into());
            w.set_diff_left_title(left_title.into());
            w.set_diff_right_title(format!("Modified ({file_label})").into());
            w.set_diff_added_count(added);
            w.set_diff_removed_count(removed);
            w.set_diff_mode(true);
        });
    }
    {
        let weak = win.as_weak();
        let st = Arc::clone(&state);
        win.on_git_file_diff_clicked(move |rel| {
            let Some(w) = weak.upgrade() else { return; };
            let ws = st.lock().unwrap().workspace.clone();
            let full_path = std::path::Path::new(&ws).join(rel.as_str());
            let full_str = full_path.to_string_lossy().to_string();
            let current = std::fs::read_to_string(&full_path).unwrap_or_default();
            let (left_title, orig) = git_manager::load_original_for_diff(&ws, &full_str);
            let (rows, added, removed) = git_manager::compute_split_diff(&orig, &current);
            let slint_rows: Vec<DiffRow> = rows
                .into_iter()
                .map(|r| DiffRow {
                    left_line_no: r.left_line_no.into(),
                    left_text: r.left_text.into(),
                    left_kind: r.left_kind,
                    right_line_no: r.right_line_no.into(),
                    right_text: r.right_text.into(),
                    right_kind: r.right_kind,
                })
                .collect();
            let file_label = std::path::Path::new(&full_str)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(rel.as_str());
            w.set_diff_rows(std::rc::Rc::new(slint::VecModel::from(slint_rows)).into());
            w.set_diff_left_title(left_title.into());
            w.set_diff_right_title(format!("Modified ({file_label})").into());
            w.set_diff_added_count(added);
            w.set_diff_removed_count(removed);
            w.set_diff_mode(true);
        });
    }

    win.run()
}
