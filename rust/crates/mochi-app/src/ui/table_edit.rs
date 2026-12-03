//! 单元格编辑仅替换源码内容区，保留管道、空白和 CRLF。
use super::{layout::Rect, widgets::TextField};
use std::{ops::Range, path::PathBuf};
#[derive(Clone, Debug)]
pub struct Cell {
    pub range: Range<usize>,
    pub rect: Rect,
    pub unclipped_rect: Rect,
    pub clip_bounds: Option<(f32, f32)>,
    pub header: bool,
    pub align: crate::ui::draw::Align,
    pub references: super::text::ReferenceContext,
    /// HTML 单元格的可见文本到内部源码的映射。
    pub html_content: Option<super::document::HtmlCellContent>,
}
pub struct Editing {
    pub path: PathBuf,
    pub cell: Cell,
    /// `cell.range` 中的原始源码，用于检测并发变化和保留未修改的 HTML。
    pub original: String,
    /// 编辑开始时显示的文本。HTML 单元格使用解码后的可见文本。
    pub initial: String,
    pub field: TextField,
    /// 跨单元格矩形选区 `((anchor_row, anchor_col), (end_row, end_col))`。
    pub multi_range: Option<((usize, usize), (usize, usize))>,
    /// 当前帧 `multi_range` 内各单元格的屏幕矩形（用于绘制统一矩形选区高亮）。
    pub multi_rects: Vec<Rect>,
    /// 当前所属表格的 `(总行数, 总列数)`。
    pub table_dims: (usize, usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    RowBefore,
    RowAfter,
    DeleteRow,
    ColumnBefore,
    ColumnAfter,
    DeleteColumn,
    DeleteTable,
    ParagraphBefore,
    ParagraphAfter,
}
pub const ACTIONS: &[(&str, Action)] = &[
    ("surfaces.table.action.row_before", Action::RowBefore),
    ("surfaces.table.action.row_after", Action::RowAfter),
    ("surfaces.table.action.delete_row", Action::DeleteRow),
    ("surfaces.table.action.column_before", Action::ColumnBefore),
    ("surfaces.table.action.column_after", Action::ColumnAfter),
    ("surfaces.table.action.delete_column", Action::DeleteColumn),
    (
        "surfaces.table.action.paragraph_before",
        Action::ParagraphBefore,
    ),
    (
        "surfaces.table.action.paragraph_after",
        Action::ParagraphAfter,
    ),
    ("surfaces.table.action.delete_table", Action::DeleteTable),
];

/// 表格的行列坐标快照，用于 `Enter` 同列下移、`Tab` 末格自动续行与多格矩形框选。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridPos {
    pub table_start: usize,
    pub table_end: usize,
    pub row: usize,
    pub col: usize,
    pub row_count: usize,
    pub col_count: usize,
    pub row_is_empty: bool,
}

pub fn is_html_table_raw(raw: &str) -> bool {
    raw.trim_start()
        .get(..6)
        .is_some_and(|p| p.eq_ignore_ascii_case("<table"))
}

#[allow(clippy::type_complexity)]
fn parse_table_model(
    text: &str,
    block: &super::document::RangedBlock,
    at: Option<usize>,
) -> Option<(Vec<Vec<String>>, Vec<String>, usize, usize)> {
    let raw = text.get(block.start..block.end)?;
    if is_html_table_raw(raw) {
        let (html_rows, _) = super::document::parse_html_table_cells(raw)?;
        let cols = html_rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
        let mut found_row = 0usize;
        let mut found_col = 0usize;
        if let Some(at) = at {
            let rel = at.saturating_sub(block.start);
            for (ri, r) in html_rows.iter().enumerate() {
                if let Some(ci) = r
                    .iter()
                    .position(|c| c.range.start <= rel && rel <= c.range.end)
                {
                    found_row = ri;
                    found_col = ci;
                    break;
                }
                if r.first()
                    .zip(r.last())
                    .is_some_and(|(f, l)| f.range.start <= rel && rel <= l.range.end)
                {
                    found_row = ri;
                }
            }
        }
        let mut rows = html_rows
            .into_iter()
            .map(|r| {
                let mut vals: Vec<String> =
                    r.into_iter().map(|c| encode(&c.content.text)).collect();
                vals.resize(cols, String::new());
                vals
            })
            .collect::<Vec<_>>();
        if rows.is_empty() {
            rows.push(vec![String::new(); cols]);
        }
        let separators = vec!["---".to_owned(); cols];
        return Some((
            rows,
            separators,
            found_row,
            found_col.min(cols.saturating_sub(1)),
        ));
    }
    let mut rows = Vec::new();
    let mut separators = Vec::new();
    let mut offset = block.start;
    let mut found_row = 0usize;
    let mut found_col = 0usize;
    let mut matched = false;
    for (i, line) in raw.split_inclusive('\n').enumerate() {
        let cell_ranges = ranges(line, offset);
        if i != 1 {
            if let Some(at) = at {
                if !matched && offset <= at && at <= offset + line.len() {
                    found_row = rows.len();
                    found_col = cell_ranges
                        .iter()
                        .position(|r| r.start <= at && at <= r.end)
                        .unwrap_or(0);
                    matched = true;
                }
            }
        }
        let values = cell_ranges
            .into_iter()
            .map(|r| text[r].to_owned())
            .collect::<Vec<_>>();
        if i == 1 {
            separators = values;
        } else {
            rows.push(values);
        }
        offset += line.len();
    }
    let cols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    for cells in &mut rows {
        cells.resize(cols, String::new());
    }
    separators.resize(cols, "---".into());
    let max_row = rows.len().saturating_sub(1);
    Some((
        rows,
        separators,
        found_row.min(max_row),
        found_col.min(cols.saturating_sub(1)),
    ))
}

/// 查询表格中 `at` 所在单元格的完整行列信息（同时兼容管道表格与 HTML `<table>`）。
pub fn grid_position(text: &str, at: usize) -> Option<GridPos> {
    let parsed = super::document::parse_ranged(text);
    let block = parsed.blocks.iter().find(|b| {
        b.start <= at && at <= b.end && matches!(b.block, super::document::Block::Table { .. })
    })?;
    let (rows, _, row, col) = parse_table_model(text, block, Some(at))?;
    let col_count = rows.first().map_or(1, Vec::len).max(1);
    let row_is_empty = rows
        .get(row)
        .is_some_and(|r| r.iter().all(|c| c.trim().is_empty()));
    Some(GridPos {
        table_start: block.start,
        table_end: block.end,
        row,
        col,
        row_count: rows.len(),
        col_count,
        row_is_empty,
    })
}

