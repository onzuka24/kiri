//! Small, fast, line-oriented syntax highlighter. Only visible lines are
//! tokenised; block-comment state is recovered by scanning a bounded window.

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tok {
    Normal,
    Keyword,
    Type,
    Str,
    Comment,
    Number,
    Function,
    Heading,
    /// The lines a diff adds and removes.
    Added,
    Removed,
}

pub struct Lang {
    pub name: &'static str,
    pub exts: &'static [&'static str],
    pub files: &'static [&'static str],
    pub line_comment: &'static [&'static str],
    pub block_comment: Option<(&'static str, &'static str)>,
    pub keywords: &'static [&'static str],
    pub types: &'static [&'static str],
    pub quotes: &'static [char],
    /// Single quote only delimits short char literals (Rust lifetimes).
    pub char_literal_only: bool,
    pub markdown: bool,
}

const C_TYPES: &[&str] = &["int", "char", "void", "long", "short", "float", "double", "unsigned", "signed", "bool", "size_t", "uint8_t", "uint16_t", "uint32_t", "uint64_t", "int8_t", "int16_t", "int32_t", "int64_t", "auto"];

pub static LANGS: &[Lang] = &[
    Lang {
        name: "rust",
        exts: &["rs"],
        files: &[],
        line_comment: &["//"],
        block_comment: Some(("/*", "*/")),
        keywords: &["as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while"],
        types: &["i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize", "f32", "f64", "bool", "char", "str"],
        quotes: &['"', '\''],
        char_literal_only: true,
        markdown: false,
    },
    Lang {
        name: "c",
        exts: &["c", "h", "cc", "cpp", "cxx", "hpp", "hh", "m", "mm"],
        files: &[],
        line_comment: &["//"],
        block_comment: Some(("/*", "*/")),
        keywords: &["break", "case", "class", "const", "constexpr", "continue", "default", "delete", "do", "else", "enum", "extern", "false", "for", "goto", "if", "inline", "namespace", "new", "nullptr", "private", "protected", "public", "return", "sizeof", "static", "struct", "switch", "template", "this", "true", "typedef", "typename", "union", "using", "virtual", "volatile", "while", "#include", "#define", "#if", "#ifdef", "#ifndef", "#endif", "#else", "#pragma"],
        types: C_TYPES,
        quotes: &['"', '\''],
        char_literal_only: false,
        markdown: false,
    },
    Lang {
        name: "go",
        exts: &["go"],
        files: &[],
        line_comment: &["//"],
        block_comment: Some(("/*", "*/")),
        keywords: &["break", "case", "chan", "const", "continue", "default", "defer", "else", "fallthrough", "false", "for", "func", "go", "goto", "if", "import", "interface", "map", "nil", "package", "range", "return", "select", "struct", "switch", "true", "type", "var"],
        types: &["int", "int8", "int16", "int32", "int64", "uint", "uint8", "uint16", "uint32", "uint64", "float32", "float64", "string", "bool", "byte", "rune", "error", "any"],
        quotes: &['"', '\'', '`'],
        char_literal_only: false,
        markdown: false,
    },
    Lang {
        name: "javascript",
        exts: &["js", "mjs", "cjs", "jsx", "ts", "tsx", "mts"],
        files: &[],
        line_comment: &["//"],
        block_comment: Some(("/*", "*/")),
        keywords: &["async", "await", "break", "case", "catch", "class", "const", "continue", "default", "delete", "do", "else", "export", "extends", "false", "finally", "for", "from", "function", "if", "import", "in", "instanceof", "interface", "let", "new", "null", "of", "return", "static", "super", "switch", "this", "throw", "true", "try", "type", "typeof", "undefined", "var", "void", "while", "yield"],
        types: &["string", "number", "boolean", "any", "unknown", "never", "void"],
        quotes: &['"', '\'', '`'],
        char_literal_only: false,
        markdown: false,
    },
    Lang {
        name: "python",
        exts: &["py", "pyi"],
        files: &[],
        line_comment: &["#"],
        block_comment: None,
        keywords: &["and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else", "except", "False", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "None", "nonlocal", "not", "or", "pass", "raise", "return", "True", "try", "while", "with", "yield", "self"],
        types: &["int", "str", "float", "bool", "list", "dict", "set", "tuple", "bytes", "object"],
        quotes: &['"', '\''],
        char_literal_only: false,
        markdown: false,
    },
    Lang {
        name: "elixir",
        exts: &["ex", "exs"],
        files: &[],
        line_comment: &["#"],
        block_comment: None,
        keywords: &["def", "defp", "defmodule", "defmacro", "defstruct", "defprotocol", "defimpl", "do", "end", "fn", "if", "else", "unless", "case", "cond", "with", "for", "receive", "after", "try", "catch", "rescue", "raise", "when", "and", "or", "not", "in", "true", "false", "nil", "use", "import", "alias", "require"],
        types: &[],
        quotes: &['"', '\''],
        char_literal_only: false,
        markdown: false,
    },
    Lang {
        name: "sh",
        exts: &["sh", "bash", "zsh"],
        files: &[".bashrc", ".zshrc", ".profile", ".bash_profile"],
        line_comment: &["#"],
        block_comment: None,
        keywords: &["if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac", "in", "function", "return", "local", "export", "readonly", "echo", "exit", "set", "source"],
        types: &[],
        quotes: &['"', '\''],
        char_literal_only: false,
        markdown: false,
    },
    Lang {
        name: "lua",
        exts: &["lua"],
        files: &[],
        line_comment: &["--"],
        block_comment: Some(("--[[", "]]")),
        keywords: &["and", "break", "do", "else", "elseif", "end", "false", "for", "function", "goto", "if", "in", "local", "nil", "not", "or", "repeat", "return", "then", "true", "until", "while"],
        types: &[],
        quotes: &['"', '\''],
        char_literal_only: false,
        markdown: false,
    },
    Lang {
        name: "toml",
        exts: &["toml", "ini", "cfg"],
        files: &[],
        line_comment: &["#", ";"],
        block_comment: None,
        keywords: &["true", "false"],
        types: &[],
        quotes: &['"', '\''],
        char_literal_only: false,
        markdown: false,
    },
    Lang {
        name: "yaml",
        exts: &["yml", "yaml"],
        files: &[],
        line_comment: &["#"],
        block_comment: None,
        keywords: &["true", "false", "null", "yes", "no"],
        types: &[],
        quotes: &['"', '\''],
        char_literal_only: false,
        markdown: false,
    },
    Lang {
        name: "json",
        exts: &["json"],
        files: &[],
        line_comment: &[],
        block_comment: None,
        keywords: &["true", "false", "null"],
        types: &[],
        quotes: &['"'],
        char_literal_only: false,
        markdown: false,
    },
    Lang {
        name: "sql",
        exts: &["sql"],
        files: &[],
        line_comment: &["--"],
        block_comment: Some(("/*", "*/")),
        keywords: &[
            "select", "from", "where", "insert", "into", "values", "update", "set", "delete", "create", "alter", "drop", "table", "view", "index", "join", "inner", "left", "right", "outer", "full", "cross", "on", "using", "as", "and", "or", "not", "null", "is", "in", "exists", "between", "like", "group", "order", "by", "having", "limit", "offset", "union", "all", "distinct", "case", "when", "then", "else", "end", "primary", "key", "foreign", "references", "default", "unique", "constraint", "check", "begin", "commit", "rollback", "transaction", "with", "returning", "asc", "desc", "true", "false", "if", "cascade", "grant", "revoke",
            "SELECT", "FROM", "WHERE", "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE", "CREATE", "ALTER", "DROP", "TABLE", "VIEW", "INDEX", "JOIN", "INNER", "LEFT", "RIGHT", "OUTER", "FULL", "CROSS", "ON", "USING", "AS", "AND", "OR", "NOT", "NULL", "IS", "IN", "EXISTS", "BETWEEN", "LIKE", "GROUP", "ORDER", "BY", "HAVING", "LIMIT", "OFFSET", "UNION", "ALL", "DISTINCT", "CASE", "WHEN", "THEN", "ELSE", "END", "PRIMARY", "KEY", "FOREIGN", "REFERENCES", "DEFAULT", "UNIQUE", "CONSTRAINT", "CHECK", "BEGIN", "COMMIT", "ROLLBACK", "TRANSACTION", "WITH", "RETURNING", "ASC", "DESC", "TRUE", "FALSE", "IF", "CASCADE", "GRANT", "REVOKE",
        ],
        types: &[
            "integer", "int", "smallint", "bigint", "serial", "bigserial", "decimal", "numeric", "real", "float", "double", "precision", "char", "varchar", "text", "boolean", "bool", "date", "time", "timestamp", "timestamptz", "interval", "uuid", "json", "jsonb", "blob", "bytea",
            "INTEGER", "INT", "SMALLINT", "BIGINT", "SERIAL", "BIGSERIAL", "DECIMAL", "NUMERIC", "REAL", "FLOAT", "DOUBLE", "PRECISION", "CHAR", "VARCHAR", "TEXT", "BOOLEAN", "BOOL", "DATE", "TIME", "TIMESTAMP", "TIMESTAMPTZ", "INTERVAL", "UUID", "JSON", "JSONB", "BLOB", "BYTEA",
        ],
        quotes: &['\''],
        char_literal_only: false,
        markdown: false,
    },
    // Terraform is HCL with its own blocks and meta-arguments.
    Lang {
        name: "hcl",
        exts: &["hcl", "tf", "tfvars"],
        files: &[],
        line_comment: &["#", "//"],
        block_comment: Some(("/*", "*/")),
        keywords: &["resource", "data", "variable", "output", "module", "provider", "locals", "terraform", "backend", "required_providers", "lifecycle", "provisioner", "connection", "moved", "import", "removed", "check", "for_each", "count", "depends_on", "dynamic", "content", "for", "in", "if", "true", "false", "null"],
        types: &["string", "number", "bool", "list", "map", "set", "object", "tuple", "any"],
        quotes: &['"'],
        char_literal_only: false,
        markdown: false,
    },
    // A diff, and what `:Git` shows (`git log`, `git show`): coloured line
    // by line (`diff_line`).
    Lang {
        name: "diff",
        exts: &["diff", "patch"],
        files: &[],
        line_comment: &["#"],
        block_comment: None,
        keywords: &[],
        types: &[],
        quotes: &[],
        char_literal_only: false,
        markdown: false,
    },
    Lang {
        name: "git",
        exts: &[],
        files: &[],
        line_comment: &[],
        block_comment: None,
        keywords: &[],
        types: &[],
        quotes: &[],
        char_literal_only: false,
        markdown: false,
    },
    // Mermaid diagrams (#36, `:Diagram`): the kinds of diagram and the
    // words that open and close their parts.
    Lang {
        name: "mermaid",
        exts: &["mmd", "mermaid"],
        files: &[],
        line_comment: &["%%"],
        block_comment: None,
        keywords: &[
            "graph", "flowchart", "sequenceDiagram", "classDiagram", "stateDiagram", "erDiagram", "journey", "gantt", "pie", "quadrantChart", "requirementDiagram", "gitGraph", "mindmap", "timeline", "sankey", "xychart", "block",
            "subgraph", "end", "direction", "participant", "actor", "loop", "alt", "else", "opt", "par", "and", "critical", "break", "rect", "note", "over", "activate", "deactivate", "class", "classDef", "style", "linkStyle", "click", "state", "section", "title",
        ],
        types: &["TB", "TD", "BT", "RL", "LR"],
        quotes: &['"'],
        char_literal_only: false,
        markdown: false,
    },
    Lang {
        name: "markdown",
        exts: &["md", "markdown"],
        files: &[],
        line_comment: &[],
        block_comment: Some(("<!--", "-->")),
        keywords: &[],
        types: &[],
        quotes: &['`'],
        char_literal_only: false,
        markdown: true,
    },
];

