//! 多维表格轻量计算字段（CreatedTime / UpdatedTime / Formula）与列底统计。
use super::*;
use chrono::{Local, NaiveDate};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SummaryAggregation {
    #[default]
    None,
    Count,
    Sum,
    Avg,
    CompletionRate,
}

impl SummaryAggregation {
    pub fn next(self) -> Self {
        match self {
            Self::None => Self::Count,
            Self::Count => Self::Sum,
            Self::Sum => Self::Avg,
            Self::Avg => Self::CompletionRate,
            Self::CompletionRate => Self::None,
        }
    }
}

pub fn now_iso_minute() -> String {
    Local::now().format("%Y-%m-%dT%H:%M").to_string()
}

pub fn touch_record_created(record: &mut BaseRecord) {
    if !record.extra.contains_key("createdAt") {
        record
            .extra
            .insert("createdAt".into(), Value::String(now_iso_minute()));
    }
    if !record.extra.contains_key("updatedAt") {
        record
            .extra
            .insert("updatedAt".into(), Value::String(now_iso_minute()));
    }
}

pub fn touch_record_updated(record: &mut BaseRecord) {
    touch_record_created(record);
    record
        .extra
        .insert("updatedAt".into(), Value::String(now_iso_minute()));
}

pub fn resolved_cell_value(table: &BaseTable, record: &BaseRecord, field: &BaseField) -> CellValue {
    match field.field_type {
        FieldType::CreatedTime => record
            .extra
            .get("createdAt")
            .and_then(Value::as_str)
            .map(|s| Value::String(s.replace('T', " ")))
            .or_else(|| record.values.get(&field.id).cloned())
            .unwrap_or(Value::Null),
        FieldType::UpdatedTime => record
            .extra
            .get("updatedAt")
            .and_then(Value::as_str)
            .map(|s| Value::String(s.replace('T', " ")))
            .or_else(|| record.values.get(&field.id).cloned())
            .unwrap_or(Value::Null),
        FieldType::Formula => {
            let expr = field
                .formula
                .as_deref()
                .or_else(|| field.extra.get("formula").and_then(Value::as_str))
                .unwrap_or("");
            evaluate_formula(expr, table, record)
        }
        _ => record.values.get(&field.id).cloned().unwrap_or(Value::Null),
    }
}

pub fn compute_column_summary(
    table: &BaseTable,
    records: &[&BaseRecord],
    field: &BaseField,
    agg: SummaryAggregation,
) -> String {
    match agg {
        SummaryAggregation::None => String::new(),
        SummaryAggregation::Count => {
            let count = records
                .iter()
                .filter(|r| !is_cell_empty(&resolved_cell_value(table, r, field)))
                .count();
            format!("{count} 项")
        }
        SummaryAggregation::Sum => {
            let mut sum = 0.0;
            let mut any = false;
            for r in records {
                if let Some(n) = numeric_cell(&resolved_cell_value(table, r, field)) {
                    sum += n;
                    any = true;
                }
            }
            if any {
                format!("∑ {}", format_number(sum))
            } else {
                "∑ 0".into()
            }
        }
        SummaryAggregation::Avg => {
            let mut sum = 0.0;
            let mut count = 0usize;
            for r in records {
                if let Some(n) = numeric_cell(&resolved_cell_value(table, r, field)) {
                    sum += n;
                    count += 1;
                }
            }
            if count > 0 {
                format!("∅ {}", format_number(sum / count as f64))
            } else {
                "∅ -".into()
            }
        }
        SummaryAggregation::CompletionRate => {
            if records.is_empty() {
                return "✓ 0%".into();
            }
            let done = records
                .iter()
                .filter(|r| {
                    let v = resolved_cell_value(table, r, field);
                    match field.field_type {
                        FieldType::Checkbox => v.as_bool() == Some(true),
                        FieldType::Progress => v.as_f64().is_some_and(|n| n >= 100.0),
                        _ => !is_cell_empty(&v),
                    }
                })
                .count();
            let pct = (done as f64 * 100.0 / records.len() as f64).round() as i64;
            format!("✓ {pct}%")
        }
    }
}

fn numeric_cell(value: &CellValue) -> Option<f64> {
    if let Some(n) = value.as_f64() {
        return n.is_finite().then_some(n);
    }
    if let Some(b) = value.as_bool() {
        return Some(if b { 1.0 } else { 0.0 });
    }
    value
        .as_str()
        .and_then(|s| {
            s.trim()
                .strip_suffix('%')
                .unwrap_or(s.trim())
                .parse::<f64>()
                .ok()
        })
        .filter(|n| n.is_finite())
}

