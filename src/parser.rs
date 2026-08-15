// Recursive descent parser producing a typed AST.
use crate::ast::*;
use crate::lexer::{NumVal, TokKind, Token};
use std::rc::Rc;
use std::collections::HashMap;

pub struct Parser {
    pub toks: Vec<Token>,
    i: usize,
    pub structs: Vec<StructDef>,
    pub globals: Vec<GlobalVar>,
    pub funcs: Vec<Func>,
    pub strings: Vec<(String, Vec<u8>)>,
    typedefs: HashMap<String, Ty>,
    pub enum_consts: HashMap<String, i64>,
    scopes: Vec<HashMap<String, LocalInfo>>,
    tag_scopes: Vec<HashMap<(String, bool), usize>>,
    cur_func: usize, // index into funcs
    label_counter: usize,
    static_counter: usize,
    str_counter: usize,
    func_sigs: HashMap<String, (Ty, Vec<Ty>, bool)>,
    param_names: std::cell::RefCell<Vec<Vec<String>>>, // stack of param name lists
    pub variadic_info: HashMap<String, usize>, // fn name -> number of named params
    enum_tags: HashMap<String, bool>,          // enum tag -> unsigned?
}

#[derive(Clone)]
struct LocalInfo {
    ty: Ty,
    offset: i64,
    static_name: Option<String>, // static local: global asm name
    uname: String,               // unique codegen name
}

pub fn parse(toks: Vec<Token>) -> Result<Parser, String> {
    let mut p = Parser {
        toks, i: 0,
        structs: Vec::new(),
        globals: Vec::new(),
        funcs: Vec::new(),
        strings: Vec::new(),
        typedefs: HashMap::new(),
        enum_consts: HashMap::new(),
        scopes: Vec::new(),
        tag_scopes: vec![HashMap::new()],
        cur_func: 0,
        label_counter: 0,
        static_counter: 0,
        str_counter: 0,
        func_sigs: HashMap::new(),
        param_names: std::cell::RefCell::new(Vec::new()),
        variadic_info: HashMap::new(),
        enum_tags: HashMap::new(),
    };
    p.program()?;
    Ok(p)
}

impl Parser {
    // ---- token helpers ----
    fn tk(&self) -> &Token { &self.toks[self.i] }
    fn tk_at(&self, n: usize) -> &Token { &self.toks[(self.i + n).min(self.toks.len() - 1)] }
    fn next(&mut self) -> Token { let t = self.toks[self.i].clone(); if self.i < self.toks.len() - 1 { self.i += 1; } t }
    fn eat(&mut self, s: &str) -> bool {
        if self.tk().is_punct(s) || self.tk().is_ident(s) { self.i += 1; true } else { false }
    }
    fn expect(&mut self, s: &str) -> Result<(), String> {
        if self.eat(s) { Ok(()) } else { Err(self.err(format!("expected '{}', got '{}'", s, self.tk().text))) }
    }
    fn err(&self, msg: String) -> String {
        let t = self.tk();
        format!("{}:{}: {}", t.file, t.line, msg)
    }

    fn is_typename(&self) -> bool {
        let t = self.tk();
        if t.kind != TokKind::Ident { return false; }
        const KW: &[&str] = &["void","char","short","int","long","float","double","signed","unsigned","_Bool","struct","union","enum","const","volatile","static","extern","auto","register","inline","restrict","_Atomic","typedef"];
        KW.contains(&t.text.as_str()) || self.typedefs.contains_key(&t.text)
    }

    fn program(&mut self) -> Result<(), String> {
        while !self.tk().is_eof() {
            self.top_level()?;
        }
        Ok(())
    }

    // ============ declarations ============

    #[allow(clippy::type_complexity)]
    fn declspec(&mut self) -> Result<(Ty, bool, bool, bool, bool), String> {
        let mut is_static = false;
        let mut is_extern = false;
        let mut is_typedef = false;
        let mut is_signed = true;
        let mut unsig = false;
        let mut base: Option<Ty> = None;
        let mut counter = 0; // int/char/... counter
        let mut nshort = 0;
        let mut nlong = 0;
        let mut saw_int = false;
        loop {
            let t = self.tk().clone();
            if t.kind != TokKind::Ident { break; }
            match t.text.as_str() {
                "typedef" => { is_typedef = true; self.i += 1; continue; }
                "static" => { is_static = true; self.i += 1; continue; }
                "extern" => { is_extern = true; self.i += 1; continue; }
                "const" | "volatile" | "auto" | "register" | "inline" | "restrict" | "_Atomic" => { self.i += 1; continue; }
                "__attribute__" | "__asm__" | "__extension__" | "__restrict" => {
                    self.i += 1;
                    if self.tk().is_punct("(") {
                        // skip balanced parens
                        let mut depth = 0;
                        loop {
                            if self.tk().is_eof() { break; }
                            if self.tk().is_punct("(") { depth += 1; }
                            if self.tk().is_punct(")") { depth -= 1; self.i += 1; if depth == 0 { break; } continue; }
                            self.i += 1;
                        }
                    }
                    continue;
                }
                "signed" => { is_signed = true; self.i += 1; continue; }
                "unsigned" => { unsig = true; self.i += 1; continue; }
                "void" => { base = Some(Ty::Void); self.i += 1; counter += 1; }
                "_Bool" => { base = Some(Ty::Bool); self.i += 1; counter += 1; }
                "char" => { base = Some(Ty::Char { unsig: false }); counter += 1; self.i += 1; }
                "short" => { nshort += 1; counter += 1; self.i += 1; }
                "int" => { saw_int = true; counter += 1; self.i += 1; }
                "long" => { nlong += 1; counter += 1; if nlong >= 3 { return Err(self.err("too many 'long'".into())); } self.i += 1; }
                "float" => { base = Some(Ty::Float); counter += 1; self.i += 1; }
                "double" => { base = Some(Ty::Double); counter += 1; self.i += 1; }
                "struct" | "union" => {
                    let ty = self.struct_or_union(&t.text)?;
                    base = Some(ty);
                    counter += 1;
                }
                "enum" => {
                    self.i += 1;
                    if self.tk().is_ident("class") { self.i += 1; }
                    let ty = self.enum_spec()?;
                    base = Some(ty);
                    counter += 1;
                }
                name if self.typedefs.contains_key(name) => {
                    // a typedef name is only the base type if no type specifiers precede it
                    if base.is_some() || saw_int || nshort > 0 || nlong > 0 { break; }
                    base = Some(self.typedefs[name].clone());
                    self.i += 1;
                    counter += 1;
                }
                _ => break,
            }
        }
        let ty = match base {
            Some(t) => t,
            None if nshort > 0 => Ty::Short { unsig },
            None if nlong >= 2 => Ty::LLong { unsig },
            None if nlong == 1 => Ty::Long { unsig },
            None if saw_int || unsig || !is_signed => Ty::Int { unsig },
            _ => return Err(self.err("type name expected".into())),
        };
        let use_unsig = unsig || (!is_signed && matches!(ty, Ty::Char { .. } | Ty::Short { .. } | Ty::Int { .. } | Ty::Long { .. } | Ty::LLong { .. }));
        let ty = apply_unsigned(ty, use_unsig);
        Ok((ty, is_static, is_extern, is_typedef, counter > 0))
    }

