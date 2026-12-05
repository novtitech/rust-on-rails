#!/usr/bin/env bash
# Hook PostToolUse: formata com rustfmt (rustfmt.toml do projeto) o arquivo .rs recém-editado.
# Nunca bloqueia: falhas de formatação aparecem depois no `cargo fmt --check`.
set -u
entrada=$(cat | tr '\n' ' ')
arquivo=$(printf '%s' "$entrada" | grep -o '"file_path"[[:space:]]*:[[:space:]]*"[^"]*' | head -1 \
  | sed 's/^"file_path"[[:space:]]*:[[:space:]]*"//; s/\\/\//g; s#//*#/#g')
case "$arquivo" in
  *.rs) command -v rustfmt >/dev/null 2>&1 && rustfmt --edition 2024 "$arquivo" >/dev/null 2>&1 ;;
esac
exit 0
