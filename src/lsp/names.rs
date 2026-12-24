//! Names in Luau text: where each identifier stands, outside comments, strings and keywords.
//! Lines and columns are 1-based, and columns count characters.
use super::paths;
use anyhow::{anyhow, bail, ensure, Result};
use serde_json::{json, Value};

const KEYWORDS: &[&str] = &[
    "and", "break", "continue", "do", "else", "elseif", "end", "false", "for", "function", "if",
    "in", "local", "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
];
/// Words that are keywords only before another word, as in `type Item = …`.
const CONTEXTUAL: &[&str] = &["const", "export", "type"];
/// Lines an error lists.
const LISTED: usize = 20;

/// One identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Name<'t> {
    pub line: usize,
    pub column: usize,
    pub text: &'t str,
    /// Whether it follows the name before it through one `.` or `:`, as in `Inventory.add`.
    joined: bool,
}

impl Name<'_> {
    /// Its place and text, for a result.
    pub fn row(&self) -> Value {
        json!({"line": self.line, "column": self.column, "name": self.text})
    }
}

struct Lexer<'t> {
    text: &'t str,
    at: usize,
    line: usize,
    line_start: usize,
}

impl<'t> Lexer<'t> {
    fn peek(&self, ahead: usize) -> Option<u8> {
        self.text.as_bytes().get(self.at + ahead).copied()
    }

    /// Moves `count` bytes on, counting lines.
    fn skip(&mut self, count: usize) {
        for _ in 0..count {
            if self.peek(0) == Some(b'\n') {
                self.line += 1;
                self.line_start = self.at + 1;
            }
            self.at = (self.at + 1).min(self.text.len());
        }
    }

    /// `=` count of a long bracket such as `[==[` that opens here.
    fn long_bracket(&self) -> Option<usize> {
        if self.peek(0) != Some(b'[') {
            return None;
        }
        let level = (1..).take_while(|n| self.peek(*n) == Some(b'=')).count();
        (self.peek(level + 1) == Some(b'[')).then_some(level)
    }

    fn skip_long(&mut self, level: usize) {
        let close = format!("]{}]", "=".repeat(level));
        let rest = &self.text[self.at..];
        let end = rest.find(&close).map_or(rest.len(), |at| at + close.len());
        self.skip(end);
    }

    /// Skips a quoted string, or a backtick string up to its end or its next `{`. Returns
    /// whether an expression opens.
    fn skip_quoted(&mut self, quote: u8) -> bool {
        while let Some(byte) = self.peek(0) {
            match byte {
                b'\\' => self.skip(2),
                b'\n' if quote != b'`' => return false,
                b'{' if quote == b'`' => {
                    self.skip(1);
                    return true;
                }
                _ => {
                    self.skip(1);
                    if byte == quote {
                        return false;
                    }
                }
            }
        }
        false
    }

    fn word(&self) -> &'t str {
        let rest = &self.text[self.at..];
        let end = rest.bytes().take_while(|b| word_byte(*b)).count();
        &rest[..end]
    }
}

fn word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Every name in `text`, in order.
pub fn names(text: &str) -> Vec<Name<'_>> {
    let mut lexer = Lexer { text, at: 0, line: 1, line_start: 0 };
    let mut out: Vec<Name> = Vec::new();
    // Byte where the last name ended, and the open braces of each `{…}` in a backtick string.
    let mut last_end = None;
    let mut holes: Vec<usize> = Vec::new();
    while let Some(byte) = lexer.peek(0) {
        match byte {
            b'-' if lexer.peek(1) == Some(b'-') => {
                lexer.skip(2);
                match lexer.long_bracket() {
                    Some(level) => lexer.skip_long(level),
                    None => {
                        let rest = &text[lexer.at..];
                        lexer.skip(rest.find('\n').unwrap_or(rest.len()));
                    }
                }
            }
            b'[' if lexer.long_bracket().is_some() => {
                let level = lexer.long_bracket().unwrap_or_default();
                lexer.skip_long(level);
            }
            b'"' | b'\'' | b'`' => {
                lexer.skip(1);
                if lexer.skip_quoted(byte) {
                    holes.push(0);
                }
            }
            b'{' => {
                lexer.skip(1);
                if let Some(open) = holes.last_mut() {
                    *open += 1;
                }
            }
            b'}' => {
                lexer.skip(1);
                match holes.last_mut() {
                    Some(0) => {
                        holes.pop();
                        if lexer.skip_quoted(b'`') {
                            holes.push(0);
                        }
                    }
                    Some(open) => *open -= 1,
                    None => {}
                }
            }
            b'0'..=b'9' => {
                while lexer.peek(0).is_some_and(word_byte)
                    || (lexer.peek(0) == Some(b'.') && lexer.peek(1).is_some_and(|b| b.is_ascii_digit()))
                {
                    lexer.skip(1);
                }
            }
            _ if word_byte(byte) => {
                let word = lexer.word();
                let start = lexer.at;
                lexer.skip(word.len());
                let after = text[lexer.at..].trim_start_matches([' ', '\t']);
                let keyword = KEYWORDS.contains(&word)
                    || (CONTEXTUAL.contains(&word) && after.bytes().next().is_some_and(word_byte));
                let attribute = start > 0 && text.as_bytes()[start - 1] == b'@';
                if keyword || attribute {
                    continue;
                }
                let joined = last_end.is_some_and(|end: usize| {
                    end + 1 == start && matches!(text.as_bytes()[end], b'.' | b':')
                });
                last_end = Some(lexer.at);
                out.push(Name {
                    line: lexer.line,
                    column: text[lexer.line_start..start].chars().count() + 1,
                    text: word,
                    joined,
                });
            }
            _ => lexer.skip(1),
        }
    }
    out
}

