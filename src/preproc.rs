// Token-level C preprocessor: #include, #define (object/function macros,
// variadic), #if/#ifdef/#elif/#else/#endif, #undef, # ## operators,
// #pragma once, __FILE__/__LINE__/__LINE__ builtins.
use crate::lexer::{lex, NumVal, TokKind, Token};
use std::rc::Rc;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone)]
struct Macro {
    params: Option<Vec<String>>, // None = object-like
    variadic: bool,
    body: Vec<Token>,
}

pub struct Preprocessor {
    macros: HashMap<String, Macro>,
    line_map: Option<(usize, usize)>, // (physical base line, reported base line)
    once_files: HashSet<PathBuf>,
    pub include_paths: Vec<PathBuf>,
    cond_stack: Vec<Cond>,
    expanding: HashSet<String>,
}

struct Cond {
    taken: bool,   // some branch already taken
    active: bool,  // currently in a true branch
    parent_active: bool,
}

pub fn preprocess(entry: &Path, include_paths: Vec<PathBuf>) -> Result<Vec<Token>, String> {
    let mut pp = Preprocessor {
        macros: HashMap::new(),
        line_map: None,
        once_files: HashSet::new(),
        include_paths,
        cond_stack: Vec::new(),
        expanding: HashSet::new(),
    };
    // builtins
    pp.def_object("__STDC__", "1");
    pp.def_object("__STDC_HOSTED__", "1");
    pp.def_object("__STDC_VERSION__", "201710L");
    pp.def_object("__aarch64__", "1");
    pp.def_object("__ARM_ARCH", "8");
    pp.def_object("__STDC_UTF_16__", "1");
    pp.def_object("__STDC_UTF_32__", "1");
    // GNU builtins lowered to identity/constant macros
    pp.def_func_macro("__builtin_expect", &["a", "b"], "((a))");
    pp.def_func_macro("__builtin_constant_p", &["x"], "(0)");
    pp.def_func_macro("__builtin_unreachable", &[], "(0)");
    let toks = pp.do_file(entry)?;
    Ok(toks)
}

impl Preprocessor {
    fn def_object(&mut self, name: &str, val: &str) {
        let file = Rc::new("<builtin>".to_string());
        let toks = lex(file, val).unwrap();
        self.macros.insert(name.to_string(), Macro { params: None, variadic: false, body: toks });
    }

    fn def_func_macro(&mut self, name: &str, params: &[&str], body: &str) {
        let file = Rc::new("<builtin>".to_string());
        let toks = lex(file, body).unwrap();
        self.macros.insert(name.to_string(), Macro { params: Some(params.iter().map(|s| s.to_string()).collect()), variadic: false, body: toks });
    }

    fn do_file(&mut self, path: &Path) -> Result<Vec<Token>, String> {
        let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        if self.once_files.contains(&canonical) {
            return Ok(vec![Token { kind: TokKind::Eof, text: String::new(), file: Rc::new(path.display().to_string()), line: 0, at_bol: false, has_space: false }]);
        }
        let src = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot open {}: {}", path.display(), e))?;
        let fname = Rc::new(path.display().to_string());
        let toks = lex(fname, &src)?;
        let dir = path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        self.run(toks, dir, Some(canonical))
    }

    fn adj(&self, line: usize) -> usize {
        match self.line_map {
            Some((phys, base)) if line >= phys => base + (line - phys),
            _ => line,
        }
    }

    fn cur_active(&self) -> bool {
        self.cond_stack.iter().all(|c| c.active)
    }

