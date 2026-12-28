#!/bin/bash
# Checks every sliced model in the folders given: ok_* must be clean, the others must show the finding they are named for.
W="${W:-target/release/willitprint.exe}"; bad=0
for f in $(ls $(printf '%s/*.gcode ' "$@")); do
  n=$(basename "$f" .gcode); want=${n%%_*}; got=$("$W" "$f" --json | grep -o '"code":"[a-z-]*"' | cut -d'"' -f4 | sort -u | tr '\n' ' ')
  if [ "$want" = ok ] && [ -z "$got" ] || [[ " $got" == *" $want "* ]]; then echo "pass $n"; else echo "BAD  $n: $got"; bad=1; fi
done; exit $bad
