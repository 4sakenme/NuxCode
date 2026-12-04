use std::path::Path;

#[derive(Clone, Debug)]
pub struct SyntaxToken {
    pub text: String,
    pub kind: i32, // 0=default, 1=keyword/@attr, 2=type, 3=string, 4=func/modifier, 5=comment
}

struct LangSpec {
    keywords: &'static [&'static str],
    builtin_types: &'static [&'static str],
    line_comment: &'static str,
    block_comments: bool,
    hash_preprocessor: bool,
    at_decorators: bool,
    single_quote_strings: bool,
    backtick_strings: bool,
}

const SWIFT_SPEC: LangSpec = LangSpec {
    keywords: &[
        "import", "struct", "class", "enum", "protocol", "extension", "func", "var", "let",
        "private", "public", "internal", "fileprivate", "open", "static", "final", "some",
        "any", "return", "if", "else", "for", "in", "while", "repeat", "switch", "case",
        "default", "guard", "where", "true", "false", "nil", "self", "Self", "super",
        "init", "deinit", "async", "await", "try", "catch", "throw", "throws", "rethrows",
        "as", "is", "typealias", "associatedtype", "mutating", "override", "weak", "unowned",
        "lazy", "inout",
    ],
    builtin_types: &["Int", "Double", "Float", "Bool", "String", "Void", "View", "Array", "Dictionary"],
    line_comment: "//",
    block_comments: true,
    hash_preprocessor: true,
    at_decorators: true,
    single_quote_strings: false,
    backtick_strings: false,
};

const PYTHON_SPEC: LangSpec = LangSpec {
    keywords: &[
        "def", "class", "import", "from", "as", "return", "if", "elif", "else", "for",
        "in", "while", "break", "continue", "pass", "try", "except", "finally", "raise",
        "with", "yield", "lambda", "async", "await", "and", "or", "not", "is", "None",
        "True", "False", "global", "nonlocal", "assert", "del", "match", "case", "self",
    ],
    builtin_types: &["int", "float", "str", "bool", "list", "dict", "set", "tuple", "bytes", "Any", "Optional"],
    line_comment: "#",
    block_comments: false,
    hash_preprocessor: false,
    at_decorators: true,
    single_quote_strings: true,
    backtick_strings: false,
};

const CPP_SPEC: LangSpec = LangSpec {
    keywords: &[
        "auto", "break", "case", "catch", "class", "const", "constexpr", "continue",
        "default", "delete", "do", "else", "enum", "explicit", "extern", "false", "for",
        "friend", "if", "inline", "namespace", "new", "noexcept", "nullptr", "operator",
        "override", "private", "protected", "public", "return", "sizeof", "static",
        "struct", "switch", "template", "this", "throw", "true", "try", "typedef",
        "typename", "union", "using", "virtual", "volatile", "while", "co_await", "co_return",
    ],
    builtin_types: &[
        "int", "long", "short", "char", "float", "double", "bool", "void", "unsigned",
        "signed", "size_t", "uint8_t", "uint16_t", "uint32_t", "uint64_t", "int32_t",
        "int64_t", "string", "vector", "map", "unordered_map", "shared_ptr", "unique_ptr", "std",
    ],
    line_comment: "//",
    block_comments: true,
    hash_preprocessor: true,
    at_decorators: false,
    single_quote_strings: true,
    backtick_strings: false,
};

const RUST_SPEC: LangSpec = LangSpec {
    keywords: &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else",
        "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop",
        "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static",
        "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while",
    ],
    builtin_types: &[
        "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128",
        "usize", "f32", "f64", "bool", "char", "str", "String", "Vec", "Option", "Result",
        "Box", "Arc", "Rc", "Mutex", "HashMap", "HashSet",
    ],
    line_comment: "//",
    block_comments: true,
    hash_preprocessor: true,
    at_decorators: false,
    single_quote_strings: false,
    backtick_strings: false,
};

