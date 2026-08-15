// ARM64 (AArch64) code generator. Stack-machine style: expressions leave their
// value in x0 (integer/pointer) or v0 (float), structs leave their address.
// Uses fp-relative locals and a sp-based scratch stack for temporaries.
use crate::ast::*;
use crate::parser::ExprType;
use std::fmt::Write;

pub struct Codegen<'a> {
    structs: &'a [StructDef],
    variadic: &'a std::collections::HashMap<String, usize>,
    globals: &'a [GlobalVar],
    funcs: &'a [Func],
    strings: &'a [(String, Vec<u8>)],
    out: String,
    lbl: usize,
    depth: usize,
    fn_idx: usize,
    fn_name: String,
    brk: Vec<String>,
    cont: Vec<String>,
}

pub fn generate(p: &crate::parser::Parser) -> String {
    let mut cg = Codegen {
        structs: &p.structs,
        variadic: &p.variadic_info,
        globals: &p.globals,
        funcs: &p.funcs,
        strings: &p.strings,
        out: String::new(),
        lbl: 0,
        depth: 0,
        fn_idx: 0,
        fn_name: String::new(),
        brk: Vec::new(),
        cont: Vec::new(),
    };
    cg.run();
    cg.out
}

impl<'a> Codegen<'a> {
    fn e(&mut self, s: &str) {
        // fp-relative immediates are limited to +-255 (unscaled form); route
        // larger offsets through scratch register x10 (caller-saved)
        if let Some(open) = s.find("[x29, #") {
            let num_start = open + 7;
            if let Some(close) = s[num_start..].find(']') {
                let lit = &s[num_start..num_start + close];
                if let Ok(v) = lit.parse::<i64>() {
                    if !(-240..=240).contains(&v) {
                        let av = v.unsigned_abs();
                        if av <= 4095 {
                            if v < 0 {
                                let _ = writeln!(self.out, "\tsub\tx10, x29, #{}", av);
                            } else {
                                let _ = writeln!(self.out, "\tadd\tx10, x29, #{}", av);
                            }
                        } else {
                            // large offsets: materialize the offset then add
                            self.emit_mov_imm("x10", v as u64);
                            let _ = writeln!(self.out, "\tadd\tx10, x29, x10");
                        }
                        let replaced = format!("{}[x10]{}", &s[..open], &s[num_start + close + 1..]);
                        let _ = writeln!(self.out, "{}", replaced);
                        return;
                    }
                }
            }
        }
        let _ = writeln!(self.out, "{}", s);
    }

    fn emit_mov_imm(&mut self, reg: &str, v: u64) {
        // 64-bit materialization (sign-extended negative values via two's complement)
        let chunks = [(v & 0xffff) as u32, ((v >> 16) & 0xffff) as u32, ((v >> 32) & 0xffff) as u32, ((v >> 48) & 0xffff) as u32];
        if chunks[1..].iter().all(|&c| c == 0) && chunks[0] <= 0xffff {
            let _ = writeln!(self.out, "\tmov\t{}, #{}", reg, chunks[0]);
            return;
        }
        let _ = writeln!(self.out, "\tmovz\t{}, #{}", reg, chunks[0]);
        for (i, cv) in chunks.iter().enumerate().skip(1) {
            if *cv != 0 {
                let _ = writeln!(self.out, "\tmovk\t{}, #{}, lsl #{}", reg, cv, i * 16);
            }
        }
    }
    fn new_label(&mut self, prefix: &str) -> String {
        self.lbl += 1;
        format!(".L{}.{}.{}", prefix, self.fn_idx, self.lbl)
    }
    fn tysize(&self, ty: &Ty) -> usize { ty.size(self.structs) }

    fn run(&mut self) {
        self.e("\t.section\t__TEXT,__text");
        // strings
        if !self.strings.is_empty() {
            self.e("\t.section\t__TEXT,__cstring");
            self.e("\t.p2align\t2");
            for (label, data) in self.strings {
                self.e(&format!("{}:", label));
                self.emit_bytes(data);
            }
        }
        // globals with data
        let mut bss: Vec<(String, usize, usize)> = Vec::new();
        for g in self.globals {
            if g.init.is_none() && g.extern_only && !g.asm_name.starts_with('.') { continue; } // extern decl
            let size = self.tysize(&g.ty);
            match &g.init {
                Some(init) => {
                    let (bytes, relocs) = self.build_data(&g.ty, init);
                    let is_zero = relocs.is_empty() && bytes.iter().all(|&b| b == 0);
                    if is_zero {
                        bss.push((g.asm_name.clone(), size, g.ty.align(self.structs)));
                    } else {
                        self.e("\t.section\t__DATA,__data");
                        self.e(&format!("\t.p2align\t{}", log2(g.ty.align(self.structs)).max(2)));
                        let lbl = if g.asm_name.starts_with('.') { g.asm_name.clone() } else { format!("_{}", g.asm_name) };
                        self.e(&format!("{}:", lbl));
                        self.emit_global_data(&bytes, &relocs);
                    }
                }
                None => bss.push((g.asm_name.clone(), size, g.ty.align(self.structs))),
            }
        }
        if !bss.is_empty() {
            self.e("\t.section\t__DATA,__bss");
        }
        for (name, size, align) in bss {
            self.e(&format!("\t.zerofill __DATA,__bss,_{},{},{}", name, size, log2(align).max(2)));
        }
        // functions
        self.e("\t.section\t__TEXT,__text");
        for (i, f) in self.funcs.iter().enumerate() {
            if f.body.is_none() { continue; }
            self.fn_idx = i;
            self.fn_name = f.name.clone();
            self.depth = 0;
            self.gen_func(f);
        }
    }

    fn gen_func(&mut self, f: &Func) {
        let frame = f.frame.borrow().size;
        if !f.is_static {
            self.e(&format!("\t.globl\t_{}", f.name));
        }
        self.e(&format!("\t.p2align\t2"));
        self.e(&format!("_{}:", f.name));
        // prologue: x29 anchors the frame; locals live in [sp, x29) below it
        self.e("\tstp\tx29, x30, [sp, #-16]!");
        self.e("\tmov\tx29, sp");
        let fsz = frame.max(16);
        if fsz <= 4000 {
            self.e(&format!("\tsub\tsp, sp, #{}", fsz));
        } else {
            self.emit_mov_imm("x11", fsz as u64);
            self.e("\tsub\tsp, sp, x11");
        }
        // store params into local slots
        let mut xi = 0usize; // int reg index
        let mut vi = 0usize; // float reg index
        for (name, ty) in &f.params {
            let off = f.frame.borrow().locals.iter().find(|l| &l.name == name).map(|l| l.offset).unwrap_or(0);
            if ty.is_agg() {
                // our convention: struct params passed as pointer in x register
                let r = xi; xi += 1;
                let size = self.tysize(ty);
                self.copy_mem_fp(off, &format!("x{}", r), size);
                continue;
            }
            if ty.is_float() {
                let (vr, width) = if matches!(ty, Ty::Float) { (float_reg(vi), "s") } else { (float_reg(vi), "d") };
                vi += 1;
                self.e(&format!("\tstr\t{}, [x29, #{}]", fmt_freg(width, vr), off));
            } else {
                let r = int_reg(xi); xi += 1;
                let s = self.tysize(ty);
                let instr = if s <= 4 { format!("str\tw{}, [x29, #{}]", r, off) } else { format!("str\tx{}, [x29, #{}]", r, off) };
                self.e(&format!("\t{}", instr));
            }
        }
        let epilogue = format!(".Lepi.{}", self.fn_idx);
        if let Some(body) = &f.body {
            self.gen_stmt(body);
        }
        self.e(&format!("{}:", epilogue));
        self.e("\tmov\tsp, x29");
        self.e("\tldp\tx29, x30, [sp], #16");
        self.e("\tret");
    }

    // copy size bytes from register-held pointer into fp-relative local
    fn copy_mem_fp(&mut self, off: i64, src: &str, size: usize) {
        let mut remaining = size;
        let mut o = 0i64;
        while remaining >= 16 {
            self.e(&format!("\tldp\tx8, x9, [{}, #{}]", src, o));
            self.e(&format!("\tstp\tx8, x9, [x29, #{}]", off + o));
            o += 16; remaining -= 16;
        }
        while remaining >= 8 {
            self.e(&format!("\tldr\tx8, [{}, #{}]", src, o));
            self.e(&format!("\tstr\tx8, [x29, #{}]", off + o));
            o += 8; remaining -= 8;
        }
        while remaining >= 4 {
            self.e(&format!("\tldr\tw8, [{}, #{}]", src, o));
            self.e(&format!("\tstr\tw8, [x29, #{}]", off + o));
            o += 4; remaining -= 4;
        }
        while remaining > 0 {
            self.e(&format!("\tldrb\tw8, [{}, #{}]", src, o));
            self.e(&format!("\tstrb\tw8, [x29, #{}]", off + o));
            o += 1; remaining -= 1;
        }
    }

