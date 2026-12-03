//! 声明式交互组件的数学表达式求值器与数值格式化器。
//!
//! 仅做纯函数算术与金融/科学函数计算，无脚本虚拟机、无副作用、无死循环风险；
//! 公式在解析规格时预编译为 AST，滑块拖动时以 60fps 实时重算。

use std::collections::HashMap;

#[derive(Debug, Clone)]
pub enum Expr {
    Num(f64),
    Var(String),
    UnaryNeg(Box<Expr>),
    UnaryNot(Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Pow,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

impl Expr {
    pub fn parse(input: &str) -> Result<Self, String> {
        let mut p = Parser {
            src: input.trim().as_bytes(),
            full: input.trim(),
            pos: 0,
        };
        if p.src.is_empty() {
            return Err("empty expression".into());
        }
        let expr = p.parse_ternary()?;
        p.skip_ws();
        if p.pos < p.src.len() {
            return Err(format!("unexpected token at byte {}", p.pos));
        }
        Ok(expr)
    }

    pub fn eval(&self, vars: &HashMap<String, f64>) -> f64 {
        let raw = self.eval_inner(vars);
        if raw.is_finite() {
            raw
        } else {
            0.0
        }
    }

    fn eval_inner(&self, vars: &HashMap<String, f64>) -> f64 {
        match self {
            Self::Num(n) => *n,
            Self::Var(name) => match name.as_str() {
                "pi" | "PI" => std::f64::consts::PI,
                "e" | "E" => std::f64::consts::E,
                "true" => 1.0,
                "false" => 0.0,
                _ => vars.get(name).copied().unwrap_or(0.0),
            },
            Self::UnaryNeg(inner) => -inner.eval_inner(vars),
            Self::UnaryNot(inner) => {
                if inner.eval_inner(vars).abs() > 1e-12 {
                    0.0
                } else {
                    1.0
                }
            }
            Self::Binary(op, lhs, rhs) => {
                let a = lhs.eval_inner(vars);
                match op {
                    BinOp::And => {
                        return if a.abs() > 1e-12 && rhs.eval_inner(vars).abs() > 1e-12 {
                            1.0
                        } else {
                            0.0
                        };
                    }
                    BinOp::Or => {
                        return if a.abs() > 1e-12 || rhs.eval_inner(vars).abs() > 1e-12 {
                            1.0
                        } else {
                            0.0
                        };
                    }
                    _ => {}
                }
                let b = rhs.eval_inner(vars);
                match op {
                    BinOp::Add => a + b,
                    BinOp::Sub => a - b,
                    BinOp::Mul => a * b,
                    BinOp::Div => {
                        if b.abs() < 1e-15 {
                            0.0
                        } else {
                            a / b
                        }
                    }
                    BinOp::Rem => {
                        if b.abs() < 1e-15 {
                            0.0
                        } else {
                            a % b
                        }
                    }
                    BinOp::Pow => a.powf(b),
                    BinOp::Eq => f64::from((a - b).abs() <= 1e-9),
                    BinOp::Ne => f64::from((a - b).abs() > 1e-9),
                    BinOp::Lt => f64::from(a < b),
                    BinOp::Le => f64::from(a <= b + 1e-12),
                    BinOp::Gt => f64::from(a > b),
                    BinOp::Ge => f64::from(a + 1e-12 >= b),
                    BinOp::And | BinOp::Or => unreachable!(),
                }
            }
            Self::Ternary(cond, t_branch, f_branch) => {
                if cond.eval_inner(vars).abs() > 1e-12 {
                    t_branch.eval_inner(vars)
                } else {
                    f_branch.eval_inner(vars)
                }
            }
            Self::Call(name, args) => eval_call(name, args, vars),
        }
    }
}

fn eval_call(name: &str, args: &[Expr], vars: &HashMap<String, f64>) -> f64 {
    let lower = name.to_ascii_lowercase();
    let name = lower.strip_prefix("math.").unwrap_or(&lower);
    if name == "if" || name == "iff" {
        let cond = args.first().map_or(0.0, |e| e.eval(vars));
        return if cond.abs() > 1e-12 {
            args.get(1).map_or(0.0, |e| e.eval(vars))
        } else {
            args.get(2).map_or(0.0, |e| e.eval(vars))
        };
    }
    let vals: Vec<f64> = args.iter().map(|a| a.eval(vars)).collect();
    let a0 = vals.first().copied().unwrap_or(0.0);
    let a1 = vals.get(1).copied().unwrap_or(0.0);
    let a2 = vals.get(2).copied().unwrap_or(0.0);
    let a3 = vals.get(3).copied().unwrap_or(0.0);
    match name {
        "pow" => a0.powf(a1),
        "sqrt" => a0.max(0.0).sqrt(),
        "cbrt" => a0.cbrt(),
        "abs" => a0.abs(),
        "sign" | "sgn" => {
            if a0 > 0.0 {
                1.0
            } else if a0 < 0.0 {
                -1.0
            } else {
                0.0
            }
        }
        "ln" if a0 > 0.0 => a0.ln(),
        "ln" => 0.0,
        "log" => {
            if a0 <= 0.0 {
                0.0
            } else if vals.len() >= 2 && a1 > 0.0 && (a1 - 1.0).abs() > 1e-12 {
                a0.log(a1)
            } else {
                a0.ln()
            }
        }
        "log10" if a0 > 0.0 => a0.log10(),
        "log10" => 0.0,
        "log2" if a0 > 0.0 => a0.log2(),
        "log2" => 0.0,
        "exp" => a0.exp(),
        "round" => {
            if vals.len() >= 2 {
                let factor = 10_f64.powi(a1.round().clamp(-6.0, 8.0) as i32);
                (a0 * factor).round() / factor
            } else {
                a0.round()
            }
        }
        "floor" => a0.floor(),
        "ceil" => a0.ceil(),
        "trunc" => a0.trunc(),
        "min" => vals.into_iter().fold(f64::INFINITY, f64::min),
        "max" => vals.into_iter().fold(f64::NEG_INFINITY, f64::max),
        "clamp" => a0.clamp(a1.min(a2), a1.max(a2)),
        "lerp" => a0 + (a1 - a0) * a2,
        "sin" => a0.sin(),
        "cos" => a0.cos(),
        "tan" => a0.tan(),
        "asin" => a0.clamp(-1.0, 1.0).asin(),
        "acos" => a0.clamp(-1.0, 1.0).acos(),
        "atan" => a0.atan(),
        "atan2" => a0.atan2(a1),
        // 每期等额还款：pmt(rate_per_period, nper, pv) -> 正数月供/年供
        "pmt" => {
            if a1 <= 0.0 {
                0.0
            } else if a0.abs() < 1e-12 {
                a2 / a1
            } else {
                let r = a0;
                a2 * r * (1.0 + r).powf(a1) / ((1.0 + r).powf(a1) - 1.0)
            }
        }
        // 终值：fv(rate, nper, pmt, pv)
        "fv" => {
            if a0.abs() < 1e-12 {
                a3 + a2 * a1
            } else {
                let g = (1.0 + a0).powf(a1);
                a3 * g + a2 * ((g - 1.0) / a0)
            }
        }
        // 现值：pv(rate, nper, pmt, fv)
        "pv" => {
            if a0.abs() < 1e-12 {
                a3 + a2 * a1
            } else {
                let g = (1.0 + a0).powf(a1);
                (a3 + a2 * ((g - 1.0) / a0)) / g
            }
        }
        _ => 0.0,
    }
}

struct Parser<'a> {
    src: &'a [u8],
    full: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.src.len() && self.src[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn eat(&mut self, pat: &[u8]) -> bool {
        self.skip_ws();
        if self.src[self.pos..].starts_with(pat) {
            self.pos += pat.len();
            true
        } else {
            false
        }
    }

    fn parse_ternary(&mut self) -> Result<Expr, String> {
        let cond = self.parse_or()?;
        if self.eat(b"?") {
            let t_branch = self.parse_ternary()?;
            if !self.eat(b":") {
                return Err("expected ':' in ternary expression".into());
            }
            let f_branch = self.parse_ternary()?;
            return Ok(Expr::Ternary(
                Box::new(cond),
                Box::new(t_branch),
                Box::new(f_branch),
            ));
        }
        Ok(cond)
    }

    fn parse_or(&mut self) -> Result<Expr, String> {
        let mut node = self.parse_and()?;
        while self.eat(b"||") {
            node = Expr::Binary(BinOp::Or, Box::new(node), Box::new(self.parse_and()?));
        }
        Ok(node)
    }

    fn parse_and(&mut self) -> Result<Expr, String> {
        let mut node = self.parse_cmp()?;
        while self.eat(b"&&") {
            node = Expr::Binary(BinOp::And, Box::new(node), Box::new(self.parse_cmp()?));
        }
        Ok(node)
    }

    fn parse_cmp(&mut self) -> Result<Expr, String> {
        let mut node = self.parse_add()?;
        loop {
            let op = if self.eat(b"==") {
                BinOp::Eq
            } else if self.eat(b"!=") {
                BinOp::Ne
            } else if self.eat(b"<=") {
                BinOp::Le
            } else if self.eat(b">=") {
                BinOp::Ge
            } else if self.eat(b"<") {
                BinOp::Lt
            } else if self.eat(b">") {
                BinOp::Gt
            } else {
                break;
            };
            node = Expr::Binary(op, Box::new(node), Box::new(self.parse_add()?));
        }
        Ok(node)
    }

    fn parse_add(&mut self) -> Result<Expr, String> {
        let mut node = self.parse_mul()?;
        loop {
            let op = if self.eat(b"+") {
                BinOp::Add
            } else if self.eat(b"-") {
                BinOp::Sub
            } else {
                break;
            };
            node = Expr::Binary(op, Box::new(node), Box::new(self.parse_mul()?));
        }
        Ok(node)
    }

    fn parse_mul(&mut self) -> Result<Expr, String> {
        let mut node = self.parse_pow()?;
        loop {
            self.skip_ws();
            if self.src[self.pos..].starts_with(b"**") {
                break;
            }
            let op = if self.eat(b"*") {
                BinOp::Mul
            } else if self.eat(b"/") {
                BinOp::Div
            } else if self.eat(b"%") {
                BinOp::Rem
            } else {
                break;
            };
            node = Expr::Binary(op, Box::new(node), Box::new(self.parse_pow()?));
        }
        Ok(node)
    }

    fn parse_pow(&mut self) -> Result<Expr, String> {
        let base = self.parse_unary()?;
        if self.eat(b"**") || self.eat(b"^") {
            let exp = self.parse_pow()?;
            return Ok(Expr::Binary(BinOp::Pow, Box::new(base), Box::new(exp)));
        }
        Ok(base)
    }

    fn parse_unary(&mut self) -> Result<Expr, String> {
        if self.eat(b"+") {
            return self.parse_unary();
        }
        if self.eat(b"-") {
            return Ok(Expr::UnaryNeg(Box::new(self.parse_unary()?)));
        }
        if self.eat(b"!") {
            return Ok(Expr::UnaryNot(Box::new(self.parse_unary()?)));
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        self.skip_ws();
        if self.pos >= self.src.len() {
            return Err("unexpected end of expression".into());
        }
        if self.eat(b"(") {
            let inner = self.parse_ternary()?;
            if !self.eat(b")") {
                return Err("unclosed '('".into());
            }
            return Ok(inner);
        }
        let b = self.src[self.pos];
        if b.is_ascii_digit() || b == b'.' {
            let start = self.pos;
            while self.pos < self.src.len()
                && (self.src[self.pos].is_ascii_digit() || self.src[self.pos] == b'_')
            {
                self.pos += 1;
            }
            if self.pos < self.src.len() && self.src[self.pos] == b'.' {
                self.pos += 1;
                while self.pos < self.src.len() && self.src[self.pos].is_ascii_digit() {
                    self.pos += 1;
                }
            }
            if self.pos < self.src.len() && matches!(self.src[self.pos], b'e' | b'E') {
                self.pos += 1;
                if self.pos < self.src.len() && matches!(self.src[self.pos], b'+' | b'-') {
                    self.pos += 1;
                }
                while self.pos < self.src.len() && self.src[self.pos].is_ascii_digit() {
                    self.pos += 1;
                }
            }
            let raw = self.full[start..self.pos].replace('_', "");
            let val = raw
                .parse::<f64>()
                .map_err(|_| format!("invalid number '{raw}'"))?;
            return Ok(Expr::Num(val));
        }
        if is_ident_start(b) {
            let start = self.pos;
            while self.pos < self.src.len() && is_ident_continue(self.src[self.pos]) {
                self.pos += 1;
            }
            let name = self.full[start..self.pos].to_owned();
            if self.eat(b"(") {
                let mut args = Vec::new();
                if !self.eat(b")") {
                    loop {
                        args.push(self.parse_ternary()?);
                        if self.eat(b")") {
                            break;
                        }
                        if !self.eat(b",") {
                            return Err(format!("expected ',' or ')' in call to {name}"));
                        }
                    }
                }
                return Ok(Expr::Call(name, args));
            }
            return Ok(Expr::Var(name));
        }
        Err(format!("unexpected character at byte {}", self.pos))
    }
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}

fn is_ident_continue(b: u8) -> bool {
    is_ident_start(b) || b.is_ascii_digit() || b == b'.'
}

// ---------- 数值格式化与坐标刻度 ----------

#[derive(Debug, Clone, Default)]
pub struct ValueFormat {
    pub prefix: String,
    pub suffix: String,
    pub decimals: Option<usize>,
}

impl ValueFormat {
    pub fn format(&self, value: f64) -> String {
        if !value.is_finite() {
            return "—".into();
        }
        let neg = value < -1e-12;
        let abs = value.abs();
        let decimals = self.decimals.unwrap_or_else(|| {
            if (abs - abs.round()).abs() < 1e-6 || abs >= 1000.0 {
                0
            } else if (abs * 10.0 - (abs * 10.0).round()).abs() < 1e-5 {
                1
            } else {
                2
            }
        });
        let formatted = format_grouped(abs, decimals, self.decimals.is_none());
        let sign = if neg { "-" } else { "" };
        format!("{sign}{}{formatted}{}", self.prefix, self.suffix)
    }

    /// Y 轴刻度自动缩写：当未显式携带单位后缀（如 `万元`、`%`）且跨度较大时缩写为 `K` / `M` / `B`。
    pub fn format_axis_tick(&self, value: f64, step: f64) -> String {
        if !value.is_finite() {
            return "0".into();
        }
        if value.abs() < 1e-9 {
            return format!("{}0{}", self.prefix, self.suffix);
        }
        let neg = value < 0.0;
        let abs = value.abs();
        let sign = if neg { "-" } else { "" };
        if self.suffix.is_empty() && step >= 1_000.0 {
            let (scaled, unit) = if abs >= 1_000_000_000.0 || step >= 1_000_000_000.0 {
                (abs / 1_000_000_000.0, "B")
            } else if abs >= 1_000_000.0 || step >= 1_000_000.0 {
                (abs / 1_000_000.0, "M")
            } else {
                (abs / 1_000.0, "K")
            };
            let num = format_grouped(
                scaled,
                if (scaled - scaled.round()).abs() < 1e-4 {
                    0
                } else {
                    1
                },
                true,
            );
            return format!("{sign}{}{num}{unit}", self.prefix);
        }
        self.format(value)
    }
}

fn format_grouped(abs: f64, decimals: usize, trim_trailing_zeros: bool) -> String {
    let raw = format!("{abs:.decimals$}");
    let (int_part, frac_part) = raw.split_once('.').unwrap_or((&raw, ""));
    let mut grouped = String::with_capacity(int_part.len() + int_part.len() / 3);
    for (idx, ch) in int_part.chars().enumerate() {
        if idx > 0 && (int_part.len() - idx) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    if decimals == 0 || frac_part.is_empty() {
        return grouped;
    }
    let frac = if trim_trailing_zeros {
        frac_part.trim_end_matches('0')
    } else {
        frac_part
    };
    if frac.is_empty() {
        grouped
    } else {
        format!("{grouped}.{frac}")
    }
}

/// 生成人类易读的等距 Y 轴范围与刻度（如 `0, 60K, 120K, 180K, 240K, 300K` 或 `45, 60, 75, 90, 105`）。
pub fn nice_ticks(
    min_val: f64,
    max_val: f64,
    force_min: Option<f64>,
    force_max: Option<f64>,
) -> (f64, f64, Vec<f64>) {
    let mut lo = force_min.unwrap_or(if min_val >= 0.0 { 0.0 } else { min_val });
    let mut hi = force_max.unwrap_or(max_val);
    if !lo.is_finite() {
        lo = 0.0;
    }
    if !hi.is_finite() {
        hi = 100.0;
    }
    if (hi - lo).abs() < 1e-9 {
        if hi.abs() < 1e-9 {
            hi = 10.0;
        } else if lo >= 0.0 && force_min.is_none() {
            lo = 0.0;
            hi *= 1.2;
        } else {
            let pad = hi.abs() * 0.2;
            lo -= pad;
            hi += pad;
        }
    } else if force_max.is_none() {
        // 留出一点顶部呼吸余量，让最高点与圆点不顶到画布上沿（类似 Gemini 图表留白）。
        hi += (hi - lo) * 0.08;
    }
    let target_intervals = 5.0;
    let raw_step = (hi - lo) / target_intervals;
    let mag = 10_f64.powf(raw_step.abs().log10().floor());
    let norm = raw_step / mag;
    let nice_norm = if norm <= 1.0 {
        1.0
    } else if norm <= 1.2 {
        1.2
    } else if norm <= 1.5 {
        1.5
    } else if norm <= 2.0 {
        2.0
    } else if norm <= 2.5 {
        2.5
    } else if norm <= 3.0 {
        3.0
    } else if norm <= 5.0 {
        5.0
    } else if norm <= 6.0 {
        6.0
    } else {
        10.0
    };
    let step = (nice_norm * mag).max(1e-9);
    let nice_lo = force_min.unwrap_or_else(|| (lo / step).floor() * step);
    let nice_hi = force_max.unwrap_or_else(|| (hi / step).ceil() * step);
    let mut ticks = Vec::new();
    let count = ((nice_hi - nice_lo) / step).round().clamp(2.0, 8.0) as usize;
    for i in 0..=count {
        let v = if i == count {
            nice_hi
        } else {
            nice_lo + step * i as f64
        };
        ticks.push(if v.abs() < 1e-9 { 0.0 } else { v });
    }
    (nice_lo, nice_hi, ticks)
}
