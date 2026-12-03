//! 结构化搜索查询语法与抽象语法树（AST）。
//!
//! 表达式通过隐式或显式 `AND`、较低优先级的 `OR` 以及一元 `NOT`/`-` 组合检索项；
//! 字段与元数据过滤条件直接编码在 AST 中，使查询规划器无需二次解析原始文本。

use std::error::Error;
use std::fmt;

use serde::{Deserialize, Serialize};

const MAX_INPUT_BYTES: usize = 16 * 1024;
const MAX_TOKENS: usize = 4096;
const MAX_PARSE_DEPTH: usize = 64;

/// Parsed search expression.
///
/// The `type` tag and `value` content make the serialized shape explicit and
/// stable, for example `{"type":"text","value":"hello"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum QueryExpr {
    /// An empty query, which imposes no text constraint.
    All,
    /// A plain term or quoted phrase.
    Text(String),
    /// Match a file name or file title.
    File(String),
    /// Match a path.
    Path(String),
    /// Match a tag.
    Tag(String),
    /// Match a metadata property.
    Property(PropertyCondition),
    /// Match a task expression with an optional task-state constraint.
    Task {
        state: TaskState,
        expr: Box<QueryExpr>,
    },
    /// Restrict an expression to a line or paragraph.
    Scope {
        scope: SearchScope,
        expr: Box<QueryExpr>,
    },
    /// All child expressions must match.
    And(Vec<QueryExpr>),
    /// At least one child expression must match.
    Or(Vec<QueryExpr>),
    /// Negate an expression.
    Not(Box<QueryExpr>),
}

/// A metadata property predicate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PropertyCondition {
    pub key: String,
    pub op: PropertyOp,
    pub value: Option<String>,
}

/// Supported metadata property comparisons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PropertyOp {
    Exists,
    Eq,
    NotEq,
    Contains,
    Lt,
    Lte,
    Gt,
    Gte,
}

/// Task state selected by a `task:` expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Any,
    Open,
    Done,
}

/// Search region selected by a scope expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchScope {
    Line,
    Paragraph,
}

/// A discoverable query operator and its user-facing syntax.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperatorSpec {
    pub name: &'static str,
    pub syntax: &'static str,
    /// Stable localization key for this operator's user-facing description.
    pub description: &'static str,
}

impl OperatorSpec {
    pub fn localized_description(&self) -> &'static str {
        mochi_i18n::text(self.description)
    }
}

/// Operators accepted by [`parse_expression`].
pub const OPERATORS: &[OperatorSpec] = &[
    OperatorSpec {
        name: "AND",
        syntax: "AND",
        description: "core.search.operator.and",
    },
    OperatorSpec {
        name: "OR",
        syntax: "OR",
        description: "core.search.operator.or",
    },
    OperatorSpec {
        name: "NOT",
        syntax: "NOT expr",
        description: "core.search.operator.not",
    },
    OperatorSpec {
        name: "-",
        syntax: "-expr",
        description: "core.search.operator.minus",
    },
    OperatorSpec {
        name: "file",
        syntax: "file:value",
        description: "core.search.operator.file",
    },
    OperatorSpec {
        name: "path",
        syntax: "path:value",
        description: "core.search.operator.path",
    },
    OperatorSpec {
        name: "tag",
        syntax: "tag:value",
        description: "core.search.operator.tag",
    },
    OperatorSpec {
        name: "task",
        syntax: "task:expr",
        description: "core.search.operator.task",
    },
    OperatorSpec {
        name: "task-todo",
        syntax: "task-todo:expr",
        description: "core.search.operator.task_todo",
    },
    OperatorSpec {
        name: "task-done",
        syntax: "task-done:expr",
        description: "core.search.operator.task_done",
    },
    OperatorSpec {
        name: "line",
        syntax: "line:(expr)",
        description: "core.search.operator.line",
    },
    OperatorSpec {
        name: "paragraph",
        syntax: "paragraph:(expr)",
        description: "core.search.operator.paragraph",
    },
    OperatorSpec {
        name: "property_exists",
        syntax: "[key]",
        description: "core.search.operator.property_exists",
    },
    OperatorSpec {
        name: "property_eq",
        syntax: "[key:value]",
        description: "core.search.operator.property_eq",
    },
    OperatorSpec {
        name: "property_not_eq",
        syntax: "[key!=value]",
        description: "core.search.operator.property_not_eq",
    },
    OperatorSpec {
        name: "property_contains",
        syntax: "[key~=value]",
        description: "core.search.operator.property_contains",
    },
    OperatorSpec {
        name: "property_lt",
        syntax: "[key<value]",
        description: "core.search.operator.property_lt",
    },
    OperatorSpec {
        name: "property_lte",
        syntax: "[key<=value]",
        description: "core.search.operator.property_lte",
    },
    OperatorSpec {
        name: "property_gt",
        syntax: "[key>value]",
        description: "core.search.operator.property_gt",
    },
    OperatorSpec {
        name: "property_gte",
        syntax: "[key>=value]",
        description: "core.search.operator.property_gte",
    },
];

