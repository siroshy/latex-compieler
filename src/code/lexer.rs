//! Встроенный лексический анализатор популярных языков программирования.
//!
//! Каждая строка исходника разбивается на непрерывные токены с видом из
//! [`TokenKind`]. Токены покрывают исходный текст без потерь, поэтому
//! экспортёры могут раскрашивать их и сохранять пробелы и переносы строк.

use crate::Result;

/// Смысловая группа токена, для которой задаётся цвет в `code_style.yaml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Plain,
    Keyword,
    String,
    Number,
    Comment,
    Function,
    Class,
    Type,
    Variable,
    Constant,
    Operator,
    Punctuation,
    Decorator,
    Preprocessor,
    Tag,
    Attribute,
    Property,
}

impl TokenKind {
    /// Имена, допустимые в разделе `tokens` файла стиля кода.
    pub const NAMES: &'static [&'static str] = &[
        "plain",
        "keyword",
        "string",
        "number",
        "comment",
        "function",
        "class",
        "type",
        "variable",
        "constant",
        "operator",
        "punctuation",
        "decorator",
        "preprocessor",
        "tag",
        "attribute",
        "property",
    ];

    /// Возвращает имя группы в файле стиля.
    pub fn name(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Keyword => "keyword",
            Self::String => "string",
            Self::Number => "number",
            Self::Comment => "comment",
            Self::Function => "function",
            Self::Class => "class",
            Self::Type => "type",
            Self::Variable => "variable",
            Self::Constant => "constant",
            Self::Operator => "operator",
            Self::Punctuation => "punctuation",
            Self::Decorator => "decorator",
            Self::Preprocessor => "preprocessor",
            Self::Tag => "tag",
            Self::Attribute => "attribute",
            Self::Property => "property",
        }
    }
}

/// Раскрашиваемый фрагмент строки кода.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub text: String,
}

/// Языки, для которых есть встроенные правила токенизации.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Language {
    Python,
    JavaScript,
    TypeScript,
    Rust,
    C,
    Cpp,
    Java,
    Go,
    CSharp,
    Sql,
    Bash,
    Json,
    Yaml,
    Html,
    Css,
}

impl Language {
    /// Разбирает имя языка и распространённые сокращения.
    fn parse(value: &str) -> Result<Self> {
        let normalized = value.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "python" | "py" => Ok(Self::Python),
            "javascript" | "js" | "jsx" => Ok(Self::JavaScript),
            "typescript" | "ts" | "tsx" => Ok(Self::TypeScript),
            "rust" | "rs" => Ok(Self::Rust),
            "c" | "h" => Ok(Self::C),
            "cpp" | "c++" | "cxx" | "hpp" => Ok(Self::Cpp),
            "java" => Ok(Self::Java),
            "go" | "golang" => Ok(Self::Go),
            "csharp" | "cs" | "c#" => Ok(Self::CSharp),
            "sql" => Ok(Self::Sql),
            "bash" | "sh" | "shell" => Ok(Self::Bash),
            "json" => Ok(Self::Json),
            "yaml" | "yml" => Ok(Self::Yaml),
            "html" | "xhtml" => Ok(Self::Html),
            "css" => Ok(Self::Css),
            _ => Err(format!(
                "неизвестный язык блока кода {value:?}; поддерживаются: \
                 python, javascript, typescript, rust, c, cpp, java, go, csharp, \
                 sql, bash, json, yaml, html, css"
            )
            .into()),
        }
    }
}

/// Разбивает исходник на строки токенов. Табуляция раскрывается в пробелы.
pub fn tokenize(language: &str, source: &str, tab_width: usize) -> Result<Vec<Vec<Token>>> {
    if tab_width == 0 {
        return Err("tab_width должен быть положительным".into());
    }
    let language = Language::parse(language)?;
    let expanded = expand_tabs(source, tab_width);
    let lines = match language {
        Language::Python => lex_profile(&expanded, language, &PYTHON),
        Language::JavaScript => lex_profile(&expanded, language, &JAVASCRIPT),
        Language::TypeScript => lex_profile(&expanded, language, &TYPESCRIPT),
        Language::Rust => lex_profile(&expanded, language, &RUST),
        Language::C => lex_profile(&expanded, language, &C),
        Language::Cpp => lex_profile(&expanded, language, &CPP),
        Language::Java => lex_profile(&expanded, language, &JAVA),
        Language::Go => lex_profile(&expanded, language, &GO),
        Language::CSharp => lex_profile(&expanded, language, &CSHARP),
        Language::Sql => lex_profile(&expanded, language, &SQL),
        Language::Bash => lex_bash(&expanded),
        Language::Json => lex_json(&expanded),
        Language::Yaml => lex_yaml(&expanded),
        Language::Html => lex_html(&expanded),
        Language::Css => lex_css(&expanded),
    };
    Ok(lines.finish())
}

/// Раскрывает табуляцию с учётом текущей колонки.
fn expand_tabs(source: &str, tab_width: usize) -> String {
    let mut result = String::with_capacity(source.len());
    let mut column = 0usize;
    for ch in source.chars() {
        match ch {
            '\t' => {
                let spaces = tab_width - column % tab_width;
                result.extend(std::iter::repeat_n(' ', spaces));
                column += spaces;
            }
            '\n' => {
                result.push('\n');
                column = 0;
            }
            _ => {
                result.push(ch);
                column += 1;
            }
        }
    }
    result
}

/// Набор строк токенов, пополняемый фрагментами с переносами строк.
#[derive(Default)]
struct Lines {
    lines: Vec<Vec<Token>>,
}

impl Lines {
    fn new() -> Self {
        Self {
            lines: vec![Vec::new()],
        }
    }

    /// Добавляет фрагмент, разбивая его по символам перевода строки.
    fn push(&mut self, kind: TokenKind, text: &str) {
        if text.is_empty() {
            return;
        }
        for (index, part) in text.split('\n').enumerate() {
            if index > 0 {
                self.lines.push(Vec::new());
            }
            if part.is_empty() {
                continue;
            }
            let current = self.lines.last_mut().expect("есть текущая строка");
            if let Some(last) = current.last_mut()
                && last.kind == kind
            {
                last.text.push_str(part);
            } else {
                current.push(Token {
                    kind,
                    text: part.to_owned(),
                });
            }
        }
    }

    fn finish(self) -> Vec<Vec<Token>> {
        self.lines
    }
}

/// Курсор по исходнику, накапливающий токены.
struct Scanner<'a> {
    source: &'a str,
    pos: usize,
    lines: Lines,
}

impl<'a> Scanner<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            pos: 0,
            lines: Lines::new(),
        }
    }

    fn rest(&self) -> &'a str {
        &self.source[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn advance(&mut self, bytes: usize) {
        self.pos = (self.pos + bytes).min(self.source.len());
    }

    fn starts(&self, value: &str) -> bool {
        self.rest().starts_with(value)
    }

    fn push(&mut self, kind: TokenKind, start: usize) {
        self.lines.push(kind, &self.source[start..self.pos]);
    }

    fn finish(self) -> Lines {
        self.lines
    }
}