    fn struct_or_union(&mut self, kw: &str) -> Result<Ty, String> {
        self.i += 1;
        // attributes may appear between the keyword and the tag
        while self.tk().is_ident("__attribute__") {
            self.i += 1;
            if self.tk().is_punct("(") {
                let mut depth = 0;
                loop {
                    if self.tk().is_eof() { break; }
                    if self.tk().is_punct("(") { depth += 1; }
                    if self.tk().is_punct(")") { depth -= 1; self.i += 1; if depth == 0 { break; } continue; }
                    self.i += 1;
                }
            }
        }
        let mut tag = None;
        if self.tk().kind == TokKind::Ident {
            tag = Some(self.next().text);
        }
        let is_union = kw == "union";
        let key = |t: &Option<String>| -> Option<(String, bool)> { t.clone().map(|n| (n, is_union)) };
        // search tag scopes innermost-out
        let mut found: Option<usize> = None;
        if let Some(k) = key(&tag) {
            for sc in self.tag_scopes.iter().rev() {
                if let Some(&ix) = sc.get(&k) { found = Some(ix); break; }
            }
        }
        if !self.tk().is_punct("{") {
            // forward reference / tag use
            if let Some(ix) = found {
                return Ok(if is_union { Ty::Union(ix) } else { Ty::Struct(ix) });
            }
            self.structs.push(StructDef { name: tag, members: Vec::new(), size: 0, align: 1, is_union, complete: false });
            let ix = self.structs.len() - 1;
            if let Some(k) = key(&self.structs[ix].name.clone()) {
                self.tag_scopes.last_mut().unwrap().insert(k, ix);
            }
            return Ok(if is_union { Ty::Union(ix) } else { Ty::Struct(ix) });
        }
        // definition: bind in the CURRENT scope (shadowing outer tags)
        self.expect("{")?;
        let ix = match found {
            Some(ix) if self.tag_scopes.last().unwrap().values().any(|&v| v == ix) => ix,
            _ => {
                self.structs.push(StructDef { name: tag.clone(), members: Vec::new(), size: 0, align: 1, is_union, complete: false });
                let ix = self.structs.len() - 1;
                if let Some(k) = key(&tag) {
                    self.tag_scopes.last_mut().unwrap().insert(k, ix);
                }
                ix
            }
        };
        let mut members: Vec<Member> = Vec::new();
        let mut offset = 0usize;      // next free byte
        let mut max_align = 1usize;
        let mut bit_pos: Option<(usize, u32)> = None; // (unit byte offset, bit offset in unit)
        while !self.eat("}") {
            let (base, _st, _ex, _td, _) = self.declspec()?;
            let mut pending_packed = false;
            loop {
                // member-level __attribute__((packed))
                if self.tk().is_ident("__attribute__") {
                    self.i += 1;
                    if self.tk().is_punct("(") {
                        let mut depth = 0; let mut saw_packed = false;
                        loop {
                            if self.tk().is_eof() { break; }
                            if self.tk().is_punct("(") { depth += 1; }
                            if self.tk().is_punct(")") { depth -= 1; self.i += 1; if depth == 0 { break; } continue; }
                            if self.tk().is_ident("packed") { saw_packed = true; }
                            self.i += 1;
                        }
                        if saw_packed { pending_packed = true; }
                    }
                    continue;
                }
                if self.tk().is_punct(";") && !matches!(base, Ty::Struct(_) | Ty::Union(_)) {
                    // unnamed bitfield: int : 3;
                    if self.tk_at(1).is_punct(":") {
                        self.i += 1;
                        let ce = self.cond_expr()?;
                        let w = self.const_eval(&ce).ok_or_else(|| self.err("bitfield width must be constant".into()))? as u32;
                        self.layout_bitfield(&base, w, None, is_union, &mut offset, &mut max_align, &mut bit_pos, &mut members);
                        self.eat(",");
                        continue;
                    }
                    break;
                }
                let (name, ty) = self.declarator(&base)?;
                // bitfield member: name : width
                if self.tk().is_punct(":") && !name.is_empty() {
                    self.i += 1;
                    let ce = self.cond_expr()?;
                    let w = self.const_eval(&ce).ok_or_else(|| self.err("bitfield width must be constant".into()))? as u32;
                    self.layout_bitfield(&ty, w, Some(name), is_union, &mut offset, &mut max_align, &mut bit_pos, &mut members);
                    if !self.eat(",") { break; }
                    continue;
                }
                bit_pos = None; // non-bitfield member closes any open bit run
                let align = if pending_packed { 1 } else { ty.align(&self.structs) };
                let sz = ty.size(&self.structs);
                max_align = max_align.max(align);
                offset = (offset + align - 1) / align * align;
                if is_union { offset = 0; }
                let m_off = offset;
                offset += sz;
                if name.is_empty() {
                    // anonymous struct/union member: flatten its fields into the parent
                    if let Ty::Struct(ix2) | Ty::Union(ix2) = &ty {
                        let sub = self.structs[*ix2].members.clone();
                        let anon_is_union = self.structs[*ix2].is_union;
                        for m in sub {
                            members.push(Member { name: m.name, ty: m.ty, offset: if anon_is_union { m_off } else { m_off + m.offset }, bits: m.bits });
                        }
                    }
                } else {
                    members.push(Member { name, ty, offset: m_off, bits: None });
                }
                if !self.eat(",") { break; }
            }
            self.expect(";")?;
        }
        // account for a trailing bit run
        if let Some((uoff, bits)) = bit_pos {
            let end = uoff + (bits as usize + 7) / 8;
            offset = offset.max(end);
        }
        let size = ((offset + max_align - 1) / max_align * max_align).max(max_align);
        self.structs[ix] = StructDef { name: tag, members, size, align: max_align, is_union, complete: true };
        Ok(if is_union { Ty::Union(ix) } else { Ty::Struct(ix) })
    }

    fn layout_bitfield(
        &self, ty: &Ty, w: u32, name: Option<String>, is_union: bool,
        offset: &mut usize, max_align: &mut usize, bit_pos: &mut Option<(usize, u32)>,
        members: &mut Vec<Member>,
    ) {
        let unit = ty.size(&self.structs).max(1);
        *max_align = (*max_align).max(1);
        let start = match *bit_pos {
            Some((uoff, bit)) if !is_union && bit + w <= (unit as u32) * 8 && {
                // ensure the unit start is aligned for this type
                uoff % ty.align(&self.structs).max(1) == 0
            } => (uoff, bit),
            _ => {
                let align = ty.align(&self.structs).max(1);
                *offset = (*offset + align - 1) / align * align;
                if is_union { *offset = 0; }
                *max_align = (*max_align).max(align);
                (*offset, 0)
            }
        };
        *bit_pos = Some((start.0, start.1 + w));
        *offset = (*offset).max(start.0 + unit);
        if let Some(n) = name {
            members.push(Member { name: n, ty: ty.clone(), offset: start.0, bits: Some((start.1, w)) });
        }
    }

    fn enum_spec(&mut self) -> Result<Ty, String> {
        // optional tag
        let mut tag_name = None;
        if self.tk().kind == TokKind::Ident {
            tag_name = Some(self.next().text);
        }
        if !self.tk().is_punct("{") {
            // tag reference: reuse the recorded signedness of the definition
            let unsig = tag_name.as_ref().map(|t| self.enum_tags.get(t).copied().unwrap_or(false)).unwrap_or(false);
            return Ok(Ty::Enum { unsig });
        }
        self.expect("{")?;
        let mut val: i64 = 0;
        let mut any_neg = false;
        while !self.eat("}") {
            let name = match self.tk().kind {
                TokKind::Ident => self.next().text,
                _ => return Err(self.err("enum constant name expected".into())),
            };
            if self.eat("=") {
                let e = self.cond_expr()?;
                val = self.const_eval(&e).ok_or_else(|| self.err("enum value must be constant".into()))?;
            }
            self.enum_consts.insert(name, val);
            if val < 0 { any_neg = true; }
            val += 1;
            if !self.eat(",") { break; }
        }
        // break path leaves '}' unconsumed
        if self.tk().is_punct("}") { self.i += 1; }
        if let Some(t) = tag_name {
            self.enum_tags.insert(t, !any_neg);
        }
        Ok(Ty::Enum { unsig: !any_neg })
    }

    // parse pointer/array/function declarators around an identifier
    fn declarator(&mut self, base: &Ty) -> Result<(String, Ty), String> {
        let mut ty = base.clone();
        while self.tk().is_punct("*") {
            self.i += 1;
            ty = Ty::Ptr(Rc::new(ty));
            while self.tk().is_ident("const") || self.tk().is_ident("volatile") || self.tk().is_ident("restrict") || self.tk().is_ident("_Atomic") { self.i += 1; }
        }
        if self.tk().is_punct("(") && !self.is_start_of_params() {
            // nested declarator: '(' declarator ')' suffixes
            // parse inner once to get the name, compute outer suffix types,
            // then re-parse the inner chain with the real base (chibicc approach)
            let lparen = self.i;
            self.i += 1;
            let (name, _) = self.declarator(&Ty::Void)?;
            self.expect(")")?;
            let outer = self.apply_type_suffixes(ty)?;
            let after = self.i;
            // re-parse inner declarator tokens with the suffixed base
            self.i = lparen + 1;
            let (_, real) = self.declarator(&outer)?;
            self.expect(")")?;
            self.i = after;
            return Ok((name, real));
        }
        let name = match self.tk().kind {
            TokKind::Ident => self.next().text,
            _ => String::new(),
        };
        ty = self.apply_type_suffixes(ty)?;
        Ok((name, ty))
    }

    fn is_start_of_params(&self) -> bool {
        // "(" starts params if next token is ')' or typename or ident that is param name
        if !self.tk().is_punct("(") { return false; }
        let n = self.tk_at(1);
        if n.is_punct(")") { return true; }
        if n.is_punct("...") { return true; }
        let save_kw = ["void","char","short","int","long","float","double","signed","unsigned","_Bool","struct","union","enum","const"];
        if n.kind == TokKind::Ident && (save_kw.contains(&n.text.as_str()) || self.typedefs.contains_key(&n.text)) {
            return true;
        }
        false
    }

