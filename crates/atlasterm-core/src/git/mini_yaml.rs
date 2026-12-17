//! Dependency-free parser for the small YAML subset used by `.atlasterm.yaml`
//! and `.aifactory/project.yaml`: nested block maps, block and flow lists,
//! flow maps, quoted scalars and `#` comments. Block scalars (`|`, `>`) are
//! accepted so unrelated top-level blocks never break parsing.

/// A parsed YAML node. Maps keep source order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YamlValue {
    Null,
    Scalar(String),
    List(Vec<YamlValue>),
    Map(Vec<(String, YamlValue)>),
}

impl YamlValue {
    /// Value for `key` when this node is a map.
    pub fn get(&self, key: &str) -> Option<&YamlValue> {
        match self {
            YamlValue::Map(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            YamlValue::Scalar(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[YamlValue]> {
        match self {
            YamlValue::List(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_map(&self) -> Option<&[(String, YamlValue)]> {
        match self {
            YamlValue::Map(entries) => Some(entries),
            _ => None,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, YamlValue::Null)
    }
}

/// Parse errors with 1-based line numbers.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MiniYamlError {
    #[error("line {line}: tab indentation is not allowed")]
    TabIndentation { line: usize },
    #[error("line {line}: duplicate key '{key}'")]
    DuplicateKey { line: usize, key: String },
    #[error("line {line}: {message}")]
    Syntax { line: usize, message: String },
}

/// Entry point type; `MiniYaml::parse` is equivalent to [`parse`].
pub struct MiniYaml;

impl MiniYaml {
    pub fn parse(text: &str) -> Result<YamlValue, MiniYamlError> {
        parse(text)
    }
}

#[derive(Debug, Clone)]
struct Line {
    indent: usize,
    text: String,
    number: usize,
}

/// Parses a document. An empty document is an empty map.
pub fn parse(text: &str) -> Result<YamlValue, MiniYamlError> {
    let mut raw_lines: Vec<(usize, &str)> = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        raw_lines.push((i + 1, raw.trim_end_matches('\r')));
    }
    let mut parser = Parser {
        raw: raw_lines,
        lines: Vec::new(),
        pos: 0,
    };
    parser.tokenize()?;
    if parser.lines.is_empty() {
        return Ok(YamlValue::Map(Vec::new()));
    }
    let indent = parser.lines[0].indent;
    let value = parser.block(indent)?;
    if let Some(line) = parser.lines.get(parser.pos) {
        return Err(syntax(line.number, "unexpected indentation"));
    }
    Ok(value)
}

struct Parser<'a> {
    raw: Vec<(usize, &'a str)>,
    lines: Vec<Line>,
    pos: usize,
}

impl Parser<'_> {
    /// Strips comments and blank lines, rejects tab indentation and folds
    /// block scalars into a single quoted line.
    fn tokenize(&mut self) -> Result<(), MiniYamlError> {
        let mut i = 0;
        while i < self.raw.len() {
            let (number, raw) = self.raw[i];
            i += 1;
            let leading: String = raw
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            let rest = &raw[leading.len()..];
            if rest.is_empty() || rest.starts_with('#') {
                continue;
            }
            if leading.contains('\t') {
                return Err(MiniYamlError::TabIndentation { line: number });
            }
            if raw.starts_with("---") || raw.starts_with("...") {
                continue;
            }
            let indent = leading.len();
            let text = strip_comment(rest).trim_end().to_string();
            if text.is_empty() {
                continue;
            }
            // Block scalar: `key: |` / `key: >-` / `- |`
            if let Some(head) = block_scalar_head(&text) {
                let mut body: Vec<String> = Vec::new();
                while i < self.raw.len() {
                    let (_, next) = self.raw[i];
                    let next_indent = next.chars().take_while(|c| *c == ' ').count();
                    if !next.trim().is_empty() && next_indent <= indent {
                        break;
                    }
                    body.push(next.trim().to_string());
                    i += 1;
                }
                let joined = body
                    .join("\n")
                    .trim_end()
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"");
                self.lines.push(Line {
                    indent,
                    text: format!("{head}\"{}\"", joined.replace('\n', "\\n")),
                    number,
                });
                continue;
            }
            self.lines.push(Line {
                indent,
                text,
                number,
            });
        }
        Ok(())
    }

    fn block(&mut self, indent: usize) -> Result<YamlValue, MiniYamlError> {
        if is_list_item(&self.lines[self.pos].text) {
            self.list(indent)
        } else {
            self.map(indent)
        }
    }

    fn map(&mut self, indent: usize) -> Result<YamlValue, MiniYamlError> {
        let mut entries: Vec<(String, YamlValue)> = Vec::new();
        while let Some(line) = self.lines.get(self.pos).cloned() {
            if line.indent < indent {
                break;
            }
            if line.indent > indent {
                return Err(syntax(line.number, "unexpected indentation"));
            }
            if is_list_item(&line.text) {
                break;
            }
            let Some((key, rest)) = split_key(&line.text) else {
                return Err(syntax(line.number, "expected 'key: value'"));
            };
            if entries.iter().any(|(k, _)| *k == key) {
                return Err(MiniYamlError::DuplicateKey {
                    line: line.number,
                    key,
                });
            }
            self.pos += 1;
            let value = if rest.is_empty() {
                match self.lines.get(self.pos) {
                    Some(next) if next.indent > indent => {
                        let next_indent = next.indent;
                        self.block(next_indent)?
                    }
                    Some(next) if next.indent == indent && is_list_item(&next.text) => {
                        self.list(indent)?
                    }
                    _ => YamlValue::Null,
                }
            } else {
                let text = self.collect_flow(rest, line.number, indent);
                parse_inline(&text, line.number)?
            };
            entries.push((key, value));
        }
        Ok(YamlValue::Map(entries))
    }

    fn list(&mut self, indent: usize) -> Result<YamlValue, MiniYamlError> {
        let mut items = Vec::new();
        while let Some(line) = self.lines.get(self.pos).cloned() {
            if line.indent != indent || !is_list_item(&line.text) {
                if line.indent > indent {
                    return Err(syntax(line.number, "unexpected indentation"));
                }
                break;
            }
            let content = line.text[1..].trim_start();
            let offset = line.text.len() - content.len();
            if content.is_empty() {
                self.pos += 1;
                match self.lines.get(self.pos) {
                    Some(next) if next.indent > indent => {
                        let next_indent = next.indent;
                        items.push(self.block(next_indent)?);
                    }
                    _ => items.push(YamlValue::Null),
                }
                continue;
            }
            let starts_flow_or_quote = content.starts_with(['[', '{', '"', '\'']);
            if is_list_item(content) || (!starts_flow_or_quote && split_key(content).is_some()) {
                // Inline nested node (`- key: v` or `- - x`): re-indent the content.
                let nested_indent = indent + offset;
                self.lines[self.pos] = Line {
                    indent: nested_indent,
                    text: content.to_string(),
                    number: line.number,
                };
                items.push(self.block(nested_indent)?);
                continue;
            }
            self.pos += 1;
            let text = self.collect_flow(content.to_string(), line.number, indent);
            items.push(parse_inline(&text, line.number)?);
        }
        Ok(YamlValue::List(items))
    }

    /// Joins continuation lines of an unclosed flow collection.
    fn collect_flow(&mut self, first: String, _number: usize, indent: usize) -> String {
        if !first.starts_with(['[', '{']) {
            return first;
        }
        let mut text = first;
        while !flow_balanced(&text) {
            match self.lines.get(self.pos) {
                Some(next) if next.indent > indent => {
                    text.push(' ');
                    text.push_str(&next.text);
                    self.pos += 1;
                }
                _ => break,
            }
        }
        text
    }
}

fn syntax(line: usize, message: &str) -> MiniYamlError {
    MiniYamlError::Syntax {
        line,
        message: message.to_string(),
    }
}

fn is_list_item(text: &str) -> bool {
    text == "-" || text.starts_with("- ")
}

fn block_scalar_head(text: &str) -> Option<String> {
    if let Some(rest) = text.strip_prefix("- ") {
        let rest = rest.trim_start();
        if is_block_indicator(rest) {
            return Some("- ".to_string());
        }
        return block_scalar_head(rest).map(|inner| format!("- {inner}"));
    }
    let (_, rest) = split_key(text)?;
    if !is_block_indicator(&rest) {
        return None;
    }
    Some(text[..text.len() - rest.len()].to_string())
}

fn is_block_indicator(text: &str) -> bool {
    let mut chars = text.chars();
    matches!(chars.next(), Some('|') | Some('>'))
        && chars.all(|c| c == '-' || c == '+' || c.is_ascii_digit())
}

/// Removes a trailing `# comment` that is outside quotes and preceded by whitespace.
fn strip_comment(text: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut prev: Option<char> = None;
    let mut iter = text.char_indices().peekable();
    while let Some((i, c)) = iter.next() {
        match quote {
            Some('"') => {
                if c == '\\' {
                    iter.next();
                } else if c == '"' {
                    quote = None;
                }
            }
            Some(_) => {
                if c == '\'' {
                    if matches!(iter.peek(), Some((_, '\''))) {
                        iter.next();
                    } else {
                        quote = None;
                    }
                }
            }
            None => {
                let token_start = prev.is_none_or(|p| p.is_whitespace() || "[{,:-".contains(p));
                if (c == '"' || c == '\'') && token_start {
                    quote = Some(c);
                } else if c == '#' && prev.is_none_or(char::is_whitespace) {
                    return &text[..i];
                }
            }
        }
        prev = Some(c);
    }
    text
}

/// Splits `key: rest` at the first `:` outside quotes followed by space or end.
fn split_key(text: &str) -> Option<(String, String)> {
    if text.starts_with(['[', '{']) {
        return None;
    }
    let (key_raw, rest) = if text.starts_with(['"', '\'']) {
        let end = quoted_end(text)?;
        let after = text[end..].trim_start();
        let rest = after.strip_prefix(':')?;
        if !(rest.is_empty() || rest.starts_with(' ')) {
            return None;
        }
        (&text[..end], rest)
    } else {
        let bytes = text.as_bytes();
        let mut found = None;
        for (i, b) in bytes.iter().enumerate() {
            if *b == b':' && (i + 1 == bytes.len() || bytes[i + 1] == b' ') {
                found = Some(i);
                break;
            }
        }
        let i = found?;
        (&text[..i], &text[i + 1..])
    };
    let key = unquote(key_raw.trim(), 0).ok()?;
    if key.is_empty() {
        return None;
    }
    Some((key, rest.trim().to_string()))
}

/// Byte index just past the closing quote of a quoted scalar starting at 0.
fn quoted_end(text: &str) -> Option<usize> {
    let q = text.chars().next()?;
    let mut iter = text.char_indices().skip(1).peekable();
    while let Some((i, c)) = iter.next() {
        if q == '"' && c == '\\' {
            iter.next();
        } else if c == q {
            if q == '\'' && matches!(iter.peek(), Some((_, '\''))) {
                iter.next();
                continue;
            }
            return Some(i + 1);
        }
    }
    None
}

fn unquote(text: &str, line: usize) -> Result<String, MiniYamlError> {
    if text.starts_with('"') {
        let end = quoted_end(text).ok_or_else(|| syntax(line, "unterminated string"))?;
        if !text[end..].trim().is_empty() {
            return Err(syntax(line, "unexpected text after string"));
        }
        let inner = &text[1..end - 1];
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('0') => out.push('\0'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        }
        Ok(out)
    } else if text.starts_with('\'') {
        let end = quoted_end(text).ok_or_else(|| syntax(line, "unterminated string"))?;
        if !text[end..].trim().is_empty() {
            return Err(syntax(line, "unexpected text after string"));
        }
        Ok(text[1..end - 1].replace("''", "'"))
    } else {
        Ok(text.trim().to_string())
    }
}

fn flow_balanced(text: &str) -> bool {
    let mut depth: i32 = 0;
    let mut quote: Option<char> = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if q == '"' && c == '\\' {
                    chars.next();
                } else if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' => quote = Some(c),
                '[' | '{' => depth += 1,
                ']' | '}' => depth -= 1,
                _ => {}
            },
        }
    }
    depth <= 0 && quote.is_none()
}