/// A syntax error in a search query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryError {
    /// Zero-based UTF-8 byte offset in the original input.
    pub offset: usize,
    /// Chinese message suitable for display to the user.
    pub message: String,
}

impl QueryError {
    fn new(offset: usize, message: impl Into<String>) -> Self {
        Self {
            offset,
            message: message.into(),
        }
    }

    /// Return the zero-based byte offset in the original input.
    pub fn byte_offset(&self) -> usize {
        self.offset
    }
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if mochi_i18n::is_english() {
            write!(f, "{} (byte offset {})", self.message, self.offset)
        } else {
            write!(f, "{}（字节偏移 {}）", self.message, self.offset)
        }
    }
}

impl Error for QueryError {}

/// Parse a search query into a structured expression.
///
/// Empty input becomes [`QueryExpr::All`]. Errors identify a byte offset in
/// the original UTF-8 string and provide a localized user-facing message.
pub fn parse_expression(raw: &str) -> Result<QueryExpr, QueryError> {
    if raw.len() > MAX_INPUT_BYTES {
        return Err(QueryError::new(
            MAX_INPUT_BYTES,
            if mochi_i18n::is_english() {
                format!("Query cannot exceed {MAX_INPUT_BYTES} bytes")
            } else {
                format!("查询不能超过 {MAX_INPUT_BYTES} 个字节")
            },
        ));
    }

    let tokens = lex(raw)?;
    if tokens.is_empty() {
        return Ok(QueryExpr::All);
    }

    let mut parser = Parser {
        raw,
        tokens,
        pos: 0,
    };
    let expr = parser.parse_or(0)?;
    if let Some(token) = parser.peek() {
        let message = match token.kind {
            TokenKind::RParen => {
                mochi_i18n::pick("这里没有对应的左括号", "Unmatched closing parenthesis `)`")
                    .to_owned()
            }
            TokenKind::And => {
                mochi_i18n::pick("AND 左侧缺少表达式", "Missing expression before `AND`").to_owned()
            }
            TokenKind::Or => {
                mochi_i18n::pick("OR 左侧缺少表达式", "Missing expression before `OR`").to_owned()
            }
            _ => mochi_i18n::pick("无法识别此处的查询语法", "Unrecognized query syntax here")
                .to_owned(),
        };
        return Err(QueryError::new(token.offset, message));
    }
    Ok(expr)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TokenKind {
    Word(String),
    Property(PropertyCondition),
    LParen,
    RParen,
    Minus,
    And,
    Or,
    Not,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Token {
    kind: TokenKind,
    offset: usize,
}

fn lex(raw: &str) -> Result<Vec<Token>, QueryError> {
    let mut tokens = Vec::new();
    let mut i = 0;

    while i < raw.len() {
        let ch = raw[i..].chars().next().expect("i is a char boundary");
        if ch.is_whitespace() {
            i += ch.len_utf8();
            continue;
        }

        let offset = i;
        let kind = match ch {
            '(' => {
                i += 1;
                TokenKind::LParen
            }
            ')' => {
                i += 1;
                TokenKind::RParen
            }
            '-' => {
                i += 1;
                TokenKind::Minus
            }
            '[' => {
                let (condition, end) = parse_property_bracket(raw, i)?;
                i = end;
                TokenKind::Property(condition)
            }
            ']' => {
                return Err(QueryError::new(
                    i,
                    mochi_i18n::pick(
                        "属性条件缺少左方括号 `[`",
                        "Property filter is missing an opening bracket `[`",
                    ),
                ));
            }
            _ => {
                let start = i;
                let mut in_quote = false;
                let mut quote_start = None;
                let mut escaped = false;
                while i < raw.len() {
                    let c = raw[i..].chars().next().expect("i is a char boundary");
                    if in_quote {
                        if escaped {
                            escaped = false;
                        } else if c == '\\' {
                            escaped = true;
                        } else if c == '"' {
                            in_quote = false;
                        }
                        i += c.len_utf8();
                    } else if c == '"' {
                        in_quote = true;
                        quote_start = Some(i);
                        i += 1;
                    } else if c.is_whitespace() || c == '(' || c == ')' {
                        break;
                    } else {
                        i += c.len_utf8();
                    }
                }
                if in_quote {
                    return Err(QueryError::new(
                        quote_start.unwrap_or(start),
                        mochi_i18n::pick(
                            "引号没有闭合，请补上 `\"`",
                            "Unclosed quote — add a closing `\"`",
                        ),
                    ));
                }

                let value = &raw[start..i];

                if value.eq_ignore_ascii_case("AND") {
                    TokenKind::And
                } else if value.eq_ignore_ascii_case("OR") {
                    TokenKind::Or
                } else if value.eq_ignore_ascii_case("NOT") {
                    TokenKind::Not
                } else {
                    TokenKind::Word(value.to_owned())
                }
            }
        };

        tokens.push(Token { kind, offset });
        if tokens.len() > MAX_TOKENS {
            return Err(QueryError::new(
                offset,
                if mochi_i18n::is_english() {
                    format!("Query cannot contain more than {MAX_TOKENS} terms")
                } else {
                    format!("查询词不能超过 {MAX_TOKENS} 个")
                },
            ));
        }
    }

    Ok(tokens)
}

fn parse_property_bracket(
    raw: &str,
    open: usize,
) -> Result<(PropertyCondition, usize), QueryError> {
    let mut i = open + 1;
    let body_start = i;
    let mut in_quote = false;
    let mut quote_start = None;
    let mut escaped = false;
    while i < raw.len() {
        let c = raw[i..].chars().next().expect("i is a char boundary");
        if in_quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_quote = false;
            }
            i += c.len_utf8();
        } else if c == '"' {
            in_quote = true;
            quote_start = Some(i);
            i += 1;
        } else if c == '[' {
            return Err(QueryError::new(
                i,
                mochi_i18n::pick(
                    "属性条件不能嵌套方括号",
                    "Property filters cannot contain nested brackets",
                ),
            ));
        } else if c == ']' {
            let body = &raw[body_start..i];
            let condition = parse_property_body(body, body_start)?;
            return Ok((condition, i + 1));
        } else {
            i += c.len_utf8();
        }
    }

    if in_quote {
        return Err(QueryError::new(
            quote_start.unwrap_or(open),
            mochi_i18n::pick(
                "属性条件中的引号没有闭合",
                "Unclosed quote inside property filter",
            ),
        ));
    }
    Err(QueryError::new(
        open,
        mochi_i18n::pick(
            "属性条件缺少右方括号 `]`",
            "Property filter is missing a closing bracket `]`",
        ),
    ))
}

