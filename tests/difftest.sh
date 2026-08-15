#!/bin/bash
# Differential test: compile with ccc and clang, compare exit code and stdout.
CCC=./target/debug/ccc
pass=0; fail=0
for f in tests/cases/*.c; do
  name=$(basename $f .c)
  $CCC $f -o /tmp/ccc_$name 2>/tmp/ccc_$name.err
  if [ $? -ne 0 ]; then echo "FAIL(compile) $name: $(head -1 /tmp/ccc_$name.err)"; fail=$((fail+1)); continue; fi
  timeout 5 /tmp/ccc_$name >/tmp/ccc_$name.out 2>/dev/null; ce=$?
  clang -w $f -o /tmp/ref_$name 2>/dev/null
  timeout 5 /tmp/ref_$name >/tmp/ref_$name.out 2>/dev/null; re=$?
  if [ "$ce" = "$re" ] && cmp -s /tmp/ccc_$name.out /tmp/ref_$name.out; then
    pass=$((pass+1))
  else
    echo "FAIL $name: exit ccc=$ce ref=$re; stdout diff: $(diff /tmp/ccc_$name.out /tmp/ref_$name.out | head -4 | tr '\n' ' ')"
    fail=$((fail+1))
  fi
done
echo "== $pass passed, $fail failed =="
