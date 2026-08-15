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
    let mut verbose = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-o" => { i += 1; output = args.get(i).cloned().unwrap_or_else(|| "a.out".into()); }
            "-S" => emit_asm = true,
            "-v" | "--verbose" => verbose = true,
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
    let t0 = std::time::Instant::now();
    if let Err(e) = run(&inputs, &output, emit_asm, verbose) {
        eprintln!("ccc: error: {}", e);
        std::process::exit(1);
    }
    if verbose {
        eprintln!("ccc: total time: {:.1}ms", t0.elapsed().as_secs_f64() * 1000.0);
    }
}

fn run(inputs: &[String], output: &str, emit_asm: bool, verbose: bool) -> Result<(), String> {
    let t_pre = std::time::Instant::now();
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
    if verbose {
        eprintln!("ccc: preprocess: {} tokens in {:.1}ms", all_toks.len(), t_pre.elapsed().as_secs_f64() * 1000.0);
    }
    let t_parse = std::time::Instant::now();
    let p = parser::parse(all_toks)?;
    if verbose {
        eprintln!("ccc: parse: {} globals, {} functions, {} struct defs, {} strings in {:.1}ms",
            p.globals.len(), p.funcs.len(), p.structs.len(), p.strings.len(),
            t_parse.elapsed().as_secs_f64() * 1000.0);
    }
    let t_gen = std::time::Instant::now();
    let asm = codegen::generate(&p);
    if verbose {
        eprintln!("ccc: codegen: {} lines of asm in {:.1}ms",
            asm.lines().count(), t_gen.elapsed().as_secs_f64() * 1000.0);
    }

    let asm_file = std::env::temp_dir().join(format!("ccc{}.s", std::process::id()));
    std::fs::write(&asm_file, &asm).map_err(|e| e.to_string())?;
    if verbose {
        eprintln!("ccc: asm written to {}", asm_file.display());
    }
    if emit_asm {
        std::fs::copy(&asm_file, output).map_err(|e| e.to_string())?;
        return Ok(());
    }
    // assemble + link with clang (allowed: assembler/linker use only)
    if verbose {
        eprintln!("ccc: assembling + linking: clang {} -o {}", asm_file.display(), output);
    }
    let st = Command::new("clang")
        .args([&asm_file.to_string_lossy(), "-o", output])
        .status()
        .map_err(|e| format!("failed to run clang: {}", e))?;
    if !st.success() {
        return Err("link failed".to_string());
    }
    Ok(())
}
