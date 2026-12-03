//! 供文件工具与当前文档工具共用的按行源码读取辅助逻辑。

use serde_json::{json, Value};

use super::ToolArgs;
use crate::document_range;

#[derive(Debug)]
pub struct DocumentRead {
    content: String,
    start_line: usize,
    end_line: usize,
    line_count: usize,
    total_lines: usize,
    original_hash: String,
    numbered_content: Option<String>,
}

impl DocumentRead {
    pub fn into_value(self) -> Value {
        let mut value = json!({
            "content": self.content,
            "startLine": self.start_line,
            "endLine": self.end_line,
            "lineCount": self.line_count,
            "totalLines": self.total_lines,
            "originalHash": self.original_hash,
        });
        if let Some(numbered_content) = self.numbered_content {
            value["numberedContent"] = json!(numbered_content);
        }
        value
    }
}

/// Read an inclusive, 1-based line range while retaining the source's original
/// line endings in `content`. Hashing follows the range editor's normalized
/// text contract, so CRLF and CR produce the same fingerprint as LF.
pub fn read_document(content: &str, args: &ToolArgs) -> Result<DocumentRead, String> {
    let total_lines = document_range::line_count(content);
    let start_line = optional_line(args, "startLine")?.unwrap_or(1);
    let end_line = optional_line(args, "endLine")?.unwrap_or(total_lines);

    if end_line < start_line {
        return Err("endLine 不能小于 startLine".into());
    }
    if start_line > total_lines {
        return Err(format!("startLine 超出文档长度：totalLines={total_lines}"));
    }
    if end_line > total_lines {
        return Err(format!("endLine 超出文档长度：totalLines={total_lines}"));
    }

    let spans = line_spans(content);
    debug_assert_eq!(spans.len(), total_lines);
    let first = spans[start_line - 1].0;
    let last = spans[end_line - 1].1;
    let selected = &content[first..last];
    let normalized = document_range::normalize_text(selected);
    let numbered_content = optional_bool(args, "includeLineNumbers")?
        .then(|| numbered_lines(content, &spans, start_line, end_line));

    Ok(DocumentRead {
        content: selected.to_owned(),
        start_line,
        end_line,
        line_count: end_line - start_line + 1,
        total_lines,
        original_hash: document_range::hash_text(&normalized),
        numbered_content,
    })
}

fn optional_line(args: &ToolArgs, key: &str) -> Result<Option<usize>, String> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    let number = value
        .as_i64()
        .or_else(|| {
            value
                .as_str()
                .and_then(|text| text.trim().parse::<i64>().ok())
        })
        .filter(|number| *number > 0)
        .and_then(|number| usize::try_from(number).ok())
        .ok_or_else(|| format!("{key} 必须是从 1 开始的正整数行号"))?;
    Ok(Some(number))
}

fn optional_bool(args: &ToolArgs, key: &str) -> Result<bool, String> {
    match args.get(key) {
        None => Ok(false),
        Some(value) => value.as_bool().ok_or_else(|| format!("{key} 必须是布尔值")),
    }
}

/// Byte spans exclude each line terminator. CRLF, lone CR, and LF each create
/// one new line; a terminal line break therefore leaves a final empty line.
fn line_spans(content: &str) -> Vec<(usize, usize)> {
    let bytes = content.as_bytes();
    let mut spans = Vec::new();
    let mut line_start = 0;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\n' => {
                spans.push((line_start, index));
                index += 1;
                line_start = index;
            }
            b'\r' => {
                spans.push((line_start, index));
                index += 1;
                if index < bytes.len() && bytes[index] == b'\n' {
                    index += 1;
                }
                line_start = index;
            }
            _ => index += 1,
        }
    }
    spans.push((line_start, bytes.len()));
    spans
}

fn numbered_lines(
    content: &str,
    spans: &[(usize, usize)],
    start_line: usize,
    end_line: usize,
) -> String {
    (start_line..=end_line)
        .map(|line| format!("{line}: {}", &content[spans[line - 1].0..spans[line - 1].1]))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(value: Value) -> ToolArgs {
        ToolArgs::from_value(value)
    }

    #[test]
    fn default_read_preserves_source_and_reports_normalized_metadata() {
        let source = "alpha\r\nbeta\r";
        let read = read_document(source, &args(json!({})))
            .unwrap()
            .into_value();

        assert_eq!(read["content"], source);
        assert_eq!(read["startLine"], 1);
        assert_eq!(read["endLine"], 3);
        assert_eq!(read["lineCount"], 3);
        assert_eq!(read["totalLines"], 3);
        assert_eq!(
            read["originalHash"],
            document_range::hash_text("alpha\nbeta\n")
        );
        assert!(read.get("numberedContent").is_none());
    }

    #[test]
    fn selected_range_keeps_raw_endings_and_numbering_uses_document_lines() {
        let source = "alpha\r\nbeta\rgamma\n";
        let read = read_document(
            source,
            &args(json!({
                "startLine": 2,
                "endLine": 3,
                "includeLineNumbers": true
            })),
        )
        .unwrap()
        .into_value();

        assert_eq!(read["content"], "beta\rgamma");
        assert_eq!(read["startLine"], 2);
        assert_eq!(read["endLine"], 3);
        assert_eq!(read["lineCount"], 2);
        assert_eq!(read["totalLines"], 4);
        assert_eq!(
            read["originalHash"],
            document_range::hash_text("beta\ngamma")
        );
        assert_eq!(read["numberedContent"], "2: beta\n3: gamma");
    }

    #[test]
    fn empty_document_is_one_addressable_line() {
        let read = read_document("", &args(json!({}))).unwrap().into_value();
        assert_eq!(read["content"], "");
        assert_eq!(read["startLine"], 1);
        assert_eq!(read["endLine"], 1);
        assert_eq!(read["lineCount"], 1);
        assert_eq!(read["totalLines"], 1);
    }

    #[test]
    fn invalid_ranges_and_types_are_rejected_without_clamping() {
        for (value, expected) in [
            (json!({ "startLine": 0 }), "startLine"),
            (json!({ "endLine": 4 }), "endLine"),
            (json!({ "startLine": 3, "endLine": 2 }), "endLine"),
            (json!({ "startLine": "nope" }), "startLine"),
            (json!({ "includeLineNumbers": "yes" }), "includeLineNumbers"),
        ] {
            let error = read_document("one\ntwo\nthree", &args(value)).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
    }
}