    fn run(&mut self, toks: Vec<Token>, dir: PathBuf, file_once: Option<PathBuf>) -> Result<Vec<Token>, String> {
        let mut out: Vec<Token> = Vec::new();
        let mut i = 0usize;
        let n = toks.len();
        let mut lineno = 0usize; // last seen #line override

        while i < n {
            let t = &toks[i];
            if !t.at_bol {
                // normal token, macro-expand
                if self.cur_active() {
                    let (mut ts, ni) = self.expand_at(&toks, i)?;
                    for tk2 in ts.iter_mut() { tk2.line = self.adj(tk2.line); }
                    out.extend(ts);
                    i = ni;
                } else {
                    i += 1;
                }
                continue;
            }
            // start of line: check for directive
            if t.is_punct("#") && i + 1 < n && !toks[i + 1].at_bol && toks[i + 1].kind == TokKind::Ident {
                let d = toks[i + 1].text.clone();
                match d.as_str() {
                    "define" => {
                        if self.cur_active() { self.handle_define(&toks[i + 2..], &toks[i + 1].line)?; }
                        i = self.skip_line(&toks, i + 2);
                    }
                    "undef" => {
                        if self.cur_active() && toks[i + 2].kind == TokKind::Ident {
                            self.macros.remove(&toks[i + 2].text);
                        }
                        i = self.skip_line(&toks, i + 2);
                    }
                    "include" => {
                        if self.cur_active() {
                            let (ni, sub) = self.handle_include(&toks, i + 2, &dir)?;
                            i = ni;
                            out.extend(sub);
                        } else {
                            i = self.skip_line(&toks, i + 2);
                        }
                    }
                    "if" => {
                        let active = self.cur_active() && {
                            let mut j = i + 2;
                            let v = self.cond_expr(&toks, &mut j)?;
                            j = self.skip_line(&toks, j);
                            v != 0
                        };
                        let pa = self.cur_active();
                        self.cond_stack.push(Cond { taken: active, active, parent_active: pa });
                        i = self.skip_line(&toks, i + 2);
                    }
                    "ifdef" | "ifndef" => {
                        let defined = toks.get(i + 2).map(|t| t.kind == TokKind::Ident && self.macros.contains_key(&t.text)).unwrap_or(false);
                        let mut active = defined;
                        if d == "ifndef" { active = !active; }
                        let active = self.cur_active() && active;
                        let pa = self.cur_active();
                        self.cond_stack.push(Cond { taken: active, active, parent_active: pa });
                        i = self.skip_line(&toks, i + 2);
                    }
                    "elif" | "else" => {
                        let (taken, parent_active) = match self.cond_stack.last() {
                            Some(c) => (c.taken, c.parent_active),
                            None => return Err(format!("{}:{}: #{} without #if", t.file, t.line, d)),
                        };
                        let mut j = i + 2;
                        let active = if d == "else" {
                            !taken
                        } else {
                            !taken && {
                                let v = self.cond_expr(&toks, &mut j)?;
                                v != 0
                            }
                        };
                        let active = parent_active && active;
                        if let Some(c) = self.cond_stack.last_mut() {
                            c.active = active;
                            if active { c.taken = true; }
                        }
                        i = if d == "else" { self.skip_line(&toks, i + 2) } else { self.skip_line(&toks, j) };
                    }
                    "endif" => {
                        if self.cond_stack.pop().is_none() {
                            return Err(format!("{}:{}: #endif without #if", t.file, t.line));
                        }
                        i = self.skip_line(&toks, i + 2);
                    }
                    "error" => {
                        if self.cur_active() {
                            let msg: Vec<String> = toks[i + 2..].iter().take_while(|t| !t.at_bol).map(|t| t.text.clone()).collect();
                            return Err(format!("{}:{}: #error {}", t.file, t.line, msg.join(" ")));
                        }
                        i = self.skip_line(&toks, i + 2);
                    }
                    "warning" => { i = self.skip_line(&toks, i + 2); }
                    "pragma" => {
                        if self.cur_active() && toks.get(i + 2).map(|t| t.is_ident("once")).unwrap_or(false) {
                            if let Some(f) = &file_once { self.once_files.insert(f.clone()); }
                        }
                        i = self.skip_line(&toks, i + 2);
                    }
                    "line" => {
                        if self.cur_active() {
                            let mut j = i + 2;
                            let (ex, _) = self.expand_at(&toks, j)?;
                            let _ = &ex;
                            if let Some(nt) = ex.first() {
                                if let TokKind::Num(v) = nt.kind {
                                    // next physical line reports this number
                                    self.line_map = Some((t.line + 1, v.ival as usize));
                                }
                            }
                            let _ = &mut j;
                        }
                        i = self.skip_line(&toks, i + 2);
                    }
                    _ => {
                        // unknown directive: ignore whole line
                        i = self.skip_line(&toks, i + 1);
                    }
                }
                continue;
            }
            if t.is_punct("#") {
                // '# N "file"' GCC line marker, or null directive
                if let Some(nt) = toks.get(i + 1) {
                    if let TokKind::Num(v) = nt.kind {
                        if self.cur_active() {
                            self.line_map = Some((t.line + 1, v.ival as usize));
                        }
                    }
                }
                i = self.skip_line(&toks, i + 1);
                continue;
            }
            if self.cur_active() {
                let (ts, ni) = self.expand_at(&toks, i)?;
                out.extend(ts);
                i = ni;
            } else {
                i += 1;
            }
        }
        if !self.cond_stack.is_empty() {
            return Err("unterminated #if".to_string());
        }
        let _ = lineno;
        // ensure exactly one EOF
        while out.len() > 1 && out.last().map(|t| t.is_eof()).unwrap_or(false) {
            // remove duplicate EOFs from includes
            out.pop();
        }
        if out.last().map(|t| !t.is_eof()).unwrap_or(true) {
            let (f, l) = toks.last().map(|t| (t.file.clone(), t.line)).unwrap();
            out.push(Token { kind: TokKind::Eof, text: String::new(), file: f, line: l, at_bol: false, has_space: false });
        }
        Ok(out)
    }

