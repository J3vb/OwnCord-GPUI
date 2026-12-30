//! The languages: the tags that name one and what it colours.
//!
//! Ported from J3vb/OwnCord
//! `Client/src/features/messaging/content/syntaxHighlight.ts` (AGPL-3.0).

use super::TokenStyle::{Comment, Deleted, Inserted, Keyword, Number, String as Str};
use super::scan::{self, Matcher, Spec};

/// A language code can be coloured as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(missing_docs, reason = "the variants are the languages' own names")]
pub enum Language {
    JavaScript,
    TypeScript,
    Go,
    Python,
    Rust,
    Json,
    Bash,
    Css,
    Html,
    C,
    Cpp,
    Java,
    CSharp,
    Sql,
    Yaml,
    Diff,
    Ansi,
}

impl Language {
    /// The language a code fence's tag names, in any case.
    #[must_use]
    pub fn of_tag(tag: &str) -> Option<Self> {
        Some(match tag.to_ascii_lowercase().as_str() {
            "js" | "jsx" | "mjs" | "cjs" | "node" | "javascript" => Self::JavaScript,
            "ts" | "tsx" | "typescript" => Self::TypeScript,
            "go" | "golang" => Self::Go,
            "py" | "python" | "python3" => Self::Python,
            "rs" | "rust" => Self::Rust,
            "json" | "jsonc" => Self::Json,
            "sh" | "bash" | "zsh" | "shell" | "console" => Self::Bash,
            "css" | "scss" => Self::Css,
            "html" | "xml" | "svg" => Self::Html,
            "c" | "h" => Self::C,
            "cpp" | "c++" | "cc" | "cxx" | "hpp" => Self::Cpp,
            "java" => Self::Java,
            "cs" | "csharp" | "c#" => Self::CSharp,
            "sql" | "sqlite" | "postgres" | "mysql" => Self::Sql,
            "yaml" | "yml" => Self::Yaml,
            "diff" | "patch" => Self::Diff,
            "ansi" => Self::Ansi,
            _ => return None,
        })
    }
}

macro_rules! spec {
    ($keywords:expr, $($pattern:ident => $style:ident),+ $(,)?) => {
        Spec {
            patterns: &[$((scan::$pattern as Matcher, $style)),+],
            keywords: $keywords,
            ignore_case: false,
        }
    };
}

/// The patterns C-like languages share, after what comes before them.
macro_rules! c_like {
    ($keywords:expr $(, $pattern:ident => $style:ident)*) => {
        spec!(
            $keywords,
            $($pattern => $style,)*
            slash_comment => Comment,
            block_comment => Comment,
            double_quoted => Str,
            single_quoted => Str,
            number => Number,
        )
    };
}

macro_rules! js_like {
    ($keywords:expr) => {
        spec!(
            $keywords,
            slash_comment => Comment,
            block_comment => Comment,
            double_quoted => Str,
            single_quoted => Str,
            backticked => Str,
            number => Number,
        )
    };
}

const JAVASCRIPT: Spec = js_like!(
    "const let var function return if else for while do break continue class extends new this \
     typeof instanceof in of null undefined true false async await import export from default \
     try catch finally throw switch case yield static get set delete void super"
);

const TYPESCRIPT: Spec = js_like!(
    "const let var function return if else for while do break continue class extends new this \
     typeof instanceof in of null undefined true false async await import export from default \
     try catch finally throw switch case yield static get set delete void super \
     interface type enum implements public private protected readonly as satisfies keyof \
     namespace declare abstract infer never unknown any string number boolean"
);

const GO: Spec = spec!(
    "func package import var const type struct interface map chan go defer select switch case \
     if else for range return break continue fallthrough default goto nil true false iota \
     make new len cap append copy delete panic recover string int int8 int16 int32 int64 uint \
     uint8 uint16 uint32 uint64 float32 float64 bool byte rune error any",
    slash_comment => Comment,
    block_comment => Comment,
    double_quoted => Str,
    backticked => Str,
    single_quoted => Str,
    number => Number,
);

const PYTHON: Spec = spec!(
    "def class return if elif else for while import from as pass break continue try except \
     finally raise with lambda None True False and or not in is global nonlocal yield async \
     await del assert self print len range str int float bool list dict set tuple",
    hash_comment => Comment,
    triple_quoted => Str,
    prefixed_string => Str,
    number => Number,
);

