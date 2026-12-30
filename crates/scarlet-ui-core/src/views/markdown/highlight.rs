//! Colors for code, found without understanding it.

use alloc::string::String;
use alloc::vec::Vec;

use crate::color::{AdaptiveColor, Color, SystemColor};
use crate::views::TextSpan;

struct Language {
    keywords: &'static str,
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    quotes: &'static str,
    /// Keywords may be in upper case.
    any_case: bool,
}

const C_LIKE: Language = Language {
    keywords: "",
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: "\"'",
    any_case: false,
};

const SCRIPT: Language = Language {
    keywords: "",
    line_comments: &["#"],
    block_comment: None,
    quotes: "\"'",
    any_case: false,
};

fn language(name: &str) -> Option<Language> {
    let is = |names: &str| {
        names
            .split(' ')
            .any(|known| name.eq_ignore_ascii_case(known))
    };
    Some(if is("rust rs") {
        Language {
            keywords: "as async await break const continue crate dyn else enum extern false fn for \
                if impl in let loop match mod move mut pub ref return self Self static struct \
                super trait true type unsafe use where while",
            quotes: "\"",
            ..C_LIKE
        }
    } else if is("javascript js jsx typescript ts tsx mjs") {
        Language {
            keywords: "abstract any as async await boolean break case catch class const continue \
                declare default delete do else enum export extends false finally for from function \
                if implements import in instanceof interface keyof let new null number of private \
                protected public readonly return static string super switch this throw true try \
                type typeof undefined unknown var void while yield",
            quotes: "\"'`",
            ..C_LIKE
        }
    } else if is("c h cpp c++ cc hpp objc glsl wgsl hlsl metal") {
        Language {
            keywords: "auto bool break case catch char class const constexpr continue default \
                delete do double else enum explicit extern false float fn for friend goto if \
                inline int let long namespace new noexcept nullptr NULL operator private protected \
                public return short signed sizeof static struct switch template this throw true \
                try typedef typename union unsigned using var virtual void volatile while",
            ..C_LIKE
        }
    } else if is("go golang") {
        Language {
            keywords: "break case chan const continue default defer else fallthrough false for \
                func go goto if import interface map nil package range return select struct switch \
                true type var",
            quotes: "\"'`",
            ..C_LIKE
        }
    } else if is("swift kotlin kt java csharp cs c# scala dart php") {
        Language {
            keywords: "abstract as async await base bool boolean break byte case catch char class \
                const continue data def default defer do double else enum extends extension false \
                final finally float for foreach func fun function get guard if implements import \
                in init inout int interface internal is lateinit let long mutating namespace new \
                nil null object open override package private protected protocol public readonly \
                record return sealed self Self set some static struct super switch this throw \
                throws true try typealias using val var void when where while yield",
            ..C_LIKE
        }
    } else if is("python py") {
        Language {
            keywords: "and as assert async await break class continue def del elif else except \
                False finally for from global if import in is lambda None nonlocal not or pass \
                raise return self True try while with yield",
            ..SCRIPT
        }
    } else if is("ruby rb") {
        Language {
            keywords: "alias and begin break case class def do else elsif end ensure false for if \
                in module next nil not or redo rescue retry return self super then true undef \
                unless until when while yield",
            ..SCRIPT
        }
    } else if is("bash sh shell zsh console fish makefile make dockerfile docker nix") {
        Language {
            keywords: "case cd do done echo elif else esac exit export fi for function if in let \
                local return set source then until while",
            ..SCRIPT
        }
    } else if is("toml yaml yml ini properties conf") {
        Language {
            keywords: "false no null off on true yes",
            ..SCRIPT
        }
    } else if is("json json5 jsonc") {
        Language {
            keywords: "false null true",
            ..C_LIKE
        }
    } else if is("sql") {
        Language {
            keywords: "add all alter and as asc between by case create default delete desc \
                distinct drop else end exists from full group having in index inner insert into \
                is join key left like limit not null offset on or order outer primary references \
                right select set table then union unique update values view when where with",
            line_comments: &["--"],
            any_case: true,
            ..C_LIKE
        }
    } else if is("css scss less") {
        Language {
            line_comments: &[],
            ..C_LIKE
        }
    } else if is("html xml svg vue svelte") {
        Language {
            line_comments: &[],
            block_comment: Some(("<!--", "-->")),
            ..C_LIKE
        }
    } else if is("lua haskell hs") {
        Language {
            keywords: "and break case class data deriving do else elseif end false for function \
                goto if import in instance let local module newtype nil not of or repeat return \
                then true type until where while",
            line_comments: &["--"],
            block_comment: None,
            ..C_LIKE
        }
    } else {
        return None;
    })
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Kind {
    Plain,
    Comment,
    Text,
    Number,
    Keyword,
    Type,
    Function,
    Added,
    Removed,
}

fn color(kind: Kind) -> Option<AdaptiveColor> {
    let pair = |light: u32, dark: u32| {
        let color = |value: u32| Color::rgb((value >> 16) as u8, (value >> 8) as u8, value as u8);
        Some(AdaptiveColor::new(color(light), color(dark)))
    };
    match kind {
        Kind::Plain => None,
        Kind::Comment => Some(SystemColor::TextSecondary.into()),
        Kind::Text | Kind::Added => pair(0x1a7f37, 0x7ee787),
        Kind::Number => pair(0x0b5cad, 0x79c0ff),
        Kind::Keyword => pair(0xa626a4, 0xe08bf0),
        Kind::Type => pair(0x9a5b00, 0xf0c674),
        Kind::Function => pair(0x2f5bd8, 0x82aaff),
        Kind::Removed => pair(0xc0303a, 0xff8a8a),
    }
}

pub(super) fn spans(name: &str, code: &str) -> Vec<TextSpan> {
    pieces(name, code)
        .into_iter()
        .map(|(kind, text)| {
            let span = TextSpan::new(text).monospaced();
            match color(kind) {
                Some(color) => span.color(color),
                None => span,
            }
        })
        .collect()
}

pub(super) fn pieces(name: &str, code: &str) -> Vec<(Kind, String)> {
    let mut pieces: Vec<(Kind, String)> = Vec::new();
    let mut push = |kind: Kind, text: &str| {
        if text.is_empty() {
            return;
        }
        match pieces.last_mut() {
            // White space looks the same in any color.
            Some((last, before)) if *last == kind || text.trim().is_empty() => {
                before.push_str(text);
            }
            _ => pieces.push((kind, text.into())),
        }
    };
    if name.eq_ignore_ascii_case("diff") || name.eq_ignore_ascii_case("patch") {
        for line in code.split_inclusive('\n') {
            let kind = match line.as_bytes().first() {
                Some(b'+') => Kind::Added,
                Some(b'-') => Kind::Removed,
                Some(b'@') => Kind::Number,
                _ => Kind::Plain,
            };
            push(kind, line);
        }
        return pieces;
    }
    let Some(language) = language(name) else {
        push(Kind::Plain, code);
        return pieces;
    };
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut rest = code;
    let mut previous = '\n';
    while let Some(c) = rest.chars().next() {
        let (kind, length) = if let Some(end) = comment(&language, rest, previous) {
            (Kind::Comment, end)
        } else if language.quotes.contains(c) {
            (Kind::Text, string(rest, c))
        } else if c == '\'' {
            // Rust: a character, or the name of a lifetime.
            match character(rest) {
                Some(end) => (Kind::Text, end),
                None => (Kind::Plain, 1),
            }
        } else if is_word(c) || (c == '@' && rest[1..].starts_with(is_word)) {
            let length = 1
                + rest[c.len_utf8()..]
                    .find(|c| !is_word(c))
                    .unwrap_or(rest.len() - c.len_utf8())
                + (c.len_utf8() - 1);
            let word = &rest[..length];
            let after = rest[length..].chars().next();
            let is_keyword = language.keywords.split(' ').any(|keyword| {
                keyword == word || (language.any_case && keyword.eq_ignore_ascii_case(word))
            });
            let kind = if c.is_ascii_digit() {
                Kind::Number
            } else if is_keyword && !keyword_is_name(after) {
                Kind::Keyword
            } else if after == Some('(') || after == Some('!') || c == '@' {
                Kind::Function
            } else if c.is_uppercase() && word.chars().any(char::is_lowercase) {
                Kind::Type
            } else {
                Kind::Plain
            };
            (kind, length)
        } else {
            (Kind::Plain, c.len_utf8())
        };
        push(kind, &rest[..length]);
        previous = rest[..length].chars().next_back().unwrap_or(c);
        rest = &rest[length..];
    }
    pieces
}

/// `type: "a"` and `default = 1` give a value to a name.
fn keyword_is_name(after: Option<char>) -> bool {
    after == Some('=')
}

fn comment(language: &Language, rest: &str, previous: char) -> Option<usize> {
    if let Some((open, close)) = language.block_comment
        && rest.starts_with(open)
    {
        let inner = &rest[open.len()..];
        return Some(
            inner
                .find(close)
                .map_or(rest.len(), |end| open.len() + end + close.len()),
        );
    }
    let mark = (language.line_comments.iter()).find(|mark| rest.starts_with(**mark))?;
    // `$#` and `a#b` are no comments.
    if *mark == "#" && !previous.is_whitespace() {
        return None;
    }
    Some(rest.find('\n').unwrap_or(rest.len()))
}

/// Where the string at the start ends: at its quote, or with the line. Three
/// quotes and backticks go on over lines.
fn string(rest: &str, quote: char) -> usize {
    let mut buffer = [0; 4];
    let quote_text: &str = quote.encode_utf8(&mut buffer);
    if let Some(inner) = rest.strip_prefix(quote_text.repeat(3).as_str()) {
        return inner
            .find(quote_text.repeat(3).as_str())
            .map_or(rest.len(), |end| end + 6);
    }
    let mut escaped = false;
    for (index, c) in rest.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '\n' if quote == '\'' => return index,
            c if c == quote => return index + c.len_utf8(),
            _ => {}
        }
    }
    rest.len()
}

fn character(rest: &str) -> Option<usize> {
    let mut chars = rest.char_indices().skip(1);
    let (_, first) = chars.next()?;
    if first == '\\' {
        let end = rest.get(3..)?.find('\'')?;
        return (end < 10).then_some(end + 4);
    }
    let (index, close) = chars.next()?;
    (close == '\'').then_some(index + 1)
}
