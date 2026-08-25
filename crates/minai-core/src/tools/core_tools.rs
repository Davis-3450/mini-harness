//! Portable tools: calc, get_time, echo, rand. No deps, no side effects.

use super::{Tool, ToolCtx};
use crate::types::ToolDef;
use crate::{Error, Result};

fn tool_err(name: &str, msg: impl Into<String>) -> Error {
    Error::Tool { name: name.into(), message: msg.into() }
}

// ---------- calc ----------

pub struct Calc;

/// Recursive-descent arithmetic evaluator: + - * / % ^ ( ) and unary minus.
pub fn eval_arith(input: &str) -> Result<f64> {
    let toks = tokenize(input)?;
    let mut pos = 0;
    let v = parse_expr(&toks, &mut pos)?;
    if pos != toks.len() {
        return Err(tool_err("calc", "trailing tokens"));
    }
    Ok(v)
}

#[derive(Debug, PartialEq, Clone)]
enum Tok {
    Num(f64),
    Op(char),
    LParen,
    RParen,
}

fn tokenize(s: &str) -> Result<Vec<Tok>> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(&c) = chars.peek() {
        match c {
            ' ' | '\t' => {
                chars.next();
            }
            '+' | '-' | '*' | '/' | '%' | '^' => {
                out.push(Tok::Op(c));
                chars.next();
            }
            '(' => {
                out.push(Tok::LParen);
                chars.next();
            }
            ')' => {
                out.push(Tok::RParen);
                chars.next();
            }
            '0'..='9' | '.' => {
                let mut num = String::new();
                while let Some(&d) = chars.peek() {
                    if d.is_ascii_digit() || d == '.' {
                        num.push(d);
                        chars.next();
                    } else {
                        break;
                    }
                }
                let v: f64 = num.parse().map_err(|_| tool_err("calc", format!("invalid number: {num}")))?;
                out.push(Tok::Num(v));
            }
            other => return Err(tool_err("calc", format!("unexpected character: {other}"))),
        }
    }
    if out.is_empty() {
        return Err(tool_err("calc", "empty expression"));
    }
    Ok(out)
}

fn parse_expr(toks: &[Tok], pos: &mut usize) -> Result<f64> {
    let mut left = parse_term(toks, pos)?;
    while *pos < toks.len() {
        if let Tok::Op('+') = toks[*pos] {
            *pos += 1;
            left += parse_term(toks, pos)?;
        } else if let Tok::Op('-') = toks[*pos] {
            *pos += 1;
            left -= parse_term(toks, pos)?;
        } else {
            break;
        }
    }
    Ok(left)
}

fn parse_term(toks: &[Tok], pos: &mut usize) -> Result<f64> {
    let mut left = parse_unary(toks, pos)?;
    while *pos < toks.len() {
        match toks[*pos] {
            Tok::Op('*') => {
                *pos += 1;
                left *= parse_unary(toks, pos)?;
            }
            Tok::Op('/') => {
                *pos += 1;
                let d = parse_unary(toks, pos)?;
                if d == 0.0 {
                    return Err(tool_err("calc", "division by zero"));
                }
                left /= d;
            }
            Tok::Op('%') => {
                *pos += 1;
                let d = parse_unary(toks, pos)?;
                if d == 0.0 {
                    return Err(tool_err("calc", "modulo by zero"));
                }
                left %= d;
            }
            _ => break,
        }
    }
    Ok(left)
}

fn parse_unary(toks: &[Tok], pos: &mut usize) -> Result<f64> {
    if *pos < toks.len() {
        if let Tok::Op('-') = toks[*pos] {
            *pos += 1;
            return Ok(-parse_unary(toks, pos)?);
        }
        if let Tok::Op('+') = toks[*pos] {
            *pos += 1;
            return parse_unary(toks, pos);
        }
    }
    parse_power(toks, pos)
}

