// Tokenizer for C source files.
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq)]
pub enum TokKind {
    Ident,           // identifiers and keywords
    Punct,           // operators and punctuation
    Num(NumVal),     // numeric / char constants
    Str(Rc<Vec<u8>>),// string literal (bytes, may contain \0)
    Eof,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumVal {
    pub ival: i64,     // integer value (or bit pattern for unsigned)
    pub fval: f64,
    pub is_float: bool,
    pub ty_size: usize, // 1,2,4,8 for ints; 4/8 for floats
    pub is_unsigned: bool,
}

#[derive(Debug, Clone)]
pub struct Token {
    pub kind: TokKind,
    pub text: String,       // raw text of the token
    pub file: Rc<String>,
    pub line: usize,
    pub at_bol: bool,       // first token on its line
    pub has_space: bool,    // preceded by whitespace
}

impl Token {
    pub fn is_punct(&self, s: &str) -> bool {
        matches!(&self.kind, TokKind::Punct if self.text == s)
    }
    pub fn is_ident(&self, s: &str) -> bool {
        matches!(&self.kind, TokKind::Ident if self.text == s)
    }
    pub fn is_eof(&self) -> bool {
        matches!(self.kind, TokKind::Eof)
    }
}

pub fn lex(file: Rc<String>, src: &str) -> Result<Vec<Token>, String> {
    let b = src.as_bytes();
    let n = b.len();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut toks = Vec::new();
    let mut at_bol = true;
    let mut has_space = false;

    let err = |line: usize, msg: String| -> String { format!("{}:{}: {}", file, line, msg) };

    // strip comments inline (replace with spaces keeps positions simple)
    let src: String = {
        let mut out = String::with_capacity(src.len());
        let cs: Vec<char> = src.chars().collect();
        let m = cs.len();
        let mut j = 0;
        while j < m {
            if j + 1 < m && cs[j] == '/' && cs[j + 1] == '/' {
                while j < m && cs[j] != '\n' { out.push(' '); j += 1; }
            } else if j + 1 < m && cs[j] == '/' && cs[j + 1] == '*' {
                out.push_str("  ");
                j += 2;
                while j + 1 < m && !(cs[j] == '*' && cs[j + 1] == '/') {
                    out.push(if cs[j] == '\n' { '\n' } else { ' ' });
                    j += 1;
                }
                if j + 1 < m { out.push_str("  "); j += 2; }
            } else {
                out.push(cs[j]);
                j += 1;
            }
        }
        out
    };
    let b = src.as_bytes();
    let n = b.len();

    while i < n {
        let c = b[i] as char;
        if c == '\n' {
            line += 1;
            i += 1;
            at_bol = true;
            has_space = false;
            continue;
        }
        if c.is_whitespace() {
            i += 1;
            has_space = true;
            continue;
        }
        if (c == 'L' || c == 'u' || c == 'U') && matches!(b.get(i+1), Some(b'\'')) {
            let (v, ni) = read_char(&src, i + 1, line, &file)?;
            toks.push(Token { kind: TokKind::Num(NumVal { ival: v as i64, fval: 0.0, is_float: false, ty_size: 4, is_unsigned: false }), text: String::new(), file: file.clone(), line, at_bol, has_space });
            i = ni;
            at_bol = false;
            has_space = false;
            continue;
        }
        if (c == 'L' || c == 'u' || c == 'U' || c == 'u' && b.get(i+1) == Some(&b'8')) && matches!(b.get(i+1), Some(b'"')) {
            let (s, ni) = read_string(&src, i + 1, line, &file)?;
            toks.push(Token { kind: TokKind::Str(Rc::new(s)), text: String::new(), file: file.clone(), line, at_bol, has_space });
            i = ni;
            at_bol = false;
            has_space = false;
            continue;
        }
        // string literal
        if c == '"' {
            let (s, ni) = read_string(&src, i, line, &file)?;
            toks.push(Token { kind: TokKind::Str(Rc::new(s)), text: String::new(), file: file.clone(), line, at_bol, has_space });
            i = ni;
            at_bol = false;
            has_space = false;
            continue;
        }
        // char literal
        if c == '\'' {
            let (v, ni) = read_char(&src, i, line, &file)?;
            toks.push(Token { kind: TokKind::Num(NumVal { ival: v as i64, fval: 0.0, is_float: false, ty_size: 1, is_unsigned: false }), text: String::new(), file: file.clone(), line, at_bol, has_space });
            i = ni;
            at_bol = false;
            has_space = false;
            continue;
        }
        // number
        if c.is_ascii_digit() || (c == '.' && i + 1 < n && (b[i + 1] as char).is_ascii_digit()) {
            let (v, ni, raw) = read_number(&src, i, line, &file)?;
            toks.push(Token { kind: TokKind::Num(v), text: raw, file: file.clone(), line, at_bol, has_space });
            i = ni;
            at_bol = false;
            has_space = false;
            continue;
        }
        // identifier
        if c == '_' || c.is_ascii_alphabetic() || (c as u32) >= 128 {
            let start = i;
            while i < n {
                let c = b[i] as char;
                if c == '_' || c.is_ascii_alphanumeric() || (c as u32) >= 128 { i += 1; } else { break; }
            }
            let text = src[start..i].to_string();
            toks.push(Token { kind: TokKind::Ident, text, file: file.clone(), line, at_bol, has_space });
            at_bol = false;
            has_space = false;
            continue;
        }
        // punctuator: longest match first
        const PUNCTS: &[&str] = &[
            "<<=", ">>=", "...",
            "==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "*=", "/=", "%=",
            "&=", "|=", "^=", "<<", ">>", "->", "++", "--", "##",
            "+", "-", "*", "/", "%", "&", "|", "^", "~", "!", "<", ">",
            "=", "(", ")", "[", "]", "{", "}", ",", ";", ":", "?", ".",
            "#",
        ];
        let mut matched = None;
        for p in PUNCTS {
            if src[i..].starts_with(p) {
                matched = Some(*p);
                break;
            }
        }
        if let Some(p) = matched {
            toks.push(Token { kind: TokKind::Punct, text: p.to_string(), file: file.clone(), line, at_bol, has_space });
            i += p.len();
            at_bol = false;
            has_space = false;
            continue;
        }
        return Err(err(line, format!("stray character '{}'", c)));
    }
    toks.push(Token { kind: TokKind::Eof, text: String::new(), file: file.clone(), line, at_bol, has_space });
    Ok(toks)
}

fn read_esc(src: &str, i: usize, line: usize, file: &Rc<String>) -> Result<(u8, usize), String> {
    // src[i] is the char right after backslash
    let b = src.as_bytes();
    let err = |m: String| format!("{}:{}: {}", file, line, m);
    let c = b[i] as char;
    let (v, ni): (u8, usize) = match c {
        'n' => (b'\n', i + 1),
        't' => (b'\t', i + 1),
        'r' => (b'\r', i + 1),
        '0'..='7' => {
            let mut v = 0u32;
            let mut j = i;
            while j < b.len() && (j - i) < 3 && (b[j] as char).is_digit(8) {
                v = v * 8 + (b[j] - b'0') as u32;
                j += 1;
            }
            (v as u8, j)
        }
        'x' => {
            let mut v = 0u32;
            let mut j = i + 1;
            while j < b.len() && (b[j] as char).is_ascii_hexdigit() {
                v = v * 16 + (b[j] as char).to_digit(16).unwrap();
                j += 1;
            }
            (v as u8, j)
        }
        'a' => (7, i + 1),
        'b' => (8, i + 1),
        'f' => (12, i + 1),
        'v' => (11, i + 1),
        'e' => (27, i + 1), // GNU extension
        other => (other as u8, i + 1),
    };
    let _ = err;
    Ok((v, ni))
}

fn read_string(src: &str, i: usize, line: usize, file: &Rc<String>) -> Result<(Vec<u8>, usize), String> {
    // adjacent string concatenation handled by parser; here single literal
    let b = src.as_bytes();
    let mut j = i + 1;
    let mut out = Vec::new();
    while j < b.len() {
        match b[j] as char {
            '"' => return Ok((out, j + 1)),
            '\\' => {
                let (v, nj) = read_esc(src, j + 1, line, file)?;
                out.push(v);
                j = nj;
            }
            '\n' => return Err(format!("{}:{}: unterminated string", file, line)),
            c => {
                // handle multibyte UTF-8 pass-through
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                j += 1;
            }
        }
    }
    Err(format!("{}:{}: unterminated string", file, line))
}

fn read_char(src: &str, i: usize, line: usize, file: &Rc<String>) -> Result<(u8, usize), String> {
    let b = src.as_bytes();
    let mut j = i + 1;
    let v;
    if b[j] as char == '\\' {
        let (e, nj) = read_esc(src, j + 1, line, file)?;
        v = e as u32 as u8;
        j = nj;
    } else {
        // multibyte: just take first byte value of utf8 (rare in tests)
        v = b[j];
        j += 1;
    }
    if b[j] as char != '\'' {
        return Err(format!("{}:{}: unterminated char literal", file, line));
    }
    Ok((v, j + 1))
}

fn read_number(src: &str, i: usize, line: usize, file: &Rc<String>) -> Result<(NumVal, usize, String), String> {
    let b = src.as_bytes();
    let n = b.len();
    let mut j = i;
    let is_hex = src[i..].starts_with("0x") || src[i..].starts_with("0X");
    let is_oct = (b[i] == b'0') && !is_hex && i + 1 < n && (b[i + 1] as char).is_ascii_digit();
    if is_hex { j += 2; }
    while j < n {
        let c = b[j] as char;
        if c.is_ascii_alphanumeric() || c == '.' || c == '_' { j += 1; } else { break; }
    }
    let raw = &src[i..j];
    // suffix
    let mut low = raw.to_ascii_lowercase();
    let mut is_unsigned = false;
    let mut is_long = false;
    let mut is_ll = false;
    loop {
        if low.ends_with("ull") || low.ends_with("llu") { is_ll = true; is_unsigned = true; low.truncate(low.len() - 3); break; }
        if low.ends_with("ul") || low.ends_with("lu") { is_long = true; is_unsigned = true; low.truncate(low.len() - 2); break; }
        if low.ends_with("ll") { is_ll = true; low.truncate(low.len() - 2); continue; }
        if low.ends_with('u') { is_unsigned = true; low.truncate(low.len() - 1); continue; }
        if low.ends_with('l') { is_long = true; low.truncate(low.len() - 1); continue; }
        break;
    }
    let is_float = low.contains('.')
        || (low.ends_with('f') && !is_hex)
        || ((low.starts_with("0x") || low.starts_with("0X")) && low[2..].contains('p'))
        || (low.contains('e') && !low.starts_with("0x") && !low.starts_with("0X"));
    let mut is_float = is_float;
    let mut fstr = low.clone();
    if !is_hex && fstr.ends_with('f') { fstr.truncate(fstr.len() - 1); }
    if is_float && fstr.ends_with('f') { fstr.truncate(fstr.len() - 1); }

    if is_float {
        // hex floats not supported: reject
        if is_hex && low[2..].contains('p') {
            return Err(format!("{}:{}: hex float literals not supported", file, line));
        }
        let fval: f64 = fstr.parse().map_err(|_| format!("{}:{}: bad number '{}'", file, line, raw))?;
        let size = if low.ends_with('f') || raw.to_ascii_lowercase().ends_with('f') { 4 } else { 8 };
        let v = NumVal { ival: 0, fval, is_float: true, ty_size: size, is_unsigned: false };
        return Ok((v, j, raw.to_string()));
    }
    let digits = if is_hex { &low[2..] } else if is_oct { &low[1..] } else { &low[..] };
    let radix = if is_hex { 16 } else if is_oct { 8 } else { 10 };
    let mut v: u128 = 0;
    for c in digits.chars() {
        if c == '_' { continue; }
        let d = c.to_digit(radix).ok_or_else(|| format!("{}:{}: bad number '{}'", file, line, raw))? as u128;
        v = v * radix as u128 + d;
    }
    // pick type: honor suffix, else int -> long -> unsigned long
    let (size, unsig) = if is_ll {
        (8, is_unsigned || v > u64::MAX as u128)
    } else if is_long {
        (8, is_unsigned || v > i64::MAX as u128 && v <= u64::MAX as u128)
    } else if v <= i32::MAX as u128 {
        (4, is_unsigned)
    } else if v <= u32::MAX as u128 {
        (4, true)
    } else {
        (8, is_unsigned || v > i64::MAX as u128)
    };
    let ival = if size == 8 { (v as u64) as i64 } else { (v as u32) as i64 };
    let _ = is_float;
    let v = NumVal { ival, fval: ival as f64, is_float: false, ty_size: size, is_unsigned: unsig };
    Ok((v, j, raw.to_string()))
}
