//! 插件贡献点的 `when` 条件表达式（与 VS Code 的写法基本一致）。
//!
//! ```text
//! editorOpen && resourceExtname == .md
//! !aiRunning || mainView == 'schedule'
//! resourceFilename =~ /^daily-\d+/i
//! resourceExtname in example.my-plugin.supportedExtensions
//! example.my-plugin.count > 3
//! ```
//!
//! - 单独的键按真值判断（缺失、`false`、`0`、空字符串、空数组为假）；
//! - `==` / `!=` 右侧是字面量：引号字符串、数字、`true` / `false` / `null`，或不带引号的单词；
//! - `<` `<=` `>` `>=` 按数字比较；`=~` 右侧是 `/正则/标志`（仅支持 `i`）；
//! - `in` / `not in` 右侧是另一个上下文键（数组或对象）；
//! - 优先级：`!` > 比较 > `&&` > `||`，可用括号。
//!
//! 表达式在安装时解析校验，运行时每次求值不再解析。
use serde_json::Value;

const MAX_LENGTH: usize = 1024;
const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq)]
pub enum When {
    True,
    Key(String),
    Not(Box<When>),
    And(Vec<When>),
    Or(Vec<When>),
    Compare(String, Op, Value),
    Matches(String, RegexLiteral),
    In(String, String, bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// 编译好的正则；比较时只比较源码。
#[derive(Debug, Clone)]
pub struct RegexLiteral {
    pub source: String,
    regex: regex::Regex,
}

impl PartialEq for RegexLiteral {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    LParen,
    RParen,
    Not,
    And,
    Or,
    Op(Op),
    Match,
    In,
    Str(String),
    Word(String),
    Regex(String, String),
}

/// 解析表达式。空字符串表示“总是成立”。
pub fn parse(source: &str) -> Result<When, String> {
    let source = source.trim();
    if source.is_empty() {
        return Ok(When::True);
    }
    if source.len() > MAX_LENGTH {
        return Err(format!("when 表达式超过 {MAX_LENGTH} 个字符"));
    }
    let tokens = tokenize(source)?;
    let mut parser = Parser {
        tokens,
        pos: 0,
        depth: 0,
    };
    let expr = parser.or()?;
    if parser.pos != parser.tokens.len() {
        return Err(format!("when 表达式多余的内容：{source}"));
    }
    Ok(expr)
}

fn tokenize(source: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = source.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    let previous_is_match = |tokens: &Vec<Token>| matches!(tokens.last(), Some(Token::Match));
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match c {
            c if c.is_whitespace() => i += 1,
            '(' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            ')' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            '&' if next == Some('&') => {
                tokens.push(Token::And);
                i += 2;
            }
            '|' if next == Some('|') => {
                tokens.push(Token::Or);
                i += 2;
            }
            '=' if next == Some('=') => {
                tokens.push(Token::Op(Op::Eq));
                i += if chars.get(i + 2) == Some(&'=') { 3 } else { 2 };
            }
            '=' if next == Some('~') => {
                tokens.push(Token::Match);
                i += 2;
            }
            '!' if next == Some('=') => {
                tokens.push(Token::Op(Op::Ne));
                i += if chars.get(i + 2) == Some(&'=') { 3 } else { 2 };
            }
            '!' => {
                tokens.push(Token::Not);
                i += 1;
            }
            '<' | '>' => {
                let eq = next == Some('=');
                tokens.push(Token::Op(match (c, eq) {
                    ('<', false) => Op::Lt,
                    ('<', true) => Op::Le,
                    ('>', false) => Op::Gt,
                    _ => Op::Ge,
                }));
                i += if eq { 2 } else { 1 };
            }
            '/' if previous_is_match(&tokens) => {
                let mut j = i + 1;
                let mut body = String::new();
                while j < chars.len() && chars[j] != '/' {
                    if chars[j] == '\\' && j + 1 < chars.len() {
                        body.push(chars[j]);
                        j += 1;
                    }
                    body.push(chars[j]);
                    j += 1;
                }
                if j >= chars.len() {
                    return Err("正则字面量缺少结尾的 /".into());
                }
                j += 1;
                let mut flags = String::new();
                while j < chars.len() && chars[j].is_ascii_alphabetic() {
                    flags.push(chars[j]);
                    j += 1;
                }
                tokens.push(Token::Regex(body, flags));
                i = j;
            }
            '\'' | '"' => {
                let quote = c;
                let mut j = i + 1;
                let mut text = String::new();
                while j < chars.len() && chars[j] != quote {
                    if chars[j] == '\\' && j + 1 < chars.len() {
                        j += 1;
                    }
                    text.push(chars[j]);
                    j += 1;
                }
                if j >= chars.len() {
                    return Err("字符串缺少结尾引号".into());
                }
                tokens.push(Token::Str(text));
                i = j + 1;
            }
            _ => {
                let start = i;
                while i < chars.len()
                    && !chars[i].is_whitespace()
                    && !matches!(
                        chars[i],
                        '(' | ')' | '!' | '=' | '<' | '>' | '&' | '|' | '\'' | '"'
                    )
                {
                    i += 1;
                }
                if i == start {
                    return Err(format!("when 表达式中无法识别的字符 {c}"));
                }
                let word: String = chars[start..i].iter().collect();
                match word.as_str() {
                    "in" => tokens.push(Token::In),
                    "not"
                        if matches!(
                            chars[i..]
                                .iter()
                                .collect::<String>()
                                .split_whitespace()
                                .next(),
                            Some("in")
                        ) =>
                    {
                        // `not in`：吃掉后面的 in。
                        tokens.push(Token::Not);
                        tokens.push(Token::In);
                        let rest: String = chars[i..].iter().collect();
                        let skipped = rest.len() - rest.trim_start().len();
                        i += rest[..skipped].chars().count() + 2;
                    }
                    _ => tokens.push(Token::Word(word)),
                }
            }
        }
    }
    Ok(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.pos).cloned();
        self.pos += 1;
        token
    }

    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            Err("when 表达式嵌套过深".into())
        } else {
            Ok(())
        }
    }

    fn or(&mut self) -> Result<When, String> {
        self.enter()?;
        let mut items = vec![self.and()?];
        while self.peek() == Some(&Token::Or) {
            self.pos += 1;
            items.push(self.and()?);
        }
        self.depth -= 1;
        Ok(if items.len() == 1 {
            items.pop().expect("one item")
        } else {
            When::Or(items)
        })
    }

    fn and(&mut self) -> Result<When, String> {
        let mut items = vec![self.unary()?];
        while self.peek() == Some(&Token::And) {
            self.pos += 1;
            items.push(self.unary()?);
        }
        Ok(if items.len() == 1 {
            items.pop().expect("one item")
        } else {
            When::And(items)
        })
    }

    fn unary(&mut self) -> Result<When, String> {
        if self.peek() == Some(&Token::Not) {
            self.pos += 1;
            self.enter()?;
            let inner = self.unary()?;
            self.depth -= 1;
            return Ok(When::Not(Box::new(inner)));
        }
        self.comparison()
    }

    fn comparison(&mut self) -> Result<When, String> {
        match self.next() {
            Some(Token::LParen) => {
                let inner = self.or()?;
                if self.next() != Some(Token::RParen) {
                    return Err("when 表达式缺少 )".into());
                }
                Ok(inner)
            }
            Some(Token::Word(word)) => {
                let key = word;
                match self.peek().cloned() {
                    Some(Token::Op(op)) => {
                        self.pos += 1;
                        let value = match self.next() {
                            Some(Token::Str(text)) => Value::String(text),
                            Some(Token::Word(word)) => literal(&word),
                            _ => return Err(format!("{key} 的比较缺少右侧的值")),
                        };
                        if matches!(op, Op::Lt | Op::Le | Op::Gt | Op::Ge) && !value.is_number() {
                            return Err(format!("{key} 的大小比较右侧必须是数字"));
                        }
                        Ok(When::Compare(key, op, value))
                    }
                    Some(Token::Match) => {
                        self.pos += 1;
                        let Some(Token::Regex(body, flags)) = self.next() else {
                            return Err(format!("{key} =~ 右侧必须是 /正则/"));
                        };
                        if flags.chars().any(|f| f != 'i') {
                            return Err("正则只支持 i 标志".into());
                        }
                        let pattern = if flags.contains('i') {
                            format!("(?i){body}")
                        } else {
                            body.clone()
                        };
                        let regex = regex::RegexBuilder::new(&pattern)
                            .size_limit(1 << 16)
                            .build()
                            .map_err(|e| format!("正则无效：{e}"))?;
                        Ok(When::Matches(
                            key,
                            RegexLiteral {
                                source: format!("/{body}/{flags}"),
                                regex,
                            },
                        ))
                    }
                    Some(Token::In) => {
                        self.pos += 1;
                        let Some(Token::Word(container)) = self.next() else {
                            return Err(format!("{key} in 右侧必须是上下文键"));
                        };
                        Ok(When::In(key, container, true))
                    }
                    Some(Token::Not) if self.tokens.get(self.pos + 1) == Some(&Token::In) => {
                        self.pos += 2;
                        let Some(Token::Word(container)) = self.next() else {
                            return Err(format!("{key} not in 右侧必须是上下文键"));
                        };
                        Ok(When::In(key, container, false))
                    }
                    _ => Ok(match key.as_str() {
                        "true" => When::True,
                        "false" => When::Not(Box::new(When::True)),
                        _ => When::Key(key),
                    }),
                }
            }
            Some(token) => Err(format!("when 表达式在 {token:?} 处无法解析")),
            None => Err("when 表达式不完整".into()),
        }
    }
}

