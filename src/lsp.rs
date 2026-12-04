use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

#[derive(Debug, Clone)]
pub struct DiagnosticSummary {
    pub errors: usize,
    pub warnings: usize,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct CompletionItemData {
    pub kind: String,
    pub label: String,
    pub detail: String,
    pub insert_suffix: String,
}

#[derive(Debug, Clone)]
pub struct LineDiagnostic {
    pub line: i32,
    pub line_len: i32,
    pub col_start: i32,
    pub col_len: i32,
    pub is_error: bool,
    pub message: String,
    pub fix_label: String,
    pub fix_from: String,
    pub fix_to: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanguageServerSpec {
    pub command: String,
    pub args: Vec<String>,
    pub fallback_check: String,
}

fn languages_config_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home/kuro".into());
    PathBuf::from(home).join(".config/macstudio/languages.json")
}

pub fn ensure_languages_config() -> BTreeMap<String, LanguageServerSpec> {
    let path = languages_config_path();
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(parsed) = serde_json::from_str::<BTreeMap<String, LanguageServerSpec>>(&raw) {
            return parsed;
        }
    }

    let mut defaults = BTreeMap::new();
    defaults.insert(
        "swift".into(),
        LanguageServerSpec {
            command: "sourcekit-lsp".into(),
            args: vec![],
            fallback_check: "swiftc -parse".into(),
        },
    );
    defaults.insert(
        "py".into(),
        LanguageServerSpec {
            command: "pyright-langserver".into(),
            args: vec!["--stdio".into()],
            fallback_check: "python3 -m py_compile".into(),
        },
    );
    defaults.insert(
        "cpp".into(),
        LanguageServerSpec {
            command: "clangd".into(),
            args: vec![],
            fallback_check: "g++ -std=c++20 -fsyntax-only".into(),
        },
    );
    defaults.insert(
        "c".into(),
        LanguageServerSpec {
            command: "clangd".into(),
            args: vec![],
            fallback_check: "gcc -fsyntax-only".into(),
        },
    );
    defaults.insert(
        "rs".into(),
        LanguageServerSpec {
            command: "rust-analyzer".into(),
            args: vec![],
            fallback_check: "cargo check --message-format=short".into(),
        },
    );
    defaults.insert(
        "ts".into(),
        LanguageServerSpec {
            command: "typescript-language-server".into(),
            args: vec!["--stdio".into()],
            fallback_check: "node --check".into(),
        },
    );
    defaults.insert(
        "js".into(),
        LanguageServerSpec {
            command: "typescript-language-server".into(),
            args: vec!["--stdio".into()],
            fallback_check: "node --check".into(),
        },
    );
    defaults.insert(
        "go".into(),
        LanguageServerSpec {
            command: "gopls".into(),
            args: vec![],
            fallback_check: "go vet".into(),
        },
    );
    defaults.insert(
        "lua".into(),
        LanguageServerSpec {
            command: "lua-language-server".into(),
            args: vec![],
            fallback_check: "luac -p".into(),
        },
    );

    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(&defaults) {
        let _ = std::fs::write(&path, json);
    }
    defaults
}

