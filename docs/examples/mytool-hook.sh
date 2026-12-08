#!/bin/sh
# `mytool hook`, run as a bridged hook: in every harness, it reads Claude
# Code's hook input on standard input.
if grep -q 'rm -rf'; then
  echo "mytool: no rm -rf here" >&2
  exit 2
fi