    fn skip_line(&self, toks: &[Token], mut i: usize) -> usize {
        while i < toks.len() && !toks[i].at_bol { i += 1; }
        i
    }

    fn handle_define(&mut self, rest: &[Token], line: &usize) -> Result<(), String> {
        let name = match rest.first() {
            Some(t) if t.kind == TokKind::Ident => t.text.clone(),
            _ => return Err(format!("macro name expected at line {}", line)),
        };
        // function-like if '(' immediately follows with no space
        let mut idx = 1usize;
        let mut params = None;
        let mut variadic = false;
        if rest.len() > 1 && rest[1].is_punct("(") && !rest[1].has_space {
            let mut ps = Vec::new();
            idx = 2;
            if rest[idx].is_punct(")") {
                idx += 1;
            } else {
                loop {
                    if rest[idx].is_punct("...") {
                        variadic = true;
                        idx += 1;
                    } else if rest[idx].kind == TokKind::Ident {
                        // GNU named variadic: name...
                        if rest.len() > idx + 1 && rest[idx + 1].is_punct("...") {
                            variadic = true;
                            idx += 2;
                        } else {
                            ps.push(rest[idx].text.clone());
                            idx += 1;
                        }
                    } else {
                        return Err(format!("bad macro parameter at line {}", line));
                    }
                    if rest[idx].is_punct(",") { idx += 1; continue; }
                    if rest[idx].is_punct(")") { idx += 1; break; }
                    return Err(format!("bad macro parameter list at line {}", line));
                }
            }
            params = Some(ps);
        }
        let body: Vec<Token> = rest[idx..].iter().take_while(|t| !t.at_bol).cloned().collect();
        self.macros.insert(name, Macro { params, variadic, body });
        Ok(())
    }

    fn handle_include(&mut self, toks: &[Token], start: usize, dir: &Path) -> Result<(usize, Vec<Token>), String> {
        // forms: "file" string token, <file> glued punct tokens, or macro-expanded
        let mut j = start;
        // Case 1: "file" (direct string token)
        if let Some(t) = toks.get(j) {
            if let TokKind::Str(bytes) = &t.kind {
                let rel = String::from_utf8_lossy(bytes).to_string();
                let p = dir.join(&rel);
                let p = if p.exists() { p } else { self.search(&rel)? };
                let mut sub = self.do_file(&p)?;
                while sub.last().map(|t| t.is_eof()).unwrap_or(false) { sub.pop(); }
                return Ok((self.skip_line(toks, j + 1), sub));
            }
        }
        // Case 2: macro-expansion producing a string, or <file> raw tokens
        let (expanded, _) = self.expand_at(toks, j)?;
        if expanded.len() == 1 {
            if let TokKind::Str(bytes) = &expanded[0].kind {
                let rel = String::from_utf8_lossy(bytes).to_string();
                let p = dir.join(&rel);
                let p = if p.exists() { p } else { self.search(&rel)? };
                let mut sub = self.do_file(&p)?;
                while sub.last().map(|t| t.is_eof()).unwrap_or(false) { sub.pop(); }
                return Ok((self.skip_line(toks, j + 1), sub));
            }
        }
        // Case 3: <file> — join raw token texts on this line
        let mut parts: Vec<String> = Vec::new();
        while j < toks.len() && !toks[j].at_bol {
            parts.push(toks[j].text.clone());
            j += 1;
        }
        let joined = parts.join("");
        if joined.starts_with('<') && joined.ends_with('>') {
            let rel = joined[1..joined.len() - 1].to_string();
            let p = self.search(&rel)?;
            let mut sub = self.do_file(&p)?;
            while sub.last().map(|t| t.is_eof()).unwrap_or(false) { sub.pop(); }
            return Ok((j, sub));
        }
        Err(format!("#include expects \"fname\" or <fname>, got '{}'", joined))
    }
}

