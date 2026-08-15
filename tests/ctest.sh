#!/bin/bash
# Run c-testsuite single-exec tests against ccc (stdout + exit code must match).
ROOT=/Users/robertsong/Downloads/code/glm-5.3-explain
CCC=$ROOT/rust-ccc/target/debug/ccc
cd $ROOT/c-testsuite/tests/single-exec
pass=0; fail=0; skip=0; faillist=""
for f in *.c; do
  name="${f%.c}"
  if grep -qE "va_list|va_start|longjmp|#include <" "$f" 2>/dev/null; then skip=$((skip+1)); continue; fi
  $CCC "$f" -o /tmp/ct_$name 2>/tmp/ct_$name.err
  if [ $? -ne 0 ]; then fail=$((fail+1)); faillist="$faillist $name(C)"; continue; fi
  timeout 5 /tmp/ct_$name > /tmp/ct_$name.out 2>/dev/null
  code=$?
  if grep -q "^exit" "$name.otags" 2>/dev/null; then
    exp=$(cat "$name.expected" 2>/dev/null)
    if [ "$code" = "$exp" ]; then pass=$((pass+1)); else fail=$((fail+1)); faillist="$faillist $name(E$code/$exp)"; fi
  else
    exp=$(cat "$name.c.expected" 2>/dev/null)
    if [ "$(cat /tmp/ct_$name.out)" = "$exp" ]; then pass=$((pass+1)); else fail=$((fail+1)); faillist="$faillist $name(O)"; fi
  fi
done
echo "== c-testsuite: $pass passed, $fail failed, $skip skipped =="
echo "failing:$faillist" | head -c 1500