/// 第 `row` 行第 `col` 列单元格内容的起点（公开供 `Enter` / `Tab` 跨行聚焦使用）。
pub fn cell_offset_at(text: &str, table_start: usize, row: usize, col: usize) -> Option<usize> {
    cell_offset(text, table_start, row, col)
}

/// 在表格末尾追加一行空白行，并返回新行第 0 列的源码偏移（用于最后一格按 `Tab` 自动续建新行）。
pub fn append_row_first_cell(buffer: &mut super::editor::TextBuffer, at: usize) -> Option<usize> {
    let pos = grid_position(buffer.text(), at)?;
    append_row_at_table(buffer, pos.table_start)
}

/// 在 `table_start` 所属表格底部追加一行空白行，并返回新行第 0 列的源码偏移（自动将 HTML 表格转为标准管道表格）。
pub fn append_row_at_table(
    buffer: &mut super::editor::TextBuffer,
    table_start: usize,
) -> Option<usize> {
    let parsed = super::document::parse_ranged(buffer.text());
    let block = parsed.blocks.iter().find(|b| {
        b.start == table_start && matches!(b.block, super::document::Block::Table { .. })
    })?;
    let raw = &buffer.text()[block.start..block.end];
    let newline = if raw.contains("\r\n") || buffer.text().contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let (mut rows, separators, _, _) = parse_table_model(buffer.text(), block, None)?;
    let cols = rows.first().map_or(1, Vec::len).max(1);
    let new_row = rows.len();
    rows.push(vec![String::new(); cols]);
    let value = serialize(&rows, &separators, newline);
    buffer.replace_range_select(block.start..block.end, &value, 0..0);
    cell_offset(buffer.text(), block.start, new_row, 0)
}

/// 在 `table_start` 所属表格右侧追加一列空白列，并返回表头新列单元格的源码偏移（自动将 HTML 表格转为标准管道表格）。
pub fn append_column_at_table(
    buffer: &mut super::editor::TextBuffer,
    table_start: usize,
) -> Option<usize> {
    let parsed = super::document::parse_ranged(buffer.text());
    let block = parsed.blocks.iter().find(|b| {
        b.start == table_start && matches!(b.block, super::document::Block::Table { .. })
    })?;
    let raw = &buffer.text()[block.start..block.end];
    let newline = if raw.contains("\r\n") || buffer.text().contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let (mut rows, mut separators, _, _) = parse_table_model(buffer.text(), block, None)?;
    let new_col = rows.first().map_or(1, Vec::len);
    for (ri, cells) in rows.iter_mut().enumerate() {
        cells.push(if ri == 0 {
            mochi_i18n::message(
                "surfaces.table.column",
                &[("number", (new_col + 1).to_string())],
            )
        } else {
            String::new()
        });
    }
    separators.push("---".into());
    let value = serialize(&rows, &separators, newline);
    buffer.replace_range_select(block.start..block.end, &value, 0..0);
    cell_offset(buffer.text(), block.start, 0, new_col)
}

/// 清空 `multi_range` 覆盖的矩形单元格区域内容，保留完整表格行列与对齐结构（单步可撤销）。
pub fn clear_cell_range(
    buffer: &mut super::editor::TextBuffer,
    table_start: usize,
    ((r1, c1), (r2, c2)): ((usize, usize), (usize, usize)),
) -> Option<usize> {
    let parsed = super::document::parse_ranged(buffer.text());
    let block = parsed.blocks.iter().find(|b| {
        b.start == table_start && matches!(b.block, super::document::Block::Table { .. })
    })?;
    let raw = &buffer.text()[block.start..block.end];
    let newline = if raw.contains("\r\n") || buffer.text().contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let (mut rows, separators, _, _) = parse_table_model(buffer.text(), block, None)?;
    let (r_min, r_max) = (r1.min(r2), r1.max(r2).min(rows.len().saturating_sub(1)));
    let cols = rows.first().map_or(1, Vec::len).max(1);
    let (c_min, c_max) = (c1.min(c2), c1.max(c2).min(cols.saturating_sub(1)));
    for row in &mut rows[r_min..=r_max] {
        for cell in &mut row[c_min..=c_max] {
            cell.clear();
        }
    }
    let value = serialize(&rows, &separators, newline);
    buffer.replace_range_select(block.start..block.end, &value, 0..0);
    cell_offset(buffer.text(), block.start, r_min, c_min)
}

/// 提取跨单元格矩形选区的 `(TSV 纯文本, Markdown 管道子表)`，供 `Ctrl+C` 剪贴板复制使用。
pub fn subtable_copy_payload(
    text: &str,
    table_start: usize,
    ((r1, c1), (r2, c2)): ((usize, usize), (usize, usize)),
) -> Option<(String, String)> {
    let parsed = super::document::parse_ranged(text);
    let block = parsed.blocks.iter().find(|b| {
        b.start == table_start && matches!(b.block, super::document::Block::Table { .. })
    })?;
    let (rows, separators, _, _) = parse_table_model(text, block, None)?;
    if rows.is_empty() {
        return None;
    }
    let (r_min, r_max) = (r1.min(r2), r1.max(r2).min(rows.len() - 1));
    let cols = rows[0].len().max(1);
    let (c_min, c_max) = (c1.min(c2), c1.max(c2).min(cols - 1));
    let mut tsv_rows = Vec::with_capacity(r_max - r_min + 1);
    let mut md_rows = Vec::with_capacity(r_max - r_min + 1);
    for row in &rows[r_min..=r_max] {
        let slice = &row[c_min..=c_max];
        let tsv_line = slice
            .iter()
            .map(|cell| {
                decode(cell)
                    .replace("\\|", "|")
                    .replace(['\r', '\n'], " ")
                    .replace('\t', " ")
            })
            .collect::<Vec<_>>()
            .join("\t");
        tsv_rows.push(tsv_line);
        md_rows.push(slice.to_vec());
    }
    let sub_seps = separators[c_min..=c_max].to_vec();
    let md = serialize(&md_rows, &sub_seps, "\n");
    Some((tsv_rows.join("\n"), md))
}