fn catalog_for_ext(ext: &str) -> &'static [(&'static str, &'static str, &'static str)] {
    match ext {
        "py" => &[
            ("kw", "def", "Function definition"),
            ("kw", "class", "Class definition"),
            ("kw", "import", "Module import"),
            ("kw", "from", "From module import"),
            ("kw", "return", "Return value"),
            ("kw", "async", "Async coroutine"),
            ("kw", "await", "Await coroutine"),
            ("fn", "print", "(*values, sep=' ', end='\\n')"),
            ("fn", "range", "(start, stop[, step])"),
            ("fn", "enumerate", "(iterable, start=0)"),
            ("fn", "len", "(obj) -> int"),
            ("fn", "isinstance", "(obj, class_or_tuple) -> bool"),
            ("struct", "dict", "Dictionary type"),
            ("struct", "list", "List type"),
            ("struct", "Path", "pathlib.Path"),
        ],
        "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" => &[
            ("kw", "#include", "Preprocessor include"),
            ("kw", "namespace", "Namespace declaration"),
            ("kw", "struct", "Struct declaration"),
            ("kw", "class", "Class declaration"),
            ("kw", "constexpr", "Compile-time constant"),
            ("kw", "return", "Return statement"),
            ("struct", "std::vector", "Dynamic array"),
            ("struct", "std::string", "UTF-8 byte string"),
            ("fn", "std::cout", "Standard output stream"),
            ("fn", "std::println", "C++23 formatted print"),
            ("fn", "printf", "(const char* fmt, ...)"),
            ("kw", "nullptr", "Null pointer literal"),
        ],
        "rs" => &[
            ("kw", "fn", "Function declaration"),
            ("kw", "struct", "Struct declaration"),
            ("kw", "enum", "Enum declaration"),
            ("kw", "impl", "Implementation block"),
            ("kw", "match", "Pattern match"),
            ("kw", "pub", "Public visibility"),
            ("kw", "async", "Async function/block"),
            ("fn", "println!", "Print with newline"),
            ("fn", "format!", "Format String"),
            ("struct", "Vec", "Growable vector"),
            ("struct", "Option", "Optional value"),
            ("struct", "Result", "Recoverable result"),
            ("struct", "HashMap", "Hash map"),
        ],
        "js" | "jsx" | "ts" | "tsx" => &[
            ("kw", "const", "Constant binding"),
            ("kw", "function", "Function declaration"),
            ("kw", "interface", "TypeScript interface"),
            ("kw", "export", "Module export"),
            ("kw", "import", "Module import"),
            ("kw", "async", "Async function"),
            ("kw", "await", "Await Promise"),
            ("fn", "console.log", "(...data) -> void"),
            ("fn", "fetch", "(input, init?) -> Promise<Response>"),
            ("struct", "Promise", "Async promise"),
            ("struct", "Record", "Record<K, V>"),
        ],
        "go" => &[
            ("kw", "package", "Package declaration"),
            ("kw", "import", "Import packages"),
            ("kw", "func", "Function declaration"),
            ("kw", "struct", "Struct type"),
            ("kw", "interface", "Interface type"),
            ("kw", "defer", "Deferred call"),
            ("fn", "fmt.Println", "(a ...any) (int, error)"),
            ("fn", "fmt.Printf", "(format string, a ...any)"),
        ],
        "lua" | "luau" => &[
            ("kw", "local", "Local variable"),
            ("kw", "function", "Function declaration"),
            ("kw", "return", "Return value"),
            ("kw", "elseif", "Else-if branch"),
            ("fn", "print", "(...)"),
            ("fn", "ipairs", "(t) -> iterator"),
            ("fn", "pairs", "(t) -> iterator"),
            ("struct", "Vector3", "3D vector"),
        ],
        _ => &[
            ("mod", "SwiftUI", "Framework"),
            ("mod", "Foundation", "Framework"),
            ("struct", "VStack", "(alignment:spacing:content:) -> View"),
            ("struct", "HStack", "(alignment:spacing:content:) -> View"),
            ("struct", "ZStack", "(alignment:content:) -> View"),
            ("struct", "ScrollView", "(_ axes:content:) -> View"),
            ("struct", "NavigationStack", "(root:) -> View"),
            ("struct", "Text", "(_ content: String) -> View"),
            ("struct", "Button", "(_ title:action:) -> View"),
            ("struct", "Image", "(systemName:) -> View"),
            ("struct", "RoundedRectangle", "(cornerRadius:) -> Shape"),
            ("struct", "LinearGradient", "(colors:startPoint:endPoint:) -> View"),
            ("kw", "import", "Module import"),
            ("kw", "struct", "Value type declaration"),
            ("kw", "var", "Mutable property"),
            ("kw", "let", "Immutable constant"),
            ("kw", "@State", "SwiftUI source of truth"),
            ("kw", "@Binding", "Two-way view binding"),
            ("kw", "@Observable", "Observation macro"),
            ("fn", ".padding", "(_ edges:length:) -> some View"),
            ("fn", ".background", "(_ style:in:) -> some View"),
            ("fn", ".foregroundStyle", "(_ style:) -> some View"),
            ("fn", ".font", "(_ font: Font?) -> some View"),
            ("fn", ".frame", "(width:height:alignment:) -> some View"),
            ("fn", ".overlay", "(alignment:content:) -> some View"),
            ("fn", ".opacity", "(_ opacity: Double) -> some View"),
            ("fn", ".buttonStyle", "(_ style:) -> some View"),
            ("fn", ".ignoresSafeArea", "(_ regions:edges:) -> some View"),
            ("fn", ".glassEffect", "(_ glass:in:) -> some View"),
        ],
    }
}