const JS_TS_SPEC: LangSpec = LangSpec {
    keywords: &[
        "async", "await", "break", "case", "catch", "class", "const", "continue", "default",
        "delete", "do", "else", "enum", "export", "extends", "false", "finally", "for",
        "from", "function", "if", "implements", "import", "in", "instanceof", "interface",
        "let", "new", "null", "of", "private", "protected", "public", "readonly", "return",
        "static", "super", "switch", "this", "throw", "true", "try", "type", "typeof",
        "undefined", "var", "void", "while", "yield", "as",
    ],
    builtin_types: &["string", "number", "boolean", "any", "unknown", "never", "Promise", "Array", "Record", "Map", "Set"],
    line_comment: "//",
    block_comments: true,
    hash_preprocessor: false,
    at_decorators: true,
    single_quote_strings: true,
    backtick_strings: true,
};

const GO_SPEC: LangSpec = LangSpec {
    keywords: &[
        "break", "case", "chan", "const", "continue", "default", "defer", "else",
        "fallthrough", "for", "func", "go", "goto", "if", "import", "interface", "map",
        "package", "range", "return", "select", "struct", "switch", "type", "var",
        "true", "false", "nil",
    ],
    builtin_types: &["int", "int64", "int32", "uint", "float64", "float32", "bool", "string", "byte", "rune", "error", "any"],
    line_comment: "//",
    block_comments: true,
    hash_preprocessor: false,
    at_decorators: false,
    single_quote_strings: true,
    backtick_strings: true,
};

const JAVA_KT_SPEC: LangSpec = LangSpec {
    keywords: &[
        "abstract", "boolean", "break", "byte", "case", "catch", "char", "class", "const",
        "continue", "data", "default", "do", "double", "else", "enum", "extends", "false",
        "final", "finally", "float", "for", "fun", "if", "implements", "import", "in",
        "int", "interface", "is", "long", "new", "null", "object", "override", "package",
        "private", "protected", "public", "return", "sealed", "short", "static", "super",
        "suspend", "switch", "this", "throw", "throws", "true", "try", "val", "var",
        "void", "when", "while",
    ],
    builtin_types: &["String", "Int", "Long", "Double", "Float", "Boolean", "Unit", "List", "Map", "Set", "Object", "System"],
    line_comment: "//",
    block_comments: true,
    hash_preprocessor: false,
    at_decorators: true,
    single_quote_strings: true,
    backtick_strings: false,
};

const LUA_SPEC: LangSpec = LangSpec {
    keywords: &[
        "and", "break", "do", "else", "elseif", "end", "false", "for", "function",
        "if", "in", "local", "nil", "not", "or", "repeat", "return", "then", "true",
        "until", "while", "export", "type", "continue",
    ],
    builtin_types: &["number", "string", "boolean", "table", "any", "Vector3", "CFrame", "Instance"],
    line_comment: "--",
    block_comments: false,
    hash_preprocessor: false,
    at_decorators: false,
    single_quote_strings: true,
    backtick_strings: true,
};

const SHELL_SPEC: LangSpec = LangSpec {
    keywords: &[
        "if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "until",
        "case", "esac", "function", "return", "local", "export", "set", "unset", "exit",
        "true", "false", "echo", "cd", "source",
    ],
    builtin_types: &[],
    line_comment: "#",
    block_comments: false,
    hash_preprocessor: false,
    at_decorators: false,
    single_quote_strings: true,
    backtick_strings: true,
};

const CONFIG_SPEC: LangSpec = LangSpec {
    keywords: &[
        "true", "false", "null", "import", "export", "component", "inherits", "property",
        "in", "out", "in-out", "private", "callback", "public", "function", "animate",
        "if", "for", "global", "struct", "enum", "root", "self", "parent",
    ],
    builtin_types: &["string", "int", "float", "bool", "length", "color", "image", "duration", "Rectangle", "Text", "HorizontalLayout", "VerticalLayout"],
    line_comment: "//",
    block_comments: true,
    hash_preprocessor: false,
    at_decorators: true,
    single_quote_strings: true,
    backtick_strings: false,
};