fn literal(word: &str) -> Value {
    match word {
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        "null" => Value::Null,
        _ => word
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && !word.starts_with('.'))
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(word.to_owned())),
    }
}

/// JavaScript 风格的真值。
pub fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(_)) => true,
    }
}

fn loosely_equal(left: Option<&Value>, right: &Value) -> bool {
    match (left, right) {
        (None, Value::Null) => true,
        (None, _) => false,
        (Some(Value::Number(a)), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Some(Value::Number(a)), Value::String(b)) => a.to_string() == *b,
        (Some(Value::Bool(a)), Value::String(b)) => a.to_string() == *b,
        (Some(left), right) => left == right,
    }
}

fn as_text(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

impl When {
    /// 用上下文查找函数求值。
    pub fn eval(&self, lookup: &dyn Fn(&str) -> Option<Value>) -> bool {
        match self {
            When::True => true,
            When::Key(key) => truthy(lookup(key).as_ref()),
            When::Not(inner) => !inner.eval(lookup),
            When::And(items) => items.iter().all(|i| i.eval(lookup)),
            When::Or(items) => items.iter().any(|i| i.eval(lookup)),
            When::Compare(key, op, right) => {
                let left = lookup(key);
                match op {
                    Op::Eq => loosely_equal(left.as_ref(), right),
                    Op::Ne => !loosely_equal(left.as_ref(), right),
                    _ => {
                        let (Some(l), Some(r)) = (
                            left.as_ref().and_then(|v| match v {
                                Value::Number(n) => n.as_f64(),
                                Value::String(s) => s.parse().ok(),
                                _ => None,
                            }),
                            right.as_f64(),
                        ) else {
                            return false;
                        };
                        match op {
                            Op::Lt => l < r,
                            Op::Le => l <= r,
                            Op::Gt => l > r,
                            _ => l >= r,
                        }
                    }
                }
            }
            When::Matches(key, regex) => regex.regex.is_match(&as_text(lookup(key).as_ref())),
            When::In(key, container, positive) => {
                let needle = lookup(key);
                let found = match lookup(container) {
                    Some(Value::Array(items)) => needle
                        .as_ref()
                        .is_some_and(|n| items.iter().any(|item| loosely_equal(Some(item), n))),
                    Some(Value::Object(map)) => map.contains_key(&as_text(needle.as_ref())),
                    _ => false,
                };
                found == *positive
            }
        }
    }

    /// 表达式引用的全部上下文键（用于文档和调试）。
    pub fn keys(&self) -> Vec<&str> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect<'a>(&'a self, out: &mut Vec<&'a str>) {
        match self {
            When::True => {}
            When::Key(k) | When::Compare(k, _, _) | When::Matches(k, _) => out.push(k),
            When::In(k, c, _) => {
                out.push(k);
                out.push(c);
            }
            When::Not(inner) => inner.collect(out),
            When::And(items) | When::Or(items) => items.iter().for_each(|i| i.collect(out)),
        }
    }
}