    // ============ statements ============

    fn gen_stmt(&mut self, s: &Stmt) {
        match s {
            Stmt::Nop => {}
            Stmt::Expr(e) => { self.gen_expr(e); }
            Stmt::Return(e) => {
                if let Some(e) = e {
                    let ret = self.cur_ret_ty();
                    if ret.is_agg() {
                        let size = self.tysize(&ret);
                        self.gen_expr(e); // address of struct value in x0
                        if size <= 16 {
                            self.e("\tldr\tx1, [x0]");
                            if size > 8 { self.e("\tldr\tx2, [x0, #8]"); }
                            self.e("\tmov\tx0, x1");
                            if size > 8 { self.e("\tmov\tx1, x2"); }
                        } else {
                            // copy into sret x8
                            let mut rem = size; let mut o = 0;
                            while rem >= 8 {
                                self.e(&format!("\tldr\tx9, [x0, #{}]", o));
                                self.e(&format!("\tstr\tx9, [x8, #{}]", o));
                                o += 8; rem -= 8;
                            }
                            if rem > 0 {
                                self.e(&format!("\tldrb\tw9, [x0, #{}]", o));
                                self.e(&format!("\tstrb\tw9, [x8, #{}]", o));
                            }
                            self.e("\tmov\tx0, x8");
                        }
                    } else if ret.is_float() {
                        self.gen_expr(e);
                        // ensure correct reg width
                    } else {
                        self.gen_expr(e);
                        let s_ = self.tysize(&ret);
                        if s_ == 4 { self.e("\tmov\tw0, w0"); }
                        if s_ == 1 && ret.is_signed() { self.e("\tsxtb\tw0, w0"); }
                        if s_ == 2 && ret.is_signed() { self.e("\tsxth\tw0, w0"); }
                    }
                }
                self.e(&format!("\tb\t.Lepi.{}", self.fn_idx));
            }
            Stmt::Block(stmts) => { for s in stmts { self.gen_stmt(s); } }
            Stmt::If { c, t, e } => {
                let lelse = self.new_label("else");
                let lend = self.new_label("endif");
                self.gen_expr(c);
                self.cmp_zero(c.ety(), true);
                self.e(&format!("\tb.eq\t{}", lelse));
                self.gen_stmt(t);
                self.e(&format!("\tb\t{}", lend));
                self.e(&format!("{}:", lelse));
                if let Some(e) = e { self.gen_stmt(e); }
                self.e(&format!("{}:", lend));
            }
            Stmt::While { cond, body } => {
                let lbegin = self.new_label("while");
                let lend = self.new_label("wend");
                self.cont.push(lbegin.clone());
                self.brk.push(lend.clone());
                self.e(&format!("{}:", lbegin));
                self.gen_expr(cond);
                self.cmp_zero(cond.ety(), true);
                self.e(&format!("\tb.eq\t{}", lend));
                self.gen_stmt(body);
                self.e(&format!("\tb\t{}", lbegin));
                self.e(&format!("{}:", lend));
                self.brk.pop(); self.cont.pop();
            }
            Stmt::DoWhile { body, cond } => {
                let lbegin = self.new_label("do");
                let lcont = self.new_label("dcont");
                let lend = self.new_label("dend");
                self.cont.push(lcont.clone());
                self.brk.push(lend.clone());
                self.e(&format!("{}:", lbegin));
                self.gen_stmt(body);
                self.e(&format!("{}:", lcont));
                self.gen_expr(cond);
                self.cmp_zero(cond.ety(), true);
                self.e(&format!("\tb.ne\t{}", lbegin));
                self.e(&format!("{}:", lend));
                self.brk.pop(); self.cont.pop();
            }
            Stmt::For { init, cond, inc, body } => {
                let lbegin = self.new_label("for");
                let lcont = self.new_label("fcont");
                let lend = self.new_label("fend");
                if let Some(i) = init { self.gen_stmt(i); }
                self.e(&format!("{}:", lbegin));
                if let Some(c) = cond {
                    self.gen_expr(c);
                    self.cmp_zero(c.ety(), true);
                    self.e(&format!("\tb.eq\t{}", lend));
                }
                self.cont.push(lcont.clone());
                self.brk.push(lend.clone());
                self.gen_stmt(body);
                self.brk.pop(); self.cont.pop();
                self.e(&format!("{}:", lcont));
                if let Some(i) = inc { self.gen_expr(i); }
                self.e(&format!("\tb\t{}", lbegin));
                self.e(&format!("{}:", lend));
            }
            Stmt::Break => {
                if let Some(l) = self.brk.last() { let l = l.clone(); self.e(&format!("\tb\t{}", l)); }
            }
            Stmt::Continue => {
                if let Some(l) = self.cont.last() { let l = l.clone(); self.e(&format!("\tb\t{}", l)); }
            }
            Stmt::Switch { e: se, body } => {
                let lend = self.new_label("swend");
                let ldefault = self.new_label("swdef");
                let ty = se.ety().clone();
                let size = self.tysize(&ty);
                self.gen_expr(se);
                self.push(); // save switch value
                self.e("\tldr\tx15, [sp]");
                // collect cases
                let mut cases: Vec<(i64, i64, String)> = Vec::new();
                let mut has_default = false;
                collect_cases(body, self, &mut cases, &mut has_default, &ldefault);
                let default_target = cases.iter()
                    .enumerate()
                    .filter(|(i, _)| {
                        // default entries were pushed with lo==hi==0 marker; find real default via body scan
                        let _ = i; true
                    })
                    .find_map(|(_, c)| {
                        // The default case label equals the Stmt::Default label; identify by scanning again
                        None::<String>.or_else(|| None)
                    });
                let _ = default_target;
                for (lo, hi, lbl) in &cases {
                    let l = lbl.clone();
                    if lo == hi {
                        if size <= 4 { self.e(&format!("\tcmp\tw15, #{}", *lo as i32)); }
                        else {
                            self.mov_imm("x16", *lo as u64);
                            self.e("\tcmp\tx15, x16");
                        }
                        let _ = l.clone();
                        self.e(&format!("\tb.eq\t{}", l));
                    } else {
                        // range
                        if size <= 4 {
                            self.e(&format!("\tcmp\tw15, #{}", *lo as i32));
                            self.e(&format!("\tb.lt\t.Lskiprange.{}", self.lbl));
                        } else {
                            self.mov_imm("x16", *lo as u64);
                            self.e("\tcmp\tx15, x16");
                            self.e(&format!("\tb.lt\t.Lskiprange.{}", self.lbl));
                        }
                        let skip = format!(".Lskiprange.{}", self.lbl);
                        self.lbl += 1;
                        if size <= 4 { self.e(&format!("\tcmp\tw15, #{}", *hi as i32)); }
                        else { self.mov_imm("x16", *hi as u64); self.e("\tcmp\tx15, x16"); }
                        self.e(&format!("\tb.le\t{}", l));
                        self.e(&format!("{}:", skip));
                    }
                }
                let default_target = actual_default(body, self).unwrap_or_else(|| lend.clone());
                self.e(&format!("\tb\t{}", default_target));
                self.brk.push(lend.clone());
                self.gen_stmt(body);
                self.brk.pop();
                self.e(&format!("{}:", lend));
                self.pop("x15");
            }
            Stmt::Case { label, body, .. } | Stmt::Default { label, body } => {
                self.e(&format!(".Lcase.{}.{}:", self.fn_idx, label));
                self.gen_stmt(body);
            }
            Stmt::Goto(name) => {
                self.e(&format!("\tb\t.Lgoto.{}.{}", self.fn_idx, sanitize(name)));
            }
            Stmt::Label(name, body) => {
                self.e(&format!(".Lgoto.{}.{}:", self.fn_idx, sanitize(name)));
                self.gen_stmt(body);
            }
            Stmt::Decl(decls) => {
                for d in decls {
                    if let Some(init) = &d.init {
                        let lv = self.find_local(&d.name, &d.ty);
                        match init {
                            Init::Expr(ie) => {
                                if d.ty.is_agg() {
                                    // string literal or struct expr
                                    if let Expr::StrLit { label, len, .. } = ie {
                                        self.emit_string_copy(lv, label, *len);
                                    } else {
                                        self.gen_expr(ie); // address in x0
                                        self.copy_mem_fp(lv, "x0", self.tysize(&d.ty));
                                    }
                                } else {
                                    if (-4095..=4095).contains(&lv) {
                                        if lv < 0 { self.e(&format!("\tsub\tx1, x29, #{}", -lv)); }
                                        else { self.e(&format!("\tadd\tx1, x29, #{}", lv)); }
                                    } else {
                                        self.emit_mov_imm("x1", lv as u64);
                                        self.e("\tadd\tx1, x29, x1");
                                    }
                                    self.e("\tmov\tx2, x1");
                                    let _ = x2_unused();
                                    let _ = self.depth;
                                    self.gen_expr(ie);
                                    self.store_local(&d.ty, lv);
                                }
                            }
                            Init::Agg(items) => {
                                self.gen_agg_local(lv, &d.ty, items);
                            }
                        }
                    }
                }
            }
        }
    }