/// 将 HTML `<table>` 转为标准 Markdown 管道表格并写入第 `(row, col)` 格的新文本（单步可撤销）。
pub fn set_html_table_cell(
    buffer: &mut super::editor::TextBuffer,
    table_start: usize,
    row: usize,
    col: usize,
    new_text: &str,
) -> Option<usize> {
    let parsed = super::document::parse_ranged(buffer.text());
    let block = parsed.blocks.iter().find(|b| {
        b.start == table_start && matches!(b.block, super::document::Block::Table { .. })
    })?;
    let raw = &buffer.text()[block.start..block.end];
    let newline = if raw.contains("\r\n") || buffer.text().contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let (mut rows, separators, _, _) = parse_table_model(buffer.text(), block, None)?;
    let cell = rows.get_mut(row)?.get_mut(col)?;
    *cell = encode(new_text);
    let value = serialize(&rows, &separators, newline);
    buffer.replace_range_select(block.start..block.end, &value, 0..0);
    cell_offset(buffer.text(), block.start, row, col)
}

/// 表格中 `at` 所在单元格的 (表格起点, 行, 列)；行号不含分隔行，表头为 0。
fn cell_position(text: &str, at: usize) -> Option<(usize, usize, usize)> {
    let parsed = super::document::parse_ranged(text);
    let block = parsed.blocks.iter().find(|b| {
        b.start <= at && at <= b.end && matches!(b.block, super::document::Block::Table { .. })
    })?;
    let (_, _, row, col) = parse_table_model(text, block, Some(at))?;
    Some((block.start, row, col))
}

/// 第 `row` 行第 `col` 列单元格内容的起点。
fn cell_offset(text: &str, table_start: usize, row: usize, col: usize) -> Option<usize> {
    let tail = text.get(table_start..)?;
    if is_html_table_raw(tail) {
        let parsed = super::document::parse_ranged(text);
        let block = parsed.blocks.iter().find(|b| b.start == table_start)?;
        let raw = text.get(block.start..block.end)?;
        let (rows, _) = super::document::parse_html_table_cells(raw)?;
        let r = rows.get(row)?;
        let c = r.get(col.min(r.len().saturating_sub(1)))?;
        return Some(block.start + c.range.start);
    }
    let line_index = if row == 0 { 0 } else { row + 1 };
    let mut offset = table_start;
    for (i, line) in tail.split_inclusive('\n').enumerate() {
        if i == line_index {
            let cells = ranges(line, offset);
            return cells
                .get(col.min(cells.len().saturating_sub(1)))
                .map(|r| r.start);
        }
        offset += line.len();
    }
    None
}

/// 在 `at` 所在行的上方或下方插入一行空白单元格，列数与对齐行保持不变。
/// 在表头上方插入时放到表头下方，表头不会被挤成正文。返回新行同一列单元格的起点。
pub fn insert_row(buffer: &mut super::editor::TextBuffer, at: usize, below: bool) -> Option<usize> {
    let (start, row, col) = cell_position(buffer.text(), at)?;
    let (action, new_row) = if below || row == 0 {
        (Action::RowAfter, row + 1)
    } else {
        (Action::RowBefore, row)
    };
    if !apply(buffer, at, action) {
        return None;
    }
    cell_offset(buffer.text(), start, new_row, col)
}

pub fn insert(buffer: &mut super::editor::TextBuffer, rows: usize, cols: usize) {
    let row = vec![String::new(); cols.clamp(1, 10)];
    let mut data = vec![row; rows.clamp(1, 10)];
    for (col, value) in data[0].iter_mut().enumerate() {
        *value = mochi_i18n::message(
            "surfaces.table.column",
            &[("number", (col + 1).to_string())],
        );
    }
    let newline = if buffer.text().contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let table = serialize(&data, &vec!["---".into(); cols.clamp(1, 10)], newline);
    super::format::insert_block(buffer, &table);
}

fn serialize(rows: &[Vec<String>], separators: &[String], newline: &str) -> String {
    let render = |row: &[String]| format!("| {} |", row.join(" | "));
    let mut lines = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        lines.push(render(row));
        if i == 0 {
            lines.push(render(separators));
        }
    }
    lines.join(newline)
}

pub fn apply(buffer: &mut super::editor::TextBuffer, at: usize, action: Action) -> bool {
    let parsed = super::document::parse_ranged(buffer.text());
    let Some(block) = parsed.blocks.iter().find(|b| {
        b.start <= at && at <= b.end && matches!(b.block, super::document::Block::Table { .. })
    }) else {
        return false;
    };
    let raw = &buffer.text()[block.start..block.end];
    let newline = if raw.contains("\r\n") || buffer.text().contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    if action == Action::ParagraphBefore {
        let meta_start =
            mochi_core::table_style::attached_metadata_range(buffer.text(), block.start).start;
        let at = super::block_markers::standalone_marker_before(buffer.text(), meta_start)
            .map(|marker| marker.start)
            .unwrap_or(meta_start);
        buffer.replace_range_select(at..at, newline, 0..0);
        return true;
    }
    if action == Action::ParagraphAfter {
        super::rich::enter_after_table(buffer, block.end);
        return true;
    }
    let Some((mut rows, mut separators, row, col)) =
        parse_table_model(buffer.text(), block, Some(at))
    else {
        return false;
    };
    let cols = rows.first().map_or(1, Vec::len).max(1);
    match action {
        Action::RowBefore | Action::RowAfter => {
            let insert_at = if action == Action::RowBefore && row == 0 {
                1
            } else {
                row + usize::from(action == Action::RowAfter)
            };
            rows.insert(insert_at.min(rows.len()), vec![String::new(); cols]);
        }
        Action::DeleteRow => {
            if row < rows.len() {
                rows.remove(row);
            }
        }
        Action::ColumnBefore | Action::ColumnAfter => {
            let col = (col + usize::from(action == Action::ColumnAfter)).min(cols);
            for cells in &mut rows {
                cells.insert(col, String::new());
            }
            separators.insert(col, "---".into());
        }
        Action::DeleteColumn => {
            if col < cols {
                for cells in &mut rows {
                    cells.remove(col);
                }
                separators.remove(col);
            }
        }
        Action::DeleteTable => rows.clear(),
        Action::ParagraphBefore | Action::ParagraphAfter => unreachable!(),
    }
    let value = if rows.is_empty() || rows[0].is_empty() {
        String::new()
    } else {
        serialize(&rows, &separators, newline)
    };
    let replace_start = if value.is_empty() {
        mochi_core::table_style::attached_metadata_range(buffer.text(), block.start).start
    } else {
        block.start
    };
    buffer.replace_range_select(replace_start..block.end, &value, 0..0);
    true
}