impl Preprocessor {
    fn search(&self, name: &str) -> Result<PathBuf, String> {
        for d in &self.include_paths {
            let p = d.join(name);
            if p.exists() { return Ok(p); }
        }
        Err(format!("'{}' file not found", name))
    }

    fn expand_at(&mut self, toks: &[Token], i: usize) -> Result<(Vec<Token>, usize), String> {
        let t = &toks[i];
        let name = match &t.kind {
            TokKind::Ident => t.text.clone(),
            _ => return Ok((vec![t.clone()], i + 1)),
        };
        // builtins
        if self.cur_active() {
            if name == "__FILE__" {
                let v = Token { kind: TokKind::Str(Rc::new(t.file.as_bytes().to_vec())), text: String::new(), file: t.file.clone(), line: t.line, at_bol: false, has_space: false };
                return Ok((vec![v], i + 1));
            }
            if name == "__LINE__" {
                let v = Token { kind: TokKind::Num(NumVal { ival: self.adj(t.line) as i64, fval: 0.0, is_float: false, ty_size: 8, is_unsigned: false }), text: String::new(), file: t.file.clone(), line: t.line, at_bol: false, has_space: false };
                return Ok((vec![v], i + 1));
            }
        }
        if !self.macros.contains_key(&name) || self.expanding.contains(&name) {
            return Ok((vec![t.clone()], i + 1));
        }
        let mac = self.macros.get(&name).unwrap().clone();
        let mut j = i + 1;
        let body;
        match &mac.params {
            None => {
                body = mac.body.clone();
            }
            Some(params) => {
                // read argument list
                if !toks.get(j).map(|t| t.is_punct("(")).unwrap_or(false) {
                    // function-like macro without parens: not an invocation
                    return Ok((vec![t.clone()], i + 1));
                }
                let (args, nj) = self.read_args(toks, j, params.len(), mac.variadic)?;
                j = nj;
                // substitute
                body = self.substitute(&mac, params, &args, t)?;
            }
        }
        // recursively expand the substituted body
        self.expanding.insert(name.clone());
        let eof = Token { kind: TokKind::Eof, text: String::new(), file: t.file.clone(), line: t.line, at_bol: false, has_space: false };
        let mut input = body;
        input.push(eof);
        let mut out = Vec::new();
        let mut k = 0usize;
        while !input[k].is_eof() {
            if !input[k].at_bol {
                let (ts, nk) = self.expand_at(&input, k)?;
                out.extend(ts);
                k = nk;
            } else {
                out.push(input[k].clone());
                k += 1;
            }
        }
        self.expanding.remove(&name);
        if !out.is_empty() {
            out[0].has_space = t.has_space;
            out[0].at_bol = t.at_bol;
        }
        Ok((out, j))
    }