/// Профиль лексических правил для языков с общим C-подобным синтаксисом.
struct Profile {
    keywords: &'static [&'static str],
    constants: &'static [&'static str],
    types: &'static [&'static str],
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    preprocessor_hash: bool,
    decorators: bool,
    backtick_string: bool,
    sql_quotes: bool,
    case_insensitive: bool,
    python_triple_quotes: bool,
    rust_literals: bool,
    csharp_verbatim: bool,
    dollar_ident: bool,
}

const PYTHON: Profile = Profile {
    keywords: &[
        "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
        "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is",
        "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while", "with",
        "yield", "match", "case",
    ],
    constants: &["True", "False", "None", "Ellipsis", "NotImplemented"],
    types: &[
        "int",
        "float",
        "str",
        "bool",
        "list",
        "dict",
        "set",
        "tuple",
        "bytes",
        "object",
        "range",
        "complex",
        "frozenset",
        "bytearray",
        "memoryview",
    ],
    line_comments: &["#"],
    block_comment: None,
    preprocessor_hash: false,
    decorators: true,
    backtick_string: false,
    sql_quotes: false,
    case_insensitive: false,
    python_triple_quotes: true,
    rust_literals: false,
    csharp_verbatim: false,
    dollar_ident: false,
};

const JAVASCRIPT: Profile = Profile {
    keywords: &[
        "async",
        "await",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "debugger",
        "default",
        "delete",
        "do",
        "else",
        "export",
        "extends",
        "finally",
        "for",
        "from",
        "function",
        "get",
        "if",
        "import",
        "in",
        "instanceof",
        "let",
        "new",
        "of",
        "return",
        "set",
        "static",
        "super",
        "switch",
        "this",
        "throw",
        "try",
        "typeof",
        "var",
        "void",
        "while",
        "with",
        "yield",
    ],
    constants: &["true", "false", "null", "undefined", "NaN", "Infinity"],
    types: &[
        "Array", "Object", "String", "Number", "Boolean", "Symbol", "BigInt", "Promise", "Map",
        "Set", "WeakMap", "WeakSet", "Date", "RegExp", "Error", "JSON", "Math",
    ],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    preprocessor_hash: false,
    decorators: true,
    backtick_string: true,
    sql_quotes: false,
    case_insensitive: false,
    python_triple_quotes: false,
    rust_literals: false,
    csharp_verbatim: false,
    dollar_ident: true,
};

const TYPESCRIPT: Profile = Profile {
    keywords: &[
        "abstract",
        "any",
        "as",
        "asserts",
        "async",
        "await",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "constructor",
        "continue",
        "debugger",
        "declare",
        "default",
        "delete",
        "do",
        "else",
        "enum",
        "export",
        "extends",
        "finally",
        "for",
        "from",
        "function",
        "get",
        "if",
        "implements",
        "import",
        "in",
        "infer",
        "instanceof",
        "interface",
        "is",
        "keyof",
        "let",
        "module",
        "namespace",
        "never",
        "new",
        "of",
        "override",
        "private",
        "protected",
        "public",
        "readonly",
        "require",
        "return",
        "satisfies",
        "set",
        "static",
        "super",
        "switch",
        "this",
        "throw",
        "try",
        "type",
        "typeof",
        "var",
        "void",
        "while",
        "with",
        "yield",
    ],
    constants: &["true", "false", "null", "undefined", "NaN", "Infinity"],
    types: &[
        "Array", "Object", "String", "Number", "Boolean", "Symbol", "BigInt", "Promise", "Map",
        "Set", "Date", "RegExp", "Error", "JSON", "Math", "string", "number", "boolean", "unknown",
        "void", "any", "never",
    ],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    preprocessor_hash: false,
    decorators: true,
    backtick_string: true,
    sql_quotes: false,
    case_insensitive: false,
    python_triple_quotes: false,
    rust_literals: false,
    csharp_verbatim: false,
    dollar_ident: true,
};

const RUST: Profile = Profile {
    keywords: &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
        "extern", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut",
        "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait", "type",
        "unsafe", "use", "where", "while",
    ],
    constants: &["true", "false", "None"],
    types: &[
        "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
        "f32", "f64", "bool", "char", "str", "String", "Vec", "Option", "Result", "Box", "Rc",
        "Arc", "HashMap", "BTreeMap",
    ],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    preprocessor_hash: false,
    decorators: false,
    backtick_string: false,
    sql_quotes: false,
    case_insensitive: false,
    python_triple_quotes: false,
    rust_literals: true,
    csharp_verbatim: false,
    dollar_ident: false,
};

const C: Profile = Profile {
    keywords: &[
        "auto",
        "break",
        "case",
        "const",
        "continue",
        "default",
        "do",
        "else",
        "enum",
        "extern",
        "for",
        "goto",
        "if",
        "inline",
        "register",
        "restrict",
        "return",
        "sizeof",
        "static",
        "struct",
        "switch",
        "typedef",
        "union",
        "volatile",
        "while",
        "_Alignas",
        "_Alignof",
        "_Atomic",
        "_Generic",
        "_Noreturn",
        "_Static_assert",
        "_Thread_local",
    ],
    constants: &["NULL", "true", "false"],
    types: &[
        "void",
        "char",
        "short",
        "int",
        "long",
        "float",
        "double",
        "signed",
        "unsigned",
        "size_t",
        "ptrdiff_t",
        "int8_t",
        "int16_t",
        "int32_t",
        "int64_t",
        "uint8_t",
        "uint16_t",
        "uint32_t",
        "uint64_t",
        "bool",
        "_Bool",
        "FILE",
    ],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    preprocessor_hash: true,
    decorators: false,
    backtick_string: false,
    sql_quotes: false,
    case_insensitive: false,
    python_triple_quotes: false,
    rust_literals: false,
    csharp_verbatim: false,
    dollar_ident: false,
};

const CPP: Profile = Profile {
    keywords: &[
        "alignas",
        "alignof",
        "and",
        "and_eq",
        "asm",
        "bitand",
        "bitor",
        "bool",
        "break",
        "case",
        "catch",
        "class",
        "compl",
        "concept",
        "const",
        "consteval",
        "constexpr",
        "constinit",
        "const_cast",
        "continue",
        "co_await",
        "co_return",
        "co_yield",
        "decltype",
        "default",
        "delete",
        "do",
        "dynamic_cast",
        "else",
        "enum",
        "explicit",
        "export",
        "extern",
        "final",
        "for",
        "friend",
        "goto",
        "if",
        "inline",
        "mutable",
        "namespace",
        "new",
        "noexcept",
        "not",
        "not_eq",
        "nullptr",
        "operator",
        "or",
        "or_eq",
        "override",
        "private",
        "protected",
        "public",
        "reinterpret_cast",
        "requires",
        "return",
        "sizeof",
        "static",
        "static_assert",
        "static_cast",
        "struct",
        "switch",
        "template",
        "this",
        "thread_local",
        "throw",
        "try",
        "typedef",
        "typeid",
        "typename",
        "union",
        "using",
        "virtual",
        "volatile",
        "wchar_t",
        "while",
        "xor",
        "xor_eq",
        "auto",
    ],
    constants: &["true", "false", "nullptr", "NULL"],
    types: &[
        "void",
        "char",
        "short",
        "int",
        "long",
        "float",
        "double",
        "signed",
        "unsigned",
        "size_t",
        "string",
        "vector",
        "map",
        "set",
        "unordered_map",
        "unordered_set",
        "unique_ptr",
        "shared_ptr",
        "optional",
        "variant",
        "int8_t",
        "int16_t",
        "int32_t",
        "int64_t",
        "uint8_t",
        "uint16_t",
        "uint32_t",
        "uint64_t",
    ],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    preprocessor_hash: true,
    decorators: false,
    backtick_string: false,
    sql_quotes: false,
    case_insensitive: false,
    python_triple_quotes: false,
    rust_literals: false,
    csharp_verbatim: false,
    dollar_ident: false,
};