/// 更新指定表格的框线样式元数据，保留未来版本的未知扩展属性与原换行风格（单步可撤销）。
pub fn update_borders(
    buffer: &mut super::editor::TextBuffer,
    table_start: usize,
    borders: mochi_core::table_style::TableBorders,
) -> bool {
    let parsed = super::document::parse_ranged(buffer.text());
    let Some(block) = parsed.blocks.iter().find(|b| {
        b.start <= table_start
            && table_start <= b.end
            && matches!(b.block, super::document::Block::Table { .. })
    }) else {
        return false;
    };
    let (range, mut meta) = mochi_core::table_style::metadata_before(buffer.text(), block.start);
    if meta.borders == borders && (!range.is_empty() || meta.is_default()) {
        return true;
    }
    let newline = if buffer.text().contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    meta.borders = borders;
    let replacement = meta.format_comment(newline);
    let caret = replacement.len();
    buffer.replace_range_select(range, &replacement, caret..caret);
    true
}
impl Editing {
    pub fn normalized_multi_range(&self) -> Option<((usize, usize), (usize, usize))> {
        let ((r1, c1), (r2, c2)) = self.multi_range?;
        Some(((r1.min(r2), c1.min(c2)), (r1.max(r2), c1.max(c2))))
    }
    fn unclipped_bounds(&self) -> (f32, f32) {
        let raw_w = self.cell.unclipped_rect.width();
        if raw_w <= 0.0 {
            return (self.cell.rect.left, self.cell.rect.width());
        }
        if let Some((clip_l, clip_r)) = self.cell.clip_bounds {
            if self.cell.rect.width() > 0.0 {
                if self.cell.rect.left > clip_l + 0.5 {
                    return (self.cell.rect.left, raw_w);
                }
                if self.cell.rect.right < clip_r - 0.5 {
                    return (self.cell.rect.right - raw_w, raw_w);
                }
            }
        } else if (self.cell.rect.width() - raw_w).abs() < 0.5 {
            return (self.cell.rect.left, raw_w);
        }
        (self.cell.unclipped_rect.left, raw_w)
    }
    fn origin(&self) -> (f32, f32) {
        let padding = super::editor_preferences::current().table_padding;
        let (left, _) = self.unclipped_bounds();
        (left + padding + 4.0, self.cell.rect.top + padding)
    }
    fn layout(&self) -> super::live::LiveLayout {
        let shown = self.field.buffer.display_text().0;
        let (_, cell_w) = self.unclipped_bounds();
        let pad = super::editor_preferences::current().table_padding;
        let width = (cell_w - (pad + 4.0) * 2.0).max(1.0);
        let mut layout = super::live::inline_cell_layout_with_references(
            &shown,
            width,
            super::draw::TextStyle::Table,
            self.cell.header,
            &self.cell.references,
        );
        for line in &mut layout.layout.lines {
            let line_width = super::text::measure_runs(&line.runs, line.style);
            line.x = match self.cell.align {
                super::draw::Align::Center => ((width - line_width) / 2.0).max(0.0),
                super::draw::Align::Trailing => (width - line_width).max(0.0),
                super::draw::Align::Leading => 0.0,
            };
        }
        layout
    }
    pub fn can_move_vertical_in_cell(&self, up: bool) -> bool {
        let layout = self.layout();
        let Some((line_idx, _)) = layout.locate(self.field.buffer.cursor()) else {
            return false;
        };
        if up {
            line_idx > 0
        } else {
            line_idx + 1 < layout.layout.lines.len()
        }
    }
    pub fn click(&mut self, x: f32, y: f32, extend: bool) {
        self.field.buffer.cancel_composition();
        if !extend {
            self.multi_range = None;
            self.multi_rects.clear();
        }
        let origin = self.origin();
        let layout = self.layout();
        if let Some(at) = layout.hit(self.field.text(), x - origin.0, y - origin.1) {
            self.field.buffer.set_cursor(at, extend);
        }
    }
    pub fn key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        let layout = self.layout();
        let b = &mut self.field.buffer;
        match key {
            0x5a | 0x59 if ctrl => {
                if key == 0x59 || shift {
                    b.redo();
                } else {
                    b.undo();
                }
            }
            0x25 | 0x27 => {
                if !shift {
                    self.multi_range = None;
                    self.multi_rects.clear();
                }
                layout.move_horizontal(b, key == 0x27, shift);
            }
            0x24 | 0x23 => {
                self.multi_range = None;
                self.multi_rects.clear();
                let (a, z) = layout.line_bounds(b.cursor());
                b.set_cursor(if key == 0x24 { a } else { z }, shift);
            }
            8 | 0x2e => super::rich::delete(b, key == 8, &layout.parsed),
            0x26 | 0x28 => {
                if !shift {
                    self.multi_range = None;
                    self.multi_rects.clear();
                }
                let x = layout
                    .locate(b.cursor())
                    .map(|(line_idx, local_x)| {
                        layout.layout.lines.get(line_idx).map_or(0.0, |line| line.x) + local_x
                    })
                    .unwrap_or(0.0);
                let at =
                    layout.move_vertical(b.text(), b.cursor(), if key == 0x26 { -1 } else { 1 }, x);
                b.set_cursor(at, shift);
            }
            0x41 if ctrl => {
                let full_cell_selected = b.selection() == (0, b.text().len());
                if self.multi_range.is_none() && !full_cell_selected {
                    b.select_all();
                } else {
                    b.select_all();
                    let rows = self.table_dims.0.max(1);
                    let cols = self.table_dims.1.max(1);
                    self.multi_range = Some(((0, 0), (rows - 1, cols - 1)));
                }
            }
            _ => {
                return !matches!(
                    self.field.key(key, shift, ctrl),
                    super::widgets::FieldKey::Ignored
                )
            }
        }
        true
    }
    pub fn selected_text(&self) -> String {
        self.layout().selected_text(&self.field.buffer)
    }
    pub fn caret(&self) -> Option<Rect> {
        if self.multi_range.is_some() {
            return None;
        }
        let r = self.layout().caret(self.field.buffer.display_cursor())?;
        let (x, y) = self.origin();
        let caret = Rect::new(x + r.left, y + r.top, x + r.right, y + r.bottom);
        if let Some((clip_l, clip_r)) = self.cell.clip_bounds {
            if caret.right <= clip_l || caret.left >= clip_r {
                return None;
            }
        }
        Some(caret)
    }
    pub fn paint(
        &self,
        list: &mut super::draw::DrawList,
        focused: bool,
        p: &super::theme::Palette,
    ) {
        let rect = self.cell.rect;
        let (x, y) = self.origin();
        let layout = self.layout();
        let prefs = super::editor_preferences::current();
        let live_bottom = (y + layout.layout.height + prefs.table_padding).max(rect.bottom);
        let (clip_left, clip_right) = if let Some((cl, cr)) = self.cell.clip_bounds {
            (rect.left.clamp(cl, cr), rect.right.clamp(cl, cr))
        } else {
            (rect.left, rect.right)
        };
        let live_rect = Rect::new(clip_left, rect.top, clip_right, live_bottom);
        if live_rect.width() > 0.5 {
            list.push_clip(live_rect);
            // 普通点击进入编辑时不画强调色选中框：底色与单元格原样一致，
            // 表格边框保持可见，焦点由插入符表示。
            let fill = if self.cell.header {
                prefs
                    .table_header_background_color
                    .unwrap_or(p.surface_muted)
            } else {
                p.area_main_default
            };
            let border = prefs.table_border;
            let (raw_left, _) = self.unclipped_bounds();
            let fill_left = (raw_left + border).max(live_rect.left);
            if live_rect.right > fill_left {
                list.rect(
                    Rect::new(
                        fill_left,
                        live_rect.top + border,
                        live_rect.right,
                        live_rect.bottom,
                    ),
                    fill,
                );
            }
            if live_bottom > rect.bottom + 0.5 {
                list.rounded_border(live_rect, 0.0, p.border);
            }
            let (_, cell_w) = self.unclipped_bounds();
            let area = Rect::new(
                x - prefs.padding_left,
                y,
                (raw_left + cell_w).max(live_rect.right),
                live_rect.bottom,
            );
            super::document::paint_in(list, area, &layout.layout, 0.0, None, p);
            let single_overlay = focused && self.multi_range.is_none();
            super::live::paint_overlay(
                list,
                area,
                &layout,
                &self.field.buffer,
                0.0,
                single_overlay,
                single_overlay,
                p,
            );
            list.pop_clip();
        }
        if self.multi_range.is_some() && !self.multi_rects.is_empty() {
            let clip = self.cell.clip_bounds;
            let visible_rects: Vec<Rect> = self
                .multi_rects
                .iter()
                .copied()
                .map(|r| {
                    if let Some((cl, cr)) = clip {
                        Rect::new(r.left.clamp(cl, cr), r.top, r.right.clamp(cl, cr), r.bottom)
                    } else {
                        r
                    }
                })
                .filter(|r| r.width() > 0.5 && r.height() > 0.5)
                .collect();
            if let Some(&first_r) = visible_rects.first() {
                let mut union = first_r;
                for &cell_rect in &visible_rects {
                    list.rect_alpha(cell_rect, p.accent, 0.14);
                    union = Rect::new(
                        union.left.min(cell_rect.left),
                        union.top.min(cell_rect.top),
                        union.right.max(cell_rect.right),
                        union.bottom.max(cell_rect.bottom),
                    );
                }
                list.rounded_border(union, 2.0, p.accent);
            }
        }
    }
}
pub fn ranges(line: &str, offset: usize) -> Vec<Range<usize>> {
    let line = line.trim_end_matches(['\r', '\n']);
    super::document::table_cell_ranges(line)
        .into_iter()
        .map(|range| offset + range.start..offset + range.end)
        .collect()
}
pub fn encode(value: &str) -> String {
    let mut out = String::new();
    let mut slashes = 0;
    for ch in value.chars() {
        if ch == '\n' {
            out.push_str("<br>");
            slashes = 0;
            continue;
        }
        if ch == '\r' {
            continue;
        }
        if ch == '|' && slashes % 2 == 0 {
            out.push('\\');
        }
        out.push(ch);
        if ch == '\\' {
            slashes += 1
        } else {
            slashes = 0
        }
    }
    out
}