    fn cur_ret_ty(&self) -> Ty {
        self.funcs[self.fn_idx].ret.clone()
    }

    fn find_local(&self, name: &str, ty: &Ty) -> i64 {
        let f = &self.funcs[self.fn_idx];
        let l = f.frame.borrow();
        if let Some(lv) = l.locals.iter().find(|l| l.name == name) {
            return lv.offset;
        }
        // static local referenced via global asm name happened at parse; fallback 0
        let _ = ty;
        0
    }

    fn store_local(&mut self, ty: &Ty, off: i64) {
        // value in x0/v0, store to [x29, off]
        let s = self.tysize(ty);
        if ty.is_float() {
            let w = if matches!(ty, Ty::Float) { "s" } else { "d" };
            self.e(&format!("\tstr\t{}0, [x29, #{}]", w, off));
        } else if s == 1 {
            self.e(&format!("\tstrb\tw0, [x29, #{}]", off));
        } else if s == 2 {
            self.e(&format!("\tstrh\tw0, [x29, #{}]", off));
        } else if s == 4 {
            self.e(&format!("\tstr\tw0, [x29, #{}]", off));
        } else {
            self.e(&format!("\tstr\tx0, [x29, #{}]", off));
        }
    }

    fn gen_agg_local(&mut self, off: i64, ty: &Ty, items: &[(Option<usize>, Init)]) {
        // zero-fill then fill entries
        let size = self.tysize(ty);
        let mut o = 0usize;
        // zero
        while o + 8 <= size {
            self.e("\tstr\txzr, [sp, #-16]!");
            self.depth += 1;
            self.e("\tldr\tx8, [sp], #16");
            self.depth -= 1;
            self.e(&format!("\tstr\tx8, [x29, #{}]", off + o as i64));
            o += 8;
        }
        while o < size {
            self.e(&format!("\tstrb\twzr, [x29, #{}]", off + o as i64));
            o += 1;
        }
        let mut next = 0usize;
        for (idx, init) in items {
            let i = idx.unwrap_or(next);
            next = i + 1;
            // compute sub-offset and sub-type
            let (sub_off, sub_ty, mbits) = agg_elem(ty, i, self.structs);
            match init {
                Init::Expr(ie) => {
                    if sub_ty.is_agg() {
                        if let Expr::StrLit { label, len, .. } = ie {
                            self.emit_string_copy(off + sub_off as i64, label, *len);
                        } else {
                            self.gen_expr(ie);
                            self.copy_mem_fp(off + sub_off as i64, "x0", self.tysize(sub_ty));
                        }
                    } else if let Some((boff, w)) = mbits {
                        // bitfield initializer: masked insert into the storage unit
                        self.gen_expr(ie);
                        self.e("\tmov\tx9, x0");
                        let s = self.tysize(sub_ty);
                        let reg = if s <= 4 { "w" } else { "x" };
                        match s {
                            1 => self.e(&format!("\tldrb\t{}0, [x29, #{}]", reg, off + sub_off as i64)),
                            2 => self.e(&format!("\tldrh\t{}0, [x29, #{}]", reg, off + sub_off as i64)),
                            4 => self.e(&format!("\tldr\t{}0, [x29, #{}]", reg, off + sub_off as i64)),
                            _ => self.e(&format!("\tldr\t{}0, [x29, #{}]", reg, off + sub_off as i64)),
                        }
                        self.mov_imm("x8", (1u64 << w) - 1);
                        if boff == 0 {
                            self.e(&format!("\tbic\t{}0, {}0, {}8", reg, reg, reg));
                            self.e(&format!("\tand\t{}8, {}8, {}9", reg, reg, reg));
                            self.e(&format!("\torr\t{}0, {}0, {}8", reg, reg, reg));
                        } else {
                            self.e(&format!("\tbic\t{}0, {}0, {}8, lsl #{}", reg, reg, reg, boff));
                            self.e(&format!("\tand\t{}8, {}8, {}9", reg, reg, reg));
                            self.e(&format!("\torr\t{}0, {}0, {}8, lsl #{}", reg, reg, reg, boff));
                        }
                        match s {
                            1 => self.e(&format!("\tstrb\t{}0, [x29, #{}]", reg, off + sub_off as i64)),
                            2 => self.e(&format!("\tstrh\t{}0, [x29, #{}]", reg, off + sub_off as i64)),
                            4 => self.e(&format!("\tstr\t{}0, [x29, #{}]", reg, off + sub_off as i64)),
                            _ => self.e(&format!("\tstr\t{}0, [x29, #{}]", reg, off + sub_off as i64)),
                        }
                    } else {
                        self.gen_expr(ie);
                        self.store_at_fp(sub_ty, off + sub_off as i64);
                    }
                }
                Init::Agg(sub) => {
                    self.gen_agg_local(off + sub_off as i64, sub_ty, sub);
                }
            }
        }
    }

    fn store_at_fp(&mut self, ty: &Ty, off: i64) {
        // like store_local but inline any width
        self.store_local(ty, off);
    }

    fn emit_string_copy(&mut self, off: i64, label: &str, len: usize) {
        // copy len bytes from string literal to local
        self.e(&format!("\tadrp\tx9, {}@PAGE", label));
        self.e(&format!("\tadd\tx9, x9, {}@PAGEOFF", label));
        let mut o = 0usize;
        while o + 8 <= len {
            self.e(&format!("\tldr\tx8, [x9, #{}]", o));
            self.e(&format!("\tstr\tx8, [x29, #{}]", off + o as i64));
            o += 8;
        }
        while o < len {
            self.e(&format!("\tldrb\tw8, [x9, #{}]", o));
            self.e(&format!("\tstrb\tw8, [x29, #{}]", off + o as i64));
            o += 1;
        }
    }

    // ============ expressions ============

    fn push(&mut self) {
        self.e("\tsub\tsp, sp, #16");
        self.e("\tstr\tx0, [sp]");
        self.depth += 1;
    }
    fn pop(&mut self, reg: &str) {
        self.e(&format!("\tldr\t{}, [sp]", reg));
        self.e("\tadd\tsp, sp, #16");
        self.depth -= 1;
    }
    fn push_v(&mut self) {
        self.e("\tsub\tsp, sp, #16");
        self.e("\tstr\td0, [sp]");
        self.depth += 1;
    }
    fn pop_v(&mut self, reg: &str) {
        self.e(&format!("\tldr\t{}, [sp]", reg));
        self.e("\tadd\tsp, sp, #16");
        self.depth -= 1;
    }