    fn read_args(&mut self, toks: &[Token], lparen: usize, nparams: usize, variadic: bool) -> Result<(Vec<Vec<Token>>, usize), String> {
        let mut j = lparen + 1;
        let mut args: Vec<Vec<Token>> = Vec::new();
        let mut cur: Vec<Token> = Vec::new();
        let mut depth = 0;
        loop {
            let t = &toks[j];
            if t.is_eof() { return Err("unterminated macro argument list".into()); }
            if depth == 0 && t.is_punct(")") {
                args.push(cur);
                j += 1;
                break;
            }
            if depth == 0 && t.is_punct(",") {
                // once we are collecting the variadic tail, commas stay inside it
                if variadic && args.len() >= nparams {
                    cur.push(t.clone());
                } else {
                    args.push(std::mem::take(&mut cur));
                }
                j += 1;
                continue;
            }
            if t.is_punct("(") { depth += 1; }
            if t.is_punct(")") { depth -= 1; }
            cur.push(t.clone());
            j += 1;
        }
        // empty arg list: ( ) with zero params
        if args.len() == 1 && args[0].is_empty() && nparams == 0 {
            args.clear();
        }
        while variadic && args.len() < nparams + 1 { args.push(Vec::new()); }
        while !variadic && args.len() < nparams { args.push(Vec::new()); }
        Ok((args, j))
    }

    fn substitute(&mut self, mac: &Macro, params: &[String], args: &[Vec<Token>], site: &Token) -> Result<Vec<Token>, String> {
        let body = &mac.body;
        let mut out: Vec<Token> = Vec::new();
        let mut i = 0;
        while i < body.len() {
            let t = &body[i];
            // # param  (stringify)
            if t.is_punct("#") && i + 1 < body.len() && body[i + 1].kind == TokKind::Ident {
                if let Some(pi) = params.iter().position(|p| p == &body[i + 1].text) {
                    let s = stringify(&args[pi]);
                    out.push(Token { kind: TokKind::Str(Rc::new(s)), text: String::new(), file: site.file.clone(), line: site.line, at_bol: false, has_space: false });
                    i += 2;
                    continue;
                }
            }
            // x ## y
            if i + 1 < body.len() && body[i + 1].is_punct("##") {
                // left side
                let lhs: Vec<Token> = if t.kind == TokKind::Ident {
                    if let Some(pi) = params.iter().position(|p| p == &t.text) {
                        args[pi].clone()
                    } else { vec![t.clone()] }
                } else { vec![t.clone()] };
                let mut acc: Vec<Token> = lhs;
                let mut k = i + 1;
                while k < body.len() && body[k].is_punct("##") {
                    let rhs_t = &body[k + 1];
                    let rhs: Vec<Token> = if rhs_t.kind == TokKind::Ident {
                        if let Some(pi) = params.iter().position(|p| p == &rhs_t.text) {
                            args[pi].clone()
                        } else { vec![rhs_t.clone()] }
                    } else { vec![rhs_t.clone()] };
                    // paste last of acc with first of rhs
                    if rhs.is_empty() {
                        // nothing
                    } else if acc.is_empty() {
                        acc = rhs;
                    } else {
                        let last = acc.pop().unwrap();
                        let first = &rhs[0];
                        let pasted_text = format!("{}{}", last.text_for_paste(), first.text_for_paste());
                        let pasted = crate::lexer::lex(site.file.clone(), &pasted_text)
                            .map_err(|e| format!("paste '{}' failed: {}", pasted_text, e))?;
                        acc.extend(pasted);
                        acc.extend(rhs[1..].iter().cloned());
                    }
                    k += 2;
                }
                // empty arg to ## becomes placemarker: fine
                out.extend(acc);
                i = k;
                continue;
            }
            // __VA_ARGS__
            if t.is_ident("__VA_ARGS__") && mac.variadic {
                let va = args.last().cloned().unwrap_or_default();
                out.extend(va.iter().cloned());
                i += 1;
                continue;
            }
            // plain parameter -> fully-expanded argument
            if t.kind == TokKind::Ident {
                if let Some(pi) = params.iter().position(|p| p == &t.text) {
                    let mut arg = args[pi].clone();
                    if !arg.is_empty() {
                        let eof = Token { kind: TokKind::Eof, text: String::new(), file: site.file.clone(), line: site.line, at_bol: false, has_space: false };
                        arg.push(eof);
                        let mut k = 0;
                        while !arg[k].is_eof() {
                            let (ts, nk) = self.expand_at(&arg, k)?;
                            out.extend(ts);
                            k = nk;
                        }
                    }
                    i += 1;
                    continue;
                }
            }
            out.push(t.clone());
            i += 1;
        }
        Ok(out)
    }