fn spec_for_path(path: &str) -> &'static LangSpec {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("swift")
        .to_ascii_lowercase();
    match ext.as_str() {
        "swift" => &SWIFT_SPEC,
        "py" => &PYTHON_SPEC,
        "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "hh" => &CPP_SPEC,
        "rs" => &RUST_SPEC,
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" => &JS_TS_SPEC,
        "go" => &GO_SPEC,
        "java" | "kt" | "kts" => &JAVA_KT_SPEC,
        "lua" | "luau" => &LUA_SPEC,
        "sh" | "bash" | "zsh" | "fish" => &SHELL_SPEC,
        "json" | "toml" | "yaml" | "yml" | "md" | "slint" => &CONFIG_SPEC,
        _ => &SWIFT_SPEC,
    }
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_ident_continue(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn push_tok(out: &mut Vec<SyntaxToken>, text: String, kind: i32) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.kind == kind {
            last.text.push_str(&text);
            return;
        }
    }
    out.push(SyntaxToken { text, kind });
}

fn starts_with_str(chars: &[char], idx: usize, pat: &str) -> bool {
    let pchars: Vec<char> = pat.chars().collect();
    if pchars.is_empty() || idx + pchars.len() > chars.len() {
        return false;
    }
    for (k, pc) in pchars.iter().enumerate() {
        if chars[idx + k] != *pc {
            return false;
        }
    }
    true
}

