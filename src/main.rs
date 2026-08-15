// ccc driver: preprocess -> parse -> codegen -> assemble+link via clang.
mod ast;
mod codegen;
mod lexer;
mod parser;
mod preproc;

use std::path::{Path, PathBuf};
use std::process::Command;

fn builtin_include_dir() -> PathBuf {
    // headers bundled next to the binary or in the source tree
    let exe = std::env::current_exe().unwrap();
    let candidates = [
        exe.parent().unwrap().join("../include"),
        exe.parent().unwrap().join("include"),
        PathBuf::from("include"),
    ];
    for c in &candidates {
        if c.join("stdio.h").exists() {
            return c.clone();
        }
    }
    candidates[2].clone()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut inputs: Vec<String> = Vec::new();
    let mut output = String::from("a.out");
    let mut emit_asm = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-o" => { i += 1; output = args.get(i).cloned().unwrap_or_else(|| "a.out".into()); }
            "-S" => emit_asm = true,
            "-c" => {
                // compile only: produce .o
                let _ = &args[i];
                emit_asm = true; // simplified: treat as -S for the demo
            }
            a if a.starts_with('-') => {}
            a => inputs.push(a.to_string()),
        }
        i += 1;
    }
    if inputs.is_empty() {
        eprintln!("usage: ccc [-S] [-o out] file.c");
        std::process::exit(1);
    }
    if std::env::var("CCC_DUMP_TOKENS").is_ok() {
        // debug: print preprocessed token stream
        let p = Path::new(&inputs[0]);
        let dir = p.parent().map(|x| x.to_path_buf()).unwrap_or_default();
        let mut inc = vec![dir];
        inc.push(builtin_include_dir());
        match preproc::preprocess(p, inc) {
            Ok(toks) => {
                for t in &toks {
                    if t.is_eof() { continue; }
                    if t.has_space { print!(" "); }
                    if t.at_bol { println!(); }
                    match &t.kind {
                        lexer::TokKind::Str(b) => print!("\"{}\"", String::from_utf8_lossy(b)),
                        _ => print!("{}", t.text),
                    }
                }
                println!();
                return;
            }
            Err(e) => { eprintln!("preproc error: {}", e); std::process::exit(1); }
        }
    }
    if let Err(e) = run(&inputs, &output, emit_asm) {
        eprintln!("ccc: error: {}", e);
        std::process::exit(1);
    }
}

fn run(inputs: &[String], output: &str, emit_asm: bool) -> Result<(), String> {
    // preprocess all inputs into one token stream (single TU expected)
    let mut all_toks = Vec::new();
    for input in inputs {
        let p = Path::new(input);
        let dir = p.parent().map(|x| x.to_path_buf()).unwrap_or_default();
        let mut inc = vec![dir];
        inc.push(builtin_include_dir());
        let toks = preproc::preprocess(p, inc)?;
        let mut t = toks;
        while t.last().map(|x| x.is_eof()).unwrap_or(false) && inputs.len() > 1 {
            t.pop();
        }
        all_toks.extend(t);
    }
    let p = parser::parse(all_toks)?;
    // convert call args using parser helper info (applied in a second pass)
    let asm = codegen::generate(&p);

    let asm_file = std::env::temp_dir().join(format!("ccc{}.s", std::process::id()));
    std::fs::write(&asm_file, &asm).map_err(|e| e.to_string())?;
    if emit_asm {
        std::fs::copy(&asm_file, output).map_err(|e| e.to_string())?;
        return Ok(());
    }
    // assemble + link with clang (allowed: assembler/linker use only)
    let st = Command::new("clang")
        .args([&asm_file.to_string_lossy(), "-o", output])
        .status()
        .map_err(|e| format!("failed to run clang: {}", e))?;
    if !st.success() {
        return Err("link failed".to_string());
    }
    Ok(())
}