    // #if constant expression evaluation over tokens
    fn cond_expr(&mut self, toks: &[Token], i: &mut usize) -> Result<i64, String> {
        // collect and macro-expand the rest of the line
        let mut line_toks: Vec<Token> = Vec::new();
        let mut j = *i;
        while j < toks.len() && !toks[j].at_bol {
            let (ts, nj) = self.expand_at(toks, j)?;
            line_toks.extend(ts);
            j = nj;
        }
        // rewrite 'defined X' / 'defined(X)' before expansion already done — handle now
        let mut filtered: Vec<Token> = Vec::new();
        let mut k = 0;
        while k < line_toks.len() {
            if line_toks[k].is_ident("defined") {
                let mut name = None;
                if line_toks.get(k + 1).map(|t| t.is_punct("(")).unwrap_or(false)
                    && line_toks.get(k + 3).map(|t| t.is_punct(")")).unwrap_or(false) {
                    name = Some(line_toks[k + 2].text.clone());
                    k += 4;
                } else if line_toks.get(k + 1).map(|t| t.kind == TokKind::Ident).unwrap_or(false) {
                    name = Some(line_toks[k + 1].text.clone());
                    k += 2;
                }
                if let Some(nm) = name {
                    let v = if self.macros.contains_key(&nm) { 1 } else { 0 };
                    let anchor = line_toks.get(k).cloned().unwrap_or_else(|| filtered.last().cloned().unwrap_or_else(|| Token { kind: TokKind::Eof, text: String::new(), file: Rc::new("<if>".into()), line: 0, at_bol: false, has_space: false }));
                    filtered.push(Token { kind: TokKind::Num(NumVal { ival: v, fval: 0.0, is_float: false, ty_size: 4, is_unsigned: false }), text: String::new(), file: anchor.file, line: anchor.line, at_bol: false, has_space: false });
                    continue;
                }
            }
            filtered.push(line_toks[k].clone());
            k += 1;
        }
        // identifiers (not expanded) become 0
        for t in filtered.iter_mut() {
            if t.kind == TokKind::Ident {
                t.kind = TokKind::Num(NumVal { ival: 0, fval: 0.0, is_float: false, ty_size: 4, is_unsigned: false });
            }
        }
        // insert eof
        let (f, l) = filtered.last().map(|t| (t.file.clone(), t.line)).unwrap_or((Rc::new("<if>".into()), 0));
        filtered.push(Token { kind: TokKind::Eof, text: String::new(), file: f, line: l, at_bol: false, has_space: false });
        let mut ev = CondEval { toks: &filtered, i: 0 };
        let v = ev.ternary()?;
        *i = j;
        Ok(v)
    }
}

impl Token {
    fn text_for_paste(&self) -> String {
        match &self.kind {
            TokKind::Str(_) => "\"\"".into(), // approximate
            TokKind::Num(v) => {
                if v.is_float { v.fval.to_string() } else { v.ival.to_string() }
            }
            _ => self.text.clone(),
        }
    }
}

fn stringify(toks: &[Token]) -> Vec<u8> {
    // The result is the string literal CONTENT (no enclosing quotes):
    // quoting characters inside the argument get backslash-escaped.
    let mut s = String::new();
    for (i, t) in toks.iter().enumerate() {
        if i > 0 && t.has_space { s.push(' '); }
        match &t.kind {
            TokKind::Str(b) => {
                s.push('"');
                for &c in b.iter() {
                    match c {
                        b'"' => s.push_str("\\\\\""),
                        b'\\' => s.push_str("\\\\\\"),
                        _ => s.push(c as char),
                    }
                }
                s.push('"');
            }
            TokKind::Num(v) => {
                if v.is_float { s.push_str(&format!("{}", v.fval)); } else { s.push_str(&v.ival.to_string()); }
            }
            _ => {
                for ch in t.text.chars() {
                    match ch {
                        '"' => s.push_str("\\\\\""),
                        '\\' => s.push_str("\\\\\\"),
                        _ => s.push(ch),
                    }
                }
            }
        }
    }
    s.into_bytes()
}

struct CondEval<'a> { toks: &'a [Token], i: usize }