fn parse_property_body(body: &str, base: usize) -> Result<PropertyCondition, QueryError> {
    let (trim_start, trim_end) = trim_bounds(body);
    let content = &body[trim_start..trim_end];
    let content_base = base + trim_start;
    if content.is_empty() {
        return Err(QueryError::new(
            base,
            mochi_i18n::pick("属性名称不能为空", "Property name cannot be empty"),
        ));
    }

    if let Some((at, spelling, op)) = find_property_operator(content, content_base)? {
        let key_raw = &content[..at];
        let key = parse_property_key(key_raw, content_base)?;
        let value_raw = &content[at + spelling.len()..];
        let (value_start, value_end) = trim_bounds(value_raw);
        let value_part = &value_raw[value_start..value_end];
        let value_offset = content_base + at + spelling.len() + value_start;
        if value_part.is_empty() {
            return Err(QueryError::new(
                value_offset,
                mochi_i18n::pick(
                    "属性比较符后缺少值",
                    "Missing value after property comparison operator",
                ),
            ));
        }
        let value = parse_property_value(value_part, value_offset)?;
        Ok(PropertyCondition {
            key,
            op,
            value: Some(value),
        })
    } else {
        let key = parse_property_key(content, content_base)?;
        Ok(PropertyCondition {
            key,
            op: PropertyOp::Exists,
            value: None,
        })
    }
}

fn find_property_operator(
    content: &str,
    base: usize,
) -> Result<Option<(usize, &'static str, PropertyOp)>, QueryError> {
    const OPERATORS: &[(&str, PropertyOp)] = &[
        ("!=", PropertyOp::NotEq),
        ("~=", PropertyOp::Contains),
        ("<=", PropertyOp::Lte),
        (">=", PropertyOp::Gte),
        (":", PropertyOp::Eq),
        ("=", PropertyOp::Eq),
        ("<", PropertyOp::Lt),
        (">", PropertyOp::Gt),
    ];
    let mut in_quote = false;
    let mut escaped = false;
    let mut quote_start = None;
    let mut i = 0;
    while i < content.len() {
        let c = content[i..].chars().next().expect("i is a char boundary");
        if in_quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_quote = false;
            }
            i += c.len_utf8();
            continue;
        }
        if c == '"' {
            in_quote = true;
            quote_start = Some(i);
            i += 1;
            continue;
        }
        if let Some((spelling, op)) = OPERATORS
            .iter()
            .find(|(needle, _)| content[i..].starts_with(needle))
        {
            return Ok(Some((i, *spelling, *op)));
        }
        i += c.len_utf8();
    }
    if in_quote {
        return Err(QueryError::new(
            base + quote_start.unwrap_or(0),
            mochi_i18n::pick(
                "属性条件中的引号没有闭合",
                "Unclosed quote inside property filter",
            ),
        ));
    }
    Ok(None)
}