pub fn get_completions_for_file(path: &str, token_prefix: &str) -> Vec<CompletionItemData> {
    let trimmed = token_prefix.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("swift")
        .to_ascii_lowercase();
    let catalog = catalog_for_ext(&ext);

    let lower = trimmed.to_lowercase();
    let mut results = Vec::new();
    for (kind, label, detail) in catalog {
        let label_lower = label.to_lowercase();
        if label_lower.starts_with(&lower) && label_lower != lower {
            let suffix = if label.len() > trimmed.len() {
                label[trimmed.len()..].to_string()
            } else {
                String::new()
            };
            results.push(CompletionItemData {
                kind: (*kind).to_string(),
                label: (*label).to_string(),
                detail: (*detail).to_string(),
                insert_suffix: suffix,
            });
        }
    }
    results.truncate(6);
    results
}

#[allow(dead_code)]
pub fn get_swift_completions(token_prefix: &str) -> Vec<CompletionItemData> {
    get_completions_for_file("file.swift", token_prefix)
}

fn line_len_at(source: &str, line_num: i32) -> i32 {
    source
        .lines()
        .nth((line_num.max(1) - 1) as usize)
        .map(|l| l.chars().count() as i32)
        .unwrap_or(0)
}

fn parse_gcc_style_diagnostics(source: &str, stderr: &str) -> (DiagnosticSummary, Option<LineDiagnostic>) {
    let mut errors = 0;
    let mut warnings = 0;
    let mut first_diag: Option<LineDiagnostic> = None;
    for line in stderr.lines() {
        let is_err = line.contains(": error:") || line.contains(": fatal error:");
        let is_warn = line.contains(": warning:");
        if is_err {
            errors += 1;
        } else if is_warn {
            warnings += 1;
        }
        if (is_err || is_warn) && first_diag.is_none() {
            let parts: Vec<&str> = line.splitn(5, ':').collect();
            if parts.len() >= 5 {
                let line_num = parts[1].trim().parse::<i32>().unwrap_or(1).max(1);
                let col_start = parts[2].trim().parse::<i32>().unwrap_or(1).saturating_sub(1);
                let msg = parts[4].trim().to_string();
                first_diag = Some(LineDiagnostic {
                    line: line_num,
                    line_len: line_len_at(source, line_num),
                    col_start,
                    col_len: 4,
                    is_error: is_err,
                    message: msg,
                    fix_label: String::new(),
                    fix_from: String::new(),
                    fix_to: String::new(),
                });
            }
        }
    }
    (
        DiagnosticSummary {
            errors,
            warnings,
            message: stderr.trim().to_string(),
        },
        first_diag,
    )
}