/// 将管道表格单元格中的 `<br>` / `<br/>` / `<br />`（非行内代码区间）解码为 `\n`，
/// 使单元格多行排版与二次点击编辑保持可见换行一致。
pub fn decode(value: &str) -> String {
    if !value.as_bytes().contains(&b'<') {
        return value.to_owned();
    }
    let bytes = value.as_bytes();
    let code_spans = super::document::inline_code_spans(value);
    let comment_spans = super::document::inline_comment_spans(value);
    let mut code_index = 0;
    let mut comment_index = 0;
    let mut out = String::with_capacity(value.len());
    let mut i = 0usize;
    while i < bytes.len() {
        while code_spans.get(code_index).is_some_and(|span| i >= span.end) {
            code_index += 1;
        }
        let in_code = code_spans
            .get(code_index)
            .is_some_and(|span| span.start <= i && i < span.end);
        while comment_spans
            .get(comment_index)
            .is_some_and(|span| i >= span.end)
        {
            comment_index += 1;
        }
        let in_comment = comment_spans
            .get(comment_index)
            .is_some_and(|span| span.start <= i && i < span.end);
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let ch = value[i + 1..].chars().next().unwrap();
            out.push('\\');
            out.push(ch);
            i += 1 + ch.len_utf8();
            continue;
        }
        if !in_code
            && !in_comment
            && bytes[i] == b'<'
            && value
                .get(i..i + 3)
                .is_some_and(|p| p.eq_ignore_ascii_case("<br"))
        {
            if let Some(close_rel) = value[i + 3..].find('>') {
                let mid = value[i + 3..i + 3 + close_rel].trim();
                if mid.is_empty() || mid == "/" {
                    out.push('\n');
                    i += 3 + close_rel + 1;
                    continue;
                }
            }
        }
        let ch = value[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blank_rows_keep_columns_alignment_and_point_at_the_same_column() {
        for newline in [
            "
", "
",
        ] {
            let source =
                format!("| 甲 | 乙 |{newline}| :--- | ---: |{newline}| a | b |{newline}| c | d |");
            let new_row = |text: &str, offset: usize| {
                let line_start = text[..offset].rfind('\n').map_or(0, |i| i + 1);
                let line_end = text[offset..].find('\n').map_or(text.len(), |i| offset + i);
                text[line_start..line_end].trim_end_matches('\r').to_owned()
            };
            // Below the first body row, pointing at the second column.
            let mut buffer = super::super::editor::TextBuffer::new(&source);
            let at = source.find('b').unwrap();
            let cell = insert_row(&mut buffer, at, true).unwrap();
            let text = buffer.text().to_owned();
            assert!(text.contains(":---") && text.contains("---:"));
            let row = new_row(&text, cell);
            assert_eq!(row.matches('|').count(), 3, "{row}");
            assert!(row.trim_matches(['|', ' ']).is_empty());
            assert!(text.find("| a |").unwrap() < cell && cell < text.find("| c |").unwrap());
            let line_start = text[..cell].rfind('\n').map_or(0, |i| i + 1);
            assert_eq!(
                text[line_start..cell].matches('|').count(),
                2,
                "second column"
            );
            // Above a body row.
            let mut buffer = super::super::editor::TextBuffer::new(&source);
            let cell = insert_row(&mut buffer, source.find('c').unwrap(), false).unwrap();
            let text = buffer.text().to_owned();
            assert!(text.find("| a |").unwrap() < cell && cell < text.find("| c |").unwrap());
            // Above the header keeps the header in place.
            let mut buffer = super::super::editor::TextBuffer::new(&source);
            let cell = insert_row(&mut buffer, source.find('甲').unwrap(), false).unwrap();
            let text = buffer.text().to_owned();
            assert!(text.starts_with("| 甲 |"));
            assert!(cell > text.find(":---").unwrap() && cell < text.find("| a |").unwrap());
            assert!(buffer.undo());
            assert_eq!(buffer.text(), source);
        }
    }
    #[test]
    fn paragraph_above_table_keeps_identity_and_caret_outside_cells() {
        for newline in ["\n", "\r\n"] {
            let marker = "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->";
            let source = format!("前文{newline}{marker}{newline}| 表头 |{newline}| --- |{newline}| 😀 |{newline}后文");
            let at = source.find("😀").unwrap();
            let insert_at = source.find(marker).unwrap();
            let mut buffer = super::super::editor::TextBuffer::new(&source);
            assert!(apply(&mut buffer, at, Action::ParagraphBefore));
            assert_eq!(
                buffer.text(),
                format!("{}{newline}{}", &source[..insert_at], &source[insert_at..])
            );
            assert_eq!(buffer.cursor(), insert_at);
            assert!(buffer.undo());
            assert_eq!(buffer.text(), source);
        }
    }
    #[test]
    fn structural_actions_preserve_surroundings_cells_alignment_and_undo() {
        for newline in ["\n", "\r\n"] {
            let source = format!("# 前文{newline}{newline}| 甲 | 乙 |{newline}| :--- | ---: |{newline}| 中\\|文 | **粗体** |{newline}{newline}后文");
            let at = source.find("**粗体**").unwrap();
            for (_, action) in ACTIONS {
                let mut buffer = super::super::editor::TextBuffer::new(&source);
                assert!(apply(&mut buffer, at, *action));
                assert!(buffer
                    .text()
                    .starts_with(&format!("# 前文{newline}{newline}")));
                assert!(buffer.text().ends_with(&format!("{newline}{newline}后文")));
                if matches!(
                    action,
                    Action::RowBefore
                        | Action::RowAfter
                        | Action::ColumnBefore
                        | Action::ColumnAfter
                ) {
                    assert!(buffer.text().contains("中\\|文"));
                    assert!(buffer.text().contains("**粗体**"));
                    assert!(buffer.text().contains(":---") && buffer.text().contains("---:"));
                }
                assert!(buffer.undo());
                assert_eq!(buffer.text(), source);
            }
        }
    }
    #[test]
    fn picker_dimensions_create_the_requested_table() {
        for (rows, cols) in [(1, 1), (3, 3), (10, 10)] {
            let mut buffer = super::super::editor::TextBuffer::new("");
            insert(&mut buffer, rows, cols);
            let parsed = super::super::document::parse_ranged(buffer.text());
            let super::super::document::Block::Table { rows: cells, .. } = &parsed.blocks[0].block
            else {
                panic!("table missing")
            };
            assert_eq!(cells.len(), rows);
            assert!(cells.iter().all(|r| r.len() == cols));
            buffer.undo();
            assert_eq!(buffer.text(), "");
        }
    }
    #[test]
    fn cell_editing_uses_visible_text_and_keeps_markdown_pairs() {
        let mut field = TextField::new("");
        field.set_text("**中文**");
        field.buffer.set_cursor(2, false);
        let mut edit = Editing {
            path: PathBuf::from("test.md"),
            cell: Cell {
                range: 0..10,
                rect: Rect::new(0.0, 0.0, 200.0, 45.0),
                unclipped_rect: Rect::new(0.0, 0.0, 200.0, 45.0),
                clip_bounds: None,
                header: false,
                align: crate::ui::draw::Align::Leading,
                references: Default::default(),
                html_content: None,
            },
            original: field.text().into(),
            initial: field.text().into(),
            field,
            multi_range: None,
            multi_rects: Vec::new(),
            table_dims: (1, 1),
        };
        edit.key(0x27, true, false);
        assert_eq!(edit.selected_text(), "中");
        assert!(edit.caret().is_some());
        edit.key(8, false, false);
        assert_eq!(edit.field.text(), "**文**");
        edit.field.buffer.undo();
        assert_eq!(edit.field.text(), "**中文**");
    }

    #[test]
    fn aligned_cell_editor_uses_the_same_text_origin_for_paint_and_hits() {
        let text = "value";
        let mut field = TextField::new("");
        field.set_text(text);
        let edit = Editing {
            path: PathBuf::from("test.md"),
            cell: Cell {
                range: 0..text.len(),
                rect: Rect::new(0.0, 0.0, 220.0, 45.0),
                unclipped_rect: Rect::new(0.0, 0.0, 220.0, 45.0),
                clip_bounds: None,
                header: false,
                align: crate::ui::draw::Align::Trailing,
                references: Default::default(),
                html_content: None,
            },
            original: text.into(),
            initial: text.into(),
            field,
            multi_range: None,
            multi_rects: Vec::new(),
            table_dims: (1, 1),
        };
        let layout = edit.layout();
        let line = &layout.layout.lines[0];
        assert!(line.x > 0.0);
        let y = line.y + line.height / 2.0;
        assert_eq!(layout.hit(text, 0.0, y), Some(0));
        assert_eq!(layout.hit(text, line.x + 100.0, y), Some(text.len()));
    }

    #[test]
    fn clicking_a_lower_wrapped_line_places_the_cursor_on_that_line() {
        let text = "alpha beta gamma delta epsilon zeta eta theta";
        let mut field = TextField::new("");
        field.set_text(text);
        let mut edit = Editing {
            path: PathBuf::from("test.md"),
            cell: Cell {
                range: 0..text.len(),
                rect: Rect::new(0.0, 0.0, 112.0, 100.0),
                unclipped_rect: Rect::new(0.0, 0.0, 112.0, 100.0),
                clip_bounds: None,
                header: false,
                align: crate::ui::draw::Align::Leading,
                references: Default::default(),
                html_content: None,
            },
            original: text.into(),
            initial: text.into(),
            field,
            multi_range: None,
            multi_rects: Vec::new(),
            table_dims: (1, 1),
        };
        let layout = edit.layout();
        assert!(layout.layout.lines.len() >= 2, "test text should wrap");
        let line = &layout.layout.lines[1];
        let click_y = edit.origin().1 + line.y + line.height / 2.0;

        edit.click(edit.origin().0 + 2.0, click_y, false);

        let (cursor_line, _) = edit
            .layout()
            .locate(edit.field.buffer.display_cursor())
            .expect("clicked cursor should have a layout position");
        assert_eq!(cursor_line, 1);
    }

    #[test]
    fn caret_and_painted_lines_fit_a_grown_cell() {
        let text = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda";
        let mut field = TextField::new("");
        field.set_text(text);
        field.buffer.set_cursor(text.len(), false);
        let mut edit = Editing {
            path: PathBuf::from("test.md"),
            cell: Cell {
                range: 0..text.len(),
                rect: Rect::new(0.0, 0.0, 112.0, 45.0),
                unclipped_rect: Rect::new(0.0, 0.0, 112.0, 45.0),
                clip_bounds: None,
                header: false,
                align: crate::ui::draw::Align::Leading,
                references: Default::default(),
                html_content: None,
            },
            original: text.into(),
            initial: text.into(),
            field,
            multi_range: None,
            multi_rects: Vec::new(),
            table_dims: (1, 1),
        };
        let layout = edit.layout();
        assert!(layout.layout.lines.len() > 1, "test text should wrap");
        let padding = super::super::editor_preferences::current().table_padding;
        let grown_height = layout.layout.height + padding * 2.0 + 1.0;
        edit.cell.rect.bottom = edit.cell.rect.top + grown_height;

        let caret = edit.caret().expect("end cursor should have a caret");
        assert!(caret.bottom <= edit.cell.rect.bottom);
        assert!(caret.top >= edit.cell.rect.top);

        let mut list = super::super::draw::DrawList::new();
        let palette = super::super::theme::tokens().palette(false);
        edit.paint(&mut list, true, palette);
        assert_eq!(list.finish(), Ok(()));
        let painted = list
            .cmds()
            .iter()
            .filter_map(|cmd| match cmd {
                super::super::draw::DrawCmd::Text { rect, .. } => Some(*rect),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(painted.len() >= layout.layout.lines.len());
        assert!(painted
            .iter()
            .all(|rect| rect.top >= edit.cell.rect.top && rect.bottom <= edit.cell.rect.bottom));
        assert!(list
            .caret_rect()
            .is_some_and(|caret| caret.bottom <= edit.cell.rect.bottom));
    }
    #[test]
    fn chinese_escaped_pipes_and_crlf_keep_exact_ranges() {
        let s = "  | 中文 | a\\|b | 尾巴 |\r\n";
        let r = ranges(s, 0);
        assert_eq!(
            r.iter().map(|r| &s[r.clone()]).collect::<Vec<_>>(),
            ["中文", "a\\|b", "尾巴"]
        );
        let mut next = s.to_owned();
        next.replace_range(r[1].clone(), &encode("新|值"));
        assert_eq!(next, "  | 中文 | 新\\|值 | 尾巴 |\r\n");
    }
    #[test]
    fn encoding_does_not_double_escape_existing_pipe() {
        assert_eq!(encode("a\\|b"), "a\\|b");
        assert_eq!(encode("a\nb"), "a<br>b");
    }

    #[test]
    fn cell_ranges_and_row_edits_keep_code_pipes_and_separator_alignment() {
        let source = "| Head | Value |\n| :--- | ---: |\n| `x|y` | 2 |";
        let code_pipe = source.find("x|y").unwrap() + 1;
        let position = grid_position(source, code_pipe).expect("pipe belongs to first cell");
        assert_eq!((position.row, position.col), (1, 0));

        let mut buffer = super::super::editor::TextBuffer::new(source);
        assert!(apply(&mut buffer, code_pipe, Action::RowAfter));
        assert!(apply(&mut buffer, code_pipe, Action::ColumnAfter));
        assert!(buffer.text().contains("| `x|y` |  | 2 |"));
        assert!(buffer.text().contains("| :--- | --- | ---: |"));

        let parsed = super::super::document::parse_ranged(buffer.text());
        let super::super::document::Block::Table {
            rows, alignments, ..
        } = &parsed.blocks[0].block
        else {
            panic!("table structure must survive structural edits")
        };
        assert_eq!(
            rows[1],
            vec!["`x|y`".to_owned(), String::new(), "2".to_owned()]
        );
        assert_eq!(
            alignments,
            &[
                crate::ui::draw::Align::Leading,
                crate::ui::draw::Align::Leading,
                crate::ui::draw::Align::Trailing,
            ]
        );
    }

    #[test]
    fn br_decoding_uses_matched_code_spans() {
        assert_eq!(decode("a<br>b"), "a\nb");
        assert_eq!(decode("`<br>`"), "`<br>`");
        assert_eq!(decode("<!--<br>-->"), "<!--<br>-->");
        assert_eq!(decode("`unterminated<br>"), "`unterminated\n");
        assert_eq!(decode(r"\`<br>"), "\\`\n");
    }

    #[test]
    fn html_table_row_and_column_additions_convert_cleanly_to_pipe_markdown() {
        let html =
            "<table><tr><th>姓名</th><th>得分</th></tr><tr><td>甲|乙</td><td>95</td></tr></table>";
        let mut buffer = super::super::editor::TextBuffer::new(html);
        let row_offset = append_row_at_table(&mut buffer, 0).expect("append row on HTML table");
        assert!(!buffer.text().contains("<table"));
        assert!(buffer.text().contains("甲\\|乙"));
        let parsed = super::super::document::parse_ranged(buffer.text());
        let super::super::document::Block::Table { rows, .. } = &parsed.blocks[0].block else {
            panic!("expected converted Markdown table");
        };
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| r.len() == 2));
        assert!(row_offset <= buffer.text().len());

        let col_offset = append_column_at_table(&mut buffer, 0).expect("append col on table");
        let parsed = super::super::document::parse_ranged(buffer.text());
        let super::super::document::Block::Table { rows, .. } = &parsed.blocks[0].block else {
            panic!("expected 3-col Markdown table");
        };
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| r.len() == 3));
        assert!(col_offset <= buffer.text().len());

        assert!(buffer.undo());
        assert!(buffer.undo());
        assert_eq!(buffer.text(), html);
    }

    #[test]
    fn multi_cell_range_ctrl_a_copy_payload_and_clear_keep_structure_intact() {
        let md = "| A | B | C |\n| :--- | :---: | ---: |\n| 1 | 2\\|x | 3 |\n| 4 | 5 | 6 |";
        let mut buffer = super::super::editor::TextBuffer::new(md);

        let mut field = TextField::new("");
        field.set_text("1");
        let mut edit = Editing {
            path: PathBuf::from("test.md"),
            cell: Cell {
                range: 0..1,
                rect: Rect::new(0.0, 0.0, 100.0, 36.0),
                unclipped_rect: Rect::new(0.0, 0.0, 100.0, 36.0),
                clip_bounds: None,
                header: false,
                align: crate::ui::draw::Align::Leading,
                references: Default::default(),
                html_content: None,
            },
            original: "1".into(),
            initial: "1".into(),
            field,
            multi_range: None,
            multi_rects: Vec::new(),
            table_dims: (3, 3),
        };
        // First Ctrl+A selects current cell text; second Ctrl+A expands to full 3x3 table.
        assert!(edit.key(0x41, false, true));
        assert_eq!(edit.multi_range, None);
        assert_eq!(edit.field.buffer.selection(), (0, 1));
        assert!(edit.key(0x41, false, true));
        assert_eq!(edit.multi_range, Some(((0, 0), (2, 2))));

        let (tsv, pipe_md) =
            subtable_copy_payload(buffer.text(), 0, ((1, 0), (2, 1))).expect("subtable payload");
        assert_eq!(tsv, "1\t2|x\n4\t5");
        assert!(pipe_md.contains("| 1 | 2\\|x |"));
        assert!(pipe_md.contains("| :--- | :---: |"));

        clear_cell_range(&mut buffer, 0, ((1, 0), (2, 1))).expect("clear subtable");
        let parsed = super::super::document::parse_ranged(buffer.text());
        let super::super::document::Block::Table { rows, header, .. } = &parsed.blocks[0].block
        else {
            panic!("table structure must remain intact after clearing multi_range");
        };
        assert_eq!(rows.len(), 3);
        assert!(*header);
        assert!(buffer.text().contains("| A | B | C |"));
        assert!(buffer.text().contains("|  |  | 3 |"));
        assert!(buffer.text().contains("|  |  | 6 |"));

        assert!(buffer.undo());
        assert_eq!(buffer.text(), md);
    }

    #[test]
    fn scrolled_cell_and_multi_rects_clip_strictly_within_content_bounds() {
        let mut field = TextField::new("");
        field.set_text("wide cell");
        let edit = Editing {
            path: PathBuf::from("test.md"),
            cell: Cell {
                range: 0..9,
                rect: Rect::new(100.0, 40.0, 180.0, 76.0),
                unclipped_rect: Rect::new(40.0, 40.0, 180.0, 76.0),
                clip_bounds: Some((100.0, 300.0)),
                header: false,
                align: crate::ui::draw::Align::Leading,
                references: Default::default(),
                html_content: None,
            },
            original: "wide cell".into(),
            initial: "wide cell".into(),
            field,
            multi_range: Some(((0, 0), (0, 1))),
            multi_rects: vec![
                Rect::new(20.0, 40.0, 80.0, 76.0),
                Rect::new(80.0, 40.0, 340.0, 76.0),
            ],
            table_dims: (1, 2),
        };
        let mut list = super::super::draw::DrawList::new();
        let palette = super::super::theme::tokens().palette(false);
        edit.paint(&mut list, true, palette);
        assert_eq!(list.finish(), Ok(()));
        for cmd in list.cmds() {
            if let super::super::draw::DrawCmd::Rect { rect, .. } = cmd {
                assert!(
                    rect.left >= 100.0 && rect.right <= 300.0,
                    "rect leaked outside content bounds: {rect:?}"
                );
            }
        }
    }
}