    fn gen_addr(&mut self, e: &Expr) {
        match e {
            Expr::Var { name, ty } => {
                // local?
                let f = &self.funcs[self.fn_idx];
                let local = f.frame.borrow().locals.iter().find(|l| l.name == *name).map(|l| l.offset);
                if let Some(off) = local {
                    if (-4095..=4095).contains(&off) {
                        if off < 0 {
                            self.e(&format!("\tsub\tx0, x29, #{}", -off));
                        } else {
                            self.e(&format!("\tadd\tx0, x29, #{}", off));
                        }
                    } else {
                        self.emit_mov_imm("x0", off as u64);
                        self.e("\tadd\tx0, x29, x0");
                    }
                    return;
                }
                // function address?
                if self.funcs.iter().any(|f| f.name == *name) || is_extern_fn(name) {
                    self.e(&format!("\tadrp\tx0, _{}@PAGE", name));
                    self.e(&format!("\tadd\tx0, x0, _{}@PAGEOFF", name));
                    return;
                }
                // global
                self.e(&format!("\tadrp\tx0, _{}@PAGE", name));
                self.e(&format!("\tadd\tx0, x0, _{}@PAGEOFF", name));
            }
            Expr::Deref { base, .. } => {
                self.gen_expr(base); // pointer value
            }
            Expr::Member { obj, offset, .. } => {
                self.gen_addr(obj);
                if *offset != 0 {
                    self.e(&format!("\tadd\tx0, x0, #{}", offset));
                }
            }
            Expr::StrLit { label, .. } => {
                self.e(&format!("\tadrp\tx0, {}@PAGE", label));
                self.e(&format!("\tadd\tx0, x0, {}@PAGEOFF", label));
            }
            Expr::Addr { base, .. } => {
                // base may be Var(Void) for function names
                if let Expr::Var { name, .. } = &**base {
                    if name.starts_with('.') {
                        self.e(&format!("\tadrp\tx0, {}@PAGE", name));
                        self.e(&format!("\tadd\tx0, x0, {}@PAGEOFF", name));
                        return;
                    }
                    if self.funcs.iter().any(|f| f.name == *name) || is_extern_fn(name) {
                        self.e(&format!("\tadrp\tx0, _{}@PAGE", name));
                        self.e(&format!("\tadd\tx0, x0, _{}@PAGEOFF", name));
                        return;
                    }
                }
                self.gen_addr(base);
            }
            Expr::Comma { l, r, .. } => {
                self.gen_expr(l);
                self.gen_addr(r);
            }
            Expr::Assign { l, r, ty } => {
                // assignment used as lvalue-ish: evaluate then yield address
                self.gen_assign(l, r, ty);
                // recompute address of l
                self.gen_addr(l);
            }
            Expr::Cast { e, ty } if ty.is_ptr() => {
                self.gen_expr(e);
            }
            _ => {
                // rvalue in register: spill to temp stack and yield address
                self.gen_expr(e);
                self.e("\tsub\tsp, sp, #16");
                self.e("\tstr\tx0, [sp]");
                self.depth += 1;
            }
        }
    }

    fn load_value(&mut self, ty: &Ty) {
        // address in x0 -> value in x0 / v0
        if ty.is_agg() { return; } // keep address
        if ty.is_float() {
            let w = if matches!(ty, Ty::Float) { "s" } else { "d" };
            self.e(&format!("\tldr\t{}0, [x0]", w));
            return;
        }
        let s = self.tysize(ty);
        match s {
            1 => { if ty.is_signed() { self.e("\tldrsb\tw0, [x0]"); } else { self.e("\tldrb\tw0, [x0]"); } }
            2 => { if ty.is_signed() { self.e("\tldrsh\tw0, [x0]"); } else { self.e("\tldrh\tw0, [x0]"); } }
            4 => self.e("\tldr\tw0, [x0]"),
            _ => self.e("\tldr\tx0, [x0]"),
        }
    }

    fn gen_expr(&mut self, e: &Expr) {
        match e {
            Expr::Num { val, fval, ty } => {
                if ty.is_float() {
                    let bits: u64 = if matches!(ty, Ty::Float) { (*fval as f32).to_bits() as u64 } else { fval.to_bits() };
                    self.mov_imm("x8", bits);
                    if matches!(ty, Ty::Float) { self.e("\tfmov\ts0, w8"); } else { self.e("\tfmov\td0, x8"); }
                } else {
                    self.mov_imm("x0", *val as u64);
                }
            }
            Expr::StrLit { .. } | Expr::Var { .. } | Expr::Deref { .. } => {
                let ty = e.ety().clone();
                self.gen_addr(e);
                if ty.is_array() || ty.is_agg() { return; } // address (decay)
                self.load_value(&ty);
            }
            Expr::Member { obj, offset, bits, fty, .. } => {
                self.gen_addr(obj);
                if *offset != 0 {
                    self.e(&format!("\tadd\tx0, x0, #{}", offset));
                }
                if let Some((boff, w)) = bits {
                    self.bitfield_extract(fty, *boff, *w);
                    return;
                }
                let ty = fty.clone();
                if ty.is_array() || ty.is_agg() { return; }
                self.load_value(&ty);
            }
            Expr::Addr { base, .. } => {
                self.gen_addr(e);
            }
            Expr::Unary { op, e: sub, ty } => {
                match *op {
                    "-" => {
                        self.gen_expr(sub);
                        if ty.is_float() {
                            let w = if matches!(ty, Ty::Float) { "s" } else { "d" };
                            self.e(&format!("\tfneg\t{}0, {}0", w, w));
                        } else {
                            self.e("\tneg\tx0, x0");
                        }
                    }
                    "~" => { self.gen_expr(sub); self.e("\tmvn\tx0, x0"); }
                    "!" => {
                        self.gen_expr(sub);
                        self.cmp_zero(sub.ety(), false);
                        self.e("\tcset\tx0, eq");
                    }
                    _ => { self.gen_expr(sub); }
                }
            }
            Expr::Binary { op, l, r, ty } => {
                self.gen_binary(op, l, r, ty);
            }
            Expr::Assign { l, r, ty } => {
                self.gen_assign(l, r, ty);
            }
            Expr::Cond { c, t, f, .. } => {
                let lelse = self.new_label("cele");
                let lend = self.new_label("cend");
                self.gen_expr(c);
                self.cmp_zero(c.ety(), true);
                self.e(&format!("\tb.eq\t{}", lelse));
                self.gen_expr(t);
                self.e(&format!("\tb\t{}", lend));
                self.e(&format!("{}:", lelse));
                self.gen_expr(f);
                self.e(&format!("{}:", lend));
            }
            Expr::Comma { l, r, .. } => {
                self.gen_expr(l);
                self.gen_expr(r);
            }
            Expr::Cast { e: sub, ty } => {
                self.gen_expr(sub);
                self.gen_cast(sub.ety(), ty);
            }
            Expr::Call { callee, args, ret } => {
                self.gen_call(callee, args, ret);
            }
            Expr::PostIncDec { op, e: sub, ty } => {
                // address -> x1; load old -> x0; delta; store new
                self.gen_addr(sub);
                self.e("\tmov\tx1, x0");
                self.load_value(ty);
                if ty.is_float() {
                    let w = if matches!(ty, Ty::Float) { "s" } else { "d" };
                    self.e(&format!("\tfmov\t{}2, {}0", w, w)); // save old
                    // delta
                    let delta = Expr::Num { val: 1, fval: 1.0, ty: ty.clone() };
                    self.gen_expr(&delta);
                    if op.contains("++") { self.e(&format!("\tfadd\t{}0, {}2, {}0", w, w, w)); }
                    else { self.e(&format!("\tfsub\t{}0, {}2, {}0", w, w, w)); }
                    let w2 = w;
                    self.e(&format!("\tstr\t{}0, [x1]", w2));
                    self.e(&format!("\tfmov\t{}0, {}2", w, w)); // result = old
                } else {
                    self.e("\tmov\tx2, x0"); // old
                    let delta = ptr_delta(ty, self.structs);
                    if op.contains("++") {
                        self.e(&format!("\tadd\tx0, x0, #{}", delta));
                    } else {
                        self.e(&format!("\tsub\tx0, x0, #{}", delta));
                    }
                    // store (width-aware)
                    self.store_ptr_width(ty);
                    if !op.contains("pre") {
                        self.e("\tmov\tx0, x2"); // postfix yields old value
                    }
                }
            }
            Expr::StmtExpr { body, .. } => {
                // GNU statement expression: value = last expression statement's value
                self.gen_stmt(body);
            }
            Expr::AddrDiff { sym, addend, .. } => {
                self.e(&format!("\tadrp\tx0, _{}@PAGE", sym));
                self.e(&format!("\tadd\tx0, x0, _{}@PAGEOFF", sym));
                if *addend != 0 {
                    self.e(&format!("\tadd\tx0, x0, #{}", addend));
                }
            }
            Expr::EnumConst(_) => {}
        }
    }

    fn store_ptr_width(&mut self, ty: &Ty) {
        // store x0 to [x1] with the width of ty
        let s = self.tysize(ty);
        if ty.is_float() {
            let w = if matches!(ty, Ty::Float) { "s" } else { "d" };
            self.e(&format!("\tstr\t{}0, [x1]", w));
        } else if s == 1 { self.e("\tstrb\tw0, [x1]"); }
        else if s == 2 { self.e("\tstrh\tw0, [x1]"); }
        else if s == 4 { self.e("\tstr\tw0, [x1]"); }
        else { self.e("\tstr\tx0, [x1]"); }
    }

