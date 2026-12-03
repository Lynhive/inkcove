use super::*;
#[test]
fn navigation_and_delete_never_split_crlf() {
    let source = "中\r\n文";
    let mut buffer = TextBuffer::new(source);
    buffer.set_cursor(3, false);
    buffer.move_right(false);
    assert_eq!(buffer.cursor(), 5);
    buffer.move_left(false);
    assert_eq!(buffer.cursor(), 3);
    buffer.set_cursor(4, false);
    assert_eq!(buffer.cursor(), 3);
    buffer.delete_forward();
    assert_eq!(buffer.text(), "中文");
    buffer.undo();
    assert_eq!(buffer.text(), source);
    buffer.set_cursor(5, false);
    buffer.delete_backward();
    assert_eq!(buffer.text(), "中文");
    buffer.undo();
    assert_eq!(buffer.text(), source);
}
#[test]
fn soft_wrapped_source_preserves_spaces_and_crlf_byte_positions() {
    let source = "  alpha beta  中文 😀 gamma   delta\r\n  第二行 words words  \r\n末尾";
    for width in [42.0, 80.0, 130.0] {
        let laid = layout(source, TextStyle::Document, width);
        for line in &laid.lines {
            let drawn = line
                .runs
                .iter()
                .map(|r| r.text.as_str())
                .collect::<String>();
            assert_eq!(
                drawn,
                &source[line.start..line.end],
                "range mismatch at {}",
                line.start
            );
        }
        for (index, line) in laid.lines.iter().enumerate() {
            let clicked = laid.offset_at(index, 0.0, TextStyle::Document);
            assert_eq!(clicked, line.start);
            let mut buffer = TextBuffer::new(source);
            buffer.set_cursor(clicked, false);
            buffer.insert("验");
            assert_eq!(
                buffer.text(),
                format!("{}验{}", &source[..line.start], &source[line.start..])
            );
            buffer.undo();
            assert_eq!(buffer.text(), source);
        }
        let drawn = laid
            .lines
            .iter()
            .flat_map(|l| l.runs.iter())
            .map(|r| r.text.as_str())
            .collect::<String>();
        assert_eq!(
            drawn,
            source.replace("\r\n", ""),
            "source whitespace was lost"
        );
    }
}
