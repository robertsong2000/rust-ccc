// Type system and AST definitions.
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    Void,
    Bool,
    Char { unsig: bool },
    Short { unsig: bool },
    Int { unsig: bool },
    Long { unsig: bool },
    LLong { unsig: bool },
    Float,
    Double,
    LDouble,
    Ptr(Rc<Ty>),
    Func { ret: Rc<Ty>, params: Vec<Ty>, variadic: bool, no_proto: bool },
    Array(Rc<Ty>, usize),          // element type, length
    VLA(Rc<Ty>),                   // incomplete array (treated as pointer after decay)
    Struct(usize),                 // index into struct table
    Union(usize),
    Enum { unsig: bool },           // plain enums: unsigned when all values are non-negative
}

#[derive(Debug, Clone)]
pub struct Member {
    pub name: String,
    pub ty: Ty,
    pub offset: usize,               // byte offset of storage unit
    pub bits: Option<(u32, u32)>,    // (bit offset within unit, width) for bitfields
}

#[derive(Debug, Clone)]
pub struct StructDef {
    pub name: Option<String>,
    pub members: Vec<Member>,
    pub size: usize,
    pub align: usize,
    pub is_union: bool,
    pub complete: bool,
}

impl Ty {
    pub fn is_integer(&self) -> bool {
        matches!(self, Ty::Void | Ty::Bool | Ty::Char { .. } | Ty::Short { .. } | Ty::Int { .. } | Ty::Long { .. } | Ty::LLong { .. } | Ty::Enum { .. })
            && !matches!(self, Ty::Void)
    }
    pub fn is_numeric(&self) -> bool { self.is_integer() || self.is_float() }
    pub fn is_float(&self) -> bool { matches!(self, Ty::Float | Ty::Double | Ty::LDouble) }
    pub fn is_ptr(&self) -> bool { matches!(self, Ty::Ptr(_)) || self.is_array() }
    pub fn is_array(&self) -> bool { matches!(self, Ty::Array(..) | Ty::VLA(_)) }
    pub fn is_scalar(&self) -> bool { self.is_numeric() || self.is_ptr() }
    pub fn is_agg(&self) -> bool { matches!(self, Ty::Struct(_) | Ty::Union(_)) || self.is_array() }
    pub fn is_signed(&self) -> bool {
        match self {
            Ty::Char { unsig } | Ty::Short { unsig } | Ty::Int { unsig } | Ty::Long { unsig } | Ty::LLong { unsig } => !unsig,
            Ty::Enum { unsig } => !unsig,
            _ => false,
        }
    }
    pub fn size(&self, structs: &[StructDef]) -> usize {
        match self {
            Ty::Void => 1,
            Ty::Bool => 1,
            Ty::Char { .. } => 1,
            Ty::Short { .. } => 2,
            Ty::Enum { .. } | Ty::Int { .. } | Ty::Float => 4,
            Ty::Double | Ty::LDouble | Ty::Long { .. } | Ty::LLong { .. } => 8,
            Ty::Ptr(_) | Ty::VLA(_) => 8,
            Ty::Array(el, n) => el.size(structs) * n,
            Ty::Struct(i) => structs[*i].size,
            Ty::Union(i) => structs[*i].size,
            Ty::Func { .. } => 1,
        }
    }
    pub fn align(&self, structs: &[StructDef]) -> usize {
        match self {
            Ty::Array(el, _) => el.align(structs),
            Ty::Struct(i) => structs[*i].align,
            Ty::Union(i) => structs[*i].align,
            Ty::Void => 1,
            _ => self.size(structs).min(8).max(1),
        }
    }
    pub fn base(&self) -> &Ty {
        match self {
            Ty::Ptr(t) | Ty::Array(t, _) | Ty::VLA(t) => t,
            _ => self,
        }
    }
    // integer rank for usual arithmetic conversions
    pub fn rank(&self) -> u32 {
        match self {
            Ty::Bool => 0,
            Ty::Char { .. } => 1,
            Ty::Short { .. } => 2,
            Ty::Int { .. } | Ty::Enum { .. } => 3,
            Ty::Long { .. } => 4,
            Ty::LLong { .. } => 5,
            _ => 3,
        }
    }
}