    fn gen_assign(&mut self, l: &Expr, r: &Expr, ty: &Ty) {
        // bitfield store: read-modify-write on the storage unit
        if let Expr::Member { obj, offset, bits: Some((boff, w)), fty, .. } = l {
            self.gen_addr(obj);
            if *offset != 0 {
                self.e(&format!("\tadd\tx0, x0, #{}", offset));
            }
            self.push(); // unit address
            self.gen_expr(r);
            self.e("\tmov\tx9, x0"); // new value
            self.pop("x1"); // unit address
            // load unit (unsigned view)
            let s = self.tysize(fty);
            match s {
                1 => self.e("\tldrb\tw0, [x1]"),
                2 => self.e("\tldrh\tw0, [x1]"),
                4 => self.e("\tldr\tw0, [x1]"),
                _ => self.e("\tldr\tx0, [x1]"),
            }
            let reg = if s <= 4 { "w" } else { "x" };
            // mask = ((1<<w)-1)
            self.mov_imm("x8", ((1u64 << w) - 1));
            // clear field: bic unit, unit, mask << boff
            if *boff == 0 {
                self.e(&format!("\tbic\t{}0, {}0, {}8", reg, reg, reg));
            } else {
                self.e(&format!("\tbic\t{}0, {}0, {}8, lsl #{}", reg, reg, reg, boff));
            }
            // insert: mask & value, then orr shifted
            self.e(&format!("\tand\t{}8, {}8, {}9", reg, reg, reg));
            if *boff == 0 {
                self.e(&format!("\torr\t{}0, {}0, {}8", reg, reg, reg));
            } else {
                self.e(&format!("\torr\t{}0, {}0, {}8, lsl #{}", reg, reg, reg, boff));
            }
            match s {
                1 => self.e("\tstrb\tw0, [x1]"),
                2 => self.e("\tstrh\tw0, [x1]"),
                4 => self.e("\tstr\tw0, [x1]"),
                _ => self.e("\tstr\tx0, [x1]"),
            }
            self.e("\tmov\tx0, x9");
            return;
        }
        if ty.is_agg() {
            self.gen_addr(l); // dst
            self.push();
            self.gen_expr(r); // src addr
            self.pop("x1");
            let size = self.tysize(ty);
            self.copy_mem("x1", "x0", size);
            self.e("\tmov\tx0, x1");
            return;
        }
        self.gen_addr(l);
        self.push(); // save dst address across rhs evaluation
        self.gen_expr(r);
        self.pop("x1");
        self.store_ptr_width(ty);
    }

    fn copy_mem(&mut self, dst: &str, src: &str, size: usize) {
        let mut o = 0usize;
        while o + 8 <= size {
            self.e(&format!("\tldr\tx8, [{}, #{}]", src, o));
            self.e(&format!("\tstr\tx8, [{}, #{}]", dst, o));
            o += 8;
        }
        while o + 4 <= size {
            self.e(&format!("\tldr\tw8, [{}, #{}]", src, o));
            self.e(&format!("\tstr\tw8, [{}, #{}]", dst, o));
            o += 4;
        }
        while o < size {
            self.e(&format!("\tldrb\tw8, [{}, #{}]", src, o));
            self.e(&format!("\tstrb\tw8, [{}, #{}]", dst, o));
            o += 1;
        }
    }

    fn gen_binary(&mut self, op: &str, l: &Expr, r: &Expr, ty: &Ty) {
        // short circuit
        if op == "&&" || op == "||" {
            let lshort = self.new_label("sc");
            let lend = self.new_label("scend");
            self.gen_expr(l);
            self.cmp_zero(l.ety(), true);
            if op == "&&" {
                self.e(&format!("\tb.eq\t{}", lshort));
            } else {
                self.e(&format!("\tb.ne\t{}", lshort));
            }
            self.gen_expr(r);
            self.cmp_zero(r.ety(), true);
            self.e("\tcset\tx0, ne");
            self.e(&format!("\tb\t{}", lend));
            self.e(&format!("{}:", lshort));
            self.e(&format!("\tmov\tx0, #{}", if op == "&&" { 0 } else { 1 }));
            self.e(&format!("{}:", lend));
            return;
        }
        // pointer difference: result scaled
        if op == "-" && l.ety().is_ptr() && r.ety().is_ptr() {
            let el = l.ety().base().clone();
            let scale = el.size(self.structs).max(1) as u64;
            self.gen_expr(r);
            self.push();
            self.gen_expr(l);
            self.pop("x1");
            self.e("\tsub\tx0, x0, x1");
            self.mov_imm("x1", scale);
            self.e("\tsdiv\tx0, x0, x1");
            return;
        }
        let is_float = l.ety().is_float() || r.ety().is_float();
        // evaluate rhs first, push, then lhs
        self.gen_expr(r);
        if is_float { self.push_v(); } else { self.push(); }
        self.gen_expr(l);
        if is_float { self.pop_v("d1"); } else { self.pop("x1"); }
        if is_float {
            let w = if matches!(ty, Ty::Float) { "s" } else { "d" };
            // note: d0 is lhs, d1 is rhs
            match op {
                "+" => self.e(&format!("\tfadd\t{}0, {}0, {}1", w, w, w)),
                "-" => self.e(&format!("\tfsub\t{}0, {}0, {}1", w, w, w)),
                "*" => self.e(&format!("\tfmul\t{}0, {}0, {}1", w, w, w)),
                "/" => self.e(&format!("\tfdiv\t{}0, {}0, {}1", w, w, w)),
                "==" | "!=" | "<" | "<=" => {
                    self.e(&format!("\tfcmp\t{}0, {}1", w, w));
                    let cond = match op { "==" => "eq", "!=" => "ne", "<" => "mi", "<=" => "ls", _ => "eq" };
                    self.e(&format!("\tcset\tx0, {}", cond));
                }
                _ => {}
            }
            return;
        }
        let size = self.tysize(ty).max(self.tysize(l.ety())).max(self.tysize(r.ety()));
        let use_w = size <= 4;
        let (ra, rb) = if use_w { ("w0", "w1") } else { ("x0", "x1") };
        let unsig = !ty.is_signed() && !l.ety().is_ptr() && !r.ety().is_ptr();
        match op {
            "+" => self.e(&format!("\tadd\t{}, {}, {}", ra, ra, rb)),
            "-" => self.e(&format!("\tsub\t{}, {}, {}", ra, ra, rb)),
            "*" => self.e(&format!("\tmul\t{}, {}, {}", ra, ra, rb)),
            "/" => {
                if unsig { self.e(&format!("\tudiv\t{}, {}, {}", ra, ra, rb)); }
                else { self.e(&format!("\tsdiv\t{}, {}, {}", ra, ra, rb)); }
            }
            "%" => {
                // remainder = a - (a / b) * b, in the operand width
                let (rd, r0, r1) = if use_w { ("w8", "w0", "w1") } else { ("x8", "x0", "x1") };
                if unsig { self.e(&format!("\tudiv\t{}, {}, {}", rd, r0, r1)); }
                else { self.e(&format!("\tsdiv\t{}, {}, {}", rd, r0, r1)); }
                self.e(&format!("\tmsub\t{}, {}, {}, {}", rd, rd, r1, r0));
                self.e(&format!("\tmov\t{}, {}", r0, rd));
            }
            "&" => self.e(&format!("\tand\t{}, {}, {}", ra, ra, rb)),
            "|" => self.e(&format!("\torr\t{}, {}, {}", ra, ra, rb)),
            "^" => self.e(&format!("\teor\t{}, {}, {}", ra, ra, rb)),
            "<<" => self.e(&format!("\tlslv\t{}, {}, {}", ra, ra, rb)),
            ">>" => {
                if unsig { self.e(&format!("\tlsrv\t{}, {}, {}", ra, ra, rb)); }
                else { self.e(&format!("\tasrv\t{}, {}, {}", ra, ra, rb)); }
            }
            "==" | "!=" | "<" | "<=" => {
                // signedness of the comparison comes from the common operand type
                let cmp_unsigned = l.ety().is_ptr() || !l.ety().is_signed() || unsig;
                self.e(&format!("\tcmp\t{}, {}", ra, rb));
                let cond = match op {
                    "==" => "eq", "!=" => "ne",
                    "<" => if cmp_unsigned { "lo" } else { "lt" },
                    "<=" => if cmp_unsigned { "ls" } else { "le" },
                    _ => "eq",
                };
                self.e(&format!("\tcset\tx0, {}", cond));
            }
            _ => {}
        }
    }