    fn apply_type_suffixes(&mut self, base: Ty) -> Result<Ty, String> {
        let mut ty = base;
        if self.tk().is_punct("(") {
            // function
            self.i += 1;
            let mut params: Vec<Ty> = Vec::new();
            let mut names: Vec<String> = Vec::new();
            let mut variadic = false;
            let mut no_proto = false;
            if self.tk().is_punct(")") {
                self.i += 1;
                no_proto = true;
            } else if self.tk().is_punct("void") && self.tk_at(1).is_punct(")") {
                self.i += 2;
            } else {
                loop {
                    if self.eat("...") { variadic = true; }
                    else {
                        let (b, _s, _e, _t, _) = self.declspec()?;
                        let (n, pty) = self.declarator(&b)?;
                        // adjust: array param -> pointer
                        let pty = match pty { Ty::Array(el, _) | Ty::VLA(el) => Ty::Ptr(el), t => t };
                        params.push(pty);
                        names.push(n);
                    }
                    if self.eat(",") { continue; }
                    self.expect(")")?;
                    break;
                }
            }
            self.param_names.borrow_mut().push(names);
            ty = Ty::Func { ret: Rc::new(ty), params, variadic, no_proto };
            // allow further suffixes? (arrays of functions invalid) stop
            return Ok(ty);
        }
        if self.tk().is_punct("[") {
            self.i += 1;
            // skip qualifiers in array declarators: [static 5], [const 5], ...
            while self.tk().is_ident("static") || self.tk().is_ident("const")
                || self.tk().is_ident("volatile") || self.tk().is_ident("restrict") || self.tk().is_ident("_Atomic") {
                self.i += 1;
            }
            if self.tk().is_punct("*") { self.i += 1; } // [*] unsized VLA param marker
            if self.tk().is_punct("]") {
                self.i += 1;
                let el = self.apply_type_suffixes(ty)?; // recurse: element type
                return Ok(Ty::VLA(Rc::new(el)));
            }
            let e = self.cond_expr()?;
            let n = self.const_eval(&e).ok_or_else(|| self.err("array size must be constant".into()))?;
            self.expect("]")?;
            let el = self.apply_type_suffixes(ty)?;
            return Ok(Ty::Array(Rc::new(el), n.max(0) as usize));
        }
        Ok(ty)
    }

    fn abstract_declarator(&mut self, base: &Ty) -> Result<Ty, String> {
        let mut ty = base.clone();
        while self.tk().is_punct("*") {
            self.i += 1;
            ty = Ty::Ptr(Rc::new(ty));
            while self.tk().is_ident("const") || self.tk().is_ident("volatile") { self.i += 1; }
        }
        // suffixes without name
        if self.tk().is_punct("[") {
            self.i += 1;
            // skip qualifiers in array declarators: [static 5], [const 5], ...
            while self.tk().is_ident("static") || self.tk().is_ident("const")
                || self.tk().is_ident("volatile") || self.tk().is_ident("restrict") || self.tk().is_ident("_Atomic") {
                self.i += 1;
            }
            if self.tk().is_punct("*") { self.i += 1; } // [*] unsized VLA param marker
            if self.tk().is_punct("]") { self.i += 1; } else {
                let e = self.cond_expr()?;
                let n = self.const_eval(&e).ok_or_else(|| self.err("array size must be constant".into()))?;
                self.expect("]")?;
                let el = self.abstract_declarator(&base)?;
                return Ok(Ty::Array(Rc::new(el), n.max(0) as usize));
            }
            let el = self.abstract_declarator(&base)?;
            return Ok(Ty::VLA(Rc::new(el)));
        }
        // T (*...)(params) — pointer-to-function abstract declarator
        if self.tk().is_punct("(") && (self.tk_at(1).is_punct("*") || self.tk_at(1).is_ident("const") || self.tk_at(1).is_ident("restrict") || self.tk_at(1).is_ident("__attribute__")) {
            self.i += 1; // (
            let mut stars = 0;
            self.skip_attributes();
            while self.tk().is_punct("*") || self.tk().is_ident("const") || self.tk().is_ident("restrict") || self.tk().is_ident("volatile") || self.tk().is_ident("__attribute__") {
                if self.tk().is_ident("__attribute__") { self.skip_attributes(); continue; }
                if self.tk().is_punct("*") { stars += 1; }
                self.i += 1;
            }
            self.expect(")")?;
            // suffixes bind to the pointee: T (*)(args) = ptr-to-func-returning-T
            let inner = self.apply_type_suffixes(base.clone())?;
            let mut ty = inner;
            for _ in 0..stars { ty = Ty::Ptr(Rc::new(ty)); }
            return Ok(ty);
        }
        if self.tk().is_punct("(") && self.is_start_of_params() {
            // function type in abstract declarator — rare; treat as pointer target
            self.i += 1;
            let mut params = Vec::new();
            while !self.tk().is_punct(")") && !self.tk().is_eof() {
                let (b, _s, _e, _t, _) = self.declspec()?;
                let (_n, pty) = self.declarator(&b)?;
                params.push(pty);
                if !self.eat(",") { break; }
            }
            self.expect(")")?;
            return Ok(Ty::Ptr(Rc::new(Ty::Func { ret: Rc::new(ty), params, variadic: false, no_proto: false })));
        }
        Ok(ty)
    }

    // ============ top level ============

    fn top_level(&mut self) -> Result<(), String> {
        loop {
            if self.tk().is_punct(";") { self.i += 1; return Ok(()); }
            if self.tk().is_eof() { return Ok(()); }
            let (base, is_static, is_extern, is_typedef, _) = self.declspec()?;
            loop {
                let (name, ty) = self.declarator(&base)?;
                if name.is_empty() {
                    if self.tk().is_punct(";") { self.i += 1; return Ok(()); }
                    return Err(self.err("declaration name expected".into()));
                }
                if let Ty::Func { ret, params, variadic, .. } = &ty {
                    if is_typedef {
                        self.typedefs.insert(name, ty.clone());
                    } else {
                        self.func_sigs.insert(name.clone(), (ret.as_ref().clone(), params.clone(), *variadic));
                        if self.tk().is_punct("{") {
                            self.func_def(name, ret.as_ref().clone(), params.clone(), *variadic, is_static)?;
                            return Ok(());
                        }
                    }
                    self.skip_attributes();
                    if !self.eat(",") { self.eat(";"); return Ok(()); }
                    continue;
                }
                if is_typedef {
                    self.typedefs.insert(name, ty.clone());
                } else if is_extern && !self.tk().is_punct("=") {
                    // pure extern declaration: record only if unknown
                    if !self.globals.iter().any(|g| g.name == name) {
                        self.globals.push(GlobalVar { name: name.clone(), asm_name: name.clone(), ty: ty.clone(), init: None, is_static: true, extern_only: true });
                    }
                } else {
                    let init = if self.eat("=") { Some(self.initializer(&ty)?) } else { None };
                    let ty = match (&init, self.complete_vla(&ty, &Init::Expr(Expr::Num { val: 0, fval: 0.0, ty: Ty::Int { unsig: false } }))) {
                        _ => {
                            let mut t = ty.clone();
                            if let Some(i) = &init {
                                if let Some(nt) = self.complete_vla(&t, i) { t = nt; }
                            }
                            t
                        }
                    };
                    match self.globals.iter_mut().find(|g| g.name == name) {
                        Some(g) => {
                            g.ty = ty.clone();
                            if let Some(i) = init { g.init = Some(i); }
                            g.is_static = is_static;
                            g.extern_only = false;
                        }
                        None => self.globals.push(GlobalVar { name: name.clone(), asm_name: name.clone(), ty: ty.clone(), init, is_static, extern_only: false }),
                    }
                }
                self.skip_attributes();
                if !self.eat(",") { self.eat(";"); return Ok(()); }
            }
        }
    }

    fn skip_attributes(&mut self) {
        while self.tk().is_ident("__attribute__") || self.tk().is_ident("__asm") || self.tk().is_ident("__asm__") {
            self.i += 1;
            if self.tk().is_punct("(") {
                let mut depth = 0;
                loop {
                    if self.tk().is_eof() { break; }
                    if self.tk().is_punct("(") { depth += 1; }
                    if self.tk().is_punct(")") { depth -= 1; self.i += 1; if depth == 0 { break; } continue; }
                    self.i += 1;
                }
            }
        }
    }

