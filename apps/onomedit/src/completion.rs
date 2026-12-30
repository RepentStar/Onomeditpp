use crate::i18n::{Language, current};

pub const SHELLS: [&str; 5] = ["bash", "zsh", "pwsh", "fish", "psc"];

const BASH: &str = r#"# bash completion for onomedit
# 生成: onomedit completion bash
# 安装到 ~/.bashrc:  source /path/to/onomedit.bash
_onomedit()
{
    local cur prev i
    COMPREPLY=()
    cur="${COMP_WORDS[COMP_CWORD]}"
    prev="${COMP_WORDS[COMP_CWORD-1]}"

    local cmd_idx=1
    while [ "$cmd_idx" -lt "$COMP_CWORD" ] && [ "${COMP_WORDS[cmd_idx]}" = "--debug" ]; do
        (( cmd_idx++ ))
    done
    local cmd="${COMP_WORDS[cmd_idx]}"
    local sub_cword=$(( COMP_CWORD - cmd_idx ))

    # 值型选项的取值补全
    if [ "$cmd" = "rename" ] && [ "$sub_cword" -ge 1 ]; then
        case "$prev" in
            --path-type) COMPREPLY=( $(compgen -W "@@PATH_TYPES@@" -- "$cur") ); return 0 ;;
            --sort-by) COMPREPLY=( $(compgen -W "@@SORT_KEYS@@" -- "$cur") ); return 0 ;;
            --exclude) COMPREPLY=( $(compgen -W "@@EXCLUDE_TYPES@@" -- "$cur") ); return 0 ;;
            --preset) COMPREPLY=( $(compgen -W "@@BUILTIN_PRESETS@@" -- "$cur") ); return 0 ;;
            *) ;;
        esac
        if [[ "$cur" != -* ]]; then
            for (( i = COMP_CWORD - 1; i > cmd_idx; i-- )); do
                if [[ "${COMP_WORDS[i]}" == -* ]]; then
                    if [ "${COMP_WORDS[i]}" = "--exclude" ]; then
                        COMPREPLY=( $(compgen -W "@@EXCLUDE_TYPES@@" -- "$cur") )
                        return 0
                    fi
                    break
                fi
            done
        fi
    elif [ "$cmd" = "preset" ] && [ "$sub_cword" -ge 1 ]; then
        case "$prev" in
            --preset) COMPREPLY=( $(compgen -W "@@BUILTIN_PRESETS@@" -- "$cur") ); return 0 ;;
            *) ;;
        esac
    fi

    local comps=""
    if [ "$sub_cword" -eq 0 ]; then
        comps="@@COMMANDS@@ --debug"
    else
        local arg1="" arg2="" pos_count=0 favorites=0
        for (( i = cmd_idx + 1; i < COMP_CWORD; i++ )); do
            if [ "${COMP_WORDS[i]}" = "--debug" ]; then
                continue
            fi
            if [ "$cmd" = "preset" ] && [ "${COMP_WORDS[i]}" = "--favorites" ]; then
                favorites=1
                continue
            fi
            if [ "$pos_count" -eq 0 ]; then
                arg1="${COMP_WORDS[i]}"
            elif [ "$pos_count" -eq 1 ]; then
                arg2="${COMP_WORDS[i]}"
            fi
            (( pos_count++ ))
        done

        case "$cmd" in
        rename)
            comps="--dry-run --no-editor --no-gitignore --absolute --multi-tab --reverse -r --recursive --timeout --depth --sort-by --exclude --path-type --preset --debug"
            ;;

        preset)
            if (( favorites )); then
                comps="--debug"
                if (( pos_count == 0 )); then comps="list --debug"; fi
            elif [ "$pos_count" -eq 0 ]; then
                comps="list show apply save favorite delete import export rollback --favorites --debug"
            else
                case "$arg1" in
                    list) comps="--favorites --debug" ;;
                    show) comps="@@BUILTIN_PRESETS@@ --debug" ;;
                    apply) comps="@@BUILTIN_PRESETS@@ --replace --debug" ;;
                    save) comps="--description --favorite --enabled-only --overwrite --debug" ;;
                    favorite) comps="@@BUILTIN_PRESETS@@ --off --debug" ;;
                    delete) comps="--yes --debug" ;;
                    import) comps="--debug" ;;
                    export) comps="--preset --debug" ;;
                    rollback) comps="--yes --debug" ;;
                    *) comps="--debug" ;;
                esac
            fi
            ;;

        restore)
            comps="--all --partial --yes --debug"
            ;;

        history)
            if [ "$arg1" = "clear" ]; then
                comps="--yes --debug"
            elif [ "$pos_count" -eq 0 ]; then
                comps="--all clear --debug"
            else
                comps="--debug"
            fi
            ;;

        help)
            if [ "$pos_count" -eq 0 ]; then
                comps="@@COMMANDS@@ --debug"
            else
                comps="--debug"
            fi
            ;;

        completion)
            if [ "$pos_count" -eq 0 ]; then
                comps="bash zsh pwsh fish psc --debug"
            else
                comps="--debug"
            fi
            ;;

        config)
            if [ "$pos_count" -eq 0 ]; then
                comps="set set-editor reset --debug"
            elif [ "$arg1" = "set" ] && [ "$pos_count" -eq 1 ]; then
                comps="@@CONFIG_KEYS@@ --debug"
            elif [ "$arg1" = "set" ] && [ "$pos_count" -eq 2 ] && [ "$arg2" = "language" ]; then
                comps="zh-CN en-US --debug"
            elif [ "$arg1" = "set" ] || [ "$arg1" = "reset" ]; then
                comps="--debug"
            fi
            ;;

        gui|version)
            comps="--debug"
            ;;

        *) comps="" ;;
        esac
    fi

    if [ -n "$comps" ]; then
        COMPREPLY=( $(compgen -W "$comps" -- "$cur") )
    fi
    return 0
}

complete -o default -F _onomedit onomedit onomedit.exe onomedit-cli onomedit-cli.exe
"#;

const ZSH: &str = r#"#compdef onomedit onomedit-cli
# zsh completion for onomedit
# 生成: onomedit completion zsh
# 安装: 放到 fpath, 如 ~/.zfunc/_onomedit, 并确保 ~/.zfunc 在 fpath 中
#       然后 compinit.