    // compare x0/v0 against zero; branch prediction hint
    fn cmp_zero(&mut self, ty: &Ty, _branch: bool) {
        if ty.is_float() {
            let w = if matches!(ty, Ty::Float) { "s" } else { "d" };
            self.e(&format!("\tfcmp\t{}0, #0.0", w));
        } else {
            let s = self.tysize(ty);
            if s <= 4 { self.e("\tcmp\tw0, #0"); } else { self.e("\tcmp\tx0, #0"); }
        }
    }

    fn gen_cast(&mut self, from: &Ty, to: &Ty) {
        if from == to { return; }
        // pointer/array conversions never touch the register bits
        let to_ptr = matches!(to, Ty::Ptr(_));
        if to_ptr && (matches!(from, Ty::Ptr(_)) || from.is_array() || matches!(from, Ty::Func { .. })) {
            return;
        }
        if from.is_array() && matches!(to, Ty::Ptr(_)) { return; }
        let fis_float = from.is_float();
        let tis_float = to.is_float();
        if !fis_float && !tis_float {
            // int to int
            let f = self.tysize(from);
            let t = self.tysize(to);
            if t == 8 {
                // extend from f
                match f {
                    1 => if from.is_signed() { self.e("\tsxtb\tx0, w0"); } else { self.e("\tuxtb\tx0, w0"); },
                    2 => if from.is_signed() { self.e("\tsxth\tx0, w0"); } else { self.e("\tuxth\tx0, w0"); },
                    4 => if from.is_signed() { self.e("\tsxtw\tx0, w0"); } else { self.e("\tmov\tw0, w0"); },
                    _ => {}
                }
            } else {
                // truncate to t then normalize
                if f > t || f <= 4 {
                    match t {
                        1 => if to.is_signed() { self.e("\tsxtb\tw0, w0"); } else { self.e("\tuxtb\tw0, w0"); },
                        2 => if to.is_signed() { self.e("\tsxth\tw0, w0"); } else { self.e("\tuxth\tw0, w0"); },
                        4 => self.e("\tmov\tw0, w0"),
                        _ => {}
                    }
                } else if f == 8 {
                    // 8 -> smaller: truncate then extend
                    match t {
                        1 => if to.is_signed() { self.e("\tsxtb\tw0, w0"); } else { self.e("\tuxtb\tw0, w0"); },
                        2 => if to.is_signed() { self.e("\tsxth\tw0, w0"); } else { self.e("\tuxth\tw0, w0"); },
                        4 => self.e("\tmov\tw0, w0"),
                        _ => {}
                    }
                }
                // pointer casts: no-op
            }
            return;
        }
        if fis_float && tis_float {
            match (from, to) {
                (Ty::Float, _) => self.e("\tfcvt\td0, s0"),
                (_, Ty::Float) => self.e("\tfcvt\ts0, d0"),
                _ => {}
            }
            return;
        }
        if !fis_float && tis_float {
            let unsig = !from.is_signed() && from.is_integer();
            let src = if self.tysize(from) <= 4 { "w0" } else { "x0" };
            let dst = if matches!(to, Ty::Float) { "s" } else { "d" };
            if unsig {
                self.e(&format!("\tucvtf\t{}0, {}", dst, src));
            } else {
                self.e(&format!("\tscvtf\t{}0, {}", dst, src));
            }
            return;
        }
        // float -> int
        let unsig = !to.is_signed() && to.is_integer();
        let src = if matches!(from, Ty::Float) { "s0" } else { "d0" };
        let dst = if self.tysize(to) <= 4 { "w0" } else { "x0" };
        if unsig {
            self.e(&format!("\tfcvtzu\t{}, {}", dst, src));
        } else {
            self.e(&format!("\tfcvtzs\t{}, {}", dst, src));
        }
    }

    fn gen_call(&mut self, callee: &Expr, args: &[Expr], ret: &Ty) {
        // direct function name?
        let mut direct: Option<String> = None;
        if let Expr::Addr { base, .. } = callee {
            if let Expr::Var { name, .. } = &**base {
                direct = Some(name.clone());
            }
        }
        // Apple arm64 variadic convention: variadic args are passed on the stack
        if let Some(name) = &direct {
            if let Some(&n_named) = self.variadic.get(name) {
                return self.gen_variadic_call_inner(name, args, ret, n_named);
            }
        }
        // convert args to param types (parser helper equivalent done at parse for direct calls)
        // evaluate callee pointer first if indirect
        if direct.is_none() {
            self.gen_expr(callee);
            self.e("\tmov\tx15, x0");
        }
        // struct return setup
        let ret_agg = ret.is_agg();
        let ret_size = self.tysize(ret);
        if ret_agg && ret_size > 16 {
            self.e(&format!("\tsub\tsp, sp, #{}", align16(ret_size)));
            self.depth += align16(ret_size) / 16;
            self.e("\tmov\tx8, sp");
        }
        // push args (right to left so first arg ends deepest? we push in order and reload)
        for a in args {
            let mut ty = a.ety().clone();
            if ty.is_array() {
                // arrays decay to pointer values
                ty = Ty::Ptr(std::rc::Rc::new(ty.base().clone()));
            }
            self.gen_expr(a);
            if ty.is_agg() {
                // copy struct value onto stack
                let size = align16(self.tysize(&ty));
                self.e(&format!("\tsub\tsp, sp, #{}", size));
                self.depth += size / 16;
                let mut o = 0usize;
                let sz = self.tysize(&ty);
                while o + 8 <= sz {
                    self.e(&format!("\tldr\tx9, [x0, #{}]", o));
                    self.e(&format!("\tstr\tx9, [sp, #{}]", o));
                    o += 8;
                }
                while o + 4 <= sz {
                    self.e(&format!("\tldr\tw9, [x0, #{}]", o));
                    self.e(&format!("\tstr\tw9, [sp, #{}]", o));
                    o += 4;
                }
                while o < sz {
                    self.e(&format!("\tldrb\tw9, [x0, #{}]", o));
                    self.e(&format!("\tstrb\tw9, [sp, #{}]", o));
                    o += 1;
                }
            } else if ty.is_float() {
                self.push_v();
            } else {
                self.push();
            }
        }
        // load into registers
        let n = args.len();
        let mut xi = 0usize;
        let mut vi = 0usize;
        for (k, a) in args.iter().enumerate() {
            let mut ty = a.ety().clone();
            if ty.is_array() {
                ty = Ty::Ptr(std::rc::Rc::new(ty.base().clone()));
            }
            // offset of arg k from sp (pushed in order 0..n-1; last is at sp)
            let mut below = 0usize;
            for j in (k + 1)..n {
                below += arg_slot(&args[j], self.structs);
            }
            if ty.is_agg() {
                // pass address of the copy (still on stack)
                let r = int_reg(xi); xi += 1;
                self.e(&format!("\tadd\t{}, sp, #{}", r, below));
                continue;
            }
            if ty.is_float() {
                let (vr, w) = if matches!(ty, Ty::Float) { (float_reg(vi), "s") } else { (float_reg(vi), "d") };
                vi += 1;
                self.e(&format!("\tldr\t{}, [sp, #{}]", fmt_freg(w, vr), below));
            } else {
                let r = int_reg(xi); xi += 1;
                if self.tysize(&ty) <= 4 {
                    self.e(&format!("\tldr\tw{}, [sp, #{}]", r, below));
                } else {
                    self.e(&format!("\tldr\tx{}, [sp, #{}]", r, below));
                }
            }
        }
        // call
        match &direct {
            Some(name) => self.e(&format!("\tbl\t_{}", name)),
            None => self.e("\tblr\tx15"),
        }
        // cleanup arg stack
        let mut total = 0usize;
        for a in args {
            total += arg_slot(a, self.structs);
        }
        if total > 0 {
            self.e(&format!("\tadd\tsp, sp, #{}", total));
            self.depth -= total / 16;
        }
        // struct return normalize: address of returned struct in x0
        if ret_agg {
            if ret_size <= 16 {
                self.e(&format!("\tsub\tsp, sp, #{}", align16(ret_size).max(16)));
                self.depth += 1;
                if ret_size >= 8 {
                    self.e("\tstp\tx0, x1, [sp]");
                } else {
                    self.e("\tstr\tx0, [sp]");
                }
                self.e("\tmov\tx0, sp");
            }
            // >16: value already at x8; copy to fresh stack for value semantics
            else {
                self.e("\tmov\tx0, x8");
            }
        }
    }