pub async fn check_file_live(path: String, source: String) -> (DiagnosticSummary, Option<LineDiagnostic>) {
    let ext = Path::new(&path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    match ext.as_str() {
        "swift" => check_swift_live(path, source).await,
        "py" => {
            let tmp = "/tmp/macstudio_lint.py";
            let _ = std::fs::write(tmp, &source);
            if let Ok(o) = Command::new("python3").args(["-m", "py_compile", tmp]).output().await {
                if !o.status.success() {
                    let stderr = String::from_utf8_lossy(&o.stderr).to_string();
                    let mut line_num = 1;
                    for l in stderr.lines() {
                        if let Some(pos) = l.find(", line ") {
                            let rest = &l[pos + 7..];
                            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                            if let Ok(n) = digits.parse::<i32>() {
                                line_num = n.max(1);
                            }
                        }
                    }
                    let msg = stderr
                        .lines()
                        .rev()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("Python syntax error")
                        .trim()
                        .to_string();
                    return (
                        DiagnosticSummary {
                            errors: 1,
                            warnings: 0,
                            message: stderr.trim().to_string(),
                        },
                        Some(LineDiagnostic {
                            line: line_num,
                            line_len: line_len_at(&source, line_num),
                            col_start: 0,
                            col_len: 4,
                            is_error: true,
                            message: msg,
                            fix_label: String::new(),
                            fix_from: String::new(),
                            fix_to: String::new(),
                        }),
                    );
                }
            }
            (DiagnosticSummary { errors: 0, warnings: 0, message: String::new() }, None)
        }
        "cpp" | "cc" | "cxx" | "hpp" => {
            let mut cmd = Command::new("g++");
            cmd.args(["-std=c++20", "-fsyntax-only", "-x", "c++", "-"])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());
            if let Ok(mut child) = cmd.spawn() {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(source.as_bytes()).await;
                    drop(stdin);
                }
                if let Ok(o) = child.wait_with_output().await {
                    let stderr = String::from_utf8_lossy(&o.stderr).to_string();
                    return parse_gcc_style_diagnostics(&source, &stderr);
                }
            }
            (DiagnosticSummary { errors: 0, warnings: 0, message: String::new() }, None)
        }
        "c" | "h" => {
            let mut cmd = Command::new("gcc");
            cmd.args(["-fsyntax-only", "-x", "c", "-"])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());
            if let Ok(mut child) = cmd.spawn() {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(source.as_bytes()).await;
                    drop(stdin);
                }
                if let Ok(o) = child.wait_with_output().await {
                    let stderr = String::from_utf8_lossy(&o.stderr).to_string();
                    return parse_gcc_style_diagnostics(&source, &stderr);
                }
            }
            (DiagnosticSummary { errors: 0, warnings: 0, message: String::new() }, None)
        }
        "js" | "mjs" | "cjs" => {
            let tmp = "/tmp/macstudio_lint.js";
            let _ = std::fs::write(tmp, &source);
            if let Ok(o) = Command::new("node").args(["--check", tmp]).output().await {
                if !o.status.success() {
                    let stderr = String::from_utf8_lossy(&o.stderr).to_string();
                    let line_num = stderr
                        .lines()
                        .next()
                        .and_then(|l| l.rsplit(':').next())
                        .and_then(|s| s.trim().parse::<i32>().ok())
                        .unwrap_or(1)
                        .max(1);
                    let msg = stderr
                        .lines()
                        .find(|l| l.contains("SyntaxError"))
                        .unwrap_or("JavaScript syntax error")
                        .trim()
                        .to_string();
                    return (
                        DiagnosticSummary { errors: 1, warnings: 0, message: stderr.trim().to_string() },
                        Some(LineDiagnostic {
                            line: line_num,
                            line_len: line_len_at(&source, line_num),
                            col_start: 0,
                            col_len: 4,
                            is_error: true,
                            message: msg,
                            fix_label: String::new(),
                            fix_from: String::new(),
                            fix_to: String::new(),
                        }),
                    );
                }
            }
            (DiagnosticSummary { errors: 0, warnings: 0, message: String::new() }, None)
        }
        "sh" | "bash" => {
            let tmp = "/tmp/macstudio_lint.sh";
            let _ = std::fs::write(tmp, &source);
            if let Ok(o) = Command::new("bash").args(["-n", tmp]).output().await {
                if !o.status.success() {
                    let stderr = String::from_utf8_lossy(&o.stderr).to_string();
                    let msg = stderr.lines().next().unwrap_or("Shell syntax error").trim().to_string();
                    return (
                        DiagnosticSummary { errors: 1, warnings: 0, message: stderr.trim().to_string() },
                        Some(LineDiagnostic {
                            line: 1,
                            line_len: line_len_at(&source, 1),
                            col_start: 0,
                            col_len: 4,
                            is_error: true,
                            message: msg,
                            fix_label: String::new(),
                            fix_from: String::new(),
                            fix_to: String::new(),
                        }),
                    );
                }
            }
            (DiagnosticSummary { errors: 0, warnings: 0, message: String::new() }, None)
        }
        "json" => {
            if let Err(e) = serde_json::from_str::<serde_json::Value>(&source) {
                let line_num = (e.line() as i32).max(1);
                return (
                    DiagnosticSummary { errors: 1, warnings: 0, message: e.to_string() },
                    Some(LineDiagnostic {
                        line: line_num,
                        line_len: line_len_at(&source, line_num),
                        col_start: e.column().saturating_sub(1) as i32,
                        col_len: 3,
                        is_error: true,
                        message: e.to_string(),
                        fix_label: String::new(),
                        fix_from: String::new(),
                        fix_to: String::new(),
                    }),
                );
            }
            (DiagnosticSummary { errors: 0, warnings: 0, message: String::new() }, None)
        }
        _ => (DiagnosticSummary { errors: 0, warnings: 0, message: String::new() }, None),
    }
}