fn parse_property_key(raw: &str, offset: usize) -> Result<String, QueryError> {
    let (start, end) = trim_bounds(raw);
    let value = &raw[start..end];
    let value_offset = offset + start;
    if value.is_empty() {
        return Err(QueryError::new(
            value_offset,
            mochi_i18n::pick("属性名称不能为空", "Property name cannot be empty"),
        ));
    }
    if value.starts_with('"') {
        let key = parse_quoted_exact(
            value,
            value_offset,
            mochi_i18n::pick("属性名称", "Property name"),
        )?;
        if key.trim().is_empty() {
            return Err(QueryError::new(
                value_offset,
                mochi_i18n::pick("属性名称不能为空", "Property name cannot be empty"),
            ));
        }
        Ok(key)
    } else if value.contains('"') {
        Err(QueryError::new(
            value_offset,
            mochi_i18n::pick(
                "属性名称中的引号必须包住整个名称",
                "Quotes around a property name must enclose the entire name",
            ),
        ))
    } else {
        Ok(value.to_owned())
    }
}

fn parse_property_value(raw: &str, offset: usize) -> Result<String, QueryError> {
    if raw.starts_with('"') {
        parse_quoted_exact(raw, offset, mochi_i18n::pick("属性值", "Property value"))
    } else if raw.contains('"') {
        Err(QueryError::new(
            offset,
            mochi_i18n::pick(
                "属性值中的引号必须包住整个值",
                "Quotes around a property value must enclose the entire value",
            ),
        ))
    } else {
        Ok(raw.to_owned())
    }
}

fn parse_quoted_exact(raw: &str, offset: usize, label: &str) -> Result<String, QueryError> {
    if !raw.starts_with('"') {
        return Err(QueryError::new(
            offset,
            if mochi_i18n::is_english() {
                format!("{label} must use double quotes")
            } else {
                format!("{label}需要使用双引号")
            },
        ));
    }
    let mut output = String::new();
    let mut chars = raw.char_indices();
    let _opening = chars.next();
    let mut closed_at = None;
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => {
                closed_at = Some(i);
                break;
            }
            '\\' => {
                if let Some(&(next_i, next)) = chars.clone().next().as_ref() {
                    if next == '"' || next == '\\' {
                        output.push(next);
                        let _ = chars.next();
                        debug_assert_eq!(next_i, i + 1);
                    } else {
                        // Preserve non-quote escapes so quoted Windows paths
                        // such as `"C:\\Users"` keep their path separators.
                        output.push('\\');
                    }
                } else {
                    return Err(QueryError::new(
                        offset + i,
                        if mochi_i18n::is_english() {
                            format!("Incomplete escape sequence in {label}")
                        } else {
                            format!("{label}的转义字符不完整")
                        },
                    ));
                }
            }
            _ => output.push(c),
        }
    }
    let Some(closed_at) = closed_at else {
        return Err(QueryError::new(
            offset,
            if mochi_i18n::is_english() {
                format!("Unclosed quote in {label}")
            } else {
                format!("{label}的引号没有闭合")
            },
        ));
    };
    if raw[closed_at + 1..].trim().is_empty() {
        Ok(output)
    } else {
        Err(QueryError::new(
            offset + closed_at + 1,
            if mochi_i18n::is_english() {
                format!("Unexpected characters after closing quote in {label}")
            } else {
                format!("{label}的闭合引号后不能再有内容")
            },
        ))
    }
}

fn trim_bounds(value: &str) -> (usize, usize) {
    let start = value.len() - value.trim_start().len();
    let end = value.trim_end().len();
    (start.min(end), end)
}