fn parse_inline(text: &str, line: usize) -> Result<YamlValue, MiniYamlError> {
    let text = text.trim();
    if text.starts_with(['[', '{']) {
        let mut flow = Flow {
            chars: text.chars().collect(),
            pos: 0,
            line,
        };
        let value = flow.value()?;
        flow.skip_ws();
        if flow.pos != flow.chars.len() {
            return Err(syntax(line, "unexpected text after flow collection"));
        }
        return Ok(value);
    }
    if text == "~" || text == "null" {
        return Ok(YamlValue::Null);
    }
    Ok(YamlValue::Scalar(unquote(text, line)?))
}

struct Flow {
    chars: Vec<char>,
    pos: usize,
    line: usize,
}

impl Flow {
    fn skip_ws(&mut self) {
        while self.pos < self.chars.len() && self.chars[self.pos].is_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn err(&self, message: &str) -> MiniYamlError {
        syntax(self.line, message)
    }

    fn value(&mut self) -> Result<YamlValue, MiniYamlError> {
        self.skip_ws();
        match self.peek() {
            Some('[') => self.list(),
            Some('{') => self.map(),
            Some(_) => {
                let s = self.scalar(&[',', ']', '}'])?;
                if s.is_empty() {
                    Ok(YamlValue::Null)
                } else {
                    Ok(YamlValue::Scalar(s))
                }
            }
            None => Err(self.err("unexpected end of flow collection")),
        }
    }

    /// Reads a quoted or plain scalar, stopping at any `stops` char outside quotes.
    fn scalar(&mut self, stops: &[char]) -> Result<String, MiniYamlError> {
        self.skip_ws();
        match self.peek() {
            Some(q @ ('"' | '\'')) => {
                let start = self.pos;
                self.pos += 1;
                loop {
                    let Some(c) = self.peek() else {
                        return Err(self.err("unterminated string"));
                    };
                    self.pos += 1;
                    if q == '"' && c == '\\' {
                        self.pos += 1;
                    } else if c == q {
                        if q == '\'' && self.peek() == Some('\'') {
                            self.pos += 1;
                            continue;
                        }
                        break;
                    }
                }
                let raw: String = self.chars[start..self.pos].iter().collect();
                unquote(&raw, self.line)
            }
            _ => {
                let start = self.pos;
                while let Some(c) = self.peek() {
                    if c == ':' {
                        let next = self.chars.get(self.pos + 1).copied();
                        let ends_key =
                            next.is_none_or(|n| n.is_whitespace() || n == ',' || n == '}');
                        if stops.contains(&':') && ends_key {
                            break;
                        }
                    } else if stops.contains(&c) {
                        break;
                    }
                    self.pos += 1;
                }
                Ok(self.chars[start..self.pos]
                    .iter()
                    .collect::<String>()
                    .trim()
                    .to_string())
            }
        }
    }

    fn list(&mut self) -> Result<YamlValue, MiniYamlError> {
        self.pos += 1; // [
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                Some(']') => {
                    self.pos += 1;
                    return Ok(YamlValue::List(items));
                }
                None => return Err(self.err("unterminated flow list")),
                _ => {}
            }
            items.push(self.value()?);
            self.skip_ws();
            match self.peek() {
                Some(',') => self.pos += 1,
                Some(']') => {}
                _ => return Err(self.err("expected ',' or ']'")),
            }
        }
    }

    fn map(&mut self) -> Result<YamlValue, MiniYamlError> {
        self.pos += 1; // {
        let mut entries: Vec<(String, YamlValue)> = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                Some('}') => {
                    self.pos += 1;
                    return Ok(YamlValue::Map(entries));
                }
                None => return Err(self.err("unterminated flow map")),
                _ => {}
            }
            let key = self.scalar(&[':', ',', '}'])?;
            if key.is_empty() {
                return Err(self.err("expected key in flow map"));
            }
            self.skip_ws();
            let value = if self.peek() == Some(':') {
                self.pos += 1;
                self.skip_ws();
                match self.peek() {
                    Some(',') | Some('}') => YamlValue::Null,
                    _ => self.value()?,
                }
            } else {
                YamlValue::Null
            };
            if entries.iter().any(|(k, _)| *k == key) {
                return Err(MiniYamlError::DuplicateKey {
                    line: self.line,
                    key,
                });
            }
            entries.push((key, value));
            self.skip_ws();
            match self.peek() {
                Some(',') => self.pos += 1,
                Some('}') => {}
                _ => return Err(self.err("expected ',' or '}'")),
            }
        }
    }
}