pub fn detect(path: &Path) -> Option<&'static Lang> {
    let fname = path.file_name()?.to_str()?;
    if let Some(l) = LANGS.iter().find(|l| l.files.contains(&fname)) {
        return Some(l);
    }
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    LANGS.iter().find(|l| l.exts.contains(&ext.as_str()))
}

/// Neovim's name for the file type of `path`. Finer than `Lang`: C and
/// C++, or JavaScript and TypeScript, share their colours but not the name
/// that `:autocmd FileType` sees.
pub fn filetype(path: &Path) -> Option<&'static str> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    Some(match ext.as_str() {
        "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" => "cpp",
        "m" => "objc",
        "mm" => "objcpp",
        "jsx" => "javascriptreact",
        "ts" | "mts" => "typescript",
        "tsx" => "typescriptreact",
        "zsh" => "zsh",
        "ini" => "dosini",
        "cfg" => "cfg",
        "txt" => "text",
        // Neovim calls an empty `.tf` file `tf` (TinyFugue) and looks at
        // the text; kiri goes by the name only.
        "tf" => "terraform",
        "tfvars" => "terraform-vars",
        _ => return detect(path).map(|l| l.name),
    })
}

/// The language whose colours a file type gets.
pub fn for_filetype(ft: &str) -> Option<&'static Lang> {
    by_name(match ft {
        "cpp" | "objc" | "objcpp" => "c",
        "javascriptreact" | "typescript" | "typescriptreact" => "javascript",
        "zsh" | "bash" => "sh",
        "dosini" | "cfg" => "toml",
        "jsonc" => "json",
        "terraform" | "terraform-vars" => "hcl",
        ft => ft,
    })
}