const JAVA: Profile = Profile {
    keywords: &[
        "abstract",
        "assert",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "default",
        "do",
        "else",
        "enum",
        "extends",
        "final",
        "finally",
        "for",
        "goto",
        "if",
        "implements",
        "import",
        "instanceof",
        "interface",
        "native",
        "new",
        "package",
        "private",
        "protected",
        "public",
        "return",
        "static",
        "strictfp",
        "super",
        "switch",
        "synchronized",
        "this",
        "throw",
        "throws",
        "transient",
        "try",
        "volatile",
        "while",
        "var",
        "record",
        "sealed",
        "permits",
        "yield",
        "non-sealed",
    ],
    constants: &["true", "false", "null"],
    types: &[
        "boolean",
        "byte",
        "char",
        "double",
        "float",
        "int",
        "long",
        "short",
        "void",
        "String",
        "Object",
        "Integer",
        "Double",
        "Long",
        "Boolean",
        "Character",
        "List",
        "Map",
        "Set",
        "ArrayList",
        "HashMap",
        "HashSet",
        "Optional",
        "Stream",
    ],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    preprocessor_hash: false,
    decorators: true,
    backtick_string: false,
    sql_quotes: false,
    case_insensitive: false,
    python_triple_quotes: false,
    rust_literals: false,
    csharp_verbatim: false,
    dollar_ident: false,
};

const GO: Profile = Profile {
    keywords: &[
        "break",
        "default",
        "func",
        "interface",
        "select",
        "case",
        "defer",
        "go",
        "map",
        "struct",
        "chan",
        "else",
        "goto",
        "package",
        "switch",
        "const",
        "fallthrough",
        "if",
        "range",
        "type",
        "continue",
        "for",
        "import",
        "return",
        "var",
    ],
    constants: &["true", "false", "nil", "iota"],
    types: &[
        "bool",
        "byte",
        "complex64",
        "complex128",
        "error",
        "float32",
        "float64",
        "int",
        "int8",
        "int16",
        "int32",
        "int64",
        "rune",
        "string",
        "uint",
        "uint8",
        "uint16",
        "uint32",
        "uint64",
        "uintptr",
        "any",
    ],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    preprocessor_hash: false,
    decorators: false,
    backtick_string: true,
    sql_quotes: false,
    case_insensitive: false,
    python_triple_quotes: false,
    rust_literals: false,
    csharp_verbatim: false,
    dollar_ident: false,
};

const CSHARP: Profile = Profile {
    keywords: &[
        "abstract",
        "as",
        "base",
        "bool",
        "break",
        "byte",
        "case",
        "catch",
        "char",
        "checked",
        "class",
        "const",
        "continue",
        "decimal",
        "default",
        "delegate",
        "do",
        "double",
        "else",
        "enum",
        "event",
        "explicit",
        "extern",
        "false",
        "finally",
        "fixed",
        "float",
        "for",
        "foreach",
        "goto",
        "if",
        "implicit",
        "in",
        "int",
        "interface",
        "internal",
        "is",
        "lock",
        "long",
        "namespace",
        "new",
        "null",
        "object",
        "operator",
        "out",
        "override",
        "params",
        "private",
        "protected",
        "public",
        "readonly",
        "ref",
        "return",
        "sbyte",
        "sealed",
        "short",
        "sizeof",
        "stackalloc",
        "static",
        "string",
        "struct",
        "switch",
        "this",
        "throw",
        "true",
        "try",
        "typeof",
        "uint",
        "ulong",
        "unchecked",
        "unsafe",
        "ushort",
        "using",
        "virtual",
        "void",
        "volatile",
        "while",
        "async",
        "await",
        "dynamic",
        "get",
        "set",
        "init",
        "record",
        "required",
        "file",
        "partial",
        "where",
        "yield",
        "var",
    ],
    constants: &["true", "false", "null"],
    types: &[
        "string",
        "object",
        "int",
        "uint",
        "long",
        "ulong",
        "short",
        "ushort",
        "byte",
        "sbyte",
        "float",
        "double",
        "decimal",
        "bool",
        "char",
        "DateTime",
        "Guid",
        "Task",
        "List",
        "Dictionary",
        "IEnumerable",
    ],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    preprocessor_hash: true,
    decorators: false,
    backtick_string: false,
    sql_quotes: false,
    case_insensitive: false,
    python_triple_quotes: false,
    rust_literals: false,
    csharp_verbatim: true,
    dollar_ident: false,
};

const SQL: Profile = Profile {
    keywords: &[
        "select",
        "from",
        "where",
        "insert",
        "into",
        "values",
        "update",
        "set",
        "delete",
        "create",
        "alter",
        "drop",
        "table",
        "index",
        "view",
        "join",
        "inner",
        "left",
        "right",
        "full",
        "outer",
        "on",
        "as",
        "and",
        "or",
        "not",
        "null",
        "is",
        "in",
        "like",
        "between",
        "exists",
        "group",
        "by",
        "order",
        "having",
        "limit",
        "offset",
        "union",
        "all",
        "distinct",
        "case",
        "when",
        "then",
        "else",
        "end",
        "begin",
        "commit",
        "rollback",
        "transaction",
        "primary",
        "key",
        "foreign",
        "references",
        "constraint",
        "unique",
        "default",
        "check",
        "procedure",
        "function",
        "trigger",
        "database",
        "schema",
        "grant",
        "revoke",
        "asc",
        "desc",
        "count",
        "sum",
        "avg",
        "min",
        "max",
    ],
    constants: &["true", "false", "null"],
    types: &[
        "int",
        "integer",
        "bigint",
        "smallint",
        "tinyint",
        "decimal",
        "numeric",
        "float",
        "real",
        "double",
        "precision",
        "char",
        "varchar",
        "nvarchar",
        "text",
        "date",
        "time",
        "timestamp",
        "datetime",
        "boolean",
        "blob",
    ],
    line_comments: &["--"],
    block_comment: Some(("/*", "*/")),
    preprocessor_hash: false,
    decorators: false,
    backtick_string: false,
    sql_quotes: true,
    case_insensitive: true,
    python_triple_quotes: false,
    rust_literals: false,
    csharp_verbatim: false,
    dollar_ident: false,
};