    fn func_def(&mut self, name: String, ret: Ty, params: Vec<Ty>, variadic: bool, is_static: bool) -> Result<(), String> {
        // parse param names: we need names — re-parse? We lost them in declarator.
        // Solution: parse body directly; param names were captured via scopes in declarator? No.
        self.scopes.clear();
        self.scopes.push(HashMap::new());
        self.tag_scopes.push(HashMap::new());
        // re-derive param names: we must have stored them — simplest: keep a side table filled by declarator.
        let names = self.param_names.borrow_mut().pop().unwrap_or_default();
        let mut frame_locals = Vec::new();
        let mut off: i64 = 0;
        let mut pnames = Vec::new();
        let mut orig_names: Vec<String> = Vec::new();
        for (idx, pty) in params.iter().enumerate() {
            let orig = names.get(idx).cloned().unwrap_or_else(|| format!("arg{}", idx));
            self.static_counter += 1;
            let pname = format!("{}#{}", orig, self.static_counter);
            orig_names.push(orig);
            let sz = pty.size(&self.structs).max(8);
            off += sz as i64;
            off = (off + 15) / 16 * 16;
            let offset = -off;
            frame_locals.push(LocalVar { name: pname.clone(), offset, ty: pty.clone() });
            pnames.push((pname, pty.clone()));
        }
        self.funcs.push(Func {
            name: name.clone(),
            ret: ret.clone(),
            params: pnames.clone(),
            variadic,
            local_label: name.clone(),
            is_static,
            body: None,
            frame: std::cell::RefCell::new(FrameInfo { locals: frame_locals.clone(), size: off as usize }),
        });
        self.cur_func = self.funcs.len() - 1;
        for (i, lv) in frame_locals.iter().enumerate() {
            self.scopes.last_mut().unwrap().insert(orig_names[i].clone(), LocalInfo { ty: lv.ty.clone(), offset: lv.offset, static_name: None, uname: lv.name.clone() });
        }
        // body
        self.expect("{")?;
        let body = self.block_stmts()?;
        self.funcs[self.cur_func].body = Some(body);
        // recompute frame size from locals
        let mut max_off = 0i64;
        for lv in self.funcs[self.cur_func].frame.borrow().locals.iter() {
            max_off = max_off.min(lv.offset - lv.ty.size(&self.structs) as i64 + 1).min(lv.offset);
        }
        let min = self.funcs[self.cur_func].frame.borrow().locals.iter().map(|l| l.offset).min().unwrap_or(0);
        let _ = max_off;
        let size = ((-min + 15) / 16 * 16) as usize;
        self.funcs[self.cur_func].frame.borrow_mut().size = size;
        self.scopes.clear();
        self.tag_scopes.pop();
        Ok(())
    }

    // ============ statements ============

    fn block_stmts(&mut self) -> Result<Stmt, String> {
        // assumes '{' consumed
        self.scopes.push(HashMap::new());
        self.tag_scopes.push(HashMap::new());
        let mut stmts = Vec::new();
        while !self.tk().is_punct("}") {
            if self.tk().is_eof() { return Err(self.err("unexpected EOF in block".into())); }
            stmts.push(self.stmt()?);
        }
        self.expect("}")?;
        self.scopes.pop();
        self.tag_scopes.pop();
        Ok(Stmt::Block(stmts))
    }

    fn new_label(&mut self) -> usize {
        self.label_counter += 1;
        self.label_counter
    }

    fn stmt(&mut self) -> Result<Stmt, String> {
        let t = self.tk().clone();
        if t.is_punct("{") {
            self.i += 1;
            return self.block_stmts();
        }
        if t.is_punct(";") {
            self.i += 1;
            return Ok(Stmt::Nop);
        }
        if t.kind == TokKind::Ident {
            match t.text.as_str() {
                "return" => {
                    self.i += 1;
                    if self.tk().is_punct(";") { self.i += 1; return Ok(Stmt::Return(None)); }
                    let e = self.expr()?;
                    self.expect(";")?;
                    return Ok(Stmt::Return(Some(e)));
                }
                "if" => {
                    self.i += 1;
                    self.expect("(")?;
                    let c = self.expr()?;
                    self.expect(")")?;
                    let th = Box::new(self.stmt()?);
                    let el = if self.eat("else") { Some(Box::new(self.stmt()?)) } else { None };
                    return Ok(Stmt::If { c, t: th, e: el });
                }
                "while" => {
                    self.i += 1;
                    self.expect("(")?;
                    let c = self.expr()?;
                    self.expect(")")?;
                    let body = Box::new(self.stmt()?);
                    return Ok(Stmt::While { cond: c, body });
                }
                "do" => {
                    self.i += 1;
                    let body = Box::new(self.stmt()?);
                    if !self.eat("while") { return Err(self.err("expected 'while'".into())); }
                    self.expect("(")?;
                    let c = self.expr()?;
                    self.expect(")")?;
                    self.expect(";")?;
                    return Ok(Stmt::DoWhile { body, cond: c });
                }
                "for" => {
                    self.i += 1;
                    self.expect("(")?;
                    self.scopes.push(HashMap::new());
                    self.tag_scopes.push(HashMap::new());
                    let init = if self.tk().is_punct(";") { self.i += 1; None }
                        else if self.is_typename() {
                            let s = self.declaration_stmt()?;
                            Some(Box::new(s))
                        } else {
                            let e = self.expr()?;
                            self.expect(";")?;
                            Some(Box::new(Stmt::Expr(e)))
                        };
                    let cond = if self.tk().is_punct(";") { None } else { Some(self.expr()?) };
                    self.expect(";")?;
                    let inc = if self.tk().is_punct(")") { None } else { Some(self.expr()?) };
                    self.expect(")")?;
                    let body = Box::new(self.stmt()?);
                    self.scopes.pop();
                    self.tag_scopes.pop();
                    return Ok(Stmt::For { init, cond, inc, body });
                }
                "break" => { self.i += 1; self.expect(";")?; return Ok(Stmt::Break); }
                "continue" => { self.i += 1; self.expect(";")?; return Ok(Stmt::Continue); }
                "switch" => {
                    self.i += 1;
                    self.expect("(")?;
                    let e = self.expr()?;
                    self.expect(")")?;
                    let body = Box::new(self.stmt()?);
                    return Ok(Stmt::Switch { e, body });
                }
                "case" => {
                    self.i += 1;
                    let ce = self.cond_expr()?; let lo = self.const_eval(&ce).ok_or_else(|| self.err("case label must be constant".into()))?;
                    let hi = if self.tk().is_punct("...") { self.i += 1; let ce2 = self.cond_expr()?; self.const_eval(&ce2).ok_or_else(|| self.err("case label must be constant".into()))? } else { lo };
                    self.expect(":")?;
                    let label = self.new_label();
                    let body = Box::new(self.stmt()?);
                    return Ok(Stmt::Case { lo, hi, label, body });
                }
                "default" => {
                    self.i += 1;
                    self.expect(":")?;
                    let label = self.new_label();
                    let body = Box::new(self.stmt()?);
                    return Ok(Stmt::Default { label, body });
                }
                "goto" => {
                    self.i += 1;
                    let name = match self.tk().kind { TokKind::Ident => self.next().text, _ => return Err(self.err("label name expected".into())) };
                    self.expect(";")?;
                    return Ok(Stmt::Goto(name));
                }
                _ if self.tk_at(1).is_punct(":") => {
                    // label
                    let name = self.next().text;
                    self.i += 1; // ':'
                    let body = Box::new(self.stmt()?);
                    return Ok(Stmt::Label(name, body));
                }
                _ => {}
            }
        }
        if self.is_typename() {
            return self.declaration_stmt();
        }
        let e = self.expr()?;
        self.expect(";")?;
        Ok(Stmt::Expr(e))
    }

    fn add_local(&mut self, name: &str, ty: &Ty, static_name: Option<String>) -> LocalInfo {
        self.static_counter += 1;
        let uname = format!("{}#{}", name, self.static_counter);
        let frame = &mut self.funcs[self.cur_func].frame.borrow_mut();
        let sz = ty.size(&self.structs).max(1) as i64;
        let align = ty.align(&self.structs) as i64;
        let mut off = frame.locals.iter().map(|l| l.offset).min().unwrap_or(0);
        off -= sz;
        // round DOWN to alignment (floor division for negative offsets)
        off = (off - (align - 1)) / align * align;
        frame.locals.push(LocalVar { name: uname.clone(), offset: off, ty: ty.clone() });
        let info = LocalInfo { ty: ty.clone(), offset: off, static_name, uname: uname.clone() };
        self.scopes.last_mut().unwrap().insert(name.to_string(), info.clone());
        info
    }

    fn declaration_stmt(&mut self) -> Result<Stmt, String> {
        let (base, is_static, _is_extern, is_typedef, _) = self.declspec()?;
        let mut decls = Vec::new();
        loop {
            let (name, ty) = self.declarator(&base)?;
            if name.is_empty() {
                if self.tk().is_punct(";") { self.i += 1; return Ok(Stmt::Nop); }
                return Err(self.err("variable name expected".into()));
            }
            if is_typedef { self.typedefs.insert(name, ty.clone()); }
            else {
                let static_name = if is_static {
                    self.static_counter += 1;
                    Some(format!("{}.static.{}", name, self.static_counter))
                } else { None };
                if let Some(sn) = &static_name {
                    // static local: emit as global
                    let init = if self.tk().is_punct("=") { self.i += 1; Some(self.initializer(&ty)?) } else { None };
                    let mut ety = ty.clone();
                    if let Some(i) = &init {
                        if let Some(nt) = self.complete_vla(&ety, i) { ety = nt; }
                    }
                    self.globals.push(GlobalVar { name: format!("static.{}", sn), asm_name: sn.clone(), ty: ety, init, is_static: true, extern_only: false });
                    let info = self.add_local(&name, &ty, Some(sn.clone()));
                    decls.push(Decl { name: info.uname, ty, init: None, is_static: true });
                    if self.eat(",") { continue; }
                    break;
                }
                let init = if self.eat("=") { Some(self.local_initializer(&ty)?) } else { None };
                let mut ety = ty.clone();
                if let Some(i) = &init {
                    if let Some(nt) = self.complete_vla(&ety, i) { ety = nt; }
                }
                let info = self.add_local(&name, &ety, None);
                decls.push(Decl { name: info.uname, ty: ety, init, is_static: false });
            }
            if !self.eat(",") { break; }
        }
        self.expect(";")?;
        Ok(Stmt::Decl(decls))
    }