/// The name a position stands on. A position on anything else is an error that lists the names
/// of that line.
pub fn at(text: &str, line: usize, column: usize) -> Result<Name<'_>> {
    paths::to_lsp(text, line, column)?;
    let row = line_names(text, line);
    match row
        .iter()
        .find(|name| (name.column..name.column + name.text.len()).contains(&column))
    {
        Some(name) => Ok(*name),
        None => bail!(
            "bad-position: line {line}, column {column} holds no name; {}",
            listed(line, &row)
        ),
    }
}

/// `name` on `line`, and the columns of its other uses there. A dotted name such as
/// `Inventory.add` gives its last part.
pub fn on_line<'t>(text: &'t str, line: usize, name: &str) -> Result<(Name<'t>, Vec<usize>)> {
    paths::to_lsp(text, line, 1)?;
    let row = line_names(text, line);
    let found = matching(&row, name)?;
    match found.split_first() {
        Some((first, rest)) => Ok((*first, rest.iter().map(|other| other.column).collect())),
        None => bail!(
            "bad-position: line {line} does not hold {name}; {}",
            listed(line, &row)
        ),
    }
}

/// The declaration of `name` in a script whose document symbols are `outline`: the outermost
/// one, which must be the only one at its depth.
pub fn declared<'t>(text: &'t str, name: &str, outline: &[Value]) -> Result<Name<'t>> {
    let all = names(text);
    let uses = matching(&all, name)?;
    let label = |row: &Value| row["name"].as_str().unwrap_or("").replace(':', ".");
    let wanted = name.replace(':', ".");
    let suffix = format!(".{wanted}");
    let mut found: Vec<&Value> = outline.iter().filter(|row| label(row) == wanted).collect();
    if found.is_empty() {
        found = outline.iter().filter(|row| label(row).ends_with(&suffix)).collect();
    }
    let depth = |row: &Value| row["depth"].as_u64().unwrap_or(0);
    let outermost = found.iter().map(|row| depth(row)).min();
    found.retain(|row| Some(depth(row)) == outermost);
    let lines = |rows: Vec<usize>| -> String {
        let mut rows = rows;
        rows.sort_unstable();
        rows.dedup();
        let more = if rows.len() > LISTED { ", …" } else { "" };
        let shown: Vec<String> = rows.iter().take(LISTED).map(usize::to_string).collect();
        format!("{}{more}", shown.join(", "))
    };
    match found.as_slice() {
        [one] => {
            let at = |key: &str| one[key].as_u64().unwrap_or(1) as usize;
            uses.iter()
                .find(|used| used.line == at("line") && used.column >= at("column"))
                .copied()
                .ok_or_else(|| {
                    anyhow!("bad-position: line {} does not hold {name}; pass line", at("line"))
                })
        }
        [] if uses.is_empty() => bail!("not-found: no name {name} in this script"),
        [] => bail!(
            "not-found: this script does not declare {name}; pass a line that uses it: {}",
            lines(uses.iter().map(|used| used.line).collect())
        ),
        many => bail!(
            "ambiguous: {name} is declared on lines {}; pass one as line",
            lines(many.iter().map(|row| row["line"].as_u64().unwrap_or(0) as usize).collect())
        ),
    }
}

/// The position just inside the parentheses of the call to `name`, or None when no `(` follows.
pub fn call_position(text: &str, name: &Name) -> Option<(usize, usize)> {
    let line = paths::line_text(text, name.line - 1)?;
    let after = name.column - 1 + name.text.len();
    let rest: Vec<char> = line.chars().skip(after).collect();
    let gap = rest.iter().take_while(|c| c.is_whitespace()).count();
    (rest.get(gap) == Some(&'(')).then_some((name.line, after + gap + 2))
}