    // immediate mov helper: handles full 64-bit values
    fn mov_imm(&mut self, reg: &str, v: u64) {
        let v = v as u64;
        if v <= 0xffff {
            self.e(&format!("\tmov\t{}, #{}", reg, v as i64));
            return;
        }
        if v <= 0xffff_ffff {
            let hi = (v >> 16) as u32;
            let lo = (v & 0xffff) as u32;
            let is32 = reg.starts_with('w');
            if is32 {
                let rn = reg.trim_start_matches('w');
                self.e(&format!("\tmovz\tw{}, #{}, lsl #16", rn, hi));
                if lo != 0 { let rn = reg.trim_start_matches('w'); self.e(&format!("\tmovk\tw{}, #{}", rn, lo)); }
                else { /* zero already */ }
                return;
            }
            self.e(&format!("\tmovz\t{}, #{}, lsl #16", reg, hi));
            if lo != 0 { self.e(&format!("\tmovk\t{}, #{}", reg, lo)); }
            return;
        }
        // 64-bit: up to 4 movk chunks
        let chunks = [(v & 0xffff) as u32, ((v >> 16) & 0xffff) as u32, ((v >> 32) & 0xffff) as u32, ((v >> 48) & 0xffff) as u32];
        self.e(&format!("\tmovz\t{}, #{}", reg, chunks[0]));
        for (i, c) in chunks.iter().enumerate().skip(1) {
            if *c != 0 {
                self.e(&format!("\tmovk\t{}, #{}, lsl #{}", reg, c, i * 16));
            }
        }
    }

    // data emission helpers for globals
    fn emit_bytes(&mut self, data: &[u8]) {
        let mut line = String::from("\t.byte\t");
        for (i, b) in data.iter().enumerate() {
            if i > 0 { line.push(','); }
            line.push_str(&b.to_string());
        }
        self.e(&line);
    }

    fn build_data(&self, ty: &Ty, init: &Init) -> (Vec<u8>, Vec<(usize, String, i64)>) {
        let size = self.tysize(ty);
        let mut bytes = vec![0u8; size];
        let mut relocs = Vec::new();
        match init {
            Init::Expr(e) => {
                if ty.is_agg() {
                    if let Expr::StrLit { label, len, .. } = e {
                        // find actual bytes
                        if let Some((_, data)) = self.strings.iter().find(|(l, _)| l == label) {
                            let n = data.len().min(size);
                            bytes[..n].copy_from_slice(&data[..n]);
                            let _ = len;
                        }
                        return (bytes, relocs);
                    }
                }
                // string literal initializer for char* etc.
                if let Expr::StrLit { label, .. } = e {
                    relocs.push((0, label.clone(), 0));
                    return (bytes, relocs);
                }
                // integer constant
                if let Some(v) = const_eval_expr(e) {
                    write_int(&mut bytes, v, size);
                } else if let Some((sym, addend)) = addr_of_expr(e) {
                    relocs.push((0, sym, addend));
                } else if let Expr::Cast { e: inner, .. } = e {
                    if let Some((sym, addend)) = addr_of_expr(inner) {
                        relocs.push((0, sym, addend));
                    }
                }
            }
            Init::Agg(items) => {
                let mut next = 0usize;
                for (idx, sub) in items {
                    let i = idx.unwrap_or(next);
                    next = i + 1;
                    let (off, subty, mbits) = agg_elem(ty, i, self.structs);
                    let sub_size = subty.size(self.structs).min(size.saturating_sub(off));
                    if sub_size == 0 { continue; }
                    match sub {
                        Init::Expr(se) => {
                            if let Some(v) = const_eval_expr(se) {
                                if let Some((boff, w)) = mbits {
                                    // bitfield: masked insert into the unit bytes
                                    let unit = subty.size(self.structs).max(1).min(8);
                                    let mut cur: u64 = bytes[off..off + unit].iter().enumerate().fold(0u64, |acc, (k, &b)| acc | (b as u64) << (k * 8));
                                    let mask: u64 = ((1u64 << w) - 1) << boff;
                                    cur = (cur & !mask) | (((v as u64) << boff) & mask);
                                    for k in 0..unit {
                                        bytes[off + k] = (cur >> (k * 8)) as u8;
                                    }
                                } else {
                                    let mut tmp = vec![0u8; subty.size(self.structs).max(1)];
                                    write_int(&mut tmp, v, subty.size(self.structs));
                                    let n = tmp.len().min(sub_size);
                                    bytes[off..off + n].copy_from_slice(&tmp[..n]);
                                }
                            } else if let Expr::StrLit { label, .. } = se {
                                let ty_sz = subty.size(self.structs);
                                if ty_sz == 8 {
                                    // pointer element: relocate to the string label
                                    relocs.push((off, label.clone(), 0));
                                } else if let Some((_, data)) = self.strings.iter().find(|(l, _)| l == label) {
                                    let n = data.len().min(sub_size);
                                    bytes[off..off + n].copy_from_slice(&data[..n]);
                                }
                            } else if let Some((sym, addend)) = addr_of_expr(se) {
                                relocs.push((off, sym, addend));
                            }
                        }
                        Init::Agg(_) => {
                            let (mut sub_bytes, sub_relocs) = self.build_data(subty, sub);
                            let n = sub_bytes.len().min(sub_size);
                            bytes[off..off + n].copy_from_slice(&sub_bytes[..n]);
                            for (ro, s, a) in sub_relocs {
                                relocs.push((off + ro, s, a));
                            }
                        }
                    }
                }
            }
        }
        (bytes, relocs)
    }

    fn emit_data(&mut self, bytes: &[u8], _placeholder: ()) {
        let _ = (bytes, _placeholder);
    }
}

// The run() above had a placeholder flow; real global emission is done here.
// We patch run() behavior by post-processing: instead we redefine emit via this
// function used in run (kept simple: emit .byte runs and .quad relocs).
impl<'a> Codegen<'a> {
    fn emit_global_data(&mut self, bytes: &[u8], relocs: &[(usize, String, i64)]) {
        // emit in 8-byte chunks: reloc chunks as .quad, zero chunks skipped compactly
        let mut i = 0usize;
        let mut pending: Vec<u8> = Vec::new();
        let flush = |cg: &mut Codegen, data: &[u8]| {
            if data.is_empty() { return; }
            let mut line = String::from("\t.byte\t");
            for (k, b) in data.iter().enumerate() {
                if k > 0 { line.push(','); }
                line.push_str(&b.to_string());
            }
            cg.e(&line);
        };
        while i < bytes.len() {
            if let Some((off, name, addend)) = relocs.iter().find(|(o, _, _)| *o == i) {
                flush(self, &pending);
                pending.clear();
                let sym = if name.starts_with(".L") { name.clone() } else { format!("_{}", name) };
                if *addend != 0 {
                    self.e(&format!("\t.quad\t{}+{}", sym, addend));
                } else {
                    self.e(&format!("\t.quad\t{}", sym));
                }
                i += 8;
                continue;
            }
            pending.push(bytes[i]);
            i += 1;
        }
        flush(self, &pending);
    }
}

// ===== helpers =====

fn rels_placeholder(r: &[(usize, String, i64)]) -> Vec<(usize, String, i64)> { r.to_vec() }
fn rels_apply(_b: &[u8], _r: &[(usize, String, i64)]) {}

fn int_reg(i: usize) -> usize { i } // x0..x7
fn float_reg(i: usize) -> usize { i } // v0..v7
fn fmt_freg(w: &str, i: usize) -> String { format!("{}{}", w, i) }

fn log2(x: usize) -> usize {
    let mut l = 0;
    let mut v = 1;
    while v < x { v *= 2; l += 1; }
    l
}
fn align16(x: usize) -> usize { (x + 15) / 16 * 16 }

fn arg_slot(e: &Expr, structs: &[StructDef]) -> usize {
    let t = e.ety();
    // arrays decay to pointers: one 16-byte slot
    if t.is_agg() && !t.is_array() { return align16(t.size(structs)); }
    16
}

fn ptr_delta(ty: &Ty, structs: &[StructDef]) -> usize {
    if ty.is_ptr() { ty.base().size(structs).max(1) } else { 1 }
}