pub fn tokenize_source(source: &str, path: &str) -> Vec<Vec<SyntaxToken>> {
    let spec = spec_for_path(path);
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let hash_comment_ext = matches!(ext.as_str(), "toml" | "yaml" | "yml");

    let mut lines_out = Vec::new();
    let raw_lines: Vec<&str> = if source.is_empty() {
        vec![""]
    } else {
        source.split('\n').collect()
    };

    let mut in_block_comment = false;

    for raw in raw_lines {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            lines_out.push(vec![SyntaxToken {
                text: " ".to_string(),
                kind: 0,
            }]);
            continue;
        }

        let chars: Vec<char> = line.chars().collect();
        let len = chars.len();
        let mut i = 0;
        let mut tokens = Vec::new();

        while i < len {
            let c = chars[i];

            // Active multi-line /* ... */ block comment
            if in_block_comment {
                let start = i;
                while i < len {
                    if chars[i] == '*' && i + 1 < len && chars[i + 1] == '/' {
                        i += 2;
                        in_block_comment = false;
                        break;
                    }
                    i += 1;
                }
                let seg: String = chars[start..i].iter().collect();
                push_tok(&mut tokens, seg, 5);
                continue;
            }

            // Start of /* ... */ block comment
            if spec.block_comments && c == '/' && i + 1 < len && chars[i + 1] == '*' {
                let start = i;
                i += 2;
                in_block_comment = true;
                while i < len {
                    if chars[i] == '*' && i + 1 < len && chars[i + 1] == '/' {
                        i += 2;
                        in_block_comment = false;
                        break;
                    }
                    i += 1;
                }
                let seg: String = chars[start..i].iter().collect();
                push_tok(&mut tokens, seg, 5);
                continue;
            }

            // Line comment (//, #, --)
            if starts_with_str(&chars, i, spec.line_comment)
                || (hash_comment_ext && c == '#')
            {
                let rest: String = chars[i..].iter().collect();
                push_tok(&mut tokens, rest, 5);
                break;
            }

            // #preprocessor / #[attribute] (C/C++, Rust, Swift)
            if spec.hash_preprocessor && c == '#' {
                let start = i;
                i += 1;
                while i < len && (is_ident_continue(chars[i]) || chars[i] == '!' || chars[i] == '[') {
                    if chars[i] == '[' {
                        while i < len && chars[i] != ']' {
                            i += 1;
                        }
                        if i < len {
                            i += 1;
                        }
                        break;
                    }
                    i += 1;
                }
                let s: String = chars[start..i].iter().collect();
                push_tok(&mut tokens, s, 1);
                continue;
            }

            // String literals ("...", '...', `...`)
            if c == '"'
                || (spec.single_quote_strings && c == '\'')
                || (spec.backtick_strings && c == '`')
            {
                let quote = c;
                let start = i;
                i += 1;
                while i < len {
                    if chars[i] == '\\' && i + 1 < len {
                        i += 2;
                    } else if chars[i] == quote {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
                let s: String = chars[start..i].iter().collect();
                push_tok(&mut tokens, s, 3);
                continue;
            }

            // @Decorator / @Attribute
            if spec.at_decorators && c == '@' && i + 1 < len && is_ident_start(chars[i + 1]) {
                let start = i;
                i += 1;
                while i < len && is_ident_continue(chars[i]) {
                    i += 1;
                }
                let attr: String = chars[start..i].iter().collect();
                push_tok(&mut tokens, attr, 1);
                continue;
            }

            // Numeric literal
            if c.is_ascii_digit() {
                let start = i;
                i += 1;
                while i < len && (chars[i].is_ascii_alphanumeric() || chars[i] == '.' || chars[i] == '_') {
                    i += 1;
                }
                let num: String = chars[start..i].iter().collect();
                push_tok(&mut tokens, num, 3);
                continue;
            }

            // Dot-prefixed member / method call
            if c == '.' && i + 1 < len && is_ident_start(chars[i + 1]) {
                push_tok(&mut tokens, ".".to_string(), 0);
                i += 1;
                let start = i;
                while i < len && is_ident_continue(chars[i]) {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                push_tok(&mut tokens, word, 4);
                continue;
            }

            // Identifier / keyword / type / function call
            if is_ident_start(c) {
                let start = i;
                i += 1;
                while i < len && is_ident_continue(chars[i]) {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();

                let mut j = i;
                while j < len && chars[j] == ' ' {
                    j += 1;
                }
                let followed_by_paren = j < len && chars[j] == '(';

                let kind = if spec.keywords.contains(&word.as_str()) {
                    1
                } else if spec.builtin_types.contains(&word.as_str())
                    || word
                        .chars()
                        .next()
                        .map(|ch| ch.is_ascii_uppercase())
                        .unwrap_or(false)
                {
                    2
                } else if followed_by_paren {
                    4
                } else {
                    0
                };
                push_tok(&mut tokens, word, kind);
                continue;
            }

            // Whitespace or punctuation (preserve exact width)
            let start = i;
            i += 1;
            while i < len
                && !is_ident_start(chars[i])
                && !chars[i].is_ascii_digit()
                && chars[i] != '"'
                && chars[i] != '\''
                && chars[i] != '`'
                && chars[i] != '@'
                && chars[i] != '#'
                && chars[i] != '.'
                && chars[i] != '/'
                && chars[i] != '-'
            {
                i += 1;
            }
            let chunk: String = chars[start..i].iter().collect();
            push_tok(&mut tokens, chunk, 0);
        }

        lines_out.push(tokens);
    }

    lines_out
}

pub struct HighlightLayers {
    pub line_numbers: String,
    pub plain: String,
    pub keywords: String,
    pub types: String,
    pub strings: String,
    pub funcs: String,
    pub comments: String,
}

pub fn build_highlight_layers_for_file(source: &str, path: &str) -> HighlightLayers {
    let tokenized = tokenize_source(source, path);
    let mut line_numbers = String::new();
    let mut plain = String::new();
    let mut keywords = String::new();
    let mut types = String::new();
    let mut strings = String::new();
    let mut funcs = String::new();
    let mut comments = String::new();

    for (idx, line_toks) in tokenized.iter().enumerate() {
        if idx > 0 {
            line_numbers.push('\n');
            plain.push('\n');
            keywords.push('\n');
            types.push('\n');
            strings.push('\n');
            funcs.push('\n');
            comments.push('\n');
        }
        line_numbers.push_str(&(idx + 1).to_string());

        for tok in line_toks {
            let char_count = tok.text.chars().count();
            for _ in 0..char_count {
                if tok.kind != 0 {
                    plain.push(' ');
                }
                if tok.kind != 1 { keywords.push(' '); }
                if tok.kind != 2 { types.push(' '); }
                if tok.kind != 3 { strings.push(' '); }
                if tok.kind != 4 { funcs.push(' '); }
                if tok.kind != 5 { comments.push(' '); }
            }
            match tok.kind {
                1 => keywords.push_str(&tok.text),
                2 => types.push_str(&tok.text),
                3 => strings.push_str(&tok.text),
                4 => funcs.push_str(&tok.text),
                5 => comments.push_str(&tok.text),
                _ => plain.push_str(&tok.text),
            }
        }
    }

    HighlightLayers {
        line_numbers,
        plain,
        keywords,
        types,
        strings,
        funcs,
        comments,
    }
}

#[allow(dead_code)]
pub fn build_highlight_layers(source: &str) -> HighlightLayers {
    build_highlight_layers_for_file(source, "file.swift")
}