// usual arithmetic conversion result of two operands
pub fn usual_arith(a: &Ty, b: &Ty) -> Ty {
    if a.is_float() || b.is_float() {
        if matches!(a, Ty::LDouble) || matches!(b, Ty::LDouble) { return Ty::LDouble; }
        if matches!(a, Ty::Double) || matches!(b, Ty::Double) { return Ty::Double; }
        return Ty::Float;
    }
    // integer promotions first: types below int rank promote to int
    let (a, b) = if a.rank() < 3 && a.is_integer() && b.rank() < 3 && b.is_integer() {
        return Ty::Int { unsig: false };
    } else if a.is_integer() && a.rank() < 3 {
        (&Ty::Int { unsig: false }, b)
    } else if b.is_integer() && b.rank() < 3 {
        (a, &Ty::Int { unsig: false })
    } else {
        (a, b)
    };
    let unsig = match (a.is_signed(), b.is_signed()) {
        (_, false) => true,
        (false, _) => true,
        _ => false,
    };
    let rank = a.rank().max(b.rank());
    // if unsigned operand rank >= signed operand rank -> unsigned of that rank
    let rank = if !unsig {
        rank
    } else {
        // if signed has strictly greater rank and can hold all values of unsigned, keep signed
        let (ar, br) = (a.rank(), b.rank());
        if a.is_signed() && ar > br { ar } else if b.is_signed() && br > ar { br } else { rank }
    };
    let final_unsig = unsig && !(a.is_signed() && a.rank() > b.rank() && !b.is_signed() && false);
    let _ = final_unsig;
    let u = pick_unsig(a, b);
    match rank {
        0 => Ty::Bool,
        1 => Ty::Char { unsig: u },
        2 => Ty::Short { unsig: u },
        4 => Ty::Long { unsig: u },
        5 => Ty::LLong { unsig: u },
        _ => Ty::Int { unsig: u },
    }
}

fn pick_unsig(a: &Ty, b: &Ty) -> bool {
    // C rule: unsigned wins only when its rank >= the other operand's rank
    if !a.is_signed() && a.rank() >= b.rank() { return true; }
    if !b.is_signed() && b.rank() >= a.rank() { return true; }
    false
}

// ============ AST ============

pub type ExprId = usize;

#[derive(Debug, Clone)]
pub enum Expr {
    Num { val: i64, fval: f64, ty: Ty },       // integer or float constant
    StrLit { label: String, len: usize, ty: Ty }, // char[len]
    Var { name: String, ty: Ty },               // lvalue: local or global variable
    EnumConst(String),
    Member { obj: Box<Expr>, field: String, fty: Ty, offset: usize, bits: Option<(u32, u32)>, ty: Ty }, // obj.field (lvalue)
    Deref { base: Box<Expr>, ty: Ty },
    Addr { base: Box<Expr>, ty: Ty },
    Cast { e: Box<Expr>, ty: Ty },
    Unary { op: &'static str, e: Box<Expr>, ty: Ty },
    Binary { op: &'static str, l: Box<Expr>, r: Box<Expr>, ty: Ty },
    Assign { l: Box<Expr>, r: Box<Expr>, ty: Ty },
    Cond { c: Box<Expr>, t: Box<Expr>, f: Box<Expr>, ty: Ty },
    Comma { l: Box<Expr>, r: Box<Expr>, ty: Ty },
    Call { callee: Box<Expr>, args: Vec<Expr>, ret: Ty }, // rvalue; struct ret handled by codegen
    PostIncDec { op: &'static str, e: Box<Expr>, ty: Ty }, // e++ / e--
    AddrDiff { sym: String, addend: i64, ty: Ty },          // &sym + const (global init)
    StmtExpr { body: Box<Stmt>, ty: Ty },                    // GNU ({ ... }) statement expression
}

#[derive(Debug, Clone)]
pub enum Stmt {
    Expr(Expr),
    Return(Option<Expr>),
    If { c: Expr, t: Box<Stmt>, e: Option<Box<Stmt>> },
    For { init: Option<Box<Stmt>>, cond: Option<Expr>, inc: Option<Expr>, body: Box<Stmt> },
    While { cond: Expr, body: Box<Stmt> },
    DoWhile { body: Box<Stmt>, cond: Expr },
    Block(Vec<Stmt>),
    Break,
    Continue,
    Switch { e: Expr, body: Box<Stmt> },
    Case { lo: i64, hi: i64, label: usize, body: Box<Stmt> },
    Default { label: usize, body: Box<Stmt> },
    Goto(String),
    Label(String, Box<Stmt>),
    Nop,
    Decl(Vec<Decl>), // local declarations
}

#[derive(Debug, Clone)]
pub struct Decl {
    pub name: String,
    pub ty: Ty,
    pub init: Option<Init>,
    pub is_static: bool,
}

#[derive(Debug, Clone)]
pub enum Init {
    Expr(Expr),
    Agg(Vec<(Option<usize>, Init)>), // (index, init) pairs, index None = next sequential
}

#[derive(Debug, Clone)]
pub struct Func {
    pub name: String,
    pub ret: Ty,
    pub params: Vec<(String, Ty)>,
    pub variadic: bool,
    pub local_label: String, // asm label (unique for statics)
    pub is_static: bool,
    pub body: Option<Stmt>,   // None = prototype only
    pub frame: std::cell::RefCell<FrameInfo>,
}

#[derive(Debug, Default, Clone)]
pub struct FrameInfo {
    pub locals: Vec<LocalVar>,
    pub size: usize,
}

#[derive(Debug, Clone)]
pub struct LocalVar {
    pub name: String,
    pub offset: i64, // fp-relative, negative
    pub ty: Ty,
}

#[derive(Debug, Clone)]
pub struct GlobalVar {
    pub name: String,
    pub asm_name: String,
    pub ty: Ty,
    pub init: Option<Init>,
    pub is_static: bool,
    pub extern_only: bool, // pure extern declaration: emit nothing unless defined
}