/// 'commentstring' of a file type, as Neovim's ftplugins set it.
pub fn commentstring(ft: &str) -> String {
    match ft {
        "markdown" => "<!-- %s -->".into(),
        "dosini" => "; %s".into(),
        // Neovim has no ftplugin for it.
        "terraform-vars" => String::new(),
        _ => for_filetype(ft).and_then(|l| l.line_comment.first()).map(|c| format!("{c} %s")).unwrap_or_default(),
    }
}

/// ('tabstop', 'softtabstop', 'shiftwidth', 'expandtab') that the ftplugin
/// of a file type sets in Neovim, for the types that set them.
pub fn indent(ft: &str) -> Option<(usize, usize, usize, bool)> {
    match ft {
        "hcl" | "terraform" => Some((2, 2, 2, true)),
        // Neovim has 'softtabstop' -1 (that of 'shiftwidth').
        "mermaid" => Some((4, 2, 2, true)),
        _ => None,
    }
}

pub fn by_name(name: &str) -> Option<&'static Lang> {
    LANGS.iter().find(|l| l.name == name)
}

fn starts_with(chars: &[char], i: usize, pat: &str) -> bool {
    pat.chars().enumerate().all(|(k, p)| chars.get(i + k) == Some(&p))
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '#'
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Update block-comment state across a line without producing tokens.
pub fn advance_state(lang: &Lang, chars: &[char], in_block: &mut bool) {
    let _ = highlight(lang, chars, in_block);
}

/// The colour of a whole line of a diff, or of git's output.
fn diff_line(chars: &[char]) -> Tok {
    let at = |p| starts_with(chars, 0, p);
    if at("diff ") || at("index ") || at("--- ") || at("+++ ") {
        Tok::Heading
    } else if at("@@") {
        Tok::Function
    } else if at("+") {
        Tok::Added
    } else if at("-") {
        Tok::Removed
    } else if at("commit ") {
        Tok::Type
    } else {
        Tok::Normal
    }
}

/// Tokenise one line. `in_block` carries block-comment state between lines.
pub fn highlight(lang: &Lang, chars: &[char], in_block: &mut bool) -> Vec<Tok> {
    let n = chars.len();
    let mut out = vec![Tok::Normal; n];
    if matches!(lang.name, "diff" | "git") {
        out.fill(diff_line(chars));
        return out;
    }
    if lang.markdown {
        if chars.first() == Some(&'#') {
            out.fill(Tok::Heading);
            return out;
        }
        if starts_with(chars, 0, "```") {
            out.fill(Tok::Str);
            return out;
        }
    }
    let mut i = 0;
    while i < n {
        if *in_block {
            let (_, end) = lang.block_comment.unwrap_or(("", ""));
            let start = i;
            while i < n && !starts_with(chars, i, end) {
                i += 1;
            }
            if i < n {
                i += end.chars().count();
                *in_block = false;
            }
            out[start..i.min(n)].fill(Tok::Comment);
            continue;
        }
        let c = chars[i];
        if let Some((open, _)) = lang.block_comment {
            if starts_with(chars, i, open) {
                *in_block = true;
                continue;
            }
        }
        if lang.line_comment.iter().any(|p| starts_with(chars, i, p)) {
            out[i..].fill(Tok::Comment);
            break;
        }
        if lang.quotes.contains(&c) {
            let is_char = lang.char_literal_only && c == '\'';
            let start = i;
            let mut j = i + 1;
            while j < n && chars[j] != c {
                if chars[j] == '\\' {
                    j += 1;
                }
                j += 1;
            }
            if is_char && (j >= n || j - start > 10 || (j - start == 1)) {
                // lifetime like 'a — not a string
                i += 1;
                continue;
            }
            let end = (j + 1).min(n);
            out[start..end].fill(Tok::Str);
            i = end;
            continue;
        }
        if c.is_ascii_digit() && (i == 0 || !is_ident(chars[i - 1])) {
            let start = i;
            while i < n && (is_ident(chars[i]) || chars[i] == '.') {
                i += 1;
            }
            out[start..i].fill(Tok::Number);
            continue;
        }
        if is_ident_start(c) && (i == 0 || !is_ident(chars[i - 1])) {
            let start = i;
            i += 1;
            while i < n && is_ident(chars[i]) {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let mut k = i;
            while k < n && chars[k] == ' ' {
                k += 1;
            }
            let tok = if lang.keywords.contains(&word.as_str()) {
                Tok::Keyword
            } else if lang.types.contains(&word.as_str())
                || (c.is_uppercase() && word.chars().any(|x| x.is_lowercase()))
            {
                Tok::Type
            } else if k < n && (chars[k] == '(' || (chars[k] == '!' && lang.char_literal_only)) {
                Tok::Function
            } else {
                Tok::Normal
            };
            out[start..i].fill(tok);
            continue;
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_line() {
        let lang = by_name("rust").unwrap();
        let chars: Vec<char> = "fn f(x: &'a str) -> u8 { g(\"s\") } // c".chars().collect();
        let mut st = false;
        let t = highlight(lang, &chars, &mut st);
        assert_eq!(t[0], Tok::Keyword);
        assert_eq!(t[3], Tok::Function);
        let lt = chars.iter().position(|&c| c == '\'').unwrap();
        assert_eq!(t[lt], Tok::Normal); // lifetime, not a char literal
        assert_eq!(t[lt + 4], Tok::Type); // str
        let s = chars.iter().position(|&c| c == '"').unwrap();
        assert_eq!(t[s], Tok::Str);
        assert_eq!(*t.last().unwrap(), Tok::Comment);
    }

    #[test]
    fn diff_lines() {
        let lang = by_name("diff").unwrap();
        let tok = |s: &str| highlight(lang, &s.chars().collect::<Vec<_>>(), &mut false).first().copied();
        let got: Vec<_> = ["--- a/x", "+++ b/x", "@@ -1 +1 @@", "-old", "+new", " same", "commit 1a2b", ""].map(tok).to_vec();
        use Tok::*;
        assert_eq!(got, [Some(Heading), Some(Heading), Some(Function), Some(Removed), Some(Added), Some(Normal), Some(Type), None]);
        assert_eq!((filetype(Path::new("a.patch")), commentstring("diff").as_str(), commentstring("git").as_str()), (Some("diff"), "# %s", ""));
    }

    #[test]
    fn block_comment_state() {
        let lang = by_name("c").unwrap();
        let mut st = false;
        let a: Vec<char> = "x /* a".chars().collect();
        highlight(lang, &a, &mut st);
        assert!(st);
        let b: Vec<char> = "b */ y".chars().collect();
        let t = highlight(lang, &b, &mut st);
        assert!(!st);
        assert_eq!(t[0], Tok::Comment);
        assert_eq!(t[5], Tok::Normal);
    }

    #[test]
    fn terraform() {
        let ft = |p: &str| filetype(Path::new(p));
        assert_eq!((ft("main.tf"), ft("prod.tfvars"), ft("a/config.hcl")), (Some("terraform"), Some("terraform-vars"), Some("hcl")));
        assert_eq!((commentstring("terraform"), commentstring("hcl"), commentstring("terraform-vars")), ("# %s".into(), "# %s".into(), String::new()));
        assert_eq!((indent("terraform"), indent("terraform-vars")), (Some((2, 2, 2, true)), None));
        let lang = for_filetype("terraform-vars").unwrap();
        let chars: Vec<char> = "resource \"x\" { count = 2 } // c".chars().collect();
        let t = highlight(lang, &chars, &mut false);
        assert_eq!((t[0], t[9], t[15], t[23], t[27]), (Tok::Keyword, Tok::Str, Tok::Keyword, Tok::Number, Tok::Comment));
    }

    #[test]
    fn mermaid() {
        assert_eq!((filetype(Path::new("a.mmd")), filetype(Path::new("b.mermaid"))), (Some("mermaid"), Some("mermaid")));
        assert_eq!((commentstring("mermaid").as_str(), indent("mermaid")), ("%% %s", Some((4, 2, 2, true))));
        let chars: Vec<char> = "graph LR %% c".chars().collect();
        let t = highlight(for_filetype("mermaid").unwrap(), &chars, &mut false);
        assert_eq!((t[0], t[6], t[9]), (Tok::Keyword, Tok::Type, Tok::Comment));
    }

    #[test]
    fn sql() {
        assert_eq!(filetype(Path::new("db/schema.sql")), Some("sql"));
        assert_eq!(filetype(Path::new("Q.SQL")), Some("sql"));
        assert_eq!(commentstring("sql"), "-- %s");
        let lang = for_filetype("sql").unwrap();
        let chars: Vec<char> = "select name from users WHERE id = 'x' -- c".chars().collect();
        let mut st = false;
        let t = highlight(lang, &chars, &mut st);
        assert_eq!(t[0], Tok::Keyword);
        assert_eq!(t[23], Tok::Keyword); // WHERE
        let s = chars.iter().position(|&c| c == '\'').unwrap();
        assert_eq!(t[s], Tok::Str);
        assert_eq!(*t.last().unwrap(), Tok::Comment);
    }
}