    // global/static initializer (must be constant)
    fn initializer(&mut self, ty: &Ty) -> Result<Init, String> {
        if self.tk().is_punct("{") {
            self.i += 1;
            let mut items = Vec::new();
            let mut idx: Option<usize> = None;
            loop {
                if self.tk().is_punct("}") { break; }
                if self.tk().is_punct("[") {
                    self.i += 1;
                    let ce3 = self.cond_expr()?; let d = self.const_eval(&ce3).ok_or_else(|| self.err("designator must be constant".into()))?;
                    self.expect("]")?;
                    self.eat("=");
                    idx = Some(d as usize);
                    let v = self.initializer_elem(Some(ty))?;
                    items.push((idx, v));
                    idx = None;
                    if !self.eat(",") { break; }
                    continue;
                }
                if self.tk().is_punct(".") {
                    // designated: .field = ... — we record index via special encoding later
                    self.i += 1;
                    let fname = match self.tk().kind { TokKind::Ident => self.next().text, _ => return Err(self.err("field name expected".into())) };
                    self.expect("=")?;
                    // find field index for structs
                    let fidx = field_index(ty, &fname, &self.structs).ok_or_else(|| self.err(format!("no field '{}'", fname)))?;
                    let v = self.initializer_elem(Some(ty))?;
                    items.push((Some(fidx), v));
                    if !self.eat(",") { break; }
                    continue;
                }
                let v = self.initializer_elem(Some(ty))?;
                items.push((idx, v));
                idx = idx.map(|i| i + 1);
                if !self.eat(",") { break; }
            }
            self.expect("}")?;
            Ok(Init::Agg(items))
        } else {
            Ok(Init::Expr(self.assign_expr()?))
        }
    }

    fn initializer_elem(&mut self, pty: Option<&Ty>) -> Result<Init, String> {
        if self.tk().is_punct("{") {
            self.i += 1;
            let mut items: Vec<(Option<usize>, Init)> = Vec::new();
            let mut idx: Option<usize> = None;
            loop {
                if self.tk().is_punct("}") { break; }
                if self.tk().is_punct("[") {
                    self.i += 1;
                    let ce = self.cond_expr()?;
                    let d = self.const_eval(&ce).ok_or_else(|| self.err("designator must be constant".into()))?;
                    self.expect("]")?;
                    self.eat("=");
                    idx = Some(d as usize);
                    let v = self.initializer_elem(None)?;
                    items.push((idx, v));
                    idx = None;
                    if !self.eat(",") { break; }
                    continue;
                }
                if self.tk().is_punct(".") {
                    self.i += 1;
                    let fname = match self.tk().kind { TokKind::Ident => self.next().text, _ => return Err(self.err("field name expected".into())) };
                    self.eat("=");
                    let v = self.initializer_elem(None)?;
                    // resolve the field to its index when the parent type is known
                    let fi = pty.and_then(|t| field_index(t, &fname, &self.structs));
                    items.push((fi, v));
                    idx = fi.map(|i| i + 1);
                    if !self.eat(",") { break; }
                    continue;
                }
                let v = self.initializer_elem(None)?;
                items.push((idx, v));
                idx = idx.map(|i| i + 1);
                if !self.eat(",") { break; }
            }
            self.expect("}")?;
            Ok(Init::Agg(items))
        } else {
            Ok(Init::Expr(self.assign_expr()?))
        }
    }

    // local initializer (can be non-constant)
    fn local_initializer(&mut self, ty: &Ty) -> Result<Init, String> {
        // reuse: parse same shape, expressions allowed
        self.initializer(ty)
    }

    // char v[] = "str" / int v[] = {...}: derive missing array length
    fn complete_vla(&mut self, ty: &Ty, init: &Init) -> Option<Ty> {
        if let Ty::VLA(el) = ty {
            match init {
                Init::Expr(Expr::StrLit { len, .. }) => {
                    return Some(Ty::Array(el.clone(), *len));
                }
                Init::Agg(items) => {
                    let n = match items.last() {
                        Some((Some(i), _)) => i + 1,
                        _ => items.len(),
                    };
                    return Some(Ty::Array(el.clone(), n));
                }
                _ => {}
            }
        }
        None
    }

    // ============ expressions ============

    pub fn expr(&mut self) -> Result<Expr, String> {
        let mut e = self.assign_expr()?;
        while self.tk().is_punct(",") {
            self.i += 1;
            let r = self.assign_expr()?;
            let ty = r.ety().clone();
            e = Expr::Comma { l: Box::new(e), r: Box::new(r), ty };
        }
        Ok(e)
    }