fn lex_profile(source: &str, language: Language, profile: &Profile) -> Lines {
    let mut scanner = Scanner::new(source);
    let mut pending: Option<TokenKind> = None;
    let mut previous_dot = false;
    while let Some(ch) = scanner.peek() {
        if ch.is_whitespace() {
            let start = scanner.pos;
            while scanner.peek().is_some_and(char::is_whitespace) {
                scanner.bump();
            }
            scanner.push(TokenKind::Plain, start);
            continue;
        }
        let rest = scanner.rest();
        if let Some(prefix) = profile
            .line_comments
            .iter()
            .find(|prefix| rest.starts_with(**prefix))
        {
            let _ = prefix;
            let start = scanner.pos;
            while scanner.peek().is_some_and(|ch| ch != '\n') {
                scanner.bump();
            }
            scanner.push(TokenKind::Comment, start);
            continue;
        }
        if let Some((open, close)) = profile.block_comment
            && rest.starts_with(open)
        {
            let start = scanner.pos;
            scanner.advance(open.len());
            if let Some(end) = scanner.rest().find(close) {
                scanner.advance(end + close.len());
            } else {
                scanner.advance(scanner.rest().len());
            }
            scanner.push(TokenKind::Comment, start);
            continue;
        }
        if profile.preprocessor_hash && ch == '#' {
            let start = scanner.pos;
            while scanner.peek().is_some_and(|ch| ch != '\n') {
                scanner.bump();
            }
            scanner.push(TokenKind::Preprocessor, start);
            continue;
        }
        if profile.csharp_verbatim && rest.starts_with("@\"") {
            let start = scanner.pos;
            scanner.advance(2);
            while let Some(next) = scanner.peek() {
                scanner.bump();
                if next == '"' {
                    if scanner.peek() == Some('"') {
                        scanner.bump();
                    } else {
                        break;
                    }
                }
            }
            scanner.push(TokenKind::String, start);
            previous_dot = false;
            continue;
        }
        if profile.decorators && ch == '@' && next_is_ident(scanner.rest()[1..].chars().next()) {
            let start = scanner.pos;
            scanner.bump();
            while scanner
                .peek()
                .is_some_and(|ch| is_ident_continue(ch, profile))
            {
                scanner.bump();
            }
            scanner.push(TokenKind::Decorator, start);
            previous_dot = false;
            continue;
        }
        if profile.python_triple_quotes && (rest.starts_with("\"\"\"") || rest.starts_with("'''")) {
            let quote = if rest.starts_with("\"\"\"") {
                "\"\"\""
            } else {
                "'''"
            };
            let start = scanner.pos;
            scanner.advance(3);
            if let Some(end) = scanner.rest().find(quote) {
                scanner.advance(end + 3);
            } else {
                scanner.advance(scanner.rest().len());
            }
            scanner.push(TokenKind::String, start);
            previous_dot = false;
            continue;
        }
        if profile.rust_literals && ch == 'r' && rust_raw_string_len(rest).is_some() {
            let start = scanner.pos;
            let (prefix_len, hashes) = rust_raw_string_len(rest).expect("проверено выше");
            scanner.advance(prefix_len);
            let terminator = format!("\"{}", "#".repeat(hashes));
            if let Some(end) = scanner.rest().find(&terminator) {
                scanner.advance(end + terminator.len());
            } else {
                scanner.advance(scanner.rest().len());
            }
            scanner.push(TokenKind::String, start);
            previous_dot = false;
            continue;
        }
        if matches!(language, Language::Python)
            && matches!(ch, 'r' | 'R' | 'b' | 'B' | 'u' | 'U' | 'f' | 'F')
            && rest[ch.len_utf8()..]
                .chars()
                .next()
                .is_some_and(|next| next == '"' || next == '\'')
        {
            let quote = rest[ch.len_utf8()..].chars().next().expect("кавычка есть");
            let start = scanner.pos;
            scanner.bump();
            scanner.bump();
            scan_string_after_quote(&mut scanner, quote);
            scanner.push(TokenKind::String, start);
            previous_dot = false;
            continue;
        }
        if matches!(ch, '"' | '\'' | '`') && (ch != '`' || profile.backtick_string) {
            if profile.rust_literals && ch == '\'' && !rust_char_literal_ahead(rest) {
                let start = scanner.pos;
                scanner.bump();
                scanner.push(TokenKind::Punctuation, start);
                previous_dot = false;
                continue;
            }
            let start = scanner.pos;
            scanner.bump();
            if profile.sql_quotes && ch == '\'' {
                scan_sql_string(&mut scanner);
            } else {
                scan_string_after_quote(&mut scanner, ch);
            }
            scanner.push(TokenKind::String, start);
            previous_dot = false;
            continue;
        }
        if ch.is_ascii_digit()
            || (ch == '.'
                && scanner.rest()[1..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit()))
        {
            let start = scanner.pos;
            scan_number(&mut scanner);
            scanner.push(TokenKind::Number, start);
            previous_dot = false;
            continue;
        }
        if is_ident_start(ch, profile) {
            let start = scanner.pos;
            scanner.bump();
            while scanner
                .peek()
                .is_some_and(|ch| is_ident_continue(ch, profile))
            {
                scanner.bump();
            }
            let text = &source[start..scanner.pos];
            let next = next_non_space(scanner.rest());
            let lower = text.to_ascii_lowercase();
            let keyword = contains(profile.keywords, text, profile.case_insensitive);
            if keyword {
                let kind = classify_keyword(language, &lower);
                scanner.push(kind, start);
                pending = keyword_role(language, &lower);
                previous_dot = false;
                continue;
            }
            let kind = if let Some(kind) = pending.take() {
                kind
            } else if contains(profile.constants, text, profile.case_insensitive) {
                TokenKind::Constant
            } else if contains(profile.types, text, profile.case_insensitive) {
                TokenKind::Type
            } else if next == Some('(') {
                TokenKind::Function
            } else if previous_dot {
                TokenKind::Property
            } else if text.chars().next().is_some_and(char::is_uppercase)
                && text.chars().filter(|ch| ch.is_uppercase()).count() >= 2
                && text
                    .chars()
                    .all(|ch| ch.is_uppercase() || ch == '_' || ch.is_ascii_digit())
            {
                TokenKind::Constant
            } else if text.chars().next().is_some_and(char::is_uppercase) {
                if matches!(language, Language::Rust | Language::Go) {
                    TokenKind::Type
                } else {
                    TokenKind::Class
                }
            } else {
                TokenKind::Variable
            };
            scanner.push(kind, start);
            previous_dot = false;
            continue;
        }
        if ch == '.' {
            let start = scanner.pos;
            scanner.bump();
            scanner.push(TokenKind::Punctuation, start);
            previous_dot = true;
            if scanner.peek() != Some('.') {
                pending = None;
            }
            continue;
        }
        if matches!(ch, '(' | ')' | '{' | '}' | '[' | ']' | ';' | ',' | ':') {
            let start = scanner.pos;
            scanner.bump();
            scanner.push(TokenKind::Punctuation, start);
            previous_dot = false;
            pending = None;
            continue;
        }
        if is_operator(ch) {
            let start = scanner.pos;
            scanner.bump();
            while scanner.peek().is_some_and(is_operator) {
                scanner.bump();
            }
            scanner.push(TokenKind::Operator, start);
            previous_dot = false;
            pending = None;
            continue;
        }
        let start = scanner.pos;
        scanner.bump();
        scanner.push(TokenKind::Plain, start);
        previous_dot = false;
        pending = None;
    }
    scanner.finish()
}

