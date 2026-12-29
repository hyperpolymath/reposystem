#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# SPDX-FileCopyrightText: 2026 Jonathan D.A. Jewell
#
# Build the frontend into one page, gui/dist/index.html, which `cargo build`
# compiles into the program. The page is generated: do not commit it.
#
# AFFINESCRIPT_HOME  a checkout of hyperpolymath/affinescript with its compiler
#                    built (`dune build bin/main.exe`). It supplies the
#                    compiler, the standard library and the TEA runtime.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
home=${AFFINESCRIPT_HOME:?set it to a checkout of hyperpolymath/affinescript}
compiler=$home/_build/default/bin/main.exe
runtime=$home/affinescript-tea/src
[[ -x "$compiler" ]] || { echo "No compiler at $compiler: run dune build bin/main.exe there" >&2; exit 1; }

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

export AFFINESCRIPT_STDLIB=$home/stdlib AFFINESCRIPT_PATH=$here/src:$runtime
"$compiler" compile --bun-esm "$here/src/App.affine" -o "$work/app.bun.js"

# The host functions come first: the compiled module runs when it loads.
cat "$runtime/tea_host.js" "$here/ipc_host.js" "$work/app.bun.js" > "$work/script.js"
if grep -qi '</script' "$work/script.js" "$here/styles.css"; then
  echo "The script or the styles would end the page's <script> element early" >&2
  exit 1
fi

# The page may run only this script and use only these styles: its policy names
# their hashes. An element's text starts with the newline after its tag.
hash() { { echo; cat "$1"; } | openssl dgst -sha256 -binary | base64; }

mkdir -p "$here/../dist"
sed -e "s|@SCRIPT_HASH@|sha256-$(hash "$work/script.js")|" \
    -e "s|@STYLES_HASH@|sha256-$(hash "$here/styles.css")|" \
    -e "/^@STYLES@$/{r $here/styles.css
d}" \
    -e "/^@SCRIPT@$/{r $work/script.js
d}" "$here/index.html" > "$work/index.html"
mv "$work/index.html" "$here/../dist/index.html"
echo "Built gui/dist/index.html"