const MAX_FORMULA_DEPTH: usize = 64;
const MAX_SAFE_INT_F64: f64 = 9_007_199_254_740_992.0;

fn format_number(n: f64) -> String {
    if !n.is_finite() {
        return "#ERR".into();
    }
    if n.abs() <= MAX_SAFE_INT_F64 && (n - n.round()).abs() < 1e-6 {
        format!("{}", n.round() as i64)
    } else if n.abs() > MAX_SAFE_INT_F64 {
        format!("{n}")
    } else {
        format!("{n:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    }
}

pub fn evaluate_formula(expr: &str, table: &BaseTable, record: &BaseRecord) -> CellValue {
    let expr = expr.trim();
    if expr.is_empty() {
        return Value::Null;
    }
    let mut parser = FormulaParser {
        src: expr.as_bytes(),
        pos: 0,
        depth: 0,
        table,
        record,
    };
    match parser.parse_expr() {
        Ok(val) => {
            parser.skip_ws();
            if parser.pos < parser.src.len() {
                return Value::String("#ERR".into());
            }
            match val {
                FormulaVal::Num(n) if n.is_finite() => {
                    if n.abs() <= MAX_SAFE_INT_F64 && (n - n.round()).abs() < 1e-9 {
                        Value::Number(serde_json::Number::from(n.round() as i64))
                    } else {
                        let rounded = if n.abs() <= MAX_SAFE_INT_F64 / 100.0 {
                            (n * 100.0).round() / 100.0
                        } else {
                            n
                        };
                        serde_json::Number::from_f64(rounded)
                            .map(Value::Number)
                            .unwrap_or(Value::Null)
                    }
                }
                FormulaVal::Num(_) => Value::String("#ERR".into()),
                FormulaVal::Str(s) => Value::String(s),
            }
        }
        Err(_) => Value::String("#ERR".into()),
    }
}

#[derive(Debug, Clone)]
enum FormulaVal {
    Num(f64),
    Str(String),
}

impl FormulaVal {
    fn as_num(&self) -> Result<f64, ()> {
        match self {
            Self::Num(n) => Ok(*n),
            Self::Str(s) => s.trim().parse::<f64>().map_err(|_| ()),
        }
    }

    fn as_str(&self) -> String {
        match self {
            Self::Num(n) => format_number(*n),
            Self::Str(s) => s.clone(),
        }
    }
}

struct FormulaParser<'a> {
    src: &'a [u8],
    pos: usize,
    depth: usize,
    table: &'a BaseTable,
    record: &'a BaseRecord,
}

impl<'a> FormulaParser<'a> {
    fn enter_depth(&mut self) -> Result<(), ()> {
        if self.depth >= MAX_FORMULA_DEPTH {
            return Err(());
        }
        self.depth += 1;
        Ok(())
    }

    fn skip_ws(&mut self) {
        while self.pos < self.src.len() && self.src[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn parse_expr(&mut self) -> Result<FormulaVal, ()> {
        let mut left = self.parse_term()?;
        loop {
            self.skip_ws();
            if self.pos >= self.src.len() {
                break;
            }
            let op = self.src[self.pos];
            if op != b'+' && op != b'-' {
                break;
            }
            self.pos += 1;
            let right = self.parse_term()?;
            if op == b'+' {
                if let (Ok(a), Ok(b)) = (left.as_num(), right.as_num()) {
                    left = FormulaVal::Num(a + b);
                } else {
                    left = FormulaVal::Str(format!("{}{}", left.as_str(), right.as_str()));
                }
            } else {
                left = FormulaVal::Num(left.as_num()? - right.as_num()?);
            }
        }
        Ok(left)
    }

    fn parse_term(&mut self) -> Result<FormulaVal, ()> {
        let mut left = self.parse_unary()?;
        loop {
            self.skip_ws();
            if self.pos >= self.src.len() {
                break;
            }
            let op = self.src[self.pos];
            if op != b'*' && op != b'/' {
                break;
            }
            self.pos += 1;
            let right = self.parse_unary()?;
            let a = left.as_num()?;
            let b = right.as_num()?;
            if op == b'*' {
                left = FormulaVal::Num(a * b);
            } else {
                if b.abs() < f64::EPSILON {
                    return Err(());
                }
                left = FormulaVal::Num(a / b);
            }
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<FormulaVal, ()> {
        self.skip_ws();
        if self.pos < self.src.len() && self.src[self.pos] == b'-' {
            self.enter_depth()?;
            self.pos += 1;
            let res = self.parse_unary();
            self.depth -= 1;
            return Ok(FormulaVal::Num(-res?.as_num()?));
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<FormulaVal, ()> {
        self.skip_ws();
        if self.pos >= self.src.len() {
            return Err(());
        }
        match self.src[self.pos] {
            b'(' => {
                self.enter_depth()?;
                self.pos += 1;
                let res = self.parse_expr();
                self.depth -= 1;
                let v = res?;
                self.skip_ws();
                if self.pos < self.src.len() && self.src[self.pos] == b')' {
                    self.pos += 1;
                    Ok(v)
                } else {
                    Err(())
                }
            }
            b'{' => {
                self.pos += 1;
                let start = self.pos;
                while self.pos < self.src.len() && self.src[self.pos] != b'}' {
                    self.pos += 1;
                }
                if self.pos >= self.src.len() {
                    return Err(());
                }
                let name = std::str::from_utf8(&self.src[start..self.pos])
                    .map_err(|_| ())?
                    .trim();
                self.pos += 1;
                Ok(self.resolve_field(name))
            }
            b'"' | b'\'' => {
                let quote = self.src[self.pos];
                self.pos += 1;
                let start = self.pos;
                while self.pos < self.src.len() && self.src[self.pos] != quote {
                    self.pos += 1;
                }
                if self.pos >= self.src.len() {
                    return Err(());
                }
                let s = std::str::from_utf8(&self.src[start..self.pos])
                    .map_err(|_| ())?
                    .to_string();
                self.pos += 1;
                Ok(FormulaVal::Str(s))
            }
            b'0'..=b'9' | b'.' => {
                let start = self.pos;
                while self.pos < self.src.len()
                    && (self.src[self.pos].is_ascii_digit() || self.src[self.pos] == b'.')
                {
                    self.pos += 1;
                }
                let num = std::str::from_utf8(&self.src[start..self.pos])
                    .map_err(|_| ())?
                    .parse::<f64>()
                    .map_err(|_| ())?;
                Ok(FormulaVal::Num(num))
            }
            _ => {
                let start = self.pos;
                while self.pos < self.src.len()
                    && (self.src[self.pos].is_ascii_alphanumeric() || self.src[self.pos] == b'_')
                {
                    self.pos += 1;
                }
                let ident = std::str::from_utf8(&self.src[start..self.pos])
                    .map_err(|_| ())?
                    .to_uppercase();
                self.skip_ws();
                if self.pos < self.src.len() && self.src[self.pos] == b'(' {
                    self.enter_depth()?;
                    self.pos += 1;
                    let mut args = Vec::new();
                    self.skip_ws();
                    let parsed = (|| -> Result<(), ()> {
                        if self.pos < self.src.len() && self.src[self.pos] != b')' {
                            loop {
                                args.push(self.parse_expr()?);
                                self.skip_ws();
                                if self.pos < self.src.len() && self.src[self.pos] == b',' {
                                    self.pos += 1;
                                } else {
                                    break;
                                }
                            }
                        }
                        Ok(())
                    })();
                    self.depth -= 1;
                    parsed?;
                    if self.pos >= self.src.len() || self.src[self.pos] != b')' {
                        return Err(());
                    }
                    self.pos += 1;
                    self.eval_fn(&ident, &args)
                } else {
                    Err(())
                }
            }
        }
    }

    fn resolve_field(&self, name: &str) -> FormulaVal {
        let Some(field) = self
            .table
            .fields
            .iter()
            .find(|f| f.id == name || f.name == name)
        else {
            return FormulaVal::Num(0.0);
        };
        if field.field_type == FieldType::Formula {
            return FormulaVal::Num(0.0);
        }
        let val = resolved_cell_value(self.table, self.record, field);
        if let Some(n) = numeric_cell(&val) {
            FormulaVal::Num(n)
        } else {
            FormulaVal::Str(format_cell_value(field, &val))
        }
    }

    fn eval_fn(&self, name: &str, args: &[FormulaVal]) -> Result<FormulaVal, ()> {
        match name {
            "TODAY" => Ok(FormulaVal::Str(Local::now().format("%Y-%m-%d").to_string())),
            "NOW" => Ok(FormulaVal::Str(now_iso_minute())),
            "DATEDIFF" => {
                if args.len() != 2 {
                    return Err(());
                }
                let d1 = parse_date_prefix(&args[0].as_str()).ok_or(())?;
                let d2 = parse_date_prefix(&args[1].as_str()).ok_or(())?;
                Ok(FormulaVal::Num((d1 - d2).num_days() as f64))
            }
            "ROUND" => {
                if args.is_empty() {
                    return Err(());
                }
                Ok(FormulaVal::Num(args[0].as_num()?.round()))
            }
            _ => Err(()),
        }
    }
}

fn parse_date_prefix(s: &str) -> Option<NaiveDate> {
    let prefix: String = crate::text_util::truncate_chars(s.trim(), 10).to_owned();
    NaiveDate::parse_from_str(&prefix, "%Y-%m-%d").ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_arithmetic_and_datediff_formulas() {
        let mut table = create_base_table("测试");
        let price = create_base_field(FieldType::Number, "单价");
        let qty = create_base_field(FieldType::Number, "数量");
        let start = create_base_field(FieldType::Date, "开始");
        let end = create_base_field(FieldType::Date, "截止");
        let mut total = create_base_field(FieldType::Formula, "总价");
        total.formula = Some("{单价} * {数量} + 10".into());
        let mut days = create_base_field(FieldType::Formula, "工期");
        days.formula = Some("DATEDIFF({截止}, {开始})".into());

        let mut rec = BaseRecord {
            id: "r1".into(),
            ..Default::default()
        };
        rec.values.insert(price.id.clone(), serde_json::json!(12.5));
        rec.values.insert(qty.id.clone(), serde_json::json!(4));
        rec.values
            .insert(start.id.clone(), serde_json::json!("2026-11-01"));
        rec.values
            .insert(end.id.clone(), serde_json::json!("2026-11-15"));

        table
            .fields
            .extend([price, qty, start, end, total.clone(), days.clone()]);
        assert_eq!(
            resolved_cell_value(&table, &rec, &total),
            serde_json::json!(60)
        );
        assert_eq!(
            resolved_cell_value(&table, &rec, &days),
            serde_json::json!(14)
        );
    }

    #[test]
    fn formula_timestamps_and_calendar_gallery_views_serialize_and_parse_roundtrip() {
        let mut doc = create_base_document();
        let table = &mut doc.tables[0];
        let num = create_base_field(FieldType::Number, "预算");
        let num_id = num.id.clone();
        let mut formula = create_base_field(FieldType::Formula, "含税预算");
        formula.formula = Some("{预算} * 1.13".into());
        let created = create_base_field(FieldType::CreatedTime, "创建时间");
        let updated = create_base_field(FieldType::UpdatedTime, "更新时间");
        table.fields.extend([num, formula, created, updated]);

        let cal = create_base_view("排期日历", ViewType::Calendar);
        let gal = create_base_view("卡片画廊", ViewType::Gallery);
        table.views.extend([cal, gal]);

        let mut rec = BaseRecord {
            id: create_id("record"),
            ..Default::default()
        };
        rec.values.insert(num_id, serde_json::json!(100));
        touch_record_created(&mut rec);
        table.records.push(rec);

        let raw = serialize_base_document(&doc).expect("should serialize new field/view types");
        let parsed = parse_base_document(&raw).expect("should parse back cleanly");
        assert_eq!(parsed, doc);
        assert!(base_search_entries(&parsed).iter().any(|e| e.text == "113"));
    }

    #[test]
    fn formula_guards_recursion_depth_and_large_numbers() {
        let table = create_base_table("测试");
        let rec = BaseRecord {
            id: "r1".into(),
            ..Default::default()
        };
        let deep_parens = format!("{}1{}", "(".repeat(200), ")".repeat(200));
        assert_eq!(
            evaluate_formula(&deep_parens, &table, &rec),
            serde_json::json!("#ERR")
        );
        let deep_unary = format!("{}1", "-".repeat(200));
        assert_eq!(
            evaluate_formula(&deep_unary, &table, &rec),
            serde_json::json!("#ERR")
        );

        let huge = evaluate_formula("100000000000000000000", &table, &rec);
        assert_eq!(huge.as_f64(), Some(1e20));
        assert_ne!(huge.as_i64(), Some(i64::MAX));
        assert_ne!(format_number(1e20), i64::MAX.to_string());
    }
}
