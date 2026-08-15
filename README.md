# rust-ccc — a C compiler in Rust, targeting ARM64 (Apple Silicon)

A from-scratch C compiler built as a local run of the SWE-Marathon
`rust-c-compiler` task (`swe-marathon/tasks/rust-c-compiler`, difficulty: hard,
expert estimate 30h). Per the task rules, all C-to-assembly compilation is done
by this project itself; clang is used only as the assembler/linker (never to
compile .c files). Adapted for the local machine: generates native ARM64
assembly instead of x86-64.

## Pipeline

```
source.c → lexer → preprocessor → parser (+type checker) → ARM64 codegen → .s → clang (as/ld) → binary
```

- `src/lexer.rs` — tokenizer (ints with suffixes, floats, char/string literals
  incl. `L''`/`L""` prefixes, all C operators, comment stripping)
- `src/preproc.rs` — token-level preprocessor: `#include`, object/function-like
  macros, variadic macros (`__VA_ARGS__`), `#` stringification, `##` pasting,
  `#if/#ifdef/#elif/#else/#endif` with constant evaluation, `#pragma once`,
  `__FILE__`/`__LINE__`
- `src/parser.rs` — recursive-descent parser producing a typed AST; full C type
  system (integers w/ signedness, floats, pointers, arrays, functions,
  struct/union w/ scoped tags + anonymous members, enums, typedefs), integer
  promotions & usual arithmetic conversions, pointer arithmetic scaling,
  compound assignment desugaring, designated initializers, compound literals
- `src/codegen.rs` — stack-machine-style AArch64 backend; AAPCS64 calling
  convention plus Apple's arm64 variadic convention (variadic args on the
  stack), struct pass/return conventions, Mach-O sections & symbol naming
- `src/main.rs` — driver; bundled minimal headers in `include/` (stdio.h, ...)

## Test results

- `bash tests/difftest.sh` — **26/26** hand-written differential tests vs clang
  (exit code + stdout must match): arithmetic, control flow, pointers, arrays,
  structs/unions, recursion, function pointers, goto, nested aggregates,
  multi-dim arrays, casts/promotions, macro edge cases, libc calls, scoping,
  bitfields, statement expressions, GNU attributes, `#line`/`__LINE__`
- `bash tests/ctest.sh` — **157/157 (100%)** on the real
  [c-testsuite](https://github.com/c-testsuite/c-testsuite) single-exec suite
  (the same suite family SWE-Marathon uses), 63 skipped (va_list/longjmp/#include <...>)
- `python3 tests/fuzz.py 500` — **differential fuzzing**: random UB-free
  programs (typed variables, nested operator trees, control flow) compiled by
  ccc and clang; exit code and stdout must match. 1000 seeds run clean.
- `python3 tests/formal.py` — **exhaustive small-domain formal verification**:
  checksums of complete input domains (all 2^16 uchar pairs × 14 ops, all 2^16
  ushort values × 71 divisors for / and %, all 2^16 signed-char pairs with
  signed wrap semantics, plus 250 random u64 pairs × 8 ops) verified against an
  independent mathematical oracle (Python arbitrary-precision arithmetic) and
  cross-checked against clang — 4/4 properties hold.

Feature coverage includes bitfields (layout + ubfx/sbfx access + RMW stores +
initializers), GNU statement expressions `({...})`, `__attribute__((packed))`
and attributes in declarator/cast positions, `#line`/`# N` line markers with
`__LINE__` remapping, `[static n]`/`[*]` array parameters, anonymous
struct/union members, compound literals, designated initializers, scoped
struct/enum tags, and unsigned-enum bitfield semantics.

## Usage

```sh
cargo build
./target/debug/ccc foo.c -o foo && ./foo
./target/debug/ccc -S foo.c -o foo.s   # emit assembly only
CCC_DUMP_TOKENS=1 ./target/debug/ccc foo.c  # dump preprocessed tokens
```