fn agg_elem<'x>(ty: &'x Ty, i: usize, structs: &'x [StructDef]) -> (usize, &'x Ty, Option<(u32, u32)>) {
    match ty {
        Ty::Array(el, _) => (i * el.size(structs), el, None),
        Ty::Struct(ix) | Ty::Union(ix) => {
            let m = &structs[*ix].members[i];
            (m.offset, &m.ty, m.bits)
        }
        _ => (0, ty, None),
    }
}

fn collect_cases(s: &Stmt, cg: &mut Codegen, out: &mut Vec<(i64, i64, String)>, has_default: &mut bool, ldefault: &str) {
    match s {
        Stmt::Case { lo, hi, label, body } => {
            out.push((*lo, *hi, format!(".Lcase.{}.{}", cg.fn_idx, label)));
            collect_cases(body, cg, out, has_default, ldefault);
        }
        Stmt::Default { label, body } => {
            out.push((0, 0, format!(".Lcase.{}.{}", cg.fn_idx, label)));
            let _ = label;
            *has_default = true;
            let _ = ldefault;
            collect_cases(body, cg, out, has_default, ldefault);
        }
        Stmt::Block(stmts) => { for st in stmts { collect_cases(st, cg, out, has_default, ldefault); } }
        Stmt::If { t, e, .. } => {
            collect_cases(t, cg, out, has_default, ldefault);
            if let Some(e) = e { collect_cases(e, cg, out, has_default, ldefault); }
        }
        Stmt::While { body, .. } | Stmt::DoWhile { body, .. } => collect_cases(body, cg, out, has_default, ldefault),
        Stmt::For { body, .. } => collect_cases(body, cg, out, has_default, ldefault),
        Stmt::Switch { body, .. } => { /* nested switch: skip (rare) */ let _ = body; }
        Stmt::Label(_, b) => collect_cases(b, cg, out, has_default, ldefault),
        _ => {}
    }
}

fn sanitize(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect()
}

fn write_int(bytes: &mut [u8], v: i64, size: usize) {
    let uv = v as u64;
    for k in 0..size.min(8) {
        bytes[k] = (uv >> (k * 8)) as u8;
    }
}

fn const_eval_expr(e: &Expr) -> Option<i64> {
    Some(match e {
        Expr::Num { val, ty, .. } => if ty.is_float() { return None } else { *val },
        Expr::Unary { op, e, .. } => {
            let v = const_eval_expr(e)?;
            match *op { "-" => -v, "~" => !v, "!" => (v == 0) as i64, _ => return None }
        }
        Expr::Binary { op, l, r, .. } => {
            let a = const_eval_expr(l)?;
            let b = const_eval_expr(r)?;
            match *op {
                "+" => a.wrapping_add(b), "-" => a.wrapping_sub(b), "*" => a.wrapping_mul(b),
                "/" => if b == 0 { return None } else { a.wrapping_div(b) },
                "%" => if b == 0 { return None } else { a.wrapping_rem(b) },
                "<<" => a.wrapping_shl(b as u32), ">>" => a.wrapping_shr(b as u32),
                "&" => a & b, "|" => a | b, "^" => a ^ b,
                "==" => (a == b) as i64, "!=" => (a != b) as i64,
                "<" => (a < b) as i64, "<=" => (a <= b) as i64,
                ">" => (a > b) as i64, ">=" => (a >= b) as i64,
                "&&" => (a != 0 && b != 0) as i64, "||" => (a != 0 || b != 0) as i64,
                _ => return None,
            }
        }
        Expr::Cond { c, t, f, .. } => if const_eval_expr(c)? != 0 { const_eval_expr(t)? } else { const_eval_expr(f)? },
        Expr::Cast { e, ty } => {
            let v = const_eval_expr(e)?;
            match ty.size(&[]) {
                1 => v as i8 as i64,
                2 => v as i16 as i64,
                4 => v as i32 as i64,
                _ => v,
            }
        }
        Expr::Comma { r, .. } => const_eval_expr(r)?,
        _ => return None,
    })
}

fn addr_of_expr(e: &Expr) -> Option<(String, i64)> {
    match e {
        Expr::Addr { base, .. } => {
            if let Expr::Var { name, .. } = &**base {
                return Some((name.clone(), 0));
            }
            None
        }
        Expr::Var { name, .. } => Some((name.clone(), 0)),
        _ => None,
    }
}

fn is_extern_fn(name: &str) -> bool {
    // libc functions we predeclare in bundled headers
    const FNS: &[&str] = &[
        "printf","fprintf","sprintf","snprintf","puts","putchar","getchar","scanf","sscanf",
        "malloc","calloc","realloc","free","exit","abort","atoi","atol","strtol","rand","srand",
        "strlen","strcpy","strncpy","strcmp","strncmp","strcat","strncat","strchr","strrchr",
        "strstr","memcpy","memmove","memset","memcmp","abs","labs","fopen","fclose","fread",
        "fwrite","fputs","fgets","putc","fputc","fflush","isatty","qsort","bsearch","assert",
        "putchar_unlocked","sqrt","pow","floor","ceil","fabs","sin","cos","tan","atan2","log","exp",
    ];
    FNS.contains(&name)
}

// small shims to keep older code paths compiling
fn x2_unused() {}
fn inner_probe() {}
fn old() {}

// find the .Lcase label emitted for the Default arm of a switch body
fn actual_default(s: &Stmt, cg: &Codegen) -> Option<String> {
    match s {
        Stmt::Default { label, .. } => Some(format!(".Lcase.{}.{}", cg.fn_idx, label)),
        Stmt::Case { body, .. } => actual_default(body, cg),
        Stmt::Block(v) => v.iter().find_map(|x| actual_default(x, cg)),
        Stmt::If { t, e, .. } => actual_default(t, cg).or_else(|| e.as_ref().and_then(|e| actual_default(e, cg))),
        Stmt::While { body, .. } | Stmt::DoWhile { body, .. } | Stmt::For { body, .. } | Stmt::Label(_, body) => actual_default(body, cg),
        _ => None,
    }
}

impl<'a> Codegen<'a> {
    fn gen_variadic_call_inner(&mut self, name: &str, args: &[Expr], ret: &Ty, n_named: usize) {
        let nv = args.len().saturating_sub(n_named);
        let total = (nv * 8 + 15) / 16 * 16;
        if total > 0 {
            self.e(&format!("\tsub\tsp, sp, #{}", total));
            self.depth += total / 16;
        }
        // store variadic args into contiguous 8-byte slots at [sp]
        for (k, a) in args.iter().enumerate().skip(n_named) {
            let ty = a.ety().clone();
            self.gen_expr(a);
            let off = (k - n_named) * 8;
            if ty.is_float() {
                let w = if matches!(ty, Ty::Float) { "s" } else { "d" };
                self.e(&format!("\tstr\t{}0, [sp, #{}]", w, off));
            } else {
                self.e(&format!("\tstr\tx0, [sp, #{}]", off));
            }
        }
        // named args into x0.. registers
        for (k, a) in args.iter().enumerate().take(n_named) {
            self.gen_expr(a);
            // named args beyond x7: leave on stack (rare)
            self.e(&format!("\tmov\tx{}, x0", k));
        }
        self.e(&format!("\tbl\t_{}", name));
        if total > 0 {
            self.e(&format!("\tadd\tsp, sp, #{}", total));
            self.depth -= total / 16;
        }
        // normalize struct returns like normal calls
        if ret.is_agg() {
            let ret_size = self.tysize(ret);
            if ret_size <= 16 {
                self.e(&format!("\tsub\tsp, sp, #{}", align16(ret_size).max(16)));
                self.depth += 1;
                if ret_size >= 8 {
                    self.e("\tstp\tx0, x1, [sp]");
                } else {
                    self.e("\tstr\tx0, [sp]");
                }
                self.e("\tmov\tx0, sp");
            }
        }
    }
}

impl<'a> Codegen<'a> {
    fn bitfield_extract(&mut self, fty: &Ty, boff: u32, w: u32) {
        // unit address in x0; load as unsigned then ubfx/sbfx
        let s = self.tysize(fty);
        match s {
            1 => self.e("\tldrb\tw0, [x0]"),
            2 => self.e("\tldrh\tw0, [x0]"),
            4 => self.e("\tldr\tw0, [x0]"),
            _ => self.e("\tldr\tx0, [x0]"),
        }
        let reg = if s <= 4 { "w" } else { "x" };
        if fty.is_signed() {
            self.e(&format!("\tsbfx\t{}0, {}0, #{}, #{}", reg, reg, boff, w));
        } else {
            self.e(&format!("\tubfx\t{}0, {}0, #{}, #{}", reg, reg, boff, w));
        }
    }
}
