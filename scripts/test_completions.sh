#!/usr/bin/env bash
set -euo pipefail

cli="${1:-${CLI_BIN:-target/debug/onomedit-cli}}"
if [[ ! -x "$cli" ]]; then
    echo "CLI binary not found or not executable: $cli" >&2
    exit 1
fi

tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
export XDG_CONFIG_HOME="$tmp" HOME="$tmp"
"$cli" completion bash > "$tmp/onomedit.bash"
"$cli" completion zsh > "$tmp/_onomedit"
"$cli" completion fish > "$tmp/onomedit.fish"

source "$tmp/onomedit.bash"
for name in onomedit onomedit-cli; do
    complete -p "$name" | grep -q -- '-F _onomedit '
    COMP_WORDS=("$name" re)
    COMP_CWORD=1
    _onomedit
    [[ " ${COMPREPLY[*]} " == *" rename "* ]]
done

zsh -f <<'ZSH'
fpath=("$HOME" $fpath)
# -u: use fpath dirs without the interactive compaudit prompt (CI has no tty).
autoload -Uz compinit && compinit -u -D || exit 1
# Capture the actual candidates without requiring an interactive ZLE session.
_describe() { print -l -- "${(@P)argv[-1]}" }
for name in onomedit onomedit-cli; do
    [[ ${_comps[$name]} == _onomedit ]] || exit 1
    words=("$name" re)
    CURRENT=2
    _onomedit | grep -q '^rename:' || exit 1
done
ZSH

fish --no-config <<'FISH'
source "$HOME/onomedit.fish"; or exit 1
for name in onomedit onomedit-cli
    complete -C "$name re" | string match -qr '^rename(\t|$)'; or exit 1
end
FISH