const RUST: Spec = spec!(
    "fn let mut const static struct enum impl trait use pub mod match if else for while loop \
     return break continue as where type dyn ref move unsafe crate in true false self Self \
     async await Some None Ok Err String Vec Option Result Box i8 i16 i32 i64 u8 u16 u32 u64 \
     usize isize f32 f64 bool str char",
    slash_comment => Comment,
    block_comment => Comment,
    raw_string => Str,
    double_quoted => Str,
    char_literal => Str,
    number => Number,
);

const JSON: Spec = spec!("true false null", double_quoted => Str, number => Number);

const BASH: Spec = spec!(
    "if then else elif fi for while until do done case esac function return in export local \
     readonly source alias unset shift trap eval exec set echo cd exit sudo apt npm git make",
    hash_comment => Comment,
    double_quoted => Str,
    single_quoted => Str,
    variable => Keyword,
    number => Number,
);

const CSS: Spec = spec!(
    "",
    block_comment => Comment,
    double_quoted => Str,
    single_quoted => Str,
    at_rule => Keyword,
    important => Keyword,
    property => Keyword,
    hex_colour => Number,
    css_number => Number,
);

const HTML: Spec = spec!(
    "",
    html_comment => Comment,
    doctype => Keyword,
    tag => Keyword,
    double_quoted => Str,
    single_quoted => Str,
);

const C: Spec = c_like!(
    "if else for while do switch case default break continue return goto sizeof typedef struct \
     union enum static const extern volatile register inline void char short int long float \
     double signed unsigned NULL true false bool size_t",
    directive => Keyword
);

const CPP: Spec = c_like!(
    "if else for while do switch case default break continue return goto sizeof typedef struct \
     union enum static const extern volatile register inline void char short int long float \
     double signed unsigned NULL true false bool size_t class public private protected virtual \
     override namespace using template typename new delete this nullptr try catch throw auto \
     constexpr operator explicit friend std",
    directive => Keyword
);

const JAVA: Spec = c_like!(
    "class interface enum extends implements package import public private protected static final \
     abstract void int long short byte char float double boolean new this super return if else for \
     while do switch case default break continue try catch finally throw throws instanceof null \
     true false var synchronized String",
    text_block => Str
);

const CSHARP: Spec = c_like!(
    "namespace using class struct interface enum record public private protected internal static \
     readonly const abstract virtual override sealed void int long short byte char float double \
     decimal bool string var new this base return if else for foreach while do switch case default \
     break continue try catch finally throw null true false async await in is as get set",
    verbatim_string => Str
);

const SQL: Spec = Spec {
    ignore_case: true,
    ..spec!(
        "select from where and or not in is null like between join inner left right full outer \
         cross on group by order having limit offset as distinct union all insert into values \
         update set delete create alter drop table index view database primary key foreign \
         references default unique check constraint case when then else end exists asc desc with \
         returning begin commit rollback int integer bigint text varchar char boolean date \
         timestamp true false",
        sql_comment => Comment,
        block_comment => Comment,
        sql_string => Str,
        double_quoted => Str,
        number => Number,
    )
};

const YAML: Spec = spec!(
    "true false null",
    yaml_comment => Comment,
    double_quoted => Str,
    yaml_quoted => Str,
    yaml_key => Keyword,
    number => Number,
);

const DIFF: Spec = spec!(
    "",
    diff_header => Keyword,
    inserted_line => Inserted,
    deleted_line => Deleted,
);

/// What `language` colours; `None` for ANSI, whose escapes say it.
pub(super) fn spec(language: Language) -> Option<&'static Spec> {
    Some(match language {
        Language::JavaScript => &JAVASCRIPT,
        Language::TypeScript => &TYPESCRIPT,
        Language::Go => &GO,
        Language::Python => &PYTHON,
        Language::Rust => &RUST,
        Language::Json => &JSON,
        Language::Bash => &BASH,
        Language::Css => &CSS,
        Language::Html => &HTML,
        Language::C => &C,
        Language::Cpp => &CPP,
        Language::Java => &JAVA,
        Language::CSharp => &CSHARP,
        Language::Sql => &SQL,
        Language::Yaml => &YAML,
        Language::Diff => &DIFF,
        Language::Ansi => return None,
    })
}