/// Разбирает строковый литерал после уже съеденной открывающей кавычки.
fn scan_string_after_quote(scanner: &mut Scanner<'_>, quote: char) {
    let mut escaped = false;
    while let Some(ch) = scanner.bump() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == quote {
            break;
        }
    }
}

/// Разбирает SQL-строку с удвоенной кавычкой как экранированием.
fn scan_sql_string(scanner: &mut Scanner<'_>) {
    while let Some(ch) = scanner.bump() {
        if ch == '\'' {
            if scanner.peek() == Some('\'') {
                scanner.bump();
            } else {
                break;
            }
        }
    }
}

/// Сканирует числовой литерал, включая основания, дробную часть и суффиксы.
fn scan_number(scanner: &mut Scanner<'_>) {
    let rest = scanner.rest();
    let lower = rest.to_ascii_lowercase();
    if lower.starts_with("0x") || lower.starts_with("0b") || lower.starts_with("0o") {
        scanner.advance(2);
        while scanner
            .peek()
            .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        {
            scanner.bump();
        }
        return;
    }
    let mut seen_dot = false;
    while let Some(ch) = scanner.peek() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            scanner.bump();
        } else if ch == '.' && !seen_dot && !scanner.rest().starts_with("..") {
            seen_dot = true;
            scanner.bump();
        } else if (ch == '+' || ch == '-')
            && scanner.source[..scanner.pos]
                .chars()
                .next_back()
                .is_some_and(|prev| prev == 'e' || prev == 'E')
        {
            scanner.bump();
        } else {
            break;
        }
    }
}

/// Проверяет начало строкового префикса Python и его кавычку.
fn next_is_ident(ch: Option<char>) -> bool {
    ch.is_some_and(|ch| ch.is_alphabetic() || ch == '_')
}

fn is_ident_start(ch: char, profile: &Profile) -> bool {
    ch.is_alphabetic() || ch == '_' || (profile.dollar_ident && ch == '$')
}

fn is_ident_continue(ch: char, profile: &Profile) -> bool {
    ch.is_alphanumeric() || ch == '_' || (profile.dollar_ident && ch == '$')
}

fn is_operator(ch: char) -> bool {
    matches!(
        ch,
        '+' | '-' | '*' | '/' | '%' | '=' | '!' | '<' | '>' | '&' | '|' | '^' | '~' | '?'
    )
}

fn next_non_space(source: &str) -> Option<char> {
    source.chars().find(|ch| !ch.is_whitespace() && *ch != '\n')
}

fn contains(list: &[&str], value: &str, case_insensitive: bool) -> bool {
    list.iter().any(|item| {
        if case_insensitive {
            item.eq_ignore_ascii_case(value)
        } else {
            *item == value
        }
    })
}

fn classify_keyword(language: Language, lower: &str) -> TokenKind {
    if language == Language::Sql && matches!(lower, "true" | "false" | "null") {
        TokenKind::Constant
    } else {
        TokenKind::Keyword
    }
}

fn keyword_role(language: Language, lower: &str) -> Option<TokenKind> {
    match language {
        Language::Python => match lower {
            "class" => Some(TokenKind::Class),
            "def" => Some(TokenKind::Function),
            _ => None,
        },
        Language::JavaScript | Language::TypeScript => match lower {
            "class" | "interface" | "enum" | "namespace" => Some(TokenKind::Class),
            "type" => Some(TokenKind::Type),
            "function" => Some(TokenKind::Function),
            _ => None,
        },
        Language::Rust => match lower {
            "fn" => Some(TokenKind::Function),
            "struct" | "enum" | "trait" | "union" => Some(TokenKind::Class),
            "type" | "impl" => Some(TokenKind::Type),
            "mod" => Some(TokenKind::Variable),
            _ => None,
        },
        Language::C | Language::Cpp | Language::Java | Language::CSharp => match lower {
            "class" | "struct" | "union" | "enum" | "interface" | "record" | "namespace" => {
                Some(TokenKind::Class)
            }
            _ => None,
        },
        Language::Go => match lower {
            "func" => Some(TokenKind::Function),
            "type" => Some(TokenKind::Type),
            "struct" | "interface" => Some(TokenKind::Class),
            _ => None,
        },
        Language::Sql => match lower {
            "table" | "view" | "index" | "database" | "schema" => Some(TokenKind::Class),
            "function" | "procedure" => Some(TokenKind::Function),
            _ => None,
        },
        Language::Bash | Language::Json | Language::Yaml | Language::Html | Language::Css => None,
    }
}

fn rust_raw_string_len(rest: &str) -> Option<(usize, usize)> {
    let bytes = rest.as_bytes();
    if bytes.first() != Some(&b'r') {
        return None;
    }
    let mut index = 1;
    let mut hashes = 0;
    while bytes.get(index) == Some(&b'#') {
        hashes += 1;
        index += 1;
    }
    if bytes.get(index) == Some(&b'"') {
        Some((index + 1, hashes))
    } else {
        None
    }
}

fn rust_char_literal_ahead(rest: &str) -> bool {
    let mut chars = rest.chars();
    if chars.next() != Some('\'') {
        return false;
    }
    match chars.next() {
        Some('\\') => {
            for _ in 0..8 {
                match chars.next() {
                    Some('\'') => return true,
                    Some(_) => {}
                    None => return false,
                }
            }
            false
        }
        Some(ch) if ch != '\'' && ch != '\n' => chars.next() == Some('\''),
        _ => false,
    }
}

/// Лексический разбор JSON с выделением ключей объектов.
fn lex_json(source: &str) -> Lines {
    let mut scanner = Scanner::new(source);
    while let Some(ch) = scanner.peek() {
        if ch.is_whitespace() {
            let start = scanner.pos;
            while scanner.peek().is_some_and(char::is_whitespace) {
                scanner.bump();
            }
            scanner.push(TokenKind::Plain, start);
            continue;
        }
        if ch == '"' {
            let start = scanner.pos;
            scanner.bump();
            scan_string_after_quote(&mut scanner, '"');
            let kind = if next_non_space(scanner.rest()) == Some(':') {
                TokenKind::Property
            } else {
                TokenKind::String
            };
            scanner.push(kind, start);
            continue;
        }
        if ch.is_ascii_digit()
            || (ch == '-' && scanner.rest()[1..].starts_with(|c: char| c.is_ascii_digit()))
        {
            let start = scanner.pos;
            if ch == '-' {
                scanner.bump();
            }
            scan_number(&mut scanner);
            scanner.push(TokenKind::Number, start);
            continue;
        }
        if ch.is_alphabetic() || ch == '_' {
            let start = scanner.pos;
            scanner.bump();
            while scanner
                .peek()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
            {
                scanner.bump();
            }
            let text = &source[start..scanner.pos];
            let kind = if matches!(text, "true" | "false" | "null") {
                TokenKind::Constant
            } else {
                TokenKind::Variable
            };
            scanner.push(kind, start);
            continue;
        }
        let start = scanner.pos;
        scanner.bump();
        let kind = if matches!(ch, '{' | '}' | '[' | ']' | ':' | ',') {
            TokenKind::Punctuation
        } else {
            TokenKind::Operator
        };
        scanner.push(kind, start);
    }
    scanner.finish()
}