impl<'a> CondEval<'a> {
    fn peek(&self) -> &Token { &self.toks[self.i] }
    fn eat(&mut self, s: &str) -> bool {
        if self.peek().is_punct(s) { self.i += 1; true } else { false }
    }
    fn ternary(&mut self) -> Result<i64, String> {
        let c = self.lor()?;
        if self.eat("?") {
            let a = self.ternary()?;
            if !self.eat(":") { return Err("expected ':' in #if".into()); }
            let b = self.ternary()?;
            Ok(if c != 0 { a } else { b })
        } else { Ok(c) }
    }
    fn lor(&mut self) -> Result<i64, String> {
        let mut v = self.land()?;
        while self.eat("||") { let r = self.land()?; v = ((v != 0) || (r != 0)) as i64; }
        Ok(v)
    }
    fn land(&mut self) -> Result<i64, String> {
        let mut v = self.bor()?;
        while self.eat("&&") { let r = self.bor()?; v = ((v != 0) && (r != 0)) as i64; }
        Ok(v)
    }
    fn bor(&mut self) -> Result<i64, String> {
        let mut v = self.bxor()?;
        while self.peek().is_punct("|") { self.i += 1; let r = self.bxor()?; v |= r; }
        Ok(v)
    }
    fn bxor(&mut self) -> Result<i64, String> {
        let mut v = self.band()?;
        while self.peek().is_punct("^") { self.i += 1; let r = self.band()?; v ^= r; }
        Ok(v)
    }
    fn band(&mut self) -> Result<i64, String> {
        let mut v = self.eq()?;
        while self.peek().is_punct("&") { self.i += 1; let r = self.eq()?; v &= r; }
        Ok(v)
    }
    fn eq(&mut self) -> Result<i64, String> {
        let mut v = self.rel()?;
        loop {
            if self.eat("==") { let r = self.rel()?; v = (v == r) as i64; }
            else if self.eat("!=") { let r = self.rel()?; v = (v != r) as i64; }
            else { return Ok(v); }
        }
    }
    fn rel(&mut self) -> Result<i64, String> {
        let mut v = self.shift()?;
        loop {
            if self.eat("<=") { let r = self.shift()?; v = (v <= r) as i64; }
            else if self.eat(">=") { let r = self.shift()?; v = (v >= r) as i64; }
            else if self.eat("<") { let r = self.shift()?; v = (v < r) as i64; }
            else if self.eat(">") { let r = self.shift()?; v = (v > r) as i64; }
            else { return Ok(v); }
        }
    }
    fn shift(&mut self) -> Result<i64, String> {
        let mut v = self.add()?;
        loop {
            if self.eat("<<") { let r = self.add()?; v = v.wrapping_shl(r as u32); }
            else if self.eat(">>") { let r = self.add()?; v = v.wrapping_shr(r as u32); }
            else { return Ok(v); }
        }
    }
    fn add(&mut self) -> Result<i64, String> {
        let mut v = self.mul()?;
        loop {
            if self.eat("+") { let r = self.mul()?; v = v.wrapping_add(r); }
            else if self.eat("-") { let r = self.mul()?; v = v.wrapping_sub(r); }
            else { return Ok(v); }
        }
    }
    fn mul(&mut self) -> Result<i64, String> {
        let mut v = self.unary()?;
        loop {
            if self.eat("*") { let r = self.unary()?; v = v.wrapping_mul(r); }
            else if self.eat("/") { let r = self.unary()?; if r == 0 { v = 0 } else { v /= r; } }
            else if self.eat("%") { let r = self.unary()?; if r == 0 { v = 0 } else { v %= r; } }
            else { return Ok(v); }
        }
    }
    fn unary(&mut self) -> Result<i64, String> {
        if self.eat("!") { return Ok((self.unary()? == 0) as i64); }
        if self.eat("~") { return Ok(!self.unary()?); }
        if self.eat("-") { return Ok(-self.unary()?); }
        if self.eat("+") { return self.unary(); }
        self.primary()
    }
    fn primary(&mut self) -> Result<i64, String> {
        match &self.toks[self.i].kind {
            TokKind::Num(v) => { self.i += 1; Ok(v.ival) }
            TokKind::Punct if self.toks[self.i].text == "(" => {
                self.i += 1;
                let v = self.ternary()?;
                if !self.eat(")") { return Err("expected ')' in #if".into()); }
                Ok(v)
            }
            _ => Err(format!("bad token '{}' in #if", self.toks[self.i].text)),
        }
    }
}