    fn assign_expr(&mut self) -> Result<Expr, String> {
        let lhs = self.cond_expr()?;
        let ops = ["=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>="];
        let op = ops.iter().find(|o| self.tk().is_punct(o)).copied();
        if let Some(op) = op {
            self.i += 1;
            let mut rhs = self.assign_expr()?;
            let lty = lhs.ety().clone();
            // convert rhs to lhs type
            if lty.is_agg() {
                // struct assignment
                let (name, ty2) = self.struct_assign_target(&lhs)?;
                let _ = (name, ty2);
                return Ok(Expr::Assign { l: Box::new(lhs), r: Box::new(rhs), ty: lty });
            }
            let e = if op == "=" {
                let rhs = self.cast_to(rhs, &lty);
                Expr::Assign { l: Box::new(lhs), r: Box::new(rhs), ty: lty }
            } else {
                let bop_static: &'static str = match &op[..op.len() - 1] {
                    "+" => "+", "-" => "-", "*" => "*", "/" => "/", "%" => "%",
                    "&" => "&", "|" => "|", "^" => "^", "<<" => "<<", ">>" => ">>",
                    _ => "+",
                };
                let (le, re) = self.binary_convert(lhs.clone(), rhs, bop_static);
                let bty = le.ety().clone();
                let sum = Expr::Binary { op: bop_static, l: Box::new(le), r: Box::new(re), ty: bty };
                let sum = self.cast_to(sum, &lty);
                // the assignment target must remain the ORIGINAL (unconverted) lvalue
                Expr::Assign { l: Box::new(lhs), r: Box::new(sum), ty: lty }
            };
            return Ok(e);
        }
        Ok(lhs)
    }

    fn struct_assign_target(&mut self, _lhs: &Expr) -> Result<(String, Ty), String> { Ok((String::new(), Ty::Void)) }

    fn cond_expr(&mut self) -> Result<Expr, String> {
        let c = self.lor_expr()?;
        if self.tk().is_punct("?") {
            self.i += 1;
            let t = self.expr()?;
            self.expect(":")?;
            let f = self.cond_expr()?;
            let tty = t.ety().clone();
            let fty = f.ety().clone();
            let ty = if tty.is_float() || fty.is_float() { usual_arith(&tty, &fty) } else if tty.is_ptr() { tty } else if fty.is_ptr() { fty } else { usual_arith(&tty, &fty) };
            let t = self.cast_to(t, &ty);
            let f = self.cast_to(f, &ty);
            return Ok(Expr::Cond { c: Box::new(c), t: Box::new(t), f: Box::new(f), ty });
        }
        Ok(c)
    }

    fn lor_expr(&mut self) -> Result<Expr, String> {
        let mut l = self.land_expr()?;
        while self.tk().is_punct("||") {
            self.i += 1;
            let r = self.land_expr()?;
            l = Expr::Binary { op: "||", l: Box::new(l), r: Box::new(r), ty: Ty::Int { unsig: false } };
        }
        Ok(l)
    }
    fn land_expr(&mut self) -> Result<Expr, String> {
        let mut l = self.bor_expr()?;
        while self.tk().is_punct("&&") {
            self.i += 1;
            let r = self.bor_expr()?;
            l = Expr::Binary { op: "&&", l: Box::new(l), r: Box::new(r), ty: Ty::Int { unsig: false } };
        }
        Ok(l)
    }
    fn bor_expr(&mut self) -> Result<Expr, String> {
        let mut l = self.bxor_expr()?;
        while self.tk().is_punct("|") {
            self.i += 1;
            let r = self.bxor_expr()?;
            let (l2, r2) = self.binary_convert(l, r, "|");
            let ty = l2.ety().clone();
            l = Expr::Binary { op: "|", l: Box::new(l2), r: Box::new(r2), ty };
        }
        Ok(l)
    }
    fn bxor_expr(&mut self) -> Result<Expr, String> {
        let mut l = self.band_expr()?;
        while self.tk().is_punct("^") {
            self.i += 1;
            let r = self.band_expr()?;
            let (l2, r2) = self.binary_convert(l, r, "^");
            let ty = l2.ety().clone();
            l = Expr::Binary { op: "^", l: Box::new(l2), r: Box::new(r2), ty };
        }
        Ok(l)
    }
    fn band_expr(&mut self) -> Result<Expr, String> {
        let mut l = self.eq_expr()?;
        while self.tk().is_punct("&") {
            self.i += 1;
            let r = self.eq_expr()?;
            let (l2, r2) = self.binary_convert(l, r, "&");
            let ty = l2.ety().clone();
            l = Expr::Binary { op: "&", l: Box::new(l2), r: Box::new(r2), ty };
        }
        Ok(l)
    }
    fn eq_expr(&mut self) -> Result<Expr, String> {
        let mut l = self.rel_expr()?;
        loop {
            let op = if self.tk().is_punct("==") { "==" } else if self.tk().is_punct("!=") { "!=" } else { break };
            self.i += 1;
            let r = self.rel_expr()?;
            let (l2, r2) = self.binary_convert(l, r, op);
            l = Expr::Binary { op, l: Box::new(l2), r: Box::new(r2), ty: Ty::Int { unsig: false } };
        }
        Ok(l)
    }
    fn rel_expr(&mut self) -> Result<Expr, String> {
        let mut l = self.shift_expr()?;
        loop {
            let op = if self.tk().is_punct("<") { "<" } else if self.tk().is_punct("<=") { "<=" }
                else if self.tk().is_punct(">") { ">" } else if self.tk().is_punct(">=") { ">=" } else { break };
            self.i += 1;
            let r = self.shift_expr()?;
            // > and >= flip to < <= with swapped operands
            match op {
                ">" | ">=" => {
                    let newop = if op == ">" { "<" } else { "<=" };
                    let (l2, r2) = self.binary_convert(r, l, newop);
                    l = Expr::Binary { op: newop, l: Box::new(l2), r: Box::new(r2), ty: Ty::Int { unsig: false } };
                }
                _ => {
                    let (l2, r2) = self.binary_convert(l, r, op);
                    l = Expr::Binary { op, l: Box::new(l2), r: Box::new(r2), ty: Ty::Int { unsig: false } };
                }
            }
        }
        Ok(l)
    }
    fn shift_expr(&mut self) -> Result<Expr, String> {
        let mut l = self.add_expr()?;
        loop {
            let op = if self.tk().is_punct("<<") { "<<" } else if self.tk().is_punct(">>") { ">>" } else { break };
            self.i += 1;
            let r = self.add_expr()?;
            let (l2, r2) = self.binary_convert(l, r, op);
            let ty = l2.ety().clone();
            l = Expr::Binary { op, l: Box::new(l2), r: Box::new(r2), ty };
        }
        Ok(l)
    }
    fn add_expr(&mut self) -> Result<Expr, String> {
        let mut l = self.mul_expr()?;
        loop {
            let op = if self.tk().is_punct("+") { "+" } else if self.tk().is_punct("-") { "-" } else { break };
            self.i += 1;
            let r = self.mul_expr()?;
            let (l2, r2) = self.binary_convert(l, r, op);
            let ty = l2.ety().clone();
            l = Expr::Binary { op, l: Box::new(l2), r: Box::new(r2), ty };
        }
        Ok(l)
    }
    fn mul_expr(&mut self) -> Result<Expr, String> {
        let mut l = self.cast_expr()?;
        loop {
            let op = if self.tk().is_punct("*") { "*" } else if self.tk().is_punct("/") { "/" }
                else if self.tk().is_punct("%") { "%" } else { break };
            self.i += 1;
            let r = self.cast_expr()?;
            let (l2, r2) = self.binary_convert(l, r, op);
            let ty = l2.ety().clone();
            l = Expr::Binary { op, l: Box::new(l2), r: Box::new(r2), ty };
        }
        Ok(l)
    }

    // apply usual conversions for arithmetic ops and pointer arithmetic
    fn binary_convert(&mut self, l: Expr, r: Expr, op: &str) -> (Expr, Expr) {
        let lty = l.ety().clone();
        let rty = r.ety().clone();
        // pointer arithmetic
        let l_ptr = lty.is_ptr() || lty.is_array();
        if op == "+" || op == "-" {
            if l_ptr && rty.is_integer() {
                let el = lty.base().clone();
                let scale = el.size(&self.structs).max(1) as i64;
                let r = self.cast_to(r, &Ty::Long { unsig: false });
                let r = if scale != 1 {
                    let rs = Expr::Num { val: scale, fval: 0.0, ty: Ty::Long { unsig: false } };
                    Expr::Binary { op: "*", l: Box::new(r), r: Box::new(rs), ty: Ty::Long { unsig: false } }
                } else { r };
                return (l, r);
            }
            if op == "+" && lty.is_integer() && (rty.is_ptr() || rty.is_array()) {
                let el = rty.base().clone();
                let scale = el.size(&self.structs).max(1) as i64;
                let l = self.cast_to(l, &Ty::Long { unsig: false });
                let l = if scale != 1 {
                    Expr::Binary { op: "*", l: Box::new(l), r: Box::new(Expr::Num { val: scale, fval: 0.0, ty: Ty::Long { unsig: false } }), ty: Ty::Long { unsig: false } }
                } else { l };
                return (l, r);
            }
            if op == "-" && (lty.is_ptr() || lty.is_array()) && (rty.is_ptr() || rty.is_array()) {
                return (l, r); // codegen handles ptr-ptr diff
            }
        }
        if matches!(op, "==" | "!=" | "<" | "<=" ) && (lty.is_ptr() || lty.is_array()) && rty.is_integer() {
            let r = self.cast_to(r, &lty);
            return (l, r);
        }
        if matches!(op, "==" | "!=" | "<" | "<=" ) && lty.is_integer() && (rty.is_ptr() || rty.is_array()) {
            let l2 = self.cast_to(l, &rty);
            return (l2, r);
        }
        // shifts: promote each side to int
        if op == "<<" || op == ">>" {
            let l = self.int_promote(l);
            let r = self.int_promote(r);
            let ty = l.ety().clone();
            let _ = r.ety();
            return (l, self.cast_to(r, &ty));
        }
        if matches!(op, "==" | "!=" | "<" | "<=" | ">" | ">=" | "&&" | "||") {
            // comparisons yield int; operands to common type if numeric
            if lty.is_numeric() && rty.is_numeric() {
                let ty = usual_arith(&lty, &rty);
                let l2 = self.cast_to(l, &ty);
                let r2 = self.cast_to(r, &ty);
                return (l2, r2);
            }
            return (l, r);
        }
        if lty.is_integer() && rty.is_integer() {
            let ty = usual_arith(&lty, &rty);
            let l2 = self.cast_to(l, &ty);
            let r2 = self.cast_to(r, &ty);
            return (l2, r2);
        }
        if lty.is_float() || rty.is_float() {
            let ty = usual_arith(&lty, &rty);
            return (self.cast_to(l, &ty), self.cast_to(r, &ty));
        }
        (l, r)
    }

    fn int_promote(&mut self, e: Expr) -> Expr {
        let ty = e.ety().clone();
        if !ty.is_integer() { return e; }
        if ty.rank() < 3 || matches!(ty, Ty::Enum { .. }) {
            return self.cast_to(e, &Ty::Int { unsig: false });
        }
        e
    }

    fn cast_expr(&mut self) -> Result<Expr, String> {
        // GNU statement expression: ({ ... })
        if self.tk().is_punct("(") && self.tk_at(1).is_punct("{") {
            self.i += 2;
            let body = self.block_stmts()?;
            self.expect(")")?;
            let ty = match last_expr_of(&body) {
                Some(e) => e.ety().clone(),
                None => Ty::Void,
            };
            return Ok(Expr::StmtExpr { body: Box::new(body), ty });
        }
        if self.tk().is_punct("(") && (self.is_typename_at(1) || self.tk_at(1).is_ident("__attribute__")) {
            // cast
            self.i += 1;
            let (base, _s, _e, _t, _) = self.declspec()?;
            self.skip_attributes();
            let ty = self.abstract_declarator(&base)?;
            self.expect(")")?;
            if self.tk().is_punct("{") {
                // compound literal: materialize as an anonymous static object
                self.static_counter += 1;
                let anon = format!(".compound.{}", self.static_counter);
                let init = self.initializer(&ty)?;
                self.globals.push(GlobalVar { name: anon.clone(), asm_name: anon.clone(), ty: ty.clone(), init: Some(init), is_static: true, extern_only: false });
                let pty = Ty::Ptr(std::rc::Rc::new(ty.clone()));
                return Ok(Expr::Addr { base: Box::new(Expr::Var { name: anon, ty }), ty: pty });
            }
            let e = self.cast_expr()?;
            return Ok(self.cast_to(e, &ty));
        }
        self.unary_expr()
    }

    fn is_typename_at(&self, n: usize) -> bool {
        // lookahead without consuming: hack by temporarily checking token
        let t = self.tk_at(n);
        if t.kind != TokKind::Ident { return false; }
        const KW: &[&str] = &["void","char","short","int","long","float","double","signed","unsigned","_Bool","struct","union","enum","const","volatile"];
        KW.contains(&t.text.as_str()) || self.typedefs.contains_key(&t.text)
    }

    fn unary_expr(&mut self) -> Result<Expr, String> {
        let t = self.tk().clone();
        if t.is_punct("+") {
            self.i += 1;
            let e = self.cast_expr()?;
            return Ok(self.int_promote(e));
        }
        if t.is_punct("-") {
            self.i += 1;
            let e = self.cast_expr()?;
            let e = self.int_promote(e);
            let ty = e.ety().clone();
            // fold constants
            if let Expr::Num { val, fval, .. } = &e {
                return Ok(Expr::Num { val: -val, fval: -fval, ty });
            }
            return Ok(Expr::Unary { op: "-", e: Box::new(e), ty });
        }
        if t.is_punct("!") {
            self.i += 1;
            let e = self.cast_expr()?;
            return Ok(Expr::Unary { op: "!", e: Box::new(e), ty: Ty::Int { unsig: false } });
        }
        if t.is_punct("~") {
            self.i += 1;
            let e = self.cast_expr()?;
            let e = self.int_promote(e);
            let ty = e.ety().clone();
            return Ok(Expr::Unary { op: "~", e: Box::new(e), ty });
        }
        if t.is_punct("&") {
            self.i += 1;
            let e = self.cast_expr()?;
            let ty = e.ety().clone();
            let pty = if ty.is_array() { Ty::Ptr(Rc::new(ty.base().clone())) } else { Ty::Ptr(Rc::new(ty)) };
            return Ok(Expr::Addr { base: Box::new(e), ty: pty });
        }
        if t.is_punct("*") {
            self.i += 1;
            let e = self.cast_expr()?;
            let ety = e.ety().clone();
            let base = ety.base().clone();
            if matches!(ety, Ty::Void) { return Err(self.err("cannot dereference void".into())); }
            return Ok(Expr::Deref { base: Box::new(e), ty: base });
        }
        if t.is_punct("++") || t.is_punct("--") {
            let op: &'static str = if t.text == "++" { "++pre" } else { "--pre" };
            self.i += 1;
            let e = self.cast_expr()?;
            let ty = e.ety().clone();
            return Ok(Expr::PostIncDec { op, e: Box::new(e), ty });
        }
        if t.is_ident("sizeof") {
            // sizeof(typename) or sizeof expr
            if self.tk_at(1).is_punct("(") && self.is_typename_at(2) {
                self.i += 2;
                let (base, _s, _e, _t, _) = self.declspec()?;
                let ty = self.abstract_declarator(&base)?;
                self.expect(")")?;
                let sz = ty.size(&self.structs) as i64;
                return Ok(Expr::Num { val: sz, fval: sz as f64, ty: Ty::Long { unsig: true } });
            }
            self.i += 1;
            let e = self.unary_expr()?;
            let ty = e.ety().clone();
            let sz = ty.size(&self.structs) as i64;
            return Ok(Expr::Num { val: sz, fval: sz as f64, ty: Ty::Long { unsig: true } });
        }
        if t.is_ident("_Alignof") {
            self.i += 1;
            self.expect("(")?;
            let (base, _s, _e, _t, _) = self.declspec()?;
            let ty = self.abstract_declarator(&base)?;
            self.expect(")")?;
            return Ok(Expr::Num { val: ty.align(&self.structs) as i64, fval: 0.0, ty: Ty::Long { unsig: true } });
        }
        self.postfix_expr()
    }

    fn postfix_expr(&mut self) -> Result<Expr, String> {
        let mut e = self.primary()?;
        loop {
            if self.tk().is_punct("(") {
                self.i += 1;
                let mut args = Vec::new();
                if !self.tk().is_punct(")") {
                    loop {
                        let a = self.assign_expr()?;
                        args.push(a);
                        if !self.eat(",") { break; }
                    }
                }
                self.expect(")")?;
                // apply parameter type conversions for direct calls
                let direct_name = match &e {
                    Expr::Var { name, .. } => Some(name.clone()),
                    Expr::Addr { base, .. } => {
                        if let Expr::Var { name, .. } = &**base { Some(name.clone()) } else { None }
                    }
                    _ => None,
                };
                if let Some(n) = direct_name {
                    // ensure signature registered (implicit decl)
                    if !self.func_sigs.contains_key(&n) {
                        self.func_sigs.entry(n.clone()).or_insert((Ty::Int { unsig: false }, Vec::new(), false));
                    }
                    if let Some((_ret, params, variadic)) = self.func_sigs.get(&n) {
                        if *variadic {
                            self.variadic_info.insert(n.clone(), params.len());
                        }
                    }
                    self.convert_args_pub(&n, &mut args);
                }
                // determine return type
                let ret = self.call_ret_type(&e)?;
                e = Expr::Call { callee: Box::new(e), args, ret };
                continue;
            }
            if self.tk().is_punct("[") {
                self.i += 1;
                let idx = self.expr()?;
                self.expect("]")?;
                let (l2, r2) = self.binary_convert(e, idx, "+");
                let bty = l2.ety().clone();
                let sum = Expr::Binary { op: "+", l: Box::new(l2), r: Box::new(r2), ty: bty };
                let ty = sum.ety().base().clone();
                e = Expr::Deref { base: Box::new(sum), ty };
                continue;
            }
            if self.tk().is_punct(".") || self.tk().is_punct("->") {
                let arrow = self.tk().text == "->";
                self.i += 1;
                let fname = match self.tk().kind { TokKind::Ident => self.next().text, _ => return Err(self.err("field name expected".into())) };
                if arrow {
                    let pty = e.ety().clone();
                    let bty = pty.base().clone();
                    e = Expr::Deref { base: Box::new(e), ty: bty };
                }
                let ty = e.ety().clone();
                let (fty, off, mbits) = match &ty {
                    Ty::Struct(ix) | Ty::Union(ix) => {
                        let m = self.structs[*ix].members.iter().find(|m| m.name == fname);
                        match m { Some(mm) => (mm.ty.clone(), mm.offset, mm.bits), None => return Err(self.err(format!("no member '{}' in struct", fname))) }
                    }
                    _ => return Err(self.err("'.', not struct or union".into())),
                };
                let offset = off;
                e = Expr::Member { obj: Box::new(e), field: fname, fty: fty.clone(), offset, bits: mbits, ty: fty };
                continue;
            }
            if self.tk().is_punct("++") || self.tk().is_punct("--") {
                let op: &'static str = if self.tk().text == "++" { "++post" } else { "--post" };
                self.i += 1;
                let ty = e.ety().clone();
                e = Expr::PostIncDec { op, e: Box::new(e), ty };
                continue;
            }
            break;
        }
        Ok(e)
    }

    fn call_ret_type(&mut self, callee: &Expr) -> Result<Ty, String> {
        // callee can be: Addr{Var(func name)} (our func exprs) | Var | Deref(func ptr) | Ptr(Func) expr
        if let Expr::Addr { base, .. } = callee {
            if let Expr::Var { name, .. } = &**base {
                if let Some((ret, params, variadic)) = self.func_sigs.get(name).cloned() {
                    let _ = (params, variadic);
                    return Ok(ret);
                }
                self.func_sigs.insert(name.clone(), (Ty::Int { unsig: false }, Vec::new(), true));
                return Ok(Ty::Int { unsig: false });
            }
        }
        if let Expr::Var { name, .. } = callee {
            if let Some((ret, params, variadic)) = self.func_sigs.get(name).cloned() {
                // register implicit decl
                let _ = (params, variadic);
                return Ok(ret);
            }
            // implicit declaration: int f()
            self.func_sigs.insert(name.clone(), (Ty::Int { unsig: false }, Vec::new(), true));
            return Ok(Ty::Int { unsig: false });
        }
        let ty = callee.ety().clone();
        if let Ty::Ptr(inner) = &ty {
            if let Ty::Func { ret, .. } = &**inner { return Ok((**ret).clone()); }
        }
        if let Ty::Func { ret, .. } = &ty { return Ok(ret.as_ref().clone()); }
        Err(self.err("called object is not a function".into()))
    }

    // convert function args to parameter types when prototype known (public shim)
    pub fn convert_args_pub(&mut self, name: &str, args: &mut Vec<Expr>) {
        self.convert_args(name, args);
    }

    fn convert_args(&mut self, name: &str, args: &mut Vec<Expr>) {
        if let Some((_ret, params, variadic)) = self.func_sigs.get(name).cloned() {
            for (i, a) in args.iter_mut().enumerate() {
                if i < params.len() {
                    let pt = params[i].clone();
                    *a = self.cast_to(a.clone(), &pt);
                } else if !variadic {
                    // extra args: apply default promotions
                    *a = self.default_promote(a.clone());
                } else {
                    *a = self.default_promote(a.clone());
                }
            }
        } else {
            for a in args.iter_mut() {
                *a = self.default_promote(a.clone());
            }
        }
    }

    fn default_promote(&mut self, e: Expr) -> Expr {
        let ty = e.ety().clone();
        match ty {
            Ty::Bool | Ty::Char { .. } | Ty::Short { .. } => self.cast_to(e, &Ty::Int { unsig: false }),
            Ty::Float => self.cast_to(e, &Ty::Double),
            Ty::Enum { unsig: false } => self.cast_to(e, &Ty::Int { unsig: false }),
            _ => e,
        }
    }

    fn primary(&mut self) -> Result<Expr, String> {
        let t = self.tk().clone();
        match &t.kind {
            TokKind::Num(v) => {
                self.i += 1;
                let ty = if v.is_float {
                    if v.ty_size == 4 { Ty::Float } else { Ty::Double }
                } else {
                    int_lit_ty(*v)
                };
                return Ok(Expr::Num { val: v.ival, fval: v.fval, ty });
            }
            TokKind::Str(bytes) => {
                self.i += 1;
                // adjacent string concatenation
                let mut data = (**bytes).clone();
                while let TokKind::Str(b2) = &self.tk().kind {
                    data.extend_from_slice(b2);
                    self.i += 1;
                }
                let n = data.len();
                data.push(0);
                let label = format!(".Lstr.{}", self.str_counter);
                self.str_counter += 1;
                self.strings.push((label.clone(), data.clone()));
                let ty = Ty::Array(Rc::new(Ty::Char { unsig: false }), data.len());
                let _ = n;
                return Ok(Expr::StrLit { label, len: data.len(), ty });
            }
            TokKind::Ident => {
                // identifier
                self.i += 1;
                let name = t.text.clone();
                // enum constant?
                if let Some(v) = self.enum_consts.get(&name) {
                    return Ok(Expr::Num { val: *v, fval: *v as f64, ty: Ty::Enum { unsig: false } });
                }
                // local?
                for sc in self.scopes.iter().rev() {
                    if let Some(info) = sc.get(&name) {
                        if let Some(sn) = &info.static_name {
                            return Ok(Expr::Var { name: sn.clone(), ty: info.ty.clone() });
                        }
                        return Ok(Expr::Var { name: info.uname.clone(), ty: info.ty.clone() });
                    }
                }
                // global?
                if let Some(g) = self.globals.iter().find(|g| g.name == name) {
                    return Ok(Expr::Var { name: g.asm_name.clone(), ty: g.ty.clone() });
                }
                // function (declared or to-be-declared)?
                if self.func_sigs.contains_key(&name) || self.funcs.iter().any(|f| f.name == name) {
                    let (ret, params, var) = self.func_sigs.get(&name).cloned().unwrap_or((Ty::Int { unsig: false }, vec![], true));
                    let ty = Ty::Ptr(Rc::new(Ty::Func { ret: Rc::new(ret), params, variadic: var, no_proto: false }));
                    return Ok(Expr::Addr { base: Box::new(Expr::Var { name: name.clone(), ty: Ty::Void }), ty });
                }
                // undeclared identifier in non-call context: extern int assumption
                Ok(Expr::Var { name, ty: Ty::Int { unsig: false } })
            }
            TokKind::Punct if t.text == "(" => {
                self.i += 1;
                let e = self.expr()?;
                self.expect(")")?;
                return Ok(e);
            }
            _ => Err(self.err(format!("unexpected token '{}'", t.text))),
        }
    }

    pub fn cast_to(&mut self, e: Expr, ty: &Ty) -> Expr {
        let from = e.ety().clone();
        // fold constant casts
        if let Expr::Num { val, fval, .. } = &e {
            if ty.is_integer() && from.is_integer() {
                let v = trunc_int(*val, ty, &self.structs);
                return Expr::Num { val: v, fval: v as f64, ty: ty.clone() };
            }
            if ty.is_float() && from.is_float() {
                let v = if matches!(ty, Ty::Float) { *fval as f32 as f64 } else { *fval };
                return Expr::Num { val: 0, fval: v, ty: ty.clone() };
            }
        }
        if from == *ty { return e; }
        // array/function -> pointer decay happens at gen; wrap cast
        Expr::Cast { e: Box::new(e), ty: ty.clone() }
    }

    pub fn const_eval(&self, e: &Expr) -> Option<i64> {
        Some(match e {
            Expr::Num { val, fval, .. } => {
                let is_f = e.ety().is_float();
                if is_f { *fval as i64 } else { *val }
            }
            Expr::Unary { op, e, .. } => {
                let v = self.const_eval(e)?;
                match *op { "-" => -v, "~" => !v, "!" => (v == 0) as i64, _ => return None }
            }
            Expr::Binary { op, l, r, .. } => {
                let a = self.const_eval(l)?;
                let b = self.const_eval(r)?;
                match *op {
                    "+" => a.wrapping_add(b), "-" => a.wrapping_sub(b), "*" => a.wrapping_mul(b),
                    "/" => if b == 0 { 0 } else { a / b }, "%" => if b == 0 { 0 } else { a % b },
                    "<<" => a.wrapping_shl(b as u32), ">>" => a.wrapping_shr(b as u32),
                    "&" => a & b, "|" => a | b, "^" => a ^ b,
                    "==" => (a == b) as i64, "!=" => (a != b) as i64,
                    "<" => (a < b) as i64, "<=" => (a <= b) as i64,
                    ">" => (a > b) as i64, ">=" => (a >= b) as i64,
                    "&&" => (a != 0 && b != 0) as i64, "||" => (a != 0 || b != 0) as i64,
                    _ => return None,
                }
            }
            Expr::Cond { c, t, f, .. } => {
                if self.const_eval(c)? != 0 { self.const_eval(t)? } else { self.const_eval(f)? }
            }
            Expr::Cast { e, ty } => {
                let v = self.const_eval(e)?;
                trunc_int(v, ty, &self.structs)
            }
            Expr::Comma { r, .. } => self.const_eval(r)?,
            _ => return None,
        })
    }
}

