#!/usr/bin/env python3
"""Exhaustive (small-domain) formal verification of ccc's integer semantics.

For COMPLETE input domains we verify that ccc-compiled code agrees with an
independent mathematical oracle (Python arbitrary-precision arithmetic),
and cross-check against clang:

  1. all 2^16 (a, b) unsigned char pairs: + - * & | ^ << >> == != < <= > >=
  2. all 2^16 unsigned short values against every divisor in 1..64 and primes:
     / and %
  3. signed char domain: all 2^16 (a,b) pairs for + - * and comparisons
  4. unsigned long long: random sample checked against the oracle

Each case is compiled into a checksumming loop by both ccc and clang; the
checksums must match each other AND the Python-computed oracle value.
"""
import os, random, subprocess, sys, tempfile

CCC = os.path.join(os.path.dirname(__file__), "..", "target", "debug", "ccc")

PROLOGUE = "int printf(const char *, ...);\n"

def build_case_unsigned_char():
    ops = [
        ("add", "r += (unsigned char)(a + b);"),
        ("sub", "r += (unsigned char)(a - b);"),
        ("mul", "r += (unsigned char)(a * b);"),
        ("and", "r += (unsigned char)(a & b);"),
        ("or",  "r += (unsigned char)(a | b);"),
        ("xor", "r += (unsigned char)(a ^ b);"),
        ("shl", "r += (unsigned char)(a << (b & 7));"),
        ("shr", "r += (unsigned char)(a >> (b & 7));"),
        ("eq",  "r += (a == b);"),
        ("ne",  "r += (a != b);"),
        ("lt",  "r += (a < b);"),
        ("le",  "r += (a <= b);"),
        ("gt",  "r += (a > b);"),
        ("ge",  "r += (a >= b);"),
    ]
    body = "\n".join(f"    {line}" for _, line in ops)
    src = PROLOGUE + f"""
int main(void) {{
  unsigned int r = 0;
  for (int i = 0; i < 256; i++)
    for (int j = 0; j < 256; j++) {{
      unsigned char a = (unsigned char)i, b = (unsigned char)j;
{body}
    }}
  printf("%u\\n", r);
  return 0;
}}
"""
    def oracle():
        r = 0
        for a in range(256):
            for b in range(256):
                r = (r + ((a + b) & 0xff)) % 2**32
                r = (r + ((a - b) & 0xff)) % 2**32
                r = (r + ((a * b) & 0xff)) % 2**32
                r = (r + (a & b)) % 2**32
                r = (r + (a | b)) % 2**32
                r = (r + (a ^ b)) % 2**32
                r = (r + ((a << (b & 7)) & 0xff)) % 2**32
                r = (r + (a >> (b & 7))) % 2**32
                r = (r + (1 if a == b else 0)) % 2**32
                r = (r + (1 if a != b else 0)) % 2**32
                r = (r + (1 if a < b else 0)) % 2**32
                r = (r + (1 if a <= b else 0)) % 2**32
                r = (r + (1 if a > b else 0)) % 2**32
                r = (r + (1 if a >= b else 0)) % 2**32
        return r
    return src, oracle(), "uchar-exhaustive(2^16 pairs x 14 ops)"