struct Parser<'a> {
    raw: &'a str,
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn take(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.pos).cloned()?;
        self.pos += 1;
        Some(token)
    }

    fn parse_or(&mut self, depth: usize) -> Result<QueryExpr, QueryError> {
        let first = self.parse_and(depth)?;
        let mut expressions = vec![first];
        while matches!(self.peek().map(|token| &token.kind), Some(TokenKind::Or)) {
            let operator = self.take().expect("peeked token exists");
            if !self.can_start_unary() {
                return Err(QueryError::new(
                    operator.offset,
                    mochi_i18n::pick("OR 缺少右侧表达式", "Missing expression after `OR`"),
                ));
            }
            expressions.push(self.parse_and(depth)?);
        }
        Ok(combine(expressions, QueryExpr::Or))
    }

    fn parse_and(&mut self, depth: usize) -> Result<QueryExpr, QueryError> {
        let first = self.parse_unary(depth)?;
        let mut expressions = vec![first];
        loop {
            if matches!(self.peek().map(|token| &token.kind), Some(TokenKind::And)) {
                let operator = self.take().expect("peeked token exists");
                if !self.can_start_unary() {
                    return Err(QueryError::new(
                        operator.offset,
                        mochi_i18n::pick("AND 缺少右侧表达式", "Missing expression after `AND`"),
                    ));
                }
                expressions.push(self.parse_unary(depth)?);
            } else if self.can_start_unary() {
                // Adjacent terms form an implicit AND.
                expressions.push(self.parse_unary(depth)?);
            } else {
                break;
            }
        }
        Ok(combine(expressions, QueryExpr::And))
    }

    fn parse_unary(&mut self, depth: usize) -> Result<QueryExpr, QueryError> {
        if let Some(token) = self.peek() {
            if matches!(token.kind, TokenKind::Not | TokenKind::Minus) {
                let operator = self.take().expect("peeked token exists");
                if depth >= MAX_PARSE_DEPTH {
                    return Err(self.depth_error(operator.offset));
                }
                if !self.can_start_unary() {
                    return Err(QueryError::new(
                        operator.offset,
                        mochi_i18n::pick(
                            "NOT 后缺少要排除的表达式",
                            "Missing expression to exclude after `NOT`",
                        ),
                    ));
                }
                return Ok(QueryExpr::Not(Box::new(self.parse_unary(depth + 1)?)));
            }
        }
        self.parse_primary(depth)
    }

    fn parse_primary(&mut self, depth: usize) -> Result<QueryExpr, QueryError> {
        let token = self.take().ok_or_else(|| {
            QueryError::new(
                self.raw.len(),
                mochi_i18n::pick("查询表达式不完整", "Incomplete query expression"),
            )
        })?;
        match token.kind {
            TokenKind::Property(condition) => Ok(QueryExpr::Property(condition)),
            TokenKind::LParen => {
                if depth >= MAX_PARSE_DEPTH {
                    return Err(self.depth_error(token.offset));
                }
                if matches!(self.peek().map(|next| &next.kind), Some(TokenKind::RParen)) {
                    let close = self.take().expect("peeked token exists");
                    return Err(QueryError::new(
                        close.offset,
                        mochi_i18n::pick(
                            "括号中需要一个查询表达式",
                            "Parentheses must contain a query expression",
                        ),
                    ));
                }
                let expr = self.parse_or(depth + 1)?;
                match self.take() {
                    Some(Token {
                        kind: TokenKind::RParen,
                        ..
                    }) => Ok(expr),
                    Some(other) => Err(QueryError::new(
                        other.offset,
                        mochi_i18n::pick(
                            "这里缺少右括号 `)`",
                            "Missing closing parenthesis `)` here",
                        ),
                    )),
                    None => Err(QueryError::new(
                        self.raw.len(),
                        mochi_i18n::pick("查询缺少右括号 `)`", "Query is missing closing `)`"),
                    )),
                }
            }
            TokenKind::RParen => Err(QueryError::new(
                token.offset,
                mochi_i18n::pick("这里没有对应的左括号", "Unmatched closing parenthesis `)`"),
            )),
            TokenKind::And => Err(QueryError::new(
                token.offset,
                mochi_i18n::pick("AND 左侧缺少表达式", "Missing expression before `AND`"),
            )),
            TokenKind::Or => Err(QueryError::new(
                token.offset,
                mochi_i18n::pick("OR 左侧缺少表达式", "Missing expression before `OR`"),
            )),
            TokenKind::Not | TokenKind::Minus => Err(QueryError::new(
                token.offset,
                mochi_i18n::pick(
                    "NOT 后缺少要排除的表达式",
                    "Missing expression to exclude after `NOT`",
                ),
            )),
            TokenKind::Word(word) => self.parse_word(word, token.offset, depth),
        }
    }

    fn parse_word(
        &mut self,
        word: String,
        offset: usize,
        depth: usize,
    ) -> Result<QueryExpr, QueryError> {
        if word.starts_with('"') {
            return parse_quoted_exact(&word, offset, mochi_i18n::pick("查询短语", "Query phrase"))
                .map(QueryExpr::Text);
        }

        if let Some((prefix, value, state)) = task_prefix(&word) {
            if value.is_empty() {
                if matches!(
                    self.peek().map(|token| &token.kind),
                    Some(TokenKind::LParen)
                ) {
                    let expr = self.parse_prefixed_group(offset, depth)?;
                    return Ok(QueryExpr::Task {
                        state,
                        expr: Box::new(expr),
                    });
                }
                // An empty task selector stands on its own; following terms
                // remain ordinary implicit/explicit boolean operands.
                return Ok(QueryExpr::Task {
                    state,
                    expr: Box::new(QueryExpr::All),
                });
            }
            let inner = if value.starts_with('"') {
                parse_quoted_exact(
                    value,
                    offset + prefix.len(),
                    mochi_i18n::pick("任务查询", "Task query"),
                )?
            } else if value.contains('"') {
                return Err(QueryError::new(
                    offset + prefix.len(),
                    mochi_i18n::pick(
                        "任务查询的引号必须包住整个短语",
                        "Quotes in a task query must enclose the entire phrase",
                    ),
                ));
            } else {
                value.to_owned()
            };
            if inner.is_empty() {
                return Err(QueryError::new(
                    offset + prefix.len(),
                    mochi_i18n::pick("任务查询不能为空", "Task query cannot be empty"),
                ));
            }
            return Ok(QueryExpr::Task {
                state,
                expr: Box::new(QueryExpr::Text(inner)),
            });
        }

        if starts_with_ascii_case(&word, "line:") {
            if word.len() != "line:".len() {
                return Err(QueryError::new(
                    offset + "line:".len(),
                    mochi_i18n::pick(
                        "line: 后必须使用括号，例如 line:(词语)",
                        "`line:` must be followed by parentheses, e.g. line:(term)",
                    ),
                ));
            }
            let expr = self.parse_prefixed_group(offset, depth)?;
            return Ok(QueryExpr::Scope {
                scope: SearchScope::Line,
                expr: Box::new(expr),
            });
        }
        if starts_with_ascii_case(&word, "paragraph:") {
            if word.len() != "paragraph:".len() {
                return Err(QueryError::new(
                    offset + "paragraph:".len(),
                    mochi_i18n::pick(
                        "paragraph: 后必须使用括号，例如 paragraph:(词语)",
                        "`paragraph:` must be followed by parentheses, e.g. paragraph:(term)",
                    ),
                ));
            }
            let expr = self.parse_prefixed_group(offset, depth)?;
            return Ok(QueryExpr::Scope {
                scope: SearchScope::Paragraph,
                expr: Box::new(expr),
            });
        }

        for (prefix, constructor) in [
            ("file:", QueryExpr::File as fn(String) -> QueryExpr),
            ("path:", QueryExpr::Path as fn(String) -> QueryExpr),
            ("tag:", QueryExpr::Tag as fn(String) -> QueryExpr),
        ] {
            if starts_with_ascii_case(&word, prefix) {
                let raw_value = &word[prefix.len()..];
                if raw_value.is_empty() {
                    return Err(QueryError::new(
                        offset + prefix.len(),
                        mochi_i18n::pick("筛选符后缺少值", "Missing value after filter operator"),
                    ));
                }
                let value = if raw_value.starts_with('"') {
                    parse_quoted_exact(
                        raw_value,
                        offset + prefix.len(),
                        mochi_i18n::pick("筛选值", "Filter value"),
                    )?
                } else if raw_value.contains('"') {
                    return Err(QueryError::new(
                        offset + prefix.len(),
                        mochi_i18n::pick(
                            "筛选值的引号必须包住整个值",
                            "Quotes around a filter value must enclose the entire value",
                        ),
                    ));
                } else {
                    raw_value.to_owned()
                };
                if value.is_empty() {
                    return Err(QueryError::new(
                        offset + prefix.len(),
                        mochi_i18n::pick("筛选值不能为空", "Filter value cannot be empty"),
                    ));
                }
                return Ok(constructor(value));
            }
        }

        if let Some(tag) = word
            .strip_prefix('#')
            .filter(|rest| !rest.is_empty() && !rest.starts_with('#'))
        {
            return Ok(QueryExpr::Tag(tag.to_owned()));
        }

        // Unknown `name:value` spellings stay plain text for legacy queries,
        // URLs, and Windows drive paths.
        Ok(QueryExpr::Text(word))
    }

    fn parse_prefixed_group(
        &mut self,
        offset: usize,
        depth: usize,
    ) -> Result<QueryExpr, QueryError> {
        if depth >= MAX_PARSE_DEPTH {
            return Err(self.depth_error(offset));
        }
        match self.take() {
            Some(Token {
                kind: TokenKind::LParen,
                offset: open,
            }) => {
                if matches!(
                    self.peek().map(|token| &token.kind),
                    Some(TokenKind::RParen)
                ) {
                    let close = self.take().expect("peeked token exists");
                    return Err(QueryError::new(
                        close.offset,
                        mochi_i18n::pick(
                            "括号中需要一个查询表达式",
                            "Parentheses must contain a query expression",
                        ),
                    ));
                }
                let expr = self.parse_or(depth + 1)?;
                match self.take() {
                    Some(Token {
                        kind: TokenKind::RParen,
                        ..
                    }) => Ok(expr),
                    Some(other) => Err(QueryError::new(
                        other.offset,
                        mochi_i18n::pick(
                            "这里缺少右括号 `)`",
                            "Missing closing parenthesis `)` here",
                        ),
                    )),
                    None => Err(QueryError::new(
                        self.raw.len().max(open),
                        mochi_i18n::pick("查询缺少右括号 `)`", "Query is missing closing `)`"),
                    )),
                }
            }
            Some(other) => Err(QueryError::new(
                other.offset,
                mochi_i18n::pick(
                    "筛选符后需要括号表达式",
                    "Filter operator requires a parenthesized expression",
                ),
            )),
            None => Err(QueryError::new(
                offset + 1,
                mochi_i18n::pick(
                    "筛选符后需要括号表达式",
                    "Filter operator requires a parenthesized expression",
                ),
            )),
        }
    }

    fn can_start_unary(&self) -> bool {
        matches!(
            self.peek().map(|token| &token.kind),
            Some(
                TokenKind::Word(_)
                    | TokenKind::Property(_)
                    | TokenKind::LParen
                    | TokenKind::Minus
                    | TokenKind::Not,
            )
        )
    }

    fn depth_error(&self, offset: usize) -> QueryError {
        QueryError::new(
            offset,
            if mochi_i18n::is_english() {
                format!("Query nesting cannot exceed {MAX_PARSE_DEPTH} levels")
            } else {
                format!("查询嵌套不能超过 {MAX_PARSE_DEPTH} 层")
            },
        )
    }
}