// helper: does this Expr carry float flag? (we re-derive from ty)
pub fn is_float_const(e: &Expr) -> bool { e.ety().is_float() }

fn int_lit_ty(v: NumVal) -> Ty {
    match (v.ty_size, v.is_unsigned) {
        (1, false) => Ty::Char { unsig: false },
        (1, true) => Ty::Char { unsig: true },
        (2, false) => Ty::Short { unsig: false },
        (2, true) => Ty::Short { unsig: true },
        (4, false) => Ty::Int { unsig: false },
        (4, true) => Ty::Int { unsig: true },
        (8, false) => Ty::Long { unsig: false },
        (8, true) => Ty::Long { unsig: true },
        _ => Ty::Int { unsig: false },
    }
}

fn trunc_int(v: i64, ty: &Ty, structs: &[StructDef]) -> i64 {
    match ty.size(structs) {
        1 => v as i8 as i64,
        2 => v as i16 as i64,
        4 => v as i32 as i64,
        _ => v,
    }
}

fn apply_unsigned(ty: Ty, unsig: bool) -> Ty {
    if !unsig { return ty; }
    match ty {
        Ty::Char { .. } => Ty::Char { unsig: true },
        Ty::Short { .. } => Ty::Short { unsig: true },
        Ty::Int { .. } => Ty::Int { unsig: true },
        Ty::Long { .. } => Ty::Long { unsig: true },
        Ty::LLong { .. } => Ty::LLong { unsig: true },
        t => t,
    }
}