/// Лексический разбор YAML с ключами, комментариями и простыми значениями.
fn lex_yaml(source: &str) -> Lines {
    let mut lines = Lines::new();
    let raw_lines = source.split('\n').collect::<Vec<_>>();
    for (line_index, line) in raw_lines.iter().enumerate() {
        lex_yaml_line(&mut lines, line);
        if line_index + 1 < raw_lines.len() {
            lines.push(TokenKind::Plain, "\n");
        }
    }
    lines
}

fn lex_yaml_line(lines: &mut Lines, line: &str) {
    let comment_start = find_yaml_comment(line);
    let (code, comment) = match comment_start {
        Some(index) => (&line[..index], Some(&line[index..])),
        None => (line, None),
    };
    if let Some(colon) = find_yaml_colon(code) {
        let key = &code[..colon];
        let trimmed_key = key.trim_start();
        let leading_len = key.len() - trimmed_key.len();
        if leading_len > 0 {
            lines.push(TokenKind::Plain, &key[..leading_len]);
        }
        let mut rest = trimmed_key;
        if let Some(after_dash) = rest.strip_prefix("- ") {
            lines.push(TokenKind::Punctuation, "-");
            lines.push(TokenKind::Plain, " ");
            rest = after_dash;
        }
        if !rest.is_empty() {
            lines.push(TokenKind::Property, rest);
        }
        lines.push(TokenKind::Punctuation, ":");
        lines.push(TokenKind::String, &code[colon + 1..]);
    } else {
        lex_yaml_value(lines, code);
    }
    if let Some(comment) = comment {
        lines.push(TokenKind::Comment, comment);
    }
}

fn lex_yaml_value(lines: &mut Lines, value: &str) {
    let trimmed = value.trim_start();
    let leading = value.len() - trimmed.len();
    if leading > 0 {
        lines.push(TokenKind::Plain, &value[..leading]);
    }
    let mut rest = trimmed;
    while !rest.is_empty() {
        let ch = rest.chars().next().expect("строка не пуста");
        if ch.is_whitespace() {
            let start = rest;
            rest = rest.trim_start();
            lines.push(TokenKind::Plain, &start[..start.len() - rest.len()]);
            continue;
        }
        if ch == '"' || ch == '\'' {
            let quote = ch;
            let mut end = 1;
            let mut escaped = false;
            let mut closed = false;
            for (index, next) in rest.char_indices().skip(1) {
                if escaped {
                    escaped = false;
                    continue;
                }
                if next == '\\' && quote == '"' {
                    escaped = true;
                    continue;
                }
                if next == quote {
                    end = index + quote.len_utf8();
                    closed = true;
                    break;
                }
            }
            if !closed {
                end = rest.len();
            }
            lines.push(TokenKind::String, &rest[..end]);
            rest = &rest[end..];
            continue;
        }
        if matches!(rest, "---" | "...") {
            lines.push(TokenKind::Punctuation, rest);
            rest = "";
            continue;
        }
        if ch == '#' {
            lines.push(TokenKind::Comment, rest);
            break;
        }
        if ch.is_ascii_digit() || (ch == '-' && rest[1..].starts_with(|c: char| c.is_ascii_digit()))
        {
            let mut scanner = Scanner::new(rest);
            if ch == '-' {
                scanner.bump();
            }
            scan_number(&mut scanner);
            let consumed = scanner.pos;
            lines.push(TokenKind::Number, &rest[..consumed]);
            rest = &rest[consumed..];
            continue;
        }
        if ch.is_alphabetic() || ch == '_' || ch == '&' || ch == '*' {
            let mut end = 0;
            for (index, next) in rest.char_indices() {
                if next.is_alphanumeric() || matches!(next, '_' | '-' | '.' | '&' | '*') {
                    end = index + next.len_utf8();
                } else {
                    break;
                }
            }
            if end == 0 {
                end = ch.len_utf8();
            }
            let word = &rest[..end];
            let kind = if matches!(
                word.to_ascii_lowercase().as_str(),
                "true" | "false" | "null" | "yes" | "no" | "on" | "off"
            ) {
                TokenKind::Constant
            } else if matches!(word, "|" | ">") {
                TokenKind::Keyword
            } else if word.starts_with('&') || word.starts_with('*') {
                TokenKind::Decorator
            } else {
                TokenKind::Variable
            };
            lines.push(kind, word);
            rest = &rest[end..];
            continue;
        }
        let end = ch.len_utf8();
        let kind = if matches!(ch, '[' | ']' | '{' | '}' | ',' | ':' | '-' | '|' | '>') {
            TokenKind::Punctuation
        } else {
            TokenKind::Operator
        };
        lines.push(kind, &rest[..end]);
        rest = &rest[end..];
    }
}

fn find_yaml_comment(line: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut previous_space = true;
    for (index, ch) in line.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' && q == '"' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            previous_space = ch.is_whitespace();
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            previous_space = false;
        } else if ch == '#' && previous_space {
            return Some(index);
        } else {
            previous_space = ch.is_whitespace();
        }
    }
    None
}

fn find_yaml_colon(code: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, ch) in code.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' && q == '"' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch == ':'
            && code[index + 1..]
                .chars()
                .next()
                .is_none_or(char::is_whitespace)
        {
            return Some(index);
        }
    }
    None
}

/// Лексический разбор HTML-разметки: теги, атрибуты, строки и комментарии.
fn lex_html(source: &str) -> Lines {
    let mut scanner = Scanner::new(source);
    while let Some(ch) = scanner.peek() {
        if scanner.starts("<!--") {
            let start = scanner.pos;
            scanner.advance(4);
            if let Some(end) = scanner.rest().find("-->") {
                scanner.advance(end + 3);
            } else {
                scanner.advance(scanner.rest().len());
            }
            scanner.push(TokenKind::Comment, start);
            continue;
        }
        if ch == '<' {
            let start = scanner.pos;
            scanner.bump();
            scanner.push(TokenKind::Punctuation, start);
            if scanner.peek() == Some('/') {
                let slash = scanner.pos;
                scanner.bump();
                scanner.push(TokenKind::Punctuation, slash);
            }
            if scanner.peek() == Some('!') {
                let bang = scanner.pos;
                scanner.bump();
                scanner.push(TokenKind::Preprocessor, bang);
                while let Some(c) = scanner.bump() {
                    if c == '>' {
                        scanner.pos -= 1;
                        break;
                    }
                }
                continue;
            }
            if scanner
                .peek()
                .is_some_and(|c| c.is_alphabetic() || c == '_')
            {
                let tag_start = scanner.pos;
                scanner.bump();
                while scanner
                    .peek()
                    .is_some_and(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ':'))
                {
                    scanner.bump();
                }
                scanner.push(TokenKind::Tag, tag_start);
            }
            let mut expect_value = false;
            while let Some(c) = scanner.peek() {
                if c == '>' {
                    let end = scanner.pos;
                    scanner.bump();
                    scanner.push(TokenKind::Punctuation, end);
                    break;
                }
                if c.is_whitespace() {
                    let ws = scanner.pos;
                    while scanner.peek().is_some_and(char::is_whitespace) {
                        scanner.bump();
                    }
                    scanner.push(TokenKind::Plain, ws);
                    continue;
                }
                if c == '=' {
                    let op = scanner.pos;
                    scanner.bump();
                    scanner.push(TokenKind::Operator, op);
                    expect_value = true;
                    continue;
                }
                if matches!(c, '"' | '\'') {
                    let start = scanner.pos;
                    scanner.bump();
                    scan_string_after_quote(&mut scanner, c);
                    scanner.push(TokenKind::String, start);
                    expect_value = false;
                    continue;
                }
                if c == '/' {
                    let slash = scanner.pos;
                    scanner.bump();
                    scanner.push(TokenKind::Punctuation, slash);
                    continue;
                }
                if c.is_alphabetic() || c == '_' || c == ':' {
                    let start = scanner.pos;
                    scanner.bump();
                    while scanner
                        .peek()
                        .is_some_and(|x| x.is_alphanumeric() || matches!(x, '-' | '_' | ':' | '.'))
                    {
                        scanner.bump();
                    }
                    let kind = if expect_value {
                        TokenKind::String
                    } else {
                        TokenKind::Attribute
                    };
                    scanner.push(kind, start);
                    expect_value = false;
                    continue;
                }
                let start = scanner.pos;
                scanner.bump();
                scanner.push(TokenKind::Plain, start);
            }
            continue;
        }
        let start = scanner.pos;
        while let Some(c) = scanner.peek() {
            if c == '<' {
                break;
            }
            scanner.bump();
        }
        if scanner.pos > start {
            scanner.push(TokenKind::Plain, start);
        }
    }
    scanner.finish()
}