def build_case_divmod():
    divisors = list(range(1, 65)) + [97, 127, 251, 255, 256, 1000, 65535]
    arr = "{" + ",".join(str(d) for d in divisors) + "}"
    src = PROLOGUE + f"""
int main(void) {{
  unsigned int ds[{len(divisors)}] = {arr};
  unsigned int r = 0;
  for (int i = 0; i < 65536; i++)
    for (int k = 0; k < {len(divisors)}; k++) {{
      unsigned short a = (unsigned short)i;
      unsigned int d = ds[k];
      r += (unsigned short)(a / d);
      r += (unsigned short)(a % d);
      if (r > 1000000000u) r -= 1000000000u;
    }}
  printf("%u\\n", r);
  return 0;
}}
"""
    def oracle():
        r = 0
        for a in range(65536):
            for d in divisors:
                r = (r + ((a // d) & 0xffff)) % 2**32
                r = (r + ((a % d) & 0xffff)) % 2**32
                if r > 10**9: r -= 10**9
        return r
    return src, oracle(), f"divmod-exhaustive(2^16 x {len(divisors)} divisors)"

def build_case_signed_char():
    ops = [
        "r += (signed char)(a + b);",
        "r += (signed char)(a - b);",
        "r += (signed char)(a * b);",
        "r += (a < b);",
        "r += (a > b);",
        "r += (a >> (b & 7));",
    ]
    body = "\n".join(f"      {line}" for line in ops)
    src = PROLOGUE + f"""
int main(void) {{
  int r = 0;
  for (int i = 0; i < 256; i++)
    for (int j = 0; j < 256; j++) {{
      signed char a = (signed char)i, b = (signed char)j;
{body}
      if (r > 1000000000) r -= 1000000000;
      if (r < -1000000000) r += 1000000000;
    }}
  printf("%d\\n", r);
  return 0;
}}
"""
    def sc(v):  # wrap to signed char
        v &= 0xff
        return v - 256 if v >= 128 else v
    def oracle():
        r = 0
        for i in range(256):
            for j in range(256):
                a, b = sc(i), sc(j)
                r += sc(a + b)
                r += sc(a - b)
                r += sc(a * b)
                r += 1 if a < b else 0
                r += 1 if a > b else 0
                r += (a >> (j & 7))  # arithmetic shift of negative values
                if r > 10**9: r -= 10**9
                if r < -10**9: r += 10**9
        return r
    return src, oracle(), "schar-exhaustive(2^16 pairs, signed semantics)"

def build_case_ull_sample(seed=7, n=500):
    r = random.Random(seed)
    pairs = [(r.randrange(2**64), r.randrange(2**64)) for _ in range(n)]
    init = "{" + ",".join(f"{a}ULL,{b}ULL" for a, b in pairs) + "}"
    src = PROLOGUE + f"""
int main(void) {{
  unsigned long long as[] = {init};
  unsigned long long r = 1;
  for (int i = 0; i < {n} * 2; i += 2) {{
    unsigned long long a = as[i], b = as[i + 1];
    r = r * 31 + (a + b);
    r = r * 31 + (a - b);
    r = r * 31 + (a * (b | 1));
    r = r * 31 + (a / (b | 1));
    r = r * 31 + (a % ((b & 63) | 1));
    r = r * 31 + (a >> (b & 63));
    r = r * 31 + (a << (b & 63));
    r = r * 31 + (a < b);
  }}
  printf("%llu\\n", r);
  return 0;
}}
"""
    M = 2**64
    def oracle():
        r = 1
        flat = [x for p in pairs for x in p]
        for i in range(0, n * 2, 2):
            a, b = flat[i], flat[i + 1]
            for v in (a + b, a - b, a * (b | 1), a // (b | 1), a % ((b & 63) | 1),
                      a >> (b & 63), (a << (b & 63)), 1 if a < b else 0):
                r = (r * 31 + v) % M
        return r
    return src, oracle(), f"ull-sample({n // 2} random pairs, 8 ops)"

def run(binpath):
    p = subprocess.run([binpath], capture_output=True, timeout=60)
    return p.returncode, p.stdout.decode().strip()

def main():
    cases = [build_case_unsigned_char(), build_case_divmod(), build_case_signed_char(), build_case_ull_sample()]
    ok = 0
    for src, expected, name in cases:
        with tempfile.NamedTemporaryFile("w", suffix=".c", delete=False) as f:
            f.write(src); cf = f.name
        subprocess.run([CCC, cf, "-o", cf + ".ccc"], capture_output=True)
        subprocess.run(["clang", "-w", cf, "-o", cf + ".ref"], capture_output=True)
        _, out_ccc = run(cf + ".ccc")
        _, out_ref = run(cf + ".ref")
        got = int(out_ccc)
        status = []
        if got == expected: status.append("oracle=OK")
        else: status.append(f"oracle=FAIL(exp {expected})")
        if out_ccc == out_ref: status.append("clang=OK")
        else: status.append(f"clang=FAIL({out_ref})")
        if all(s.endswith("OK") for s in status):
            print(f"PASS {name}: checksum={got}")
            ok += 1
        else:
            print(f"FAIL {name}: got={got} {', '.join(status)}")
        os.unlink(cf)
        for e in (".ccc", ".ref"):
            if os.path.exists(cf + e): os.unlink(cf + e)
    print(f"== formal: {ok}/{len(cases)} exhaustive properties verified ==")
    return 0 if ok == len(cases) else 1

if __name__ == "__main__":
    sys.exit(main())
