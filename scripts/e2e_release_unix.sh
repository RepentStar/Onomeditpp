#!/usr/bin/env bash
# End-to-end verification for Unix/Linux CLI release binaries and archives.
set -euo pipefail

if [[ $# -lt 1 || $# -gt 2 ]]; then
    echo "Usage: bash scripts/e2e_release_unix.sh <archive_or_binary> [expected_version]" >&2
    exit 2
fi

input_path="$1"
expected_version="${2:-}"

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$script_dir/.." && pwd)"

if [[ ! -e "$input_path" ]]; then
    echo "Release input does not exist: $input_path" >&2
    exit 1
fi
input_abs="$(cd "$(dirname "$input_path")" && pwd)/$(basename "$input_path")"

parse_workspace_version() {
    awk '
        /^\[workspace\.package\][[:space:]]*$/ { in_section = 1; next }
        /^\[/ { in_section = 0 }
        in_section && /^version[[:space:]]*=[[:space:]]*"[^"]+"[[:space:]]*$/ {
            line = $0
            sub(/^version[[:space:]]*=[[:space:]]*"/, "", line)
            sub(/"[[:space:]]*$/, "", line)
            print line
            count++
        }
        END { if (count != 1) exit 1 }
    ' "$repo_root/Cargo.toml"
}

if [[ -z "$expected_version" ]]; then
    expected_version="$(parse_workspace_version)"
fi
if [[ ! "$expected_version" =~ ^(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){2}$ ]]; then
    echo "Invalid expected version: $expected_version" >&2
    exit 1
fi

temp_root="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/onomedit_release_e2e_XXXXXX")" && pwd -P)"
trap 'rm -rf -- "$temp_root"' EXIT

if [[ "$input_abs" == *.tar.gz ]]; then
    if [[ ! -f "$input_abs" || ! -s "$input_abs" ]]; then
        echo "Release archive is missing or empty: $input_abs" >&2
        exit 1
    fi
    extract_dir="$temp_root/extracted"
    mkdir -p "$extract_dir"
    tar -xzf "$input_abs" -C "$extract_dir"
    cli="$extract_dir/onomedit-cli"
    license_file="$extract_dir/LICENSE"
    if [[ ! -x "$cli" ]]; then
        echo "Extracted onomedit-cli is missing or not executable: $cli" >&2
        exit 1
    fi
    if [[ ! -s "$license_file" ]]; then
        echo "Extracted LICENSE is missing or empty: $license_file" >&2
        exit 1
    fi
else
    if [[ ! -f "$input_abs" || ! -x "$input_abs" ]]; then
        echo "Release binary is missing or not executable: $input_abs" >&2
        exit 1
    fi
    cli="$input_abs"
fi

if [[ "${EXPECT_STATIC:-0}" == "1" ]]; then
    echo "== verify static linking =="
    if command -v readelf >/dev/null 2>&1; then
        readelf_out="$(readelf -l "$cli")"
        if grep -q 'INTERP' <<<"$readelf_out"; then
            echo "Expected static binary without INTERP segment: $cli" >&2
            printf '%s\n' "$readelf_out" >&2
            exit 1
        fi
    elif command -v ldd >/dev/null 2>&1; then
        ldd_out="$(ldd "$cli" 2>&1 || true)"
        if ! grep -Eiq 'not a dynamic executable|statically linked|static-pie linked' <<<"$ldd_out"; then
            echo "Expected static binary according to ldd: $cli" >&2
            echo "$ldd_out" >&2
            exit 1
        fi
    else
        echo "Neither readelf nor ldd is available to verify EXPECT_STATIC=1" >&2
        exit 1
    fi
fi

undo_json_path() {
    if [[ "$(uname -s)" == "Darwin" ]]; then
        printf '%s/Library/Application Support/Onomedit/log/undo.json' "$HOME"
    else
        printf '%s/Onomedit/log/undo.json' "$XDG_CONFIG_HOME"
    fi
}

assert_file_content() {
    local file_path="$1"
    local expected_content="$2"
    if [[ ! -f "$file_path" ]]; then
        echo "Expected file missing: $file_path" >&2
        exit 1
    fi
    if ! cmp -s "$file_path" <(printf '%s' "$expected_content"); then
        echo "Unexpected content in $file_path" >&2
        exit 1
    fi
}

assert_tree() {
    local dir="$1"
    shift
    local expected_count="$#"
    local actual_entries=()
    local old_dotglob old_nullglob
    old_dotglob="$(shopt -p dotglob || true)"
    old_nullglob="$(shopt -p nullglob || true)"
    shopt -s dotglob nullglob
    actual_entries=("$dir"/*)
    eval "$old_dotglob"
    eval "$old_nullglob"

    if [[ "${#actual_entries[@]}" -ne "$expected_count" ]]; then
        echo "Unexpected entry count in $dir: got ${#actual_entries[@]}, expected $expected_count" >&2
        if [[ "${#actual_entries[@]}" -gt 0 ]]; then
            printf '  %s\n' "${actual_entries[@]}" >&2
        fi
        exit 1
    fi
    local spec name content
    for spec in "$@"; do
        name="${spec%%=*}"
        content="${spec#*=}"
        assert_file_content "$dir/$name" "$content"
    done
}

assert_undo_done() {
    local undo_file="$1"
    if [[ ! -f "$undo_file" ]]; then
        echo "Expected undo.json to exist: $undo_file" >&2
        exit 1
    fi
    if command -v python3 >/dev/null 2>&1; then
        python3 - "$undo_file" <<'PY'
import json, sys
with open(sys.argv[1], 'r', encoding='utf-8') as f:
    state = json.load(f)
if state.get('cursor') != 'Done' or len(state.get('sessions', [])) != 0:
    raise SystemExit(f"Expected cursor='Done' and 0 sessions, got: {state!r}")
PY
    elif command -v jq >/dev/null 2>&1; then
        jq -e '.cursor == "Done" and (.sessions | length) == 0' "$undo_file" >/dev/null
    else
        echo "Neither python3 nor jq is available to inspect undo.json" >&2
        exit 1
    fi
}

assert_undo_partial_remaining() {
    local undo_file="$1"
    local expected_a="$2"
    local expected_b="$3"
    if command -v python3 >/dev/null 2>&1; then
        python3 - "$undo_file" "$expected_a" "$expected_b" <<'PY'
import json, sys
with open(sys.argv[1], 'r', encoding='utf-8') as f:
    state = json.load(f)
sessions = state.get('sessions', [])
if len(sessions) != 1:
    raise SystemExit(f"Expected 1 session, got {len(sessions)}")
entries = sessions[0].get('entries', [])
names = [e.get('new') for e in entries]
expected = {sys.argv[2], sys.argv[3]}
if len(entries) != 2 or set(names) != expected:
    raise SystemExit(f"Unexpected remaining undo entries: {names!r} != {expected!r}")
PY
    elif command -v jq >/dev/null 2>&1; then
        jq -e --arg a "$expected_a" --arg b "$expected_b" '
            (.sessions | length) == 1 and
            (.sessions[0].entries | length) == 2 and
            ([.sessions[0].entries[].new] | sort) == ([$a, $b] | sort)
        ' "$undo_file" >/dev/null
    else
        echo "Neither python3 nor jq is available to inspect undo.json" >&2
        exit 1
    fi
}

assert_history_has_line() {
    local history_output="$1"
    local expected_line="$2"
    if ! grep -Fxq -- "$expected_line" <<<"$history_output"; then
        echo "History missing expected line: $expected_line" >&2
        echo "--- history ---" >&2
        echo "$history_output" >&2
        exit 1
    fi
}

smoke_cfg="$temp_root/config-smoke"
mkdir -p "$smoke_cfg"
export XDG_CONFIG_HOME="$smoke_cfg" HOME="$smoke_cfg"

echo "== CLI smoke =="
actual_version="$("$cli" version)"
if [[ "$actual_version" != "onomedit R$expected_version" ]]; then
    echo "Version mismatch: got '$actual_version', expected 'onomedit R$expected_version'" >&2
    exit 1
fi
"$cli" help rename >/dev/null

set +e
gui_out="$("$cli" gui 2>&1)"
gui_rc=$?
set -e
if [[ "$gui_rc" -eq 0 ]]; then
    echo "Expected 'onomedit-cli gui' to fail with non-zero exit code, got: $gui_out" >&2
    exit 1
fi
if ! grep -Eq '不包含 GUI|does not include the GUI' <<<"$gui_out"; then
    echo "Unexpected 'onomedit-cli gui' message: $gui_out" >&2
    exit 1
fi

echo "== isolated config, --no-editor, history, restore, dry-run =="
smoke_work="$temp_root/smoke-work"
mkdir -p "$smoke_work"
source_file="$smoke_work/a.txt"
renamed_file="$smoke_work/renamed.txt"
printf '%s' 'payload' > "$source_file"

"$cli" config set open_editor false >/dev/null
"$cli" config set expand_subdirs false >/dev/null
"$cli" config set exclude.hidden false >/dev/null
"$cli" config set auto_rules '[{"scope":"stem","kind":"replace","find":"a","replace":"renamed"}]' >/dev/null
config_out="$("$cli" config)"
if ! grep -q '"auto_rules"' <<<"$config_out"; then
    echo "config output missing auto_rules" >&2
    exit 1
fi

"$cli" rename "$source_file" --no-editor
if [[ -e "$source_file" || ! -f "$renamed_file" ]]; then
    echo "Unexpected file tree after --no-editor rename" >&2
    exit 1
fi
assert_file_content "$renamed_file" 'payload'

history_out="$("$cli" history)"
if ! grep -Fq -- "$renamed_file" <<<"$history_out"; then
    echo "history output missing renamed target: $renamed_file" >&2
    exit 1
fi

"$cli" restore --yes
if [[ ! -f "$source_file" || -e "$renamed_file" ]]; then
    echo "Unexpected file tree after restore --yes" >&2
    exit 1
fi
assert_file_content "$source_file" 'payload'
smoke_undo="$(undo_json_path)"
assert_undo_done "$smoke_undo"

"$cli" rename "$source_file" --no-editor --dry-run
if [[ ! -f "$source_file" || -e "$renamed_file" ]]; then
    echo "dry-run modified file tree" >&2
    exit 1
fi
assert_undo_done "$smoke_undo"

# Create mock editor with a space in its path (mirrors scripts/e2e_release.ps1).
mock_editor="$temp_root/mock editor.sh"
action_file="$temp_root/action"
abs_target_file="$temp_root/abs_target"
cat > "$mock_editor" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail

edit_path="$1"
editor_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
action="$(cat "$editor_dir/action")"

lines=()
line_no=0
while IFS= read -r line || [[ -n "$line" ]]; do
    line="${line%$'\r'}"
    if [[ "$line_no" -eq 0 ]]; then
        line="${line#$'\xef\xbb\xbf'}"
    fi
    lines+=("$line")
    line_no=$((line_no + 1))
done < "$edit_path"

out=()
case "$action" in
    prefix)
        for line in "${lines[@]}"; do
            out+=("${line/#photo-/旅行-}")
        done
        ;;
    template)
        for _ in "${lines[@]}"; do
            out+=('旅行-${seq(width=3)}')
        done
        ;;
    partial)
        for line in "${lines[@]}"; do
            if [[ "$line" == *"photo-a.jpg<-->"* ]]; then
                out+=("$line")
            fi
        done
        ;;
    conflict)
        out=('same' 'same')
        ;;
    occupied)
        out=('taken')
        ;;
    swap)
        if [[ "${#lines[@]}" -ne 2 ]]; then
            echo "Expected 2 lines for swap, got ${#lines[@]}" >&2
            exit 1
        fi
        out=("${lines[1]}" "${lines[0]}")
        ;;
    absolute)
        if [[ "${#lines[@]}" -ne 1 || "${lines[0]}" != /* ]]; then
            echo "Expected 1 absolute path line, got: ${lines[*]}" >&2
            exit 1
        fi
        out=("$(cat "$editor_dir/abs_target")")
        ;;
    *)
        echo "Unknown editor action: $action" >&2
        exit 1
        ;;
esac

if [[ "${#out[@]}" -gt 0 ]]; then
    printf '%s\n' "${out[@]}" > "$edit_path"
else
    : > "$edit_path"
fi
EOF
chmod +x "$mock_editor"

for lang in zh-CN en-US; do
    echo "== $lang editor workflow, template, partial restore, conflicts, swap, absolute =="
    lang_cfg="$temp_root/cfg-$lang"
    mkdir -p "$lang_cfg"
    export XDG_CONFIG_HOME="$lang_cfg" HOME="$lang_cfg"
    undo="$(undo_json_path)"

    folder="$temp_root/测试 & 照片 ($lang)"
    mkdir -p "$folder"

    (
        cd "$folder"
        "$cli" version >/dev/null
        "$cli" config set language "$lang" >/dev/null
        "$cli" config set-editor bash "$mock_editor" >/dev/null

        printf '%s' 'a' > "photo-a.jpg"
        printf '%s' 'b' > "photo-b.jpg"
        printf '%s' 'c' > "photo-c.jpg"

        for mode in template prefix; do
            printf '%s' "$mode" > "$action_file"
            preview="$("$cli" rename 'photo-*.jpg' --sort-by name --dry-run)"
            if [[ "$mode" == "template" ]]; then
                suffixes=(001 002 003)
            else
                suffixes=(a b c)
            fi
            for suffix in "${suffixes[@]}"; do
                if ! grep -Fq -- "旅行-${suffix}.jpg" <<<"$preview"; then
                    echo "Preview mismatch for $mode ($lang): $preview" >&2
                    exit 1
                fi
            done
            assert_tree "$folder" "photo-a.jpg=a" "photo-b.jpg=b" "photo-c.jpg=c"
            if [[ -e "$undo" ]]; then
                echo "Dry-run created undo.json: $undo" >&2
                exit 1
            fi
        done

        printf '%s' 'prefix' > "$action_file"
        "$cli" rename 'photo-*.jpg' --sort-by name >/dev/null
        assert_tree "$folder" "旅行-a.jpg=a" "旅行-b.jpg=b" "旅行-c.jpg=c"
        history_out="$("$cli" history)"
        for letter in a b c; do
            assert_history_has_line "$history_out" "photo-${letter}.jpg<-->旅行-${letter}.jpg"
        done

        printf '%s' 'partial' > "$action_file"
        "$cli" restore --partial >/dev/null
        assert_tree "$folder" "photo-a.jpg=a" "旅行-b.jpg=b" "旅行-c.jpg=c"
        assert_undo_partial_remaining "$undo" "旅行-b.jpg" "旅行-c.jpg"

        "$cli" restore --yes >/dev/null
        assert_tree "$folder" "photo-a.jpg=a" "photo-b.jpg=b" "photo-c.jpg=c"
        assert_undo_done "$undo"

        # Duplicate target conflict aborts cleanly without changing files or undo.json.
        printf '%s' 'conflict' > "$action_file"
        cp "$undo" "$temp_root/undo_before_${lang}.json"
        set +e
        conflict_out="$("$cli" rename photo-a.jpg photo-b.jpg --sort-by name 2>&1)"
        conflict_rc=$?
        set -e
        if [[ "$conflict_rc" -eq 0 ]] || ! grep -Eq '目标重名|Duplicate targets' <<<"$conflict_out"; then
            echo "Expected duplicate target error ($lang), got rc=$conflict_rc: $conflict_out" >&2
            exit 1
        fi
        assert_tree "$folder" "photo-a.jpg=a" "photo-b.jpg=b" "photo-c.jpg=c"
        if ! cmp -s "$undo" "$temp_root/undo_before_${lang}.json"; then
            echo "Duplicate target conflict modified undo.json ($lang)" >&2
            exit 1
        fi

        # Occupied target auto-numbering.
        printf '%s' 'occupied' > "$action_file"
        printf '%s' 'external' > "taken.jpg"
        "$cli" rename photo-a.jpg >/dev/null
        assert_tree "$folder" "taken (1).jpg=a" "photo-b.jpg=b" "photo-c.jpg=c" "taken.jpg=external"
        history_out="$("$cli" history)"
        assert_history_has_line "$history_out" "photo-a.jpg<-->taken (1).jpg"
        "$cli" restore --yes >/dev/null
        assert_tree "$folder" "photo-a.jpg=a" "photo-b.jpg=b" "photo-c.jpg=c" "taken.jpg=external"
        assert_undo_done "$undo"

        # Swap photo-a.jpg <-> photo-b.jpg.
        printf '%s' 'swap' > "$action_file"
        "$cli" rename photo-a.jpg photo-b.jpg --sort-by name >/dev/null
        assert_tree "$folder" "photo-a.jpg=b" "photo-b.jpg=a" "photo-c.jpg=c" "taken.jpg=external"
        "$cli" restore --yes >/dev/null
        assert_tree "$folder" "photo-a.jpg=a" "photo-b.jpg=b" "photo-c.jpg=c" "taken.jpg=external"
        assert_undo_done "$undo"

        # --path-type full --absolute rename across subdirectory + restore --yes.
        abs_target="$folder/nested sub/moved-a.jpg"
        printf '%s' 'absolute' > "$action_file"
        printf '%s' "$abs_target" > "$abs_target_file"
        "$cli" rename photo-a.jpg --path-type full --absolute >/dev/null
        if [[ -e "$folder/photo-a.jpg" || ! -f "$abs_target" ]]; then
            echo "Absolute rename failed ($lang): expected $abs_target" >&2
            exit 1
        fi
        assert_file_content "$abs_target" 'a'
        history_out="$("$cli" history)"
        assert_history_has_line "$history_out" "$folder/photo-a.jpg<-->$abs_target"
        "$cli" restore --yes >/dev/null
        if [[ ! -f "$folder/photo-a.jpg" || -e "$abs_target" ]]; then
            echo "Absolute restore failed ($lang)" >&2
            exit 1
        fi
        assert_file_content "$folder/photo-a.jpg" 'a'
        assert_undo_done "$undo"
    )
done

echo "== shell completions (bash, zsh, fish) =="
bash "$script_dir/test_completions.sh" "$cli"

echo "Unix CLI release E2E passed"