_onomedit() {
    local -a subcommands
    subcommands=(
        'completion:生成 shell 补全脚本'
        'config:查看/设置配置'
        'gui:启动图形界面'
        'help:显示帮助信息'
        'history:查看重命名日志'
        'preset:管理自动规则预设与收藏'
        'rename:编辑器模式批量重命名'
        'restore:恢复重命名'
        'version:版本信息'
    )

    local cmd_idx=2
    while (( cmd_idx < CURRENT )) && [[ "$words[cmd_idx]" == "--debug" ]]; do
        (( cmd_idx++ ))
    done

    if (( CURRENT == cmd_idx )); then
        if [[ "$words[CURRENT]" == -* ]]; then
            _arguments -s '--debug[启用调试日志]'
        else
            _describe -t commands 'onomedit 子命令' subcommands
        fi
        return
    fi

    local cmd="$words[cmd_idx]"
    local -a pos_words
    local i
    local after_double_dash=0 favorites=0
    for (( i = cmd_idx + 1; i < CURRENT; i++ )); do
        if (( after_double_dash )); then
            pos_words+=("$words[i]")
            continue
        fi
        if [[ "$words[i]" == "--" ]]; then
            after_double_dash=1
            continue
        fi
        [[ "$words[i]" == "--debug" ]] && continue
        if [[ "$cmd" == "preset" ]]; then
            case "$words[i]" in
                --favorites)
                    favorites=1
                    continue
                    ;;
                --replace|--off|--yes|--favorite|--enabled-only|--overwrite|--preset=*|--description=*)
                    continue
                    ;;
                --preset|--description)
                    (( i++ ))
                    continue
                    ;;
            esac
        fi
        pos_words+=("$words[i]")
    done

    case "$cmd" in
        rename)
            _arguments -s \
                '--debug[启用调试日志]' \
                '--dry-run[预览不执行]' \
                '--no-editor[跳过编辑器]' \
                '--no-gitignore[包含 Git 忽略的路径]' \
                '--absolute[使用绝对路径编辑（默认启用 full）]' \
                '--multi-tab[多标签编辑器]' \
                '--reverse[反转顺序]' \
                '(-r --recursive)'{-r,--recursive}'[递归匹配通配符]' \
                '--timeout=[编辑器等待超时]:秒' \
                '--depth=[目录搜索深度]:层级' \
                '--path-type=[路径类型]:类型:(@@PATH_TYPES@@)' \
                '--sort-by=[重命名顺序]:键:(@@SORT_KEYS@@)' \
                '*--exclude=[排除类型]:类型:(@@EXCLUDE_TYPES@@)' \
                '--preset=[临时应用自动规则预设]:预设:(@@BUILTIN_PRESETS@@)' \
                '*:文件:_files'
            ;;
        preset)
            local -a preset_actions
            preset_actions=(
                'list:列出预设'
                'show:查看预设详情'
                'apply:应用预设到配置'
                'save:保存当前规则为预设'
                'favorite:收藏或取消收藏预设'
                'delete:删除自定义预设'
                'import:从 JSON 文件导入预设'
                'export:导出预设到 JSON 文件'
                'rollback:回退到上一次预设备份'
            )
            if (( favorites )); then
                preset_actions=('--debug:启用调试日志')
                if (( ${#pos_words} == 0 )); then preset_actions+=('list:列出预设'); fi
                _describe -t actions 'preset 操作' preset_actions
            elif (( ${#pos_words} == 0 )); then
                if [[ "$words[CURRENT]" == -* ]]; then
                    _arguments -s '--debug[启用调试日志]' '--favorites[仅显示收藏预设]'
                else
                    _describe -t actions 'preset 操作' preset_actions
                fi
            else
                case "${pos_words[1]}" in
                    list)
                        _arguments -s '--debug[启用调试日志]' '--favorites[仅显示收藏预设]'
                        ;;
                    show)
                        if [[ "$words[CURRENT]" == -* ]]; then
                            _arguments -s '--debug[启用调试日志]'
                        elif (( ${#pos_words} == 1 )); then
                            _values '预设' @@BUILTIN_PRESETS@@
                        fi
                        ;;
                    apply)
                        if [[ "$words[CURRENT]" == -* ]]; then
                            _arguments -s '--debug[启用调试日志]' '--replace[替换现有自动规则]'
                        elif (( ${#pos_words} == 1 )); then
                            _values '预设' @@BUILTIN_PRESETS@@
                        fi
                        ;;
                    save)
                        _arguments -s \
                            '--debug[启用调试日志]' \
                            '--description=[预设说明]:说明' \
                            '--favorite[同时加入收藏]' \
                            '--enabled-only[仅保存已启用的规则]' \
                            '--overwrite[覆盖同名预设]'
                        ;;
                    favorite)
                        if [[ "$words[CURRENT]" == -* ]]; then
                            _arguments -s '--debug[启用调试日志]' '--off[取消收藏]'
                        elif (( ${#pos_words} == 1 )); then
                            _values '预设' @@BUILTIN_PRESETS@@
                        fi
                        ;;
                    delete)
                        _arguments -s '--debug[启用调试日志]' '--yes[跳过删除确认]'
                        ;;
                    import)
                        if [[ "$words[CURRENT]" == -* ]]; then
                            _arguments -s '--debug[启用调试日志]'
                        elif (( ${#pos_words} == 1 )); then
                            _files
                        fi
                        ;;
                    export)
                        if [[ "$words[CURRENT-1]" == "--preset" ]]; then
                            _values '预设' @@BUILTIN_PRESETS@@
                        elif [[ "$words[CURRENT]" == -* ]]; then
                            _arguments -s '--debug[启用调试日志]' '--preset=[指定导出的预设]:预设:(@@BUILTIN_PRESETS@@)'
                        elif (( ${#pos_words} == 1 )); then
                            _files
                        fi
                        ;;
                    rollback)
                        _arguments -s '--debug[启用调试日志]' '--yes[跳过回退确认]'
                        ;;
                esac
            fi
            ;;
        restore)
            _arguments -s '--debug[启用调试日志]' '--all[恢复全部历史]' '--partial[编辑器筛选日志行]' '--yes[跳过恢复确认]'
            ;;
        history)
            local -a history_actions
            history_actions=(
                'clear:清空历史'
            )
            if [[ "${pos_words[1]}" == clear ]]; then
                _arguments -s '--debug[启用调试日志]' '--yes[跳过清空确认]'
            elif [[ "$words[CURRENT]" == -* ]]; then
                _arguments -s '--debug[启用调试日志]' '--all[查看全部历史]'
            elif (( ${#pos_words} == 0 )); then
                _describe -t actions 'history 操作' history_actions
            fi
            ;;
        config)
            local -a config_actions
            config_actions=(
                'set:设置配置项'
                'set-editor:设置编辑器'
                'reset:重置默认配置'
            )
            if (( ${#pos_words} == 0 )); then
                if [[ "$words[CURRENT]" == -* ]]; then
                    _arguments -s '--debug[启用调试日志]'
                else
                    _describe -t actions 'config 操作' config_actions
                fi
            elif [[ "${pos_words[1]}" == set ]]; then
                if [[ "$words[CURRENT]" == -* ]]; then
                    _arguments -s '--debug[启用调试日志]'
                elif (( ${#pos_words} == 1 )); then
                    _values '配置键' @@CONFIG_KEYS@@
                elif (( ${#pos_words} == 2 )) && [[ "${pos_words[2]}" == language ]]; then
                    _values '语言' zh-CN en-US
                fi
            elif [[ "${pos_words[1]}" == reset ]]; then
                _arguments -s '--debug[启用调试日志]'
            fi
            ;;
        completion)
            if [[ "$words[CURRENT]" == -* ]]; then
                _arguments -s '--debug[启用调试日志]'
            elif (( ${#pos_words} == 0 )); then
                _values 'shell' bash zsh pwsh fish psc
            fi
            ;;
        help)
            if [[ "$words[CURRENT]" == -* ]]; then
                _arguments -s '--debug[启用调试日志]'
            elif (( ${#pos_words} == 0 )); then
                _values 'topic' completion config gui help history preset rename restore version
            fi
            ;;
        gui|version)
            _arguments -s '--debug[启用调试日志]'
            ;;
    esac
}

_onomedit
"#;

const PWSH: &str = r#"# PowerShell completion for onomedit
# 生成: onomedit completion pwsh
# 安装: 把下面内容写入 $PROFILE (或单独文件后在 profile 中 . 或 Import)

Register-ArgumentCompleter -Native -CommandName onomedit, onomedit.exe, onomedit-cli, onomedit-cli.exe -ScriptBlock {
    param($wordToComplete, $commandAst, $cursorPosition)

    # 已敲入的参数（不含最后一个补全中的词）
    $tokens = @($commandAst.CommandElements | ForEach-Object { $_.Extent.Text })
    # 当前补全目标前一个参数（用于值型选项）
    $prevIdx = if ($tokens.Count -gt 1 -and $tokens[-1] -eq $wordToComplete -and $wordToComplete -ne '') {
        $tokens.Count - 2
    } else {
        $tokens.Count - 1
    }
    # 已知子命令；只有完整命中才视为子命令。否则视为第一级补全——CommandElements
    # 会把正在补全的半截词也算作元素，直接取 $tokens[1] 会让一级子命令补全失效。
    $cmds = '@@COMMANDS@@'.Split(' ')
    $cmdIdx = 1
    while ($cmdIdx -le $prevIdx -and $tokens[$cmdIdx] -eq '--debug') {
        $cmdIdx++
    }
    $cmd = if ($cmdIdx -le $prevIdx -and $cmds -contains $tokens[$cmdIdx]) { $tokens[$cmdIdx] } else { '' }
    $posArgs = @()
    $favorites = $false
    if ($cmd -ne '') {
        for ($i = $cmdIdx + 1; $i -le $prevIdx; $i++) {
            if ($tokens[$i] -eq '--debug') { continue }
            if ($cmd -eq 'preset' -and $tokens[$i] -eq '--favorites') { $favorites = $true; continue }
            $posArgs += $tokens[$i]
        }
    }

    # 值型选项的取值
    $valueMap = @{
        '--path-type' = 'full','name','stem','ext'
        '--sort-by'   = 'default','name','path','mtime','ctime','size'
        '--exclude'   = 'f','file','d','dir','l','link','r','readonly','h','hidden','s','system'
        '--preset'    = '@@BUILTIN_PRESETS@@'.Split(' ')
    }

    $last = if ($prevIdx -ge 0) { $tokens[$prevIdx] } else { '' }
    if ($cmd -eq 'rename' -and -not $wordToComplete.StartsWith('-')) {
        for ($i = $prevIdx; $i -gt $cmdIdx; $i--) {
            if ($tokens[$i].StartsWith('-')) {
                if ($tokens[$i] -eq '--exclude') { $last = '--exclude' }
                break
            }
        }
    }
    if ($cmd -eq 'config' -and $posArgs.Count -gt 0 -and $posArgs[0] -eq 'set') {
        $configCandidates = @()
        if ($posArgs.Count -eq 1) {
            $configCandidates = '@@CONFIG_KEYS@@'.Split(' ') + '--debug'
        } elseif ($posArgs.Count -eq 2 -and $posArgs[1] -eq 'language') {
            $configCandidates = 'zh-CN','en-US','--debug'
        } elseif ($wordToComplete.StartsWith('-')) {
            $configCandidates = @('--debug')
        }
        $configCandidates | Where-Object { $_.StartsWith($wordToComplete, [System.StringComparison]::OrdinalIgnoreCase) } |
            ForEach-Object { [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_) }
        return
    }
    if (($cmd -eq 'rename' -or ($cmd -eq 'preset' -and $last -eq '--preset')) -and $valueMap.ContainsKey($last) -and -not $wordToComplete.StartsWith('-')) {
        $valueMap[$last] | Where-Object { $_.StartsWith($wordToComplete, [System.StringComparison]::OrdinalIgnoreCase) } |
            ForEach-Object { [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_) }
        return
    }
@@TWO_SPACES@@
    $candidates = @()
    switch ($cmd) {
        '' { $candidates = $cmds + '--debug' }
        'rename' {
            $candidates = '--dry-run','--no-editor','--no-gitignore','--absolute','--multi-tab','--reverse','-r','--recursive',
                '--timeout','--depth','--sort-by','--exclude','--path-type','--preset','--debug'
        }
        'preset' {
            if ($favorites) {
                $candidates = @('--debug')
                if ($posArgs.Count -eq 0) { $candidates += 'list' }
            } elseif ($posArgs.Count -eq 0) {
                $candidates = 'list','show','apply','save','favorite','delete','import','export','rollback','--favorites','--debug'
            } else {
                switch ($posArgs[0]) {
                    'list'     { $candidates = '--favorites','--debug' }
                    'show'     { $candidates = '@@BUILTIN_PRESETS@@'.Split(' ') + @('--debug') }
                    'apply'    { $candidates = '@@BUILTIN_PRESETS@@'.Split(' ') + @('--replace','--debug') }
                    'save'     { $candidates = '--description','--favorite','--enabled-only','--overwrite','--debug' }
                    'favorite' { $candidates = '@@BUILTIN_PRESETS@@'.Split(' ') + @('--off','--debug') }
                    'delete'   { $candidates = '--yes','--debug' }
                    'import'   { $candidates = @('--debug') }
                    'export'   { $candidates = '--preset','--debug' }
                    'rollback' { $candidates = '--yes','--debug' }
                    default    { $candidates = @('--debug') }
                }
            }
        }
        'restore' { $candidates = '--all','--partial','--yes','--debug' }
        'history' {
            if ($posArgs.Count -gt 0 -and $posArgs[0] -eq 'clear') { $candidates = '--yes','--debug' }
            elseif ($posArgs.Count -eq 0) { $candidates = '--all','clear','--debug' }
            else { $candidates = @('--debug') }
        }
        'config' {
            if ($posArgs.Count -eq 0) { $candidates = 'set','set-editor','reset','--debug' }
            elseif ($posArgs[0] -eq 'reset') { $candidates = @('--debug') }
        }
        'completion' {
            if ($posArgs.Count -eq 0) { $candidates = 'bash','zsh','pwsh','fish','psc','--debug' }
            else { $candidates = @('--debug') }
        }
        'help' {
            if ($posArgs.Count -eq 0) { $candidates = '@@COMMANDS@@'.Split(' ') + '--debug' }
            else { $candidates = @('--debug') }
        }
        'gui'     { $candidates = @('--debug') }
        'version' { $candidates = @('--debug') }
        default   { $candidates = @() }
    }
@@TWO_SPACES@@
    $candidates | Where-Object { $_.StartsWith($wordToComplete, [System.StringComparison]::OrdinalIgnoreCase) } |
        ForEach-Object { [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_) }
}
"#;

const FISH: &str = r#"# fish completion for onomedit
# 生成: onomedit completion fish
# 安装到 ~/.config/fish/conf.d/onomedit.fish

complete -c onomedit-cli -w onomedit
complete -c onomedit -n 'not __fish_seen_subcommand_from set-editor' -l debug -d '启用调试日志'

complete -c onomedit -f -n '__fish_use_subcommand' -a 'completion'
complete -c onomedit -f -n '__fish_use_subcommand' -a 'config'
complete -c onomedit -f -n '__fish_use_subcommand' -a 'gui'
complete -c onomedit -f -n '__fish_use_subcommand' -a 'help'
complete -c onomedit -f -n '__fish_use_subcommand' -a 'history'
complete -c onomedit -f -n '__fish_use_subcommand' -a 'preset'
complete -c onomedit -f -n '__fish_use_subcommand' -a 'rename'
complete -c onomedit -f -n '__fish_use_subcommand' -a 'restore'
complete -c onomedit -f -n '__fish_use_subcommand' -a 'version'

complete -c onomedit -n '__fish_seen_subcommand_from rename' -l dry-run -d '--dry-run'
complete -c onomedit -n '__fish_seen_subcommand_from rename' -l no-editor -d '--no-editor'
complete -c onomedit -n '__fish_seen_subcommand_from rename' -l no-gitignore -d '包含 Git 忽略的路径'
complete -c onomedit -n '__fish_seen_subcommand_from rename' -l absolute -d '使用绝对路径编辑（默认启用 full）'
complete -c onomedit -n '__fish_seen_subcommand_from rename' -l multi-tab -d '--multi-tab'
complete -c onomedit -n '__fish_seen_subcommand_from rename' -l reverse -d '--reverse'
complete -c onomedit -n '__fish_seen_subcommand_from rename' -l recursive -d '递归匹配通配符'
complete -c onomedit -n '__fish_seen_subcommand_from rename' -s r -d '递归匹配通配符'
complete -c onomedit -n '__fish_seen_subcommand_from rename' -l path-type -x -a 'full name stem ext' -d 'path-type'
complete -c onomedit -n '__fish_seen_subcommand_from rename' -l sort-by -x -a 'default name path mtime ctime size' -d 'sort-by'
complete -c onomedit -n '__fish_seen_subcommand_from rename' -l exclude -x -a 'f file d dir l link r readonly h hidden s system' -d 'exclude'
complete -c onomedit -n '__fish_seen_subcommand_from rename' -l timeout -r -d 'timeout'
complete -c onomedit -n '__fish_seen_subcommand_from rename' -l depth -r -d 'depth'
complete -c onomedit -n '__fish_seen_subcommand_from rename' -l preset -x -a '@@BUILTIN_PRESETS@@' -d '临时应用自动规则预设'

set -l preset_pending '__fish_seen_subcommand_from preset; and not __fish_seen_subcommand_from list show apply save favorite delete import export rollback'
set -l preset_unfiltered "$preset_pending; and not contains -- --favorites (commandline -opc)"
complete -c onomedit -f -n "$preset_pending" -a 'list' -d '列出预设'
complete -c onomedit -f -n "$preset_unfiltered" -l favorites -d '仅显示收藏预设'
complete -c onomedit -f -n "$preset_unfiltered" -a 'show' -d '查看预设详情'
complete -c onomedit -f -n "$preset_unfiltered" -a 'apply' -d '应用预设到配置'
complete -c onomedit -f -n "$preset_unfiltered" -a 'save' -d '保存当前规则为预设'
complete -c onomedit -f -n "$preset_unfiltered" -a 'favorite' -d '收藏或取消收藏预设'
complete -c onomedit -f -n "$preset_unfiltered" -a 'delete' -d '删除自定义预设'
complete -c onomedit -f -n "$preset_unfiltered" -a 'import' -d '从 JSON 文件导入预设'
complete -c onomedit -f -n "$preset_unfiltered" -a 'export' -d '导出预设到 JSON 文件'
complete -c onomedit -f -n "$preset_unfiltered" -a 'rollback' -d '回退到上一次预设备份'
complete -c onomedit -f -n '__fish_seen_subcommand_from preset; and __fish_seen_subcommand_from list; and not contains -- --favorites (commandline -opc)' -l favorites -d '仅显示收藏预设'
complete -c onomedit -f -n '__fish_seen_subcommand_from preset; and contains -- --favorites (commandline -opc)' -a '--debug' -d '启用调试日志'
complete -c onomedit -f -n '__fish_seen_subcommand_from preset; and __fish_seen_subcommand_from show' -a '@@BUILTIN_PRESETS@@' -d '内置预设'
complete -c onomedit -f -n '__fish_seen_subcommand_from preset; and __fish_seen_subcommand_from apply' -l replace -d '替换现有自动规则'
complete -c onomedit -f -n '__fish_seen_subcommand_from preset; and __fish_seen_subcommand_from apply' -a '@@BUILTIN_PRESETS@@' -d '内置预设'
complete -c onomedit -f -n '__fish_seen_subcommand_from preset; and __fish_seen_subcommand_from save' -l description -r -d '预设说明'
complete -c onomedit -f -n '__fish_seen_subcommand_from preset; and __fish_seen_subcommand_from save' -l favorite -d '同时加入收藏'
complete -c onomedit -f -n '__fish_seen_subcommand_from preset; and __fish_seen_subcommand_from save' -l enabled-only -d '仅保存已启用的规则'
complete -c onomedit -f -n '__fish_seen_subcommand_from preset; and __fish_seen_subcommand_from save' -l overwrite -d '覆盖同名预设'
complete -c onomedit -f -n '__fish_seen_subcommand_from preset; and __fish_seen_subcommand_from favorite' -l off -d '取消收藏'
complete -c onomedit -f -n '__fish_seen_subcommand_from preset; and __fish_seen_subcommand_from favorite' -a '@@BUILTIN_PRESETS@@' -d '内置预设'
complete -c onomedit -f -n '__fish_seen_subcommand_from preset; and __fish_seen_subcommand_from delete' -l yes -d '跳过删除确认'
complete -c onomedit -n '__fish_seen_subcommand_from preset; and __fish_seen_subcommand_from export' -l preset -x -a '@@BUILTIN_PRESETS@@' -d '指定导出的预设'
complete -c onomedit -f -n '__fish_seen_subcommand_from preset; and __fish_seen_subcommand_from rollback' -l yes -d '跳过回退确认'

complete -c onomedit -f -n '__fish_seen_subcommand_from restore' -l all -d '--all'
complete -c onomedit -f -n '__fish_seen_subcommand_from restore' -l partial -d '--partial'
complete -c onomedit -f -n '__fish_seen_subcommand_from restore' -l yes -d '--yes'

complete -c onomedit -f -n '__fish_seen_subcommand_from history; and not __fish_seen_subcommand_from clear' -l all -d '--all'
complete -c onomedit -f -n '__fish_seen_subcommand_from history; and not __fish_seen_subcommand_from clear; and __fish_is_nth_token 2' -a 'clear' -d '清空历史'
complete -c onomedit -f -n '__fish_seen_subcommand_from history; and __fish_seen_subcommand_from clear' -l yes -d '跳过清空确认'

complete -c onomedit -f -n '__fish_seen_subcommand_from config; and __fish_is_nth_token 2' -a 'set set-editor reset'
complete -c onomedit -f -n '__fish_seen_subcommand_from config; and __fish_seen_subcommand_from set; and __fish_is_nth_token 3' -a '@@CONFIG_KEYS@@'
complete -c onomedit -f -n '__fish_seen_subcommand_from config; and __fish_seen_subcommand_from set; and __fish_seen_subcommand_from language; and __fish_is_nth_token 4' -a 'zh-CN en-US'
complete -c onomedit -f -n '__fish_seen_subcommand_from completion; and __fish_is_nth_token 2' -a 'bash zsh pwsh fish psc'
complete -c onomedit -f -n '__fish_seen_subcommand_from help; and __fish_is_nth_token 2' -a 'completion config gui help history preset rename restore version'
"#;

const PSC: &str = r#"# PSCompletions completion for onomedit
# 生成: onomedit completion psc
# 用法: 配合 PSCompletions 模块（候选带 tip 提示）。把本脚本存为独立文件后在
#       $PROFILE 中 . 加载，或按 PSCompletions 的做法放置为补全文件。

Register-ArgumentCompleter -CommandName onomedit, onomedit.exe, onomedit-cli, onomedit-cli.exe -ScriptBlock {
    param($wordToComplete, $commandAst, $cursorPosition)

    # 已敲入的完成参数；不含正在补全的半截词，由 prevIdx 处理。
    $tokens = @($commandAst.CommandElements | ForEach-Object { $_.Extent.Text })
    # 值型选项判断：末位已是完成选项看末位；末位是正补的取值则看前一个。
    $prevIdx = if ($tokens.Count -gt 1 -and $tokens[-1] -eq $wordToComplete -and $wordToComplete -ne '') {
        $tokens.Count - 2
    } else {
        $tokens.Count - 1
    }
    $cmds = '@@COMMANDS@@'.Split(' ')
    # 仅当 $tokens[1] 完整命中已知子命令才视为子命令；否则视为第一级补全——
    # CommandElements 会把正在补全的半截词也算作元素，直接取 $tokens[1] 会让
    # 一级子命令补全失效。
    $cmdIdx = 1
    while ($cmdIdx -le $prevIdx -and $tokens[$cmdIdx] -eq '--debug') {
        $cmdIdx++
    }
    $cmd = if ($cmdIdx -le $prevIdx -and $cmds -contains $tokens[$cmdIdx]) { $tokens[$cmdIdx] } else { '' }
    $posArgs = @()
    $favorites = $false
    if ($cmd -ne '') {
        for ($i = $cmdIdx + 1; $i -le $prevIdx; $i++) {
            if ($tokens[$i] -eq '--debug') { continue }
            if ($cmd -eq 'preset' -and $tokens[$i] -eq '--favorites') { $favorites = $true; continue }
            $posArgs += $tokens[$i]
        }
    }

    $debugOpt = @{ name='--debug'; tip='启用调试日志' }

    # 子命令候选（带 tip）
    $commands = @(
        @{ name='completion'; tip='生成 shell 补全脚本' }
        @{ name='config'; tip='查看/设置配置' }
        @{ name='gui'; tip='启动图形界面' }
        @{ name='help'; tip='显示帮助信息' }
        @{ name='history'; tip='查看重命名日志' }
        @{ name='preset'; tip='管理自动规则预设与收藏' }
        @{ name='rename'; tip='编辑器模式批量重命名' }
        @{ name='restore'; tip='恢复重命名' }
        @{ name='version'; tip='版本信息' }
    )

    $builtinPresets = @('@@BUILTIN_PRESETS@@'.Split(' ') | ForEach-Object { @{ name=$_; tip='内置预设' } })

    # 值型选项 -> 取值候选（带 tip）
    $valueMap = @{
        '--path-type' = @(
            @{ name='full'; tip='相对当前位置的完整路径' },
            @{ name='name'; tip='完整文件名' },
            @{ name='stem'; tip='不含扩展名' },
            @{ name='ext'; tip='仅扩展名' }
        )
        '--sort-by' = @(
            @{ name='default'; tip='默认' },
            @{ name='name'; tip='名称' },
            @{ name='path'; tip='路径' },
            @{ name='mtime'; tip='修改时间' },
            @{ name='ctime'; tip='创建时间' },
            @{ name='size'; tip='大小' }
        )
        '--exclude' = @(
            @{ name='f'; tip='文件' },
            @{ name='file'; tip='文件' },
            @{ name='d'; tip='目录' },
            @{ name='dir'; tip='目录' },
            @{ name='l'; tip='链接' },
            @{ name='link'; tip='链接' },
            @{ name='r'; tip='只读' },
            @{ name='readonly'; tip='只读' },
            @{ name='h'; tip='隐藏' },
            @{ name='hidden'; tip='隐藏' },
            @{ name='s'; tip='系统' },
            @{ name='system'; tip='系统' }
        )
        '--preset' = $builtinPresets
    }

    # rename 子命令的选项候选（带 tip）；布尔选项与值型选项
    $renameOpts = @(
        @{ name='--dry-run'; tip='预览不执行' }
        @{ name='--no-editor'; tip='跳过编辑器直接重命名' }
        @{ name='--no-gitignore'; tip='包含 Git 忽略的路径' }
        @{ name='--absolute'; tip='使用绝对路径编辑（默认启用 full）' }
        @{ name='--multi-tab'; tip='多标签编辑器适配' }
        @{ name='--reverse'; tip='反转排序顺序' }
        @{ name='-r'; tip='递归匹配通配符' }
        @{ name='--recursive'; tip='递归匹配通配符' }
        @{ name='--timeout'; tip='编辑器等待超时（秒）' }
        @{ name='--depth'; tip='目录搜索深度（层级）' }
        @{ name='--sort-by'; tip='重命名顺序' }
        @{ name='--exclude'; tip='排除的类型' }
        @{ name='--path-type'; tip='路径类型' }
        @{ name='--preset'; tip='临时应用自动规则预设' }
        $debugOpt
    )

    $last = if ($prevIdx -ge 0) { $tokens[$prevIdx] } else { '' }
    if ($cmd -eq 'rename' -and -not $wordToComplete.StartsWith('-')) {
        for ($i = $prevIdx; $i -gt $cmdIdx; $i--) {
            if ($tokens[$i].StartsWith('-')) {
                if ($tokens[$i] -eq '--exclude') { $last = '--exclude' }
                break
            }
        }
    }
    if ($cmd -eq 'config' -and $posArgs.Count -gt 0 -and $posArgs[0] -eq 'set') {
        if ($posArgs.Count -eq 1) {
            if ($wordToComplete.StartsWith('-')) {
                @($debugOpt) | Where-Object { $_.name.StartsWith($wordToComplete, [System.StringComparison]::OrdinalIgnoreCase) } |
                    ForEach-Object { [System.Management.Automation.CompletionResult]::new($_.name, $_.name, 'ParameterValue', $_.tip) }
            } else {
                '@@CONFIG_KEYS@@'.Split(' ') | Where-Object { $_.StartsWith($wordToComplete, [System.StringComparison]::OrdinalIgnoreCase) } |
                    ForEach-Object { [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_) }
            }
        } elseif ($posArgs.Count -eq 2 -and $posArgs[1] -eq 'language') {
            @(@{ name='zh-CN'; tip='简体中文' }, @{ name='en-US'; tip='English' }, $debugOpt) |
                Where-Object { $_.name.StartsWith($wordToComplete, [System.StringComparison]::OrdinalIgnoreCase) } |
                ForEach-Object { [System.Management.Automation.CompletionResult]::new($_.name, $_.name, 'ParameterValue', $_.tip) }
        } elseif ($wordToComplete.StartsWith('-')) {
            @($debugOpt) | Where-Object { $_.name.StartsWith($wordToComplete, [System.StringComparison]::OrdinalIgnoreCase) } |
                ForEach-Object { [System.Management.Automation.CompletionResult]::new($_.name, $_.name, 'ParameterValue', $_.tip) }
        }
        return
    }
    if (($cmd -eq 'rename' -or ($cmd -eq 'preset' -and $last -eq '--preset')) -and $valueMap.ContainsKey($last) -and -not $wordToComplete.StartsWith('-')) {
        $valueMap[$last] | Where-Object { $_.name.StartsWith($wordToComplete, [System.StringComparison]::OrdinalIgnoreCase) } |
            ForEach-Object { [System.Management.Automation.CompletionResult]::new($_.name, $_.name, 'ParameterValue', $_.tip) }
        return
    }

    $candidates = @()
    switch ($cmd) {
        ''           { $candidates = $commands + @($debugOpt) }
        'rename'     { $candidates = $renameOpts }
        'preset'     {
            if ($favorites) {
                $candidates = @($debugOpt)
                if ($posArgs.Count -eq 0) { $candidates += @{ name='list'; tip='列出预设' } }
            } elseif ($posArgs.Count -eq 0) {
                $candidates = @(
                    @{ name='list'; tip='列出预设' }
                    @{ name='show'; tip='查看预设详情' }
                    @{ name='apply'; tip='应用预设到配置' }
                    @{ name='save'; tip='保存当前规则为预设' }
                    @{ name='favorite'; tip='收藏或取消收藏预设' }
                    @{ name='delete'; tip='删除自定义预设' }
                    @{ name='import'; tip='从 JSON 文件导入预设' }
                    @{ name='export'; tip='导出预设到 JSON 文件' }
                    @{ name='rollback'; tip='回退到上一次预设备份' }
                    @{ name='--favorites'; tip='仅显示收藏预设' }
                    $debugOpt
                )
            } else {
                switch ($posArgs[0]) {
                    'list'     { $candidates = @(@{ name='--favorites'; tip='仅显示收藏预设' }, $debugOpt) }
                    'show'     { $candidates = $builtinPresets + @($debugOpt) }
                    'apply'    { $candidates = $builtinPresets + @(@{ name='--replace'; tip='替换现有自动规则' }, $debugOpt) }
                    'save'     {
                        $candidates = @(
                            @{ name='--description'; tip='预设说明' }
                            @{ name='--favorite'; tip='同时加入收藏' }
                            @{ name='--enabled-only'; tip='仅保存已启用的规则' }
                            @{ name='--overwrite'; tip='覆盖同名预设' }
                            $debugOpt
                        )
                    }
                    'favorite' { $candidates = $builtinPresets + @(@{ name='--off'; tip='取消收藏' }, $debugOpt) }
                    'delete'   { $candidates = @(@{ name='--yes'; tip='跳过删除确认' }, $debugOpt) }
                    'import'   { $candidates = @($debugOpt) }
                    'export'   { $candidates = @(@{ name='--preset'; tip='指定导出的预设' }, $debugOpt) }
                    'rollback' { $candidates = @(@{ name='--yes'; tip='跳过回退确认' }, $debugOpt) }
                    default    { $candidates = @($debugOpt) }
                }
            }
        }
        'restore'    { $candidates = @(@{ name='--all'; tip='恢复全部历史' }, @{ name='--partial'; tip='用编辑器筛选日志行' }, @{ name='--yes'; tip='跳过恢复确认' }, $debugOpt) }
        'history'    {
            if ($posArgs.Count -gt 0 -and $posArgs[0] -eq 'clear') {
                $candidates = @(@{ name='--yes'; tip='跳过清空确认' }, $debugOpt)
            } elseif ($posArgs.Count -eq 0) {
                $candidates = @(@{ name='--all'; tip='查看全部历史' }, @{ name='clear'; tip='清空历史' }, $debugOpt)
            } else {
                $candidates = @($debugOpt)
            }
        }
        'config'     {
            if ($posArgs.Count -eq 0) {
                $candidates = @(@{ name='set'; tip='设置配置项' }, @{ name='set-editor'; tip='设置编辑器' }, @{ name='reset'; tip='重置默认配置' }, $debugOpt)
            } elseif ($posArgs[0] -eq 'reset') {
                $candidates = @($debugOpt)
            }
        }
        'completion' {
            if ($posArgs.Count -eq 0) {
                $candidates = @(
                    @{ name='bash'; tip='生成 bash 补全' }
                    @{ name='zsh'; tip='生成 zsh 补全' }
                    @{ name='pwsh'; tip='生成 pwsh 补全' }
                    @{ name='fish'; tip='生成 fish 补全' }
                    @{ name='psc'; tip='生成 psc 补全' }
                    $debugOpt
                )
            } else {
                $candidates = @($debugOpt)
            }
        }
        'help'       {
            if ($posArgs.Count -eq 0) {
                $candidates = $commands + @($debugOpt)
            } else {
                $candidates = @($debugOpt)
            }
        }
        'gui'        { $candidates = @($debugOpt) }
        'version'    { $candidates = @($debugOpt) }
        default      { $candidates = @() }
    }

    $candidates | Where-Object { $_.name.StartsWith($wordToComplete, [System.StringComparison]::OrdinalIgnoreCase) } |
        ForEach-Object { [System.Management.Automation.CompletionResult]::new($_.name, $_.name, 'ParameterValue', $_.tip) }
}
"#;

const EN_REPLACEMENTS: &[(&str, &str)] = &[
    (
        "# 生成: onomedit completion bash",
        "# Generate with: onomedit completion bash",
    ),
    (
        "# 安装到 ~/.bashrc:  source /path/to/onomedit.bash",
        "# Install in ~/.bashrc:  source /path/to/onomedit.bash",
    ),
    (
        "# 生成: onomedit completion zsh",
        "# Generate with: onomedit completion zsh",
    ),
    (
        "# 安装: 放到 fpath, 如 ~/.zfunc/_onomedit, 并确保 ~/.zfunc 在 fpath 中",
        "# Install in fpath, for example ~/.zfunc/_onomedit; ensure ~/.zfunc is in fpath",
    ),
    ("#       然后 compinit.", "#       Then run compinit."),
    (
        "# 生成: onomedit completion pwsh",
        "# Generate with: onomedit completion pwsh",
    ),
    (
        "# 安装: 把下面内容写入 $PROFILE (或单独文件后在 profile 中 . 或 Import)",
        "# Install by adding this content to $PROFILE, or dot-source/import a separate file",
    ),
    (
        "# 已敲入的参数（不含最后一个补全中的词）",
        "# Entered arguments, excluding the word currently being completed",
    ),
    (
        "# 已知子命令；只有完整命中才视为子命令。否则视为第一级补全——CommandElements",
        "# A command is recognized only on a full match; otherwise complete top-level commands.",
    ),
    (
        "# 会把正在补全的半截词也算作元素，直接取 $tokens[1] 会让一级子命令补全失效。",
        "# CommandElements includes the partial word; using $tokens[1] directly breaks top-level completion.",
    ),
    (
        "# 值型选项的取值补全",
        "# Complete values for value-taking options",
    ),
    (
        "# 值型选项的取值",
        "# Value candidates for value-taking options",
    ),
    (
        "# 当前补全目标前一个参数（用于值型选项）",
        "# Previous argument for value-taking options",
    ),
    (
        "# 生成: onomedit completion fish",
        "# Generate with: onomedit completion fish",
    ),
    (
        "# 安装到 ~/.config/fish/conf.d/onomedit.fish",
        "# Install in ~/.config/fish/conf.d/onomedit.fish",
    ),
    (
        "# 生成: onomedit completion psc",
        "# Generate with: onomedit completion psc",
    ),
    (
        "# 用法: 配合 PSCompletions 模块（候选带 tip 提示）。把本脚本存为独立文件后在",
        "# Usage: use with the PSCompletions module, which shows candidate tips. Save as a separate file and",
    ),
    (
        "#       $PROFILE 中 . 加载，或按 PSCompletions 的做法放置为补全文件。",
        "#       dot-source it in $PROFILE or install it as a PSCompletions file.",
    ),
    (
        "# 已敲入的完成参数；不含正在补全的半截词，由 prevIdx 处理。",
        "# Entered arguments, excluding the partial word handled by prevIdx.",
    ),
    (
        "# 仅当 $tokens[1] 完整命中已知子命令才视为子命令；否则视为第一级补全——",
        "# Recognize a command only on a full match; otherwise complete top-level commands.",
    ),
    (
        "# CommandElements 会把正在补全的半截词也算作元素，直接取 $tokens[1] 会让",
        "# CommandElements includes the partial word; using $tokens[1] directly breaks",
    ),
    ("# 一级子命令补全失效。", "# top-level command completion."),
    ("# 子命令候选（带 tip）", "# Command candidates with tips"),
    (
        "# 值型选项 -> 取值候选（带 tip）",
        "# Value-taking options and their value candidates with tips",
    ),
    (
        "# rename 子命令的选项候选（带 tip）；布尔选项与值型选项",
        "# rename option candidates with tips: flags and value-taking options",
    ),
    (
        "# 值型选项判断：末位已是完成选项看末位；末位是正补的取值则看前一个。",
        "# For value-taking options, inspect the last token or its preceding option.",
    ),
    ("跳过编辑器直接重命名", "Rename directly without an editor"),
    (
        "包含 Git 忽略的路径",
        "Include Git-ignored paths for this invocation",
    ),
    ("多标签编辑器适配", "Adapt to multi-tab editors"),
    ("编辑器等待超时（秒）", "Editor wait timeout (seconds)"),
    ("目录搜索深度（层级）", "Directory search depth (levels)"),
    ("排除的类型", "Excluded types"),
    ("用编辑器筛选日志行", "Select log entries in the editor"),
    ("生成 shell 补全脚本", "Generate a shell completion script"),
    ("查看/设置配置", "View or change configuration"),
    ("启动图形界面", "Start the graphical interface"),
    ("显示帮助信息", "Show help"),
    ("查看重命名日志", "View rename history"),
    ("编辑器模式批量重命名", "Batch rename in editor mode"),
    ("恢复重命名", "Restore renames"),
    ("版本信息", "Version information"),
    ("设置配置项", "Set a configuration value"),
    ("设置编辑器", "Set the editor command"),
    ("重置默认配置", "Reset configuration defaults"),
    ("onomedit 子命令", "onomedit commands"),
    ("config 操作", "config actions"),
    ("history 操作", "history actions"),
    ("配置键", "config key"),
    ("简体中文", "Simplified Chinese"),
    ("语言", "language"),
    ("预览不执行", "Preview without applying"),
    ("跳过编辑器", "Skip the editor"),
    (
        "使用绝对路径编辑（默认启用 full）",
        "Edit absolute paths (defaults to full)",
    ),
    ("多标签编辑器", "Multi-tab editor"),
    ("反转排序顺序", "Reverse sort order"),
    ("反转顺序", "Reverse order"),
    ("编辑器等待超时", "Editor wait timeout"),
    ("目录搜索深度", "Directory search depth"),
    ("路径类型", "Path type"),
    ("重命名顺序", "Rename order"),
    ("排除类型", "Excluded path types"),
    ("秒", "seconds"),
    ("层级", "levels"),
    ("类型", "type"),
    ("键", "key"),
    ("查看全部历史", "View all history"),
    ("跳过清空确认", "Skip clear confirmation"),
    ("清空历史", "Clear history"),
    ("操作", "action"),
    ("恢复全部历史", "Restore all history"),
    ("编辑器筛选日志行", "Select log entries in the editor"),
    ("跳过恢复确认", "Skip restore confirmation"),
    ("生成 bash 补全", "Generate bash completions"),
    ("生成 zsh 补全", "Generate zsh completions"),
    ("生成 pwsh 补全", "Generate pwsh completions"),
    ("生成 fish 补全", "Generate fish completions"),
    ("生成 psc 补全", "Generate psc completions"),
    (
        "相对当前位置的完整路径",
        "Full path relative to the current location",
    ),
    ("完整文件名", "File name"),
    ("不含扩展名", "File name without extension"),
    ("仅扩展名", "Extension only"),
    ("默认", "Default"),
    ("名称", "Name"),
    ("路径", "Path"),
    ("修改时间", "Modified time"),
    ("创建时间", "Creation time"),
    ("大小", "Size"),
    ("文件", "File"),
    ("目录", "Directory"),
    ("链接", "Link"),
    ("只读", "Read-only"),
    ("隐藏", "Hidden"),
    ("系统", "System"),
    ("递归匹配通配符", "Match globs recursively"),
    ("启用调试日志", "Enable debug logging"),
    (
        "管理自动规则预设与收藏",
        "Manage auto-rule presets and favorites",
    ),
    (
        "临时应用自动规则预设",
        "Temporarily apply an auto-rule preset",
    ),
    ("preset 操作", "preset actions"),
    ("列出预设", "List presets"),
    ("查看预设详情", "Show preset details"),
    ("应用预设到配置", "Apply a preset to configuration"),
    ("保存当前规则为预设", "Save current rules as a preset"),
    ("收藏或取消收藏预设", "Favorite or unfavorite a preset"),
    ("删除自定义预设", "Delete a user preset"),
    ("从 JSON 文件导入预设", "Import presets from a JSON file"),
    ("导出预设到 JSON 文件", "Export presets to a JSON file"),
    (
        "回退到上一次预设备份",
        "Roll back to previous preset backup",
    ),
    ("仅显示收藏预设", "Show only favorite presets"),
    ("替换现有自动规则", "Replace existing auto rules"),
    ("预设说明", "Preset description"),
    ("同时加入收藏", "Also mark as favorite"),
    ("仅保存已启用的规则", "Save only enabled rules"),
    (
        "覆盖同名预设",
        "Overwrite existing preset with the same name",
    ),
    ("取消收藏", "Remove from favorites"),
    ("跳过删除确认", "Skip delete confirmation"),
    ("指定导出的预设", "Preset to export"),
    ("跳过回退确认", "Skip rollback confirmation"),
    ("内置预设", "Built-in preset"),
    ("预设", "preset"),
    ("说明", "description"),
];

pub fn generate(shell: &str) -> Option<String> {
    generate_for_language(shell, current())
}

pub(crate) fn generate_for_language(shell: &str, language: Language) -> Option<String> {
    let script = match shell {
        "bash" => Some(BASH.to_owned()),
        "zsh" => Some(ZSH.to_owned()),
        "pwsh" => Some(PWSH.replace("@@TWO_SPACES@@", "  ")),
        "fish" => Some(FISH.to_owned()),
        "psc" => Some(PSC.to_owned()),
        _ => None,
    }?;
    let builtin_presets = onomedit_core::presets::builtin_preset_ids()
        .iter()
        .map(|id| {
            id.strip_prefix(onomedit_core::presets::BUILTIN_PREFIX)
                .unwrap_or(id)
        })
        .collect::<Vec<_>>()
        .join(" ");
    let script = script
        .replace("@@COMMANDS@@", &crate::cli::command_names().join(" "))
        .replace("@@CONFIG_KEYS@@", &onomedit_core::config::keys().join(" "))
        .replace(
            "@@PATH_TYPES@@",
            &onomedit_core::path::PathType::ALL.join(" "),
        )
        .replace(
            "@@SORT_KEYS@@",
            &onomedit_core::collection::SORT_BY_CHOICES.join(" "),
        )
        .replace(
            "@@EXCLUDE_TYPES@@",
            &onomedit_core::config::EXCLUDE_CHOICES.join(" "),
        )
        .replace("@@BUILTIN_PRESETS@@", &builtin_presets);
    if language == Language::ZhCn {
        return Some(script);
    }
    let mut replacements = EN_REPLACEMENTS.to_vec();
    replacements.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));
    Some(
        replacements
            .into_iter()
            .fold(script, |text, (from, to)| text.replace(from, to)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shell_contains_contract_surface() {
        for shell in SHELLS {
            let script = generate_for_language(shell, Language::ZhCn).unwrap();
            for command in "completion config gui help history preset rename restore version"
                .split_whitespace()
            {
                assert!(script.contains(command), "{shell} omitted {command}");
            }
            assert!(script.contains("--yes"), "{shell} omitted --yes");
            assert!(script.contains("clear"), "{shell} omitted history clear");
            assert!(
                script.contains("space_to_hyphen_lower"),
                "{shell} omitted built-in preset completion"
            );
            assert!(!script.as_bytes().windows(2).any(|bytes| bytes == b"\r\n"));
            if shell == "fish" {
                assert!(script.contains("-l debug"), "{shell} omitted -l debug");
                assert!(script.contains("-l preset"), "{shell} omitted -l preset");
                assert!(script.contains("-l recursive"));
                assert!(script.contains("-l absolute"));
                assert!(script.contains("-s r "));
            } else {
                assert!(script.contains("--debug"), "{shell} omitted --debug");
                assert!(script.contains("--preset"), "{shell} omitted --preset");
                assert!(
                    script.contains("--recursive"),
                    "{shell} omitted --recursive"
                );
                assert!(script.contains("-r"), "{shell} omitted -r");
                assert!(script.contains("--absolute"), "{shell} omitted --absolute");
            }
        }
        let bash = generate_for_language("bash", Language::ZhCn).unwrap();
        assert!(bash.contains("while [ \"$cmd_idx\" -lt \"$COMP_CWORD\" ] && [ \"${COMP_WORDS[cmd_idx]}\" = \"--debug\" ]"));
        assert!(bash.contains("comps=\"--yes --debug\""));
        assert!(bash.contains("comps=\"--all clear --debug\""));
        assert!(bash.contains("gui|version)"));
        assert!(
            bash.contains("--timeout --depth --sort-by --exclude --path-type --preset --debug")
        );
        assert!(!bash.contains("--path-type="));
        assert!(bash.contains(
            "complete -o default -F _onomedit onomedit onomedit.exe onomedit-cli onomedit-cli.exe"
        ));

        let zsh = generate_for_language("zsh", Language::ZhCn).unwrap();
        assert!(
            zsh.contains(
                "while (( cmd_idx < CURRENT )) && [[ \"$words[cmd_idx]\" == \"--debug\" ]]"
            )
        );
        assert!(zsh.contains("_describe -t actions 'history 操作' history_actions"));
        assert!(zsh.contains("_values 'shell' bash zsh pwsh fish psc"));
        assert!(zsh.contains("--yes[跳过清空确认]"));
        assert!(zsh.contains("--debug[启用调试日志]"));
        assert!(zsh.contains("*--exclude="));
        assert!(zsh.contains("_describe -t actions 'config 操作' config_actions"));
        assert!(zsh.contains("gui|version)"));

        let pwsh = generate_for_language("pwsh", Language::ZhCn).unwrap();
        assert!(pwsh.contains("while ($cmdIdx -le $prevIdx -and $tokens[$cmdIdx] -eq '--debug')"));
        assert!(pwsh.contains("$posArgs[0] -eq 'clear'"));
        assert!(pwsh.contains("Register-ArgumentCompleter -Native"));
        assert!(pwsh.contains("-CommandName onomedit, onomedit.exe"));
        assert!(pwsh.contains("$prevIdx = if ($tokens.Count -gt 1 -and $tokens[-1] -eq $wordToComplete -and $wordToComplete -ne '')"));
        assert!(pwsh.contains("$tokens.Count - 2"));
        assert!(pwsh.contains("$last = if ($prevIdx -ge 0) { $tokens[$prevIdx] } else { '' }"));
        assert!(pwsh.contains("if ($posArgs.Count -eq 1)"));
        assert!(pwsh.contains("elseif ($posArgs.Count -eq 2 -and $posArgs[1] -eq 'language')"));
        assert!(pwsh.contains("if ($cmd -eq 'rename' -and -not $wordToComplete.StartsWith('-'))"));

        let fish = generate_for_language("fish", Language::ZhCn).unwrap();
        assert!(fish.contains("-l debug -d '启用调试日志'"));
        assert!(fish.contains("-a 'clear' -d '"));
        assert!(fish.contains(
            "__fish_seen_subcommand_from history; and not __fish_seen_subcommand_from clear' -l all"
        ));
        assert!(!fish.contains("__fish_seen_subcommand_from history' -l all"));
        assert!(fish.contains("__fish_seen_subcommand_from clear' -l yes"));
        assert!(!fish.contains("-f -n '__fish_seen_subcommand_from rename'"));
        assert!(fish.contains("__fish_is_nth_token 2"));
        assert!(fish.contains("__fish_is_nth_token 3"));
        assert!(fish.contains("__fish_is_nth_token 4"));

        let psc = generate_for_language("psc", Language::ZhCn).unwrap();
        assert!(psc.contains("name='--debug'; tip='启用调试日志'"));
        assert!(psc.contains("name='clear'; tip='"));
        assert!(psc.contains("name='--yes'; tip='"));
        assert!(psc.contains("Register-ArgumentCompleter -CommandName onomedit, onomedit.exe"));
        assert!(!psc.contains("Register-ArgumentCompleter -Native"));
        assert!(!psc.contains("[Console]::InputEncoding"));
        assert!(!psc.contains("OutputEncoding"));
        assert!(psc.contains("tip='生成 shell 补全脚本'"));
        assert!(psc.contains("tip='编辑器模式批量重命名'"));
        assert!(psc.contains("tip='相对当前位置的完整路径'"));
        assert!(psc.contains("if ($posArgs.Count -eq 1)"));
        assert!(psc.contains("if ($cmd -eq 'rename' -and -not $wordToComplete.StartsWith('-'))"));
    }

    #[test]
    fn all_shells_support_debug_in_both_languages_with_lf_and_zero_cjk_in_english() {
        for language in [Language::ZhCn, Language::EnUs] {
            for shell in SHELLS {
                let script = generate_for_language(shell, language).unwrap();
                assert!(
                    !script.as_bytes().windows(2).any(|bytes| bytes == b"\r\n"),
                    "{shell} ({language:?}) must use LF only"
                );
                if shell == "fish" {
                    assert!(script.contains("-l debug"), "{shell} ({language:?})");
                } else {
                    assert!(script.contains("--debug"), "{shell} ({language:?})");
                }
                if language == Language::EnUs {
                    assert!(
                        !script
                            .chars()
                            .any(|ch| ('\u{3400}'..='\u{9fff}').contains(&ch)),
                        "{shell} en-US contains CJK:\n{script}"
                    );
                }
            }
        }
    }

    #[test]
    fn en_replacements_has_no_duplicates_or_dead_entries() {
        let mut seen = std::collections::HashSet::new();
        let all_templates = [BASH, ZSH, PWSH, FISH, PSC].join("\n");
        for (source, _) in EN_REPLACEMENTS {
            assert!(
                seen.insert(*source),
                "duplicate EN_REPLACEMENTS key: {source}"
            );
            assert!(
                all_templates.contains(source),
                "dead EN_REPLACEMENTS key not found in any template: {source}"
            );
        }
    }

    #[test]
    fn zsh_completion_handles_completion_history_and_preset_flags() {
        for language in [Language::ZhCn, Language::EnUs] {
            let zsh = generate_for_language("zsh", language).unwrap();
            assert!(!zsh.contains("'1:shell:(bash zsh pwsh fish psc)'"));
            assert!(!zsh.contains("'1:操作:(clear)'"));
            assert!(zsh.contains("_values 'shell' bash zsh pwsh fish psc"));
            assert!(zsh.contains("history_actions=("));
            assert!(zsh.contains("if [[ \"$cmd\" == \"preset\" ]]; then"));
            assert!(zsh.contains("--favorites)\n                    favorites=1"));
            assert!(zsh.contains(
                "--replace|--off|--yes|--favorite|--enabled-only|--overwrite|--preset=*|--description=*)"
            ));
            assert!(zsh.contains("--preset|--description)"));
        }
    }

    #[test]
    fn powershell_completions_use_literal_prefix_matching() {
        for language in [Language::ZhCn, Language::EnUs] {
            for shell in ["pwsh", "psc"] {
                let script = generate_for_language(shell, language).unwrap();
                assert!(
                    !script.contains("-like \"$wordToComplete*\""),
                    "{shell} ({language:?}) still uses unescaped -like wildcard matching"
                );
                assert!(
                    script.contains(
                        ".StartsWith($wordToComplete, [System.StringComparison]::OrdinalIgnoreCase)"
                    ),
                    "{shell} ({language:?}) missing literal StartsWith prefix match"
                );
            }
        }
    }

    #[test]
    fn absolute_descriptions_are_consistent_across_shells() {
        for (language, expected_desc) in [
            (Language::ZhCn, "使用绝对路径编辑（默认启用 full）"),
            (Language::EnUs, "Edit absolute paths (defaults to full)"),
        ] {
            for shell in ["zsh", "fish", "psc"] {
                let script = generate_for_language(shell, language).unwrap();
                assert!(
                    script.contains(expected_desc),
                    "{shell} ({language:?}) missing updated --absolute description"
                );
            }
        }
    }

    #[test]
    fn preset_favorites_limits_completions_to_list_and_debug() {
        let bash = generate_for_language("bash", Language::ZhCn).unwrap();
        assert!(bash.contains(
            "if [ \"$cmd\" = \"preset\" ] && [ \"${COMP_WORDS[i]}\" = \"--favorites\" ]; then"
        ));
        assert!(bash.contains("if (( pos_count == 0 )); then comps=\"list --debug\"; fi"));

        let zsh = generate_for_language("zsh", Language::ZhCn).unwrap();
        assert!(zsh.contains("preset_actions=('--debug:启用调试日志')"));
        assert!(
            zsh.contains("if (( ${#pos_words} == 0 )); then preset_actions+=('list:列出预设')")
        );

        let fish = generate_for_language("fish", Language::ZhCn).unwrap();
        assert!(fish.contains(r#""$preset_pending" -a 'list'"#));
        assert!(
            fish.contains(
                r#""$preset_pending; and not contains -- --favorites (commandline -opc)""#
            )
        );
        assert!(fish.contains(r#""$preset_unfiltered" -l favorites"#));
        assert!(fish.contains(r#""$preset_unfiltered" -a 'show'"#));

        for shell in ["pwsh", "psc"] {
            let script = generate_for_language(shell, Language::ZhCn).unwrap();
            assert!(
                script.contains(
                    "if ($cmd -eq 'preset' -and $tokens[$i] -eq '--favorites') { $favorites = $true; continue }"
                ),
                "{shell} should skip --favorites for preset positional words"
            );
        }
    }
}