pub async fn check_swift_live(path: String, source: String) -> (DiagnosticSummary, Option<LineDiagnostic>) {
    if !path.ends_with(".swift") {
        return (
            DiagnosticSummary {
                errors: 0,
                warnings: 0,
                message: String::new(),
            },
            None,
        );
    }

    // Fast instant check for common Swift/SwiftUI typos (e.g. `import swiftui`)
    for (idx, line) in source.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed == "import swiftui" || trimmed.starts_with("import swiftui ") {
            let diag = LineDiagnostic {
                line: (idx + 1) as i32,
                line_len: line.chars().count() as i32,
                col_start: line.find("swiftui").unwrap_or(0) as i32,
                col_len: "swiftui".len() as i32,
                is_error: true,
                message: "No such module 'swiftui' — did you mean 'SwiftUI'?".to_string(),
                fix_label: "Fix: SwiftUI".to_string(),
                fix_from: "import swiftui".to_string(),
                fix_to: "import SwiftUI".to_string(),
            };
            return (
                DiagnosticSummary {
                    errors: 1,
                    warnings: 0,
                    message: format!("{}:{}: error: {}", path, idx + 1, diag.message),
                },
                Some(diag),
            );
        }
    }

    let mut cmd = Command::new("swiftc");
    cmd.args(["-parse", "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    if let Ok(mut child) = cmd.spawn() {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(source.as_bytes()).await;
            drop(stdin);
        }
        if let Ok(o) = child.wait_with_output().await {
            let stderr = String::from_utf8_lossy(&o.stderr).to_string();
            return parse_gcc_style_diagnostics(&source, &stderr);
        }
    }

    (
        DiagnosticSummary {
            errors: 0,
            warnings: 0,
            message: String::new(),
        },
        None,
    )
}

pub async fn check_swift_file(path: String) -> DiagnosticSummary {
    let source = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(_) => {
            return DiagnosticSummary {
                errors: 0,
                warnings: 0,
                message: String::new(),
            };
        }
    };
    let (summary, _) = check_file_live(path, source).await;
    summary
}