/// 解析并求值的便捷函数；无效表达式视为不成立。
pub fn evaluate(source: &str, lookup: &dyn Fn(&str) -> Option<Value>) -> bool {
    parse(source).is_ok_and(|w| w.eval(lookup))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ctx() -> impl Fn(&str) -> Option<Value> {
        let map = json!({
            "editorOpen": true,
            "editorDirty": false,
            "resourceExtname": ".md",
            "resourceFilename": "Daily-12.md",
            "mainView": "editor",
            "count": 4,
            "empty": "",
            "list": ["a", ".md"],
            "obj": {"x": 1},
            "name": "x",
        });
        move |key: &str| map.get(key).cloned()
    }

    fn t(source: &str) -> bool {
        parse(source)
            .unwrap_or_else(|e| panic!("{source}: {e}"))
            .eval(&ctx())
    }

    #[test]
    fn evaluates_like_vscode() {
        assert!(t(""));
        assert!(t("editorOpen"));
        assert!(!t("editorDirty"));
        assert!(!t("missing"));
        assert!(!t("empty"));
        assert!(t("!editorDirty && editorOpen"));
        assert!(t("editorDirty || resourceExtname == .md"));
        assert!(t("resourceExtname == '.md'"));
        assert!(t("resourceExtname != .txt"));
        assert!(t("mainView == editor"));
        assert!(t("count > 3 && count <= 4 && count == 4"));
        assert!(!t("count < 4"));
        assert!(t("resourceFilename =~ /^daily-\\d+/i"));
        assert!(!t("resourceFilename =~ /^daily/"));
        assert!(t("resourceExtname in list"));
        assert!(t("name in obj"));
        assert!(!t("mainView in obj"));
        assert!(t("mainView not in list"));
        assert!(t("!(editorDirty || missing) && (count >= 4)"));
        assert!(t("true && !false"));
        assert!(t("missing == null"));
    }

    #[test]
    fn rejects_malformed_expressions() {
        for bad in [
            "a &&",
            "(a",
            "a == ",
            "a > b",
            "a =~ b",
            "a =~ /x/g",
            "a in 'x'",
            "a ) b",
            "'unterminated",
            "a =~ /(/",
        ] {
            assert!(parse(bad).is_err(), "{bad} should fail");
        }
        let deep = format!("{}a{}", "(".repeat(40), ")".repeat(40));
        assert!(parse(&deep).is_err());
        assert!(parse(&"a && ".repeat(300)).is_err());
    }

    #[test]
    fn lists_referenced_keys() {
        let w = parse("a && (b == 1 || c in d)").unwrap();
        assert_eq!(w.keys(), ["a", "b", "c", "d"]);
    }
}