fn line_names(text: &str, line: usize) -> Vec<Name<'_>> {
    let mut row = names(text);
    row.retain(|name| name.line == line);
    row
}

/// The names in `row` that `name`, dotted or not, stands for: for a dotted one its last part.
fn matching<'t>(row: &[Name<'t>], name: &str) -> Result<Vec<Name<'t>>> {
    let parts: Vec<&str> = name.split(['.', ':']).collect();
    ensure!(
        parts.iter().all(|p| !p.is_empty() && p.bytes().all(word_byte)),
        "bad-request: name takes an identifier such as add, or dotted names such as Inventory.add"
    );
    Ok(row
        .windows(parts.len())
        .filter(|window| {
            window
                .iter()
                .zip(&parts)
                .enumerate()
                .all(|(i, (name, part))| name.text == *part && (i == 0 || name.joined))
        })
        .map(|window| window[parts.len() - 1])
        .collect())
}

fn listed(line: usize, row: &[Name]) -> String {
    if row.is_empty() {
        return format!("line {line} has no names");
    }
    let names: Vec<String> = row
        .iter()
        .take(LISTED)
        .map(|name| format!("{} (column {})", name.text, name.column))
        .collect();
    let more = if row.len() > LISTED { ", …" } else { "" };
    format!("its names are {}{more}", names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "--!strict
export type Item = { count: number } -- a comment name
local text = `é {add({ n = 1 })} tail` .. \"quoted name\"
--[==[ long
comment ]==]
function Inventory.add(item: Item, n: number): Item
\treturn type(item) == [[raw
name]] and item.count + 0x1F + 1e5
end
Inventory.add(a, b); local add = Inventory.add
@native
";

    fn line(n: usize) -> Vec<(usize, &'static str)> {
        line_names(TEXT, n).iter().map(|name| (name.column, name.text)).collect()
    }

    #[test]
    fn names_skip_comments_strings_and_keywords() {
        assert_eq!(line(1), []);
        assert_eq!(line(2), [(13, "Item"), (22, "count"), (29, "number")]);
        assert_eq!(line(3), [(7, "text"), (18, "add"), (24, "n")]);
        assert_eq!((line(4), line(5)), (vec![], vec![]));
        assert_eq!(line(6)[..3], [(10, "Inventory"), (20, "add"), (24, "item")]);
        assert_eq!(line(7), [(9, "type"), (14, "item")]);
        assert_eq!(line(8), [(12, "item"), (17, "count")]);
        assert_eq!(line(11), []);
    }

    #[test]
    fn positions_and_names_resolve_or_list_the_line() {
        assert_eq!(at(TEXT, 6, 20).unwrap().text, "add");
        assert_eq!(at(TEXT, 6, 22).unwrap().text, "add");
        for column in [1, 19, 23] {
            let error = at(TEXT, 6, column).unwrap_err().to_string();
            assert!(error.contains("Inventory (column 10), add (column 20)"), "{error}");
        }
        let error = at(TEXT, 1, 1).unwrap_err().to_string();
        assert!(error.contains("line 1 has no names"), "{error}");
        let (first, others) = on_line(TEXT, 10, "add").unwrap();
        assert_eq!((first.column, others), (11, vec![28, 44]));
        assert_eq!(on_line(TEXT, 10, "Inventory.add").unwrap().1, [44]);
        assert!(on_line(TEXT, 10, "Inventory.b").is_err());
        assert_eq!(call_position(TEXT, &first), Some((10, 15)));
        assert!(on_line(TEXT, 10, "a b").unwrap_err().to_string().starts_with("bad-request:"));
    }

    #[test]
    fn a_name_alone_starts_at_its_outermost_declaration() {
        let row = |name: &str, line: usize, column: usize, depth: usize| match depth {
            0 => json!({"name": name, "line": line, "column": column}),
            _ => json!({"name": name, "line": line, "column": column, "depth": depth}),
        };
        let outline = [row("Inventory.add", 6, 10, 0), row("item", 6, 24, 1), row("n", 6, 36, 1), row("n", 3, 24, 1)];
        assert_eq!(declared(TEXT, "add", &outline).unwrap().column, 20);
        assert_eq!(declared(TEXT, "Inventory.add", &outline).unwrap().column, 20);
        assert_eq!(declared(TEXT, "item", &outline).unwrap().column, 24);
        let twice = declared(TEXT, "n", &outline).unwrap_err().to_string();
        assert!(twice.starts_with("ambiguous:") && twice.contains("3, 6"), "{twice}");
        let used = declared(TEXT, "count", &outline).unwrap_err().to_string();
        assert!(used.starts_with("not-found:") && used.contains("2, 8"), "{used}");
        assert!(declared(TEXT, "absent", &outline).unwrap_err().to_string().contains("no name"));
    }
}