fn parse_power(toks: &[Tok], pos: &mut usize) -> Result<f64> {
    let base = parse_atom(toks, pos)?;
    if *pos < toks.len() {
        if let Tok::Op('^') = toks[*pos] {
            *pos += 1;
            // right-associative; exponent admits unary minus
            let exp = parse_unary(toks, pos)?;
            return Ok(base.powf(exp));
        }
    }
    Ok(base)
}

fn parse_atom(toks: &[Tok], pos: &mut usize) -> Result<f64> {
    match toks.get(*pos) {
        Some(Tok::Num(v)) => {
            *pos += 1;
            Ok(*v)
        }
        Some(Tok::LParen) => {
            *pos += 1;
            let v = parse_expr(toks, pos)?;
            match toks.get(*pos) {
                Some(Tok::RParen) => {
                    *pos += 1;
                    Ok(v)
                }
                _ => Err(tool_err("calc", "unclosed parenthesis")),
            }
        }
        _ => Err(tool_err("calc", "expected number or '('")),
    }
}

fn fmt_num(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

impl Tool for Calc {
    fn def(&self) -> &ToolDef {
        static DEF: std::sync::OnceLock<ToolDef> = std::sync::OnceLock::new();
        DEF.get_or_init(|| ToolDef {
            name: "calc".into(),
            description: "Evaluates an arithmetic expression (+ - * / % ^ parentheses). E.g.: {\"expr\":\"(2+3)*4\"}".into(),
            parameters_json: "{\"type\":\"object\",\"properties\":{\"expr\":{\"type\":\"string\",\"description\":\"arithmetic expression\"}},\"required\":[\"expr\"]}".into(),
        })
    }
    fn run(&mut self, args_json: &str, _ctx: &mut ToolCtx) -> Result<String> {
        let expr: String = serde_json::from_str::<serde_json::Value>(args_json)
            .ok()
            .and_then(|v| v.get("expr").and_then(|e| e.as_str()).map(|s| s.to_string()))
            .unwrap_or_else(|| args_json.trim().to_string());
        let v = eval_arith(&expr)?;
        Ok(fmt_num(v))
    }
}

// ---------- get_time ----------

pub struct GetTime;

/// Civil days → (y, m, d). Howard Hinnant's algorithm, no chrono.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn now_utc_iso() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let secs = now.as_secs();
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let (y, mo, d) = civil_from_days(days as i64);
    format!("{y:04}-{mo:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, (rem % 3600) / 60, rem % 60)
}

impl Tool for GetTime {
    fn def(&self) -> &ToolDef {
        static DEF: std::sync::OnceLock<ToolDef> = std::sync::OnceLock::new();
        DEF.get_or_init(|| ToolDef {
            name: "get_time".into(),
            description: "Current UTC time in ISO-8601 format.".into(),
            parameters_json: "{\"type\":\"object\",\"properties\":{}}".into(),
        })
    }
    fn run(&mut self, _args: &str, _ctx: &mut ToolCtx) -> Result<String> {
        Ok(now_utc_iso())
    }
}

// ---------- echo ----------

pub struct Echo;

impl Tool for Echo {
    fn def(&self) -> &ToolDef {
        static DEF: std::sync::OnceLock<ToolDef> = std::sync::OnceLock::new();
        DEF.get_or_init(|| ToolDef {
            name: "echo".into(),
            description: "Returns the received text. Useful for testing.".into(),
            parameters_json: "{\"type\":\"object\",\"properties\":{\"text\":{\"type\":\"string\"}},\"required\":[\"text\"]}".into(),
        })
    }
    fn run(&mut self, args_json: &str, _ctx: &mut ToolCtx) -> Result<String> {
        Ok(serde_json::from_str::<serde_json::Value>(args_json)
            .ok()
            .and_then(|v| v.get("text").and_then(|t| t.as_str()).map(|s| s.to_string()))
            .unwrap_or_else(|| args_json.to_string()))
    }
}

// ---------- rand ----------

pub struct Rand {
    seq: std::cell::Cell<u64>,
}

impl Rand {
    pub fn new() -> Self {
        Self { seq: std::cell::Cell::new(0) }
    }
}

impl Default for Rand {
    fn default() -> Self {
        Self::new()
    }
}

impl Tool for Rand {
    fn def(&self) -> &ToolDef {
        static DEF: std::sync::OnceLock<ToolDef> = std::sync::OnceLock::new();
        DEF.get_or_init(|| ToolDef {
            name: "rand".into(),
            description: "Random integer in [min,max]. Not cryptographic. Default [0,100].".into(),
            parameters_json: "{\"type\":\"object\",\"properties\":{\"min\":{\"type\":\"integer\"},\"max\":{\"type\":\"integer\"}}}".into(),
        })
    }
    fn run(&mut self, args_json: &str, _ctx: &mut ToolCtx) -> Result<String> {
        let v = serde_json::from_str::<serde_json::Value>(args_json).unwrap_or_else(|_| serde_json::json!({}));
        let min = v.get("min").and_then(|x| x.as_i64()).unwrap_or(0);
        let max = v.get("max").and_then(|x| x.as_i64()).unwrap_or(100);
        if max < min {
            return Err(tool_err("rand", "max < min"));
        }
        // xorshift seeded with nanos + call counter
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().subsec_nanos() as u64;
        let mut x = nanos ^ self.seq.get().wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.seq.set(self.seq.get().wrapping_add(1));
        let span = (max - min + 1) as u64;
        Ok(format!("{}", min + (x % span) as i64))
    }
}

/// Registers the core tools into the registry.
pub fn register_all(reg: &mut super::ToolRegistry) {
    reg.register(Box::new(Calc));
    reg.register(Box::new(GetTime));
    reg.register(Box::new(Echo));
    reg.register(Box::new(Rand::new()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calc_basics() {
        assert_eq!(eval_arith("1+2*3").unwrap(), 7.0);
        assert_eq!(eval_arith("(1+2)*3").unwrap(), 9.0);
        assert_eq!(eval_arith("2^3^2").unwrap(), 512.0); // right-assoc
        assert_eq!(eval_arith("-4/2").unwrap(), -2.0);
        assert_eq!(eval_arith("10%3").unwrap(), 1.0);
        assert_eq!(eval_arith(" 3.5 + 1.5 ").unwrap(), 5.0);
        assert!(eval_arith("1/0").is_err());
        assert!(eval_arith("(1+2").is_err());
        assert!(eval_arith("").is_err());
        assert!(eval_arith("hello").is_err());
    }

    #[test]
    fn time_shape() {
        let t = now_utc_iso();
        assert_eq!(t.len(), 20);
        assert!(t.ends_with('Z'));
        assert_eq!(&t[4..5], "-");
    }

    #[test]
    fn rand_in_range() {
        use super::super::ToolRegistry;
        use crate::tools::ToolCtx;
        let mut reg = ToolRegistry::new();
        register_all(&mut reg);
        let mut ctx = ToolCtx { sandbox_root: None, http: None, skills: None, allow_shell: false };
        for _ in 0..50 {
            let out = reg.execute("rand", "{\"min\":5,\"max\":7}", &mut ctx).unwrap();
            let n: i64 = out.parse().unwrap();
            assert!((5..=7).contains(&n));
        }
    }

    #[test]
    fn echo_and_calc_via_registry() {
        use super::super::ToolRegistry;
        use crate::tools::ToolCtx;
        let mut reg = ToolRegistry::new();
        register_all(&mut reg);
        let mut ctx = ToolCtx { sandbox_root: None, http: None, skills: None, allow_shell: false };
        assert_eq!(reg.execute("echo", "{\"text\":\"hi\"}", &mut ctx).unwrap(), "hi");
        assert_eq!(reg.execute("calc", "{\"expr\":\"6*7\"}", &mut ctx).unwrap(), "42");
        assert!(reg.execute("nope", "{}", &mut ctx).is_err());
        assert_eq!(reg.side_effects_of("calc"), Some(false));
    }
}