fn field_index(ty: &Ty, fname: &str, structs: &[StructDef]) -> Option<usize> {
    match ty {
        Ty::Struct(ix) | Ty::Union(ix) => structs[*ix].members.iter().position(|m| m.name == fname),
        _ => None,
    }
}

// Expr::ty accessor
pub trait ExprType { fn ety(&self) -> &Ty; }
impl ExprType for Expr {
    fn ety(&self) -> &Ty {
        match self {
            Expr::Num { ty, .. } | Expr::StrLit { ty, .. } | Expr::Var { ty, .. }
            | Expr::Member { ty, .. } | Expr::Deref { ty, .. } | Expr::Addr { ty, .. }
            | Expr::Cast { ty, .. } | Expr::Unary { ty, .. } | Expr::Binary { ty, .. }
            | Expr::Assign { ty, .. } | Expr::Cond { ty, .. } | Expr::Comma { ty, .. }
            | Expr::Call { ret: ty, .. } | Expr::PostIncDec { ty, .. } | Expr::AddrDiff { ty, .. }
            | Expr::StmtExpr { ty, .. } => ty,
            Expr::EnumConst(_) => unreachable!(),
        }
    }
}

// find the last expression statement of a block (for statement-expression values)
fn last_expr_of(s: &Stmt) -> Option<&Expr> {
    match s {
        Stmt::Block(v) => v.last().and_then(last_expr_of),
        Stmt::Expr(e) => Some(e),
        _ => None,
    }
}