fn task_prefix(word: &str) -> Option<(&'static str, &str, TaskState)> {
    for (prefix, state) in [
        ("task-todo:", TaskState::Open),
        ("task-done:", TaskState::Done),
        ("task:", TaskState::Any),
    ] {
        if starts_with_ascii_case(word, prefix) {
            return Some((prefix, &word[prefix.len()..], state));
        }
    }
    None
}

fn starts_with_ascii_case(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

fn combine(
    mut expressions: Vec<QueryExpr>,
    constructor: fn(Vec<QueryExpr>) -> QueryExpr,
) -> QueryExpr {
    if expressions.len() == 1 {
        return expressions.pop().expect("one expression exists");
    }
    constructor(expressions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_query_is_all() {
        assert_eq!(parse_expression(" \n\t").unwrap(), QueryExpr::All);
    }

    #[test]
    fn boolean_precedence_and_implicit_and_are_preserved() {
        let parsed = parse_expression("甲 AND 乙 OR NOT 丙 丁").unwrap();
        assert_eq!(
            parsed,
            QueryExpr::Or(vec![
                QueryExpr::And(vec![
                    QueryExpr::Text("甲".into()),
                    QueryExpr::Text("乙".into())
                ]),
                QueryExpr::And(vec![
                    QueryExpr::Not(Box::new(QueryExpr::Text("丙".into()))),
                    QueryExpr::Text("丁".into()),
                ]),
            ])
        );
    }

    #[test]
    fn parentheses_override_boolean_precedence() {
        assert_eq!(
            parse_expression("甲 OR (乙 丙)").unwrap(),
            QueryExpr::Or(vec![
                QueryExpr::Text("甲".into()),
                QueryExpr::And(vec![
                    QueryExpr::Text("乙".into()),
                    QueryExpr::Text("丙".into())
                ]),
            ])
        );
    }

    #[test]
    fn property_operators_and_chinese_quoted_values_parse() {
        assert_eq!(
            parse_expression("[状态:待复习] [进度>=50] [\"学习 状态\"~=\"待复习 项目\"] [已归档]")
                .unwrap(),
            QueryExpr::And(vec![
                QueryExpr::Property(PropertyCondition {
                    key: "状态".into(),
                    op: PropertyOp::Eq,
                    value: Some("待复习".into()),
                }),
                QueryExpr::Property(PropertyCondition {
                    key: "进度".into(),
                    op: PropertyOp::Gte,
                    value: Some("50".into()),
                }),
                QueryExpr::Property(PropertyCondition {
                    key: "学习 状态".into(),
                    op: PropertyOp::Contains,
                    value: Some("待复习 项目".into()),
                }),
                QueryExpr::Property(PropertyCondition {
                    key: "已归档".into(),
                    op: PropertyOp::Exists,
                    value: None,
                }),
            ])
        );
    }

    #[test]
    fn quoted_terms_and_filter_values_decode_escapes() {
        assert_eq!(
            parse_expression(r#"tag:"study \"daily\" \\ notes" file:"my notes.md""#).unwrap(),
            QueryExpr::And(vec![
                QueryExpr::Tag("study \"daily\" \\ notes".into()),
                QueryExpr::File("my notes.md".into()),
            ])
        );
    }

    #[test]
    fn task_and_scope_expressions_accept_groups_and_terms() {
        assert_eq!(
            parse_expression("line:(task-todo:复习 OR [状态:待复习])").unwrap(),
            QueryExpr::Scope {
                scope: SearchScope::Line,
                expr: Box::new(QueryExpr::Or(vec![
                    QueryExpr::Task {
                        state: TaskState::Open,
                        expr: Box::new(QueryExpr::Text("复习".into())),
                    },
                    QueryExpr::Property(PropertyCondition {
                        key: "状态".into(),
                        op: PropertyOp::Eq,
                        value: Some("待复习".into()),
                    }),
                ])),
            }
        );
        assert_eq!(
            parse_expression("paragraph:(task-done:(甲 OR 乙))").unwrap(),
            QueryExpr::Scope {
                scope: SearchScope::Paragraph,
                expr: Box::new(QueryExpr::Task {
                    state: TaskState::Done,
                    expr: Box::new(QueryExpr::Or(vec![
                        QueryExpr::Text("甲".into()),
                        QueryExpr::Text("乙".into()),
                    ])),
                }),
            }
        );
        assert_eq!(
            parse_expression("task:\"two words\"").unwrap(),
            QueryExpr::Task {
                state: TaskState::Any,
                expr: Box::new(QueryExpr::Text("two words".into())),
            }
        );
    }

    #[test]
    fn empty_task_filters_select_all_tasks_of_the_requested_state() {
        assert_eq!(
            parse_expression("task:").unwrap(),
            QueryExpr::Task {
                state: TaskState::Any,
                expr: Box::new(QueryExpr::All),
            }
        );
        assert_eq!(
            parse_expression("task-todo:").unwrap(),
            QueryExpr::Task {
                state: TaskState::Open,
                expr: Box::new(QueryExpr::All),
            }
        );
        assert_eq!(
            parse_expression("paragraph:(task-done:)").unwrap(),
            QueryExpr::Scope {
                scope: SearchScope::Paragraph,
                expr: Box::new(QueryExpr::Task {
                    state: TaskState::Done,
                    expr: Box::new(QueryExpr::All),
                }),
            }
        );
        assert_eq!(
            parse_expression("task: OR 目标").unwrap(),
            QueryExpr::Or(vec![
                QueryExpr::Task {
                    state: TaskState::Any,
                    expr: Box::new(QueryExpr::All),
                },
                QueryExpr::Text("目标".into()),
            ])
        );
        assert_eq!(
            parse_expression("task-todo: AND 目标").unwrap(),
            QueryExpr::And(vec![
                QueryExpr::Task {
                    state: TaskState::Open,
                    expr: Box::new(QueryExpr::All),
                },
                QueryExpr::Text("目标".into()),
            ])
        );
        assert_eq!(
            parse_expression("task-todo: path:课程").unwrap(),
            QueryExpr::And(vec![
                QueryExpr::Task {
                    state: TaskState::Open,
                    expr: Box::new(QueryExpr::All),
                },
                QueryExpr::Path("课程".into()),
            ])
        );
        assert_eq!(
            parse_expression("task-todo: -tag:归档").unwrap(),
            QueryExpr::And(vec![
                QueryExpr::Task {
                    state: TaskState::Open,
                    expr: Box::new(QueryExpr::All),
                },
                QueryExpr::Not(Box::new(QueryExpr::Tag("归档".into()))),
            ])
        );
    }

    #[test]
    fn unknown_colon_terms_keep_urls_and_windows_paths_literal() {
        assert_eq!(
            parse_expression("title:abc https://example.test/a C:\\Users\\me").unwrap(),
            QueryExpr::And(vec![
                QueryExpr::Text("title:abc".into()),
                QueryExpr::Text("https://example.test/a".into()),
                QueryExpr::Text("C:\\Users\\me".into()),
            ])
        );
    }

    #[test]
    fn malformed_syntax_reports_chinese_message_and_byte_offset() {
        let quote = parse_expression("甲 tag:\"未完成").unwrap_err();
        assert_eq!(quote.offset, "甲 tag:".len());
        assert!(quote.to_string().contains("字节偏移"));
        assert!(quote.message.contains("引号"));

        let bracket = parse_expression("[状态:待复习").unwrap_err();
        assert_eq!(bracket.offset, 0);
        assert!(bracket.message.contains("右方括号"));

        let missing_value = parse_expression("file:").unwrap_err();
        assert!(missing_value.offset > 0);
        assert!(missing_value.message.contains("缺少值"));

        let paren = parse_expression("(甲").unwrap_err();
        assert_eq!(paren.offset, "(甲".len());
        assert!(paren.message.contains("右括号"));
    }

    #[test]
    fn input_token_and_nesting_bounds_return_errors() {
        let too_long = "甲".repeat(MAX_INPUT_BYTES / 3 + 1);
        assert!(parse_expression(&too_long)
            .unwrap_err()
            .message
            .contains("字节"));

        let too_deep = format!(
            "{}甲{}",
            "(".repeat(MAX_PARSE_DEPTH + 1),
            ")".repeat(MAX_PARSE_DEPTH + 1)
        );
        assert!(parse_expression(&too_deep)
            .unwrap_err()
            .message
            .contains("嵌套"));
    }

    #[test]
    fn serde_round_trip_keeps_explicit_snake_case_tags() {
        let expr = QueryExpr::Task {
            state: TaskState::Open,
            expr: Box::new(QueryExpr::And(vec![
                QueryExpr::File("note.md".into()),
                QueryExpr::Property(PropertyCondition {
                    key: "状态".into(),
                    op: PropertyOp::NotEq,
                    value: Some("完成".into()),
                }),
            ])),
        };
        let serialized = serde_json::to_value(&expr).unwrap();
        assert_eq!(serialized["type"], "task");
        assert_eq!(serialized["value"]["state"], "open");
        assert_eq!(serialized["value"]["expr"]["type"], "and");
        let decoded: QueryExpr = serde_json::from_value(serialized).unwrap();
        assert_eq!(decoded, expr);
    }
}