/// Лексический разбор CSS: комментарии, свойства, селекторы и значения.
fn lex_css(source: &str) -> Lines {
    let mut scanner = Scanner::new(source);
    let mut brace_depth = 0usize;
    let mut previous_selector_marker = false;
    while let Some(ch) = scanner.peek() {
        if ch.is_whitespace() {
            let start = scanner.pos;
            while scanner.peek().is_some_and(char::is_whitespace) {
                scanner.bump();
            }
            scanner.push(TokenKind::Plain, start);
            continue;
        }
        if scanner.starts("/*") {
            let start = scanner.pos;
            scanner.advance(2);
            if let Some(end) = scanner.rest().find("*/") {
                scanner.advance(end + 2);
            } else {
                scanner.advance(scanner.rest().len());
            }
            scanner.push(TokenKind::Comment, start);
            continue;
        }
        if matches!(ch, '"' | '\'') {
            let start = scanner.pos;
            scanner.bump();
            scan_string_after_quote(&mut scanner, ch);
            scanner.push(TokenKind::String, start);
            continue;
        }
        if ch == '@' {
            let start = scanner.pos;
            scanner.bump();
            while scanner
                .peek()
                .is_some_and(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
            {
                scanner.bump();
            }
            scanner.push(TokenKind::Keyword, start);
            continue;
        }
        if ch == '#' {
            let start = scanner.pos;
            scanner.bump();
            while scanner
                .peek()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                scanner.bump();
            }
            let text = &source[start..scanner.pos];
            let is_hex = text.len() > 1 && text[1..].chars().all(|c| c.is_ascii_hexdigit());
            let kind = if is_hex && matches!(text.len(), 4 | 5 | 7 | 9) {
                TokenKind::Number
            } else {
                TokenKind::Class
            };
            scanner.push(kind, start);
            continue;
        }
        if ch == '.'
            && scanner.rest()[1..].starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '-')
        {
            let start = scanner.pos;
            scanner.bump();
            while scanner
                .peek()
                .is_some_and(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
            {
                scanner.bump();
            }
            scanner.push(TokenKind::Class, start);
            previous_selector_marker = true;
            continue;
        }
        if ch.is_ascii_digit()
            || (ch == '.' && scanner.rest()[1..].starts_with(|c: char| c.is_ascii_digit()))
        {
            let start = scanner.pos;
            scan_number(&mut scanner);
            scanner.push(TokenKind::Number, start);
            continue;
        }
        if ch.is_alphabetic() || ch == '_' || ch == '-' {
            let start = scanner.pos;
            scanner.bump();
            while scanner
                .peek()
                .is_some_and(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
            {
                scanner.bump();
            }
            let text = &source[start..scanner.pos];
            let lower = text.to_ascii_lowercase();
            let next = next_non_space(scanner.rest());
            let kind = if brace_depth > 0 && next == Some(':') {
                TokenKind::Property
            } else if next == Some('(') {
                TokenKind::Function
            } else if previous_selector_marker {
                TokenKind::Class
            } else if matches!(
                lower.as_str(),
                "inherit"
                    | "initial"
                    | "unset"
                    | "auto"
                    | "none"
                    | "block"
                    | "inline"
                    | "flex"
                    | "grid"
                    | "relative"
                    | "absolute"
                    | "fixed"
                    | "bold"
                    | "normal"
                    | "solid"
                    | "dashed"
                    | "transparent"
                    | "center"
                    | "left"
                    | "right"
            ) {
                TokenKind::Constant
            } else {
                TokenKind::Variable
            };
            scanner.push(kind, start);
            previous_selector_marker = false;
            continue;
        }
        let start = scanner.pos;
        scanner.bump();
        let kind = match ch {
            '{' => {
                brace_depth += 1;
                TokenKind::Punctuation
            }
            '}' => {
                brace_depth = brace_depth.saturating_sub(1);
                TokenKind::Punctuation
            }
            '(' | ')' | '[' | ']' | ':' | ';' | ',' => TokenKind::Punctuation,
            '>' | '+' | '~' | '*' | '=' | '!' | '|' | '^' | '$' => TokenKind::Operator,
            _ => TokenKind::Plain,
        };
        scanner.push(kind, start);
        previous_selector_marker = false;
    }
    scanner.finish()
}

/// Лексический разбор командной оболочки Bash.
fn lex_bash(source: &str) -> Lines {
    const KEYWORDS: &[&str] = &[
        "if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "until", "case",
        "esac", "function", "select", "time", "coproc", "return", "exit", "break", "continue",
        "source", "export", "local", "readonly", "declare", "unset", "shift", "eval", "exec",
        "trap",
    ];
    let mut scanner = Scanner::new(source);
    let mut previous_dot = false;
    while let Some(ch) = scanner.peek() {
        if ch.is_whitespace() {
            let start = scanner.pos;
            while scanner.peek().is_some_and(char::is_whitespace) {
                scanner.bump();
            }
            scanner.push(TokenKind::Plain, start);
            continue;
        }
        if ch == '#' && bash_comment_ahead(source, scanner.pos) {
            let start = scanner.pos;
            while scanner.peek().is_some_and(|c| c != '\n') {
                scanner.bump();
            }
            scanner.push(TokenKind::Comment, start);
            continue;
        }
        if ch == '\'' {
            let start = scanner.pos;
            scanner.bump();
            while let Some(c) = scanner.bump() {
                if c == '\'' {
                    break;
                }
            }
            scanner.push(TokenKind::String, start);
            previous_dot = false;
            continue;
        }
        if ch == '"' {
            let start = scanner.pos;
            scanner.bump();
            scan_string_after_quote(&mut scanner, '"');
            scanner.push(TokenKind::String, start);
            previous_dot = false;
            continue;
        }
        if ch == '$' {
            let start = scanner.pos;
            scanner.bump();
            if scanner.peek() == Some('{') {
                scanner.bump();
                let mut depth = 1usize;
                while let Some(c) = scanner.bump() {
                    if c == '{' {
                        depth += 1;
                    } else if c == '}' {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                }
            } else {
                while scanner.peek().is_some_and(|c| {
                    c.is_alphanumeric()
                        || matches!(c, '_' | '?' | '@' | '*' | '#' | '$' | '!' | '-')
                }) {
                    scanner.bump();
                }
            }
            scanner.push(TokenKind::Variable, start);
            previous_dot = false;
            continue;
        }
        if ch.is_ascii_digit() {
            let start = scanner.pos;
            scan_number(&mut scanner);
            scanner.push(TokenKind::Number, start);
            previous_dot = false;
            continue;
        }
        if ch.is_alphabetic()
            || ch == '_'
            || (ch == '-' && next_is_ident(scanner.rest()[1..].chars().next()))
        {
            let start = scanner.pos;
            scanner.bump();
            while scanner
                .peek()
                .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
            {
                scanner.bump();
            }
            let text = &source[start..scanner.pos];
            let kind = if KEYWORDS.contains(&text) {
                TokenKind::Keyword
            } else if next_non_space(scanner.rest()) == Some('(') {
                TokenKind::Function
            } else if previous_dot {
                TokenKind::Property
            } else if text
                .chars()
                .all(|c| c.is_uppercase() || c == '_' || c.is_ascii_digit())
            {
                TokenKind::Constant
            } else {
                TokenKind::Variable
            };
            scanner.push(kind, start);
            previous_dot = false;
            continue;
        }
        if ch == '.' {
            let start = scanner.pos;
            scanner.bump();
            scanner.push(TokenKind::Punctuation, start);
            previous_dot = true;
            continue;
        }
        let start = scanner.pos;
        scanner.bump();
        let kind = if matches!(
            ch,
            '|' | '&' | ';' | '<' | '>' | '=' | '!' | '+' | '-' | '*' | '/' | '%'
        ) {
            TokenKind::Operator
        } else if matches!(ch, '(' | ')' | '{' | '}' | '[' | ']' | ',' | ':') {
            TokenKind::Punctuation
        } else {
            TokenKind::Plain
        };
        scanner.push(kind, start);
        previous_dot = false;
    }
    scanner.finish()
}

fn bash_comment_ahead(source: &str, pos: usize) -> bool {
    if !source[pos..].starts_with('#') {
        return false;
    }
    if pos == 0 {
        return true;
    }
    source[..pos]
        .chars()
        .next_back()
        .is_none_or(|ch| ch.is_whitespace() || matches!(ch, ';' | '&' | '|' | '(' | ')'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reconstruct(lines: &[Vec<Token>]) -> String {
        lines
            .iter()
            .map(|line| {
                line.iter()
                    .map(|token| token.text.as_str())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn kind_of(lines: &[Vec<Token>], text: &str) -> Option<TokenKind> {
        lines
            .iter()
            .flatten()
            .find(|token| token.text == text)
            .map(|token| token.kind)
    }

    #[test]
    fn tokenizers_preserve_source_for_all_supported_languages() {
        let samples = [
            ("python", "def f(x):\n    # comment\n    return \"ok\"\n"),
            ("javascript", "class A { run() { return 1; } }"),
            ("typescript", "interface A { x: string; }"),
            ("rust", "fn main() { let s = r#\"hi\"#; }"),
            ("c", "#include <stdio.h>\nint main() { return 0; }"),
            ("cpp", "class Box { public: int x; };"),
            ("java", "public class A { void run() {} }"),
            ("go", "func main() { println(\"hi\") }"),
            ("csharp", "public class A { string s = @\"x\"; }"),
            ("sql", "SELECT name FROM users WHERE id = 1; -- note"),
            ("bash", "#!/bin/bash\nname=\"test\"\necho \"$name\""),
            ("json", "{\"name\": \"test\", \"count\": 1}"),
            ("yaml", "name: test\nitems:\n  - one\n# comment"),
            ("html", "<div class=\"x\">text</div>"),
            ("css", ".button { color: #fff; font-size: 12px; }"),
        ];
        for (language, source) in samples {
            let lines = tokenize(language, source, 4).expect("язык поддержан");
            assert_eq!(
                reconstruct(&lines),
                source,
                "токены изменили исходник для {language}"
            );
        }
        assert!(tokenize("unknown", "x", 4).is_err());
    }

    #[test]
    fn highlights_language_elements_and_context() {
        let python = tokenize(
            "python",
            "@decorator\ndef average(values):\n    return \"text\" + 42  # note\n",
            4,
        )
        .unwrap();
        assert_eq!(kind_of(&python, "def"), Some(TokenKind::Keyword));
        assert_eq!(kind_of(&python, "average"), Some(TokenKind::Function));
        assert_eq!(kind_of(&python, "values"), Some(TokenKind::Variable));
        assert_eq!(kind_of(&python, "\"text\""), Some(TokenKind::String));
        assert_eq!(kind_of(&python, "42"), Some(TokenKind::Number));
        assert_eq!(kind_of(&python, "# note"), Some(TokenKind::Comment));
        assert_eq!(kind_of(&python, "@decorator"), Some(TokenKind::Decorator));

        let js = tokenize("javascript", "class Greeter { greet() { return 1; } }", 4).unwrap();
        assert_eq!(kind_of(&js, "class"), Some(TokenKind::Keyword));
        assert_eq!(kind_of(&js, "Greeter"), Some(TokenKind::Class));
        assert_eq!(kind_of(&js, "greet"), Some(TokenKind::Function));

        let rust = tokenize("rust", "fn main() { let x = \"hi\"; }", 4).unwrap();
        assert_eq!(kind_of(&rust, "fn"), Some(TokenKind::Keyword));
        assert_eq!(kind_of(&rust, "main"), Some(TokenKind::Function));
        assert_eq!(kind_of(&rust, "x"), Some(TokenKind::Variable));

        let sql = tokenize("sql", "select name from users -- note", 4).unwrap();
        assert_eq!(kind_of(&sql, "select"), Some(TokenKind::Keyword));
        assert_eq!(kind_of(&sql, "-- note"), Some(TokenKind::Comment));

        let json = tokenize("json", "{\"name\": \"test\", \"flag\": true}", 4).unwrap();
        assert_eq!(kind_of(&json, "\"name\""), Some(TokenKind::Property));
        assert_eq!(kind_of(&json, "\"test\""), Some(TokenKind::String));
        assert_eq!(kind_of(&json, "true"), Some(TokenKind::Constant));

        let html = tokenize("html", "<div class=\"x\">text</div>", 4).unwrap();
        assert_eq!(kind_of(&html, "div"), Some(TokenKind::Tag));
        assert_eq!(kind_of(&html, "class"), Some(TokenKind::Attribute));
        assert_eq!(kind_of(&html, "\"x\""), Some(TokenKind::String));

        let css = tokenize("css", ".button { color: #fff; }", 4).unwrap();
        assert_eq!(kind_of(&css, ".button"), Some(TokenKind::Class));
        assert_eq!(kind_of(&css, "color"), Some(TokenKind::Property));
        assert_eq!(kind_of(&css, "#fff"), Some(TokenKind::Number));
    }
}
