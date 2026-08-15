#!/usr/bin/env python3
"""Differential fuzzer for ccc: generate random UB-free C programs,
compile with ccc and clang, compare exit code and stdout.

Only unsigned arithmetic (well-defined wrapping), constants as divisors,
masked shift amounts, no uninitialized reads.
"""
import random, subprocess, sys, os, tempfile

CCC = os.path.join(os.path.dirname(__file__), "..", "target", "debug", "ccc")

UINT_TYPES = ["unsigned char", "unsigned short", "unsigned int", "unsigned long", "unsigned long long"]
BINOPS = ["+", "-", "*", "/", "%", "&", "|", "^", "<<", ">>", "==", "!=", "<", "<=", ">", ">="]

def rand_const(r):
    return r.choice([0, 1, 2, 3, 7, 15, 255, 256, 1000, 65535, 65536, 2**31, 2**32, 2**63, 2**64 - 1,
                     r.randrange(0, 2**64)])

def gen_expr(r, vars, depth):
    if depth <= 0 or r.random() < 0.3:
        if vars and r.random() < 0.5:
            return r.choice(vars)
        return f"({rand_const(r)}ULL)"
    op = r.choice(BINOPS)
    a = gen_expr(r, vars, depth - 1)
    b = gen_expr(r, vars, depth - 1)
    if op in ("/", "%"):
        b = f"(({b}) | 1)"          # nonzero divisor
    if op in ("<<", ">>"):
        b = f"(({b}) & 63)"         # masked shift count
        # widen the left operand: clang consteval produces poison for `int >> ull` folds
        a = f"(unsigned long long)({a})"
    return f"(({a}) {op} ({b}))"

def gen_program(seed):
    r = random.Random(seed)
    lines = ["int printf(const char *, ...);", "int main(void) {"]
    vars = []
    nvars = r.randrange(2, 6)
    for i in range(nvars):
        t = r.choice(UINT_TYPES)
        lines.append(f"  {t} v{i} = ({rand_const(r)}ULL) & ((({t}) - 1) | 1) + ({r.randrange(0, 100)});")
        vars.append(f"(unsigned long long)(v{i})")
    nstmts = r.randrange(4, 12)
    for i in range(nstmts):
        if r.random() < 0.7:
            e = gen_expr(r, vars, 3)
            lines.append(f'  printf("%llu\\n", (unsigned long long)({e}));')
        else:
            t = r.choice(UINT_TYPES)
            e = gen_expr(r, vars, 2)
            lines.append(f"  {t} s{i} = ({t})(({e}) & 0xFF);")
            lines.append(f'  printf("%llu\\n", (unsigned long long)s{i});')
            vars.append(f"(unsigned long long)(s{i})")
    # control flow sprinkled in
    if r.random() < 0.5:
        lines.append("  for (unsigned long long i = 0; i < 4; i++) {")
        lines.append(f'    printf("%llu\\n", (unsigned long long)(({r.choice(vars)}) + i));')
        lines.append("  }")
    lines.append("  return 0;")
    lines.append("}")
    return "\n".join(lines)

def run(cmd):
    try:
        p = subprocess.run(cmd, capture_output=True, timeout=10)
        return p.returncode, p.stdout
    except subprocess.TimeoutExpired:
        return -99, b"TIMEOUT"

def main():
    n = int(sys.argv[1]) if len(sys.argv) > 1 else 200
    start = int(sys.argv[2]) if len(sys.argv) > 2 else 0
    fails = 0
    for seed in range(start, start + n):
        src = gen_program(seed)
        with tempfile.NamedTemporaryFile("w", suffix=".c", delete=False) as f:
            f.write(src)
            cf = f.name
        rc1, out1 = run([CCC, cf, "-o", cf + ".ccc"])
        rc2, out2 = run(["clang", "-w", cf, "-o", cf + ".ref"])
        if rc2 != 0:
            os.unlink(cf); continue  # generator bug (invalid C): skip
        if rc1 != 0:
            fails += 1
            print(f"CCC-COMPILE-FAIL seed={seed}: {out1.decode()[:200]}")
            print(f"  saved: {cf}")
            if fails >= 5: break
            continue
        e1, o1 = run([cf + ".ccc"])
        e2, o2 = run([cf + ".ref"])
        if e1 != e2 or o1 != o2:
            fails += 1
            print(f"MISMATCH seed={seed} exit ccc={e1} clang={e2}")
            print(f"  ccc out : {o1[:120]!r}")
            print(f"  clang out: {o2[:120]!r}")
            print(f"  saved: {cf}")
            if fails >= 5:
                break
        else:
            os.unlink(cf)
            for ext in (".ccc", ".ref"):
                if os.path.exists(cf + ext): os.unlink(cf + ext)
    print(f"== fuzz: {n - fails} ok, {fails} mismatches ==")
    return 1 if fails else 0

if __name__ == "__main__":
    sys.exit(main())
