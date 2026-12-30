use onomedit_core::config;
use std::sync::atomic::{AtomicU8, Ordering};

static CURRENT_LANGUAGE: AtomicU8 = AtomicU8::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    ZhCn,
    EnUs,
}

impl Language {
    pub fn from_code(code: &str) -> Self {
        match config::normalize_language(code) {
            "en-US" => Self::EnUs,
            _ => Self::ZhCn,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN",
            Self::EnUs => "en-US",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::ZhCn => "简体中文",
            Self::EnUs => "English",
        }
    }

    pub fn text(self, source: &'static str) -> &'static str {
        if self == Self::ZhCn {
            return source;
        }
        if let Some((_, translated)) = CLI_TRANSLATIONS.iter().find(|(key, _)| *key == source) {
            return translated;
        }
        match source {
            "Onomedit - 批量重命名" => "Onomedit - Batch Rename",
            "就绪（可拖入文件或文件夹）" => "Ready (drop files or folders here)",
            "请先添加文件" => "Add files first",
            "后台线程：准备文件并等待编辑器…" => {
                "Preparing files and waiting for the editor…"
            }
            "后台线程：正在生成重命名计划…" => "Preparing the rename plan…",
            "未配置编辑器，请先在设置中填写编辑器命令" => {
                "No editor is configured; enter an editor command in Settings"
            }
            "预览模式不会执行重命名" => "Preview mode does not rename files",
            "未勾选任何项目" => "No items selected",
            "后台线程：正在执行重命名…" => "Renaming files…",
            "后台线程：正在恢复上次重命名…" => "Restoring the latest rename…",
            "后台操作进行中，请等待完成后再关闭窗口" => {
                "Background operation in progress; please wait before closing"
            }
            "添加文件…" => "Add files…",
            "添加文件夹…" => "Add folder…",
            "从剪贴板" => "From clipboard",
            "剪贴板为空或不可读" => "The clipboard is empty or unreadable",
            "清空" => "Clear",
            "已清空" => "Cleared",
            "恢复上次" => "Restore last",
            "没有可恢复的记录" => "Nothing to restore",
            "确认恢复" => "Confirm restore",
            "设置…" => "Settings…",
            "路径类型:" => "Path type:",
            "展开子文件夹" => "Expand subfolders",
            "层级:" => "Depth:",
            "开始（打开编辑器）" => "Start (open editor)",
            "直接应用规则（跳过编辑器）" => "Apply rules directly (skip editor)",
            "预览（进入重命名确认）" => "Preview (review rename plan)",
            "文件（将按此顺序写入临时文件）" => {
                "Files (written to the edit file in this order)"
            }
            "拖入文件/文件夹，或使用上方按钮添加" => {
                "Drop files/folders here or use the buttons above"
            }
            "重命名预览" => "Rename Preview",
            "重命名确认" => "Confirm Rename",
            "只读，不会修改文件" => "Read-only; no files will be changed",
            "全选" => "Select all",
            "全不选" => "Select none",
            "关闭预览" => "Close preview",
            "取消" => "Cancel",
            "执行重命名" => "Rename selected",
            "执行" => "Apply",
            "原文件名" => "Original name",
            "编辑模板" => "Edited template",
            "请求目标" => "Requested target",
            "实际目标" => "Actual target",
            "状态" => "Status",
            "新文件名" => "New name",
            "差异" => "Difference",
            "距离" => "Distance",
            "预览已关闭（未执行）" => "Preview closed (not applied)",
            "重命名确认已取消" => "Rename confirmation cancelled",
            "Onomedit 设置" => "Onomedit Settings",
            "保存" => "Save",
            "重置默认" => "Reset defaults",
            "主编辑器命令" => "Primary editor command",
            "备用编辑器命令" => "Fallback editor command",
            "等待超时（秒）" => "Wait timeout (seconds)",
            "多标签编辑器" => "Multi-tab editor",
            "打开编辑器" => "Open editor",
            "应用规则（模板与自动规则）" => {
                "Apply rules (templates and automatic rules)"
            }
            "当前已关闭“应用规则（模板与自动规则）”，无法直接应用规则；请在设置中开启后再试" => {
                "Apply rules (templates and automatic rules) is disabled; enable it in Settings before applying rules directly"
            }
            "自动替换规则" => "Automatic replacement rules",
            "路径类型" => "Path type",
            "排序依据" => "Sort by",
            "反转顺序" => "Reverse order",
            "展开层级" => "Expansion depth",
            "跳过重命名确认" => "Skip rename confirmation",
            "完成后退出" => "Exit when finished",
            "排除文件" => "Exclude files",
            "排除目录" => "Exclude folders",
            "排除符号链接" => "Exclude symbolic links",
            "排除只读" => "Exclude read-only items",
            "排除隐藏" => "Exclude hidden items",
            "排除系统" => "Exclude system items",
            "显示差异" => "Show differences",
            "显示距离" => "Show distance",
            "安全命名" => "Safe names",
            "语言" => "Language",
            "已取消设置（重置默认未保存）" => {
                "Settings cancelled (defaults were not saved)"
            }
            "设置未更改" => "Settings unchanged",
            "设置已保存" => "Settings saved",
            "目标重名，已中止" => "Duplicate targets; operation cancelled",
            "关闭" => "Close",
            "重命名完成" => "Rename complete",
            "恢复完成" => "Restore complete",
            "操作详情" => "Operation details",
            "等待超时必须是数字" => "Wait timeout must be a number",
            "展开层级必须是整数" => "Expansion depth must be an integer",
            "文件" => "Files",
            "自动规则" => "Rules",
            "历史" => "History",
            "设置" => "Settings",
            "切换深色 / 浅色主题" => "Toggle dark / light theme",
            "Git 忽略：开" => "Git ignore: On",
            "Git 忽略：关" => "Git ignore: Off",
            "点击切换本次会话的 .gitignore 过滤" => {
                "Toggle .gitignore filtering for this session"
            }
            "排序:" => "Sort:",
            "升序" => "Asc",
            "降序" => "Desc",
            "切换正序 / 倒序" => "Toggle ascending / descending order",
            "清除筛选" => "Clear filter",
            "筛选文件名…" => "Filter file names…",
            "没有匹配当前筛选条件的文件" => "No files match the current filter",
            "从列表移除" => "Remove from list",
            "此项来自已展开的文件夹" => "This item comes from an expanded folder",
            "未配置编辑器" => "No editor configured",
            "点击打开设置配置编辑器" => "Click to configure editor in Settings",
            "点击管理自动规则" => "Click to manage automatic rules",
            "内置编辑" => "Quick edit",
            "支持在外部编辑器或内置编辑器中批量修改名称、应用规则与安全恢复" => {
                "Batch rename with your external editor or built-in editor, apply rules, and restore safely"
            }
            "模板计划 · 已冻结目标" => "Template plan · Frozen targets",
            "筛选计划…" => "Filter plan…",
            "仅显示变更" => "Changed only",
            "内置批量编辑器" => "Built-in Batch Editor",
            "生成确认计划" => "Review & Apply",
            "预览计划" => "Preview plan",
            "重置内容" => "Reset",
            "返回" => "Back",
            "查找…" => "Find…",
            "替换为…" => "Replace with…",
            "区分大小写" => "Match case",
            "正则" => "Regex",
            "全部替换" => "Replace all",
            "正则表达式无效" => "Invalid regular expression",
            "前缀…" => "Prefix…",
            "后缀…" => "Suffix…",
            "应用前后缀" => "Apply prefix/suffix",
            "快捷模板:" => "Templates:",
            "原值（只读参考）" => "Original (read-only)",
            "新值（每行对应一项）" => "Edited (one line per item)",
            "行数与文件数不一致，请保持每行对应一项" => {
                "Line count does not match file count; keep one line per item"
            }
            "自动规则管理" => "Automatic Rules",
            "规则选项" => "Rule options",
            "保存规则" => "Save rules",
            "添加规则" => "Add rule",
            "规则未更改" => "Rules unchanged",
            "规则已保存" => "Rules saved",
            "暂无自动规则" => "No automatic rules yet",
            "点击上方“添加规则”创建常用替换、正则、大小写或插入规则" => {
                "Click 'Add rule' above to create replace, regex, case, or insert rules"
            }
            "复制" => "Duplicate",
            "删除" => "Delete",
            "查找" => "Find",
            "替换为" => "Replace",
            "插入文本" => "Insert text",
            "条件正则（可选）" => "Condition regex (optional)",
            "实时规则预览" => "Live rule preview",
            "重命名历史" => "Rename History",
            "最近一次" => "Latest session",
            "全部历史" => "All history",
            "筛选历史…" => "Filter history…",
            "暂无历史记录" => "No history entries",
            "将按记录把文件移回原路径" => {
                "Files will be moved back to their original paths"
            }
            "当前位置" => "Current path",
            "恢复至原路径" => "Restore to original",
            "原路径" => "Original path",
            "通用与外部编辑器" => "General & External Editor",
            "规则与模板" => "Rules & Templates",
            "文件收集与排序" => "Collection & Sorting",
            "排除项" => "Exclusions",
            "预览、安全与窗口" => "Preview, Safety & Window",
            "浏览…" => "Browse…",
            "自动探测" => "Auto-detect",
            "遵循 Git 忽略规则" => "Respect .gitignore",
            "后台线程：正在生成内置编辑计划…" => {
                "Generating rename plan from built-in editor…"
            }
            "已移除 1 项" => "Removed 1 item",
            "在每行末尾追加 3 位递增序号（如 -001、-002）" => {
                "Append a 3-digit sequence number to each line (e.g. -001, -002)"
            }
            "用修改日期加原主文件名替换全部行" => {
                "Replace all lines with modification date plus original stem"
            }
            "用拍摄日期加原主文件名替换全部行。无法读取 EXIF 拍摄时间时使用修改日期" => {
                "Replace all lines with the capture date and original stem. Use the modification date if the EXIF capture time is unavailable."
            }
            "将全部行设为大写主文件名模板" => {
                "Set all lines to uppercase stem template"
            }
            "将全部行设为小写主文件名模板" => {
                "Set all lines to lowercase stem template"
            }
            "用上级目录名加原主文件名替换全部行" => {
                "Replace all lines with parent folder name plus original stem"
            }
            "启用或停用此规则" => "Enable or disable this rule",
            "拖动调整规则顺序" => "Drag to reorder rules",
            "转换方式" => "Transform",
            "位置" => "Position",
            "仅当匹配此正则时生效…" => "Apply only when matching this regex…",
            "示例文件名" => "Sample file names",
            "自动规则当前未启用" => "Automatic rules are currently disabled",
            "没有匹配当前筛选条件的记录" => {
                "No history entries match the current filter"
            }
            "新路径" => "New path",
            "不可撤销" => "Cannot be undone",
            "迷你" => "Mini",
            "切换迷你窗口" => "Switch to mini window",
            "恢复标准窗口大小" => "Restore full window size",
            "+ 文件" => "+ Files",
            "+ 文件夹" => "+ Folder",
            "剪贴板" => "Clipboard",
            "展开" => "Expand",
            "开始" => "Start",
            "应用规则" => "Apply rules",
            "预览" => "Preview",
            "拖入文件或文件夹" => "Drop files or folders here",
            "拖大窗口可切换标准完整视图" => "Resize larger for full view",
            "筛选…" => "Filter…",
            "更多" => "More",
            "批量工具（查找替换 / 前后缀 / 模板）" => {
                "Batch tools (find/replace, prefix/suffix, templates)"
            }
            "存为预设" => "Save as preset",
            "撤销套用" => "Undo apply",
            "撤销上一次预设套用或清空操作" => {
                "Undo the last preset apply or clear action"
            }
            "恢复初始" => "Revert",
            "恢复为打开规则管理时的规则列表" => {
                "Revert to the rules loaded when opening this view"
            }
            "预设库" => "Presets",
            "展开或收起常用预设与收藏面板" => {
                "Show or hide the presets and favorites panel"
            }
            "全部" => "All",
            "收藏" => "Favorites",
            "常用预设" => "Built-in",
            "我的预设" => "My presets",
            "导入…" => "Import…",
            "导出…" => "Export…",
            "恢复上次预设库" => "Restore previous",
            "重新加载预设库" => "Reload presets",
            "将当前规则存为预设" => "Save current rules as preset",
            "预设名称" => "Preset name",
            "例如：照片日期整理" => "e.g. Photo date cleanup",
            "预设说明（可选）" => "Description (optional)",
            "简要说明此预设的用途" => "Brief description of what this preset does",
            "加入收藏" => "Add to favorites",
            "取消收藏" => "Remove from favorites",
            "仅保存已启用规则" => "Save enabled rules only",
            "已存在同名自定义预设，请选择处理方式：" => {
                "A custom preset with this name already exists. Choose how to proceed:"
            }
            "另存副本" => "Save as copy",
            "覆盖已有预设" => "Overwrite existing",
            "保存预设" => "Save preset",
            "内置" => "Built-in",
            "自定义" => "Custom",
            "追加" => "Append",
            "替换" => "Replace",
            "确认删除" => "Confirm delete",
            "确认将预设库恢复到上一次保存/删除前的状态？" => {
                "Restore the preset library to its previous state?"
            }
            "暂无收藏预设" => "No favorite presets yet",
            "点击预设左侧的星标即可加入收藏" => {
                "Click the star next to any preset to favorite it"
            }
            "暂无自定义预设" => "No custom presets yet",
            "点击上方“存为预设”或“导入…”添加自定义预设" => {
                "Click 'Save as preset' or 'Import…' above to add custom presets"
            }
            "暂无预设" => "No presets available",
            "没有可导出的自定义预设" => "No custom presets to export",
            "已重新加载预设库" => "Reloaded preset library",
            "已恢复到上一次预设库状态" => "Restored previous preset library state",
            "已撤销上一次规则套用" => "Undid last preset apply",
            "已恢复为初始规则列表" => "Reverted to initial rules",
            "已清空规则列表（可撤销套用）" => "Cleared rule list (can undo apply)",
            "未检测到 D-Bus 会话，系统文件对话框可能无法打开；您也可以直接拖入文件或文件夹" => {
                "No D-Bus session detected; the system file dialog may not open (you can also drag and drop files or folders)"
            }
            _ => source,
        }
    }
}

pub const CLI_TRANSLATIONS: &[(&str, &str)] = &[
    (
        "将清除当前及轮转历史日志、错误日志、身份侧车和撤销/恢复数据。确认继续? [y/N]",
        "This clears current and rotated history logs, error logs, the identity sidecar, and undo/restore data. Continue? [y/N]",
    ),
    ("确认清空历史", "Confirm clear history"),
    (
        "确认清空历史记录及撤销数据？此操作无法撤销。",
        "Clear rename history and undo data? This cannot be undone.",
    ),
    ("已取消清空历史", "History clear cancelled"),
    ("历史记录已清空", "History cleared"),
    ("清空历史", "Clear history"),
    ("跳过清空确认", "Skip clear confirmation"),
    (
        "没有可处理的文件（路径不存在或剪贴板为空）",
        "No files to process (paths do not exist or the clipboard is empty)",
    ),
    (
        "应用排除规则后没有可处理的文件",
        "No files remain after applying exclusion rules",
    ),
    (
        "临时文件行数 {actual} 与文件数 {expected} 不一致，已中止（防止错位改名）",
        "The edit file has {actual} lines for {expected} files; operation cancelled to prevent mismatched renames",
    ),
    (
        "检测到目标重名，已中止（未执行任何重命名）:",
        "Duplicate targets detected; operation cancelled before any rename:",
    ),
    ("  目标: {target}", "  Target: {target}"),
    (
        "需要布尔值（true/false/1/0）",
        "expected a boolean (true/false/1/0)",
    ),
    (
        "编辑器已启动（多标签模式），等待文件保存…",
        "Editor started in multi-tab mode; waiting for the file to be saved…",
    ),
    (
        "检测到单实例/标签式编辑器，等待文件保存…",
        "Detected a single-instance/tabbed editor; waiting for the file to be saved…",
    ),
    (
        "等待编辑器超时，操作已中止",
        "Editor wait timed out; operation cancelled",
    ),
    (
        "等待保存超时，已中止",
        "Save wait timed out; operation cancelled",
    ),
    (
        "检测到启动器型编辑器，等待文件保存（超时后放弃）…",
        "Detected a launcher-style editor; waiting for the file to be saved (will give up on timeout)…",
    ),
    ("未知配置键 '{key}'", "Unknown configuration key '{key}'"),
    ("未知规则种类: {kind}", "Unknown rule kind: {kind}"),
    (
        "未知插入位置: {position}",
        "Unknown insertion position: {position}",
    ),
    (
        "subdirs_depth 必须是大于或等于 0 的整数",
        "subdirs_depth must be an integer >= 0",
    ),
    (
        "editor_timeout 必须是大于 0 的有限数值",
        "editor_timeout must be a finite number greater than 0",
    ),
    ("editor_timeout 超出范围", "editor_timeout is out of range"),
    (
        "第 {line} 行: {old} -> {new}: {reason}",
        "Line {line}: {old} -> {new}: {reason}",
    ),
    (
        "源目录项与编辑计划不匹配",
        "Source entries do not match the edit plan",
    ),
    (
        "路径与活动日志目录冲突",
        "Path conflicts with the active log directory",
    ),
    ("检测到目标重名", "Duplicate target detected"),
    (
        "存在目录依赖，请拆成多次执行",
        "Directory dependencies exist; split this into multiple operations",
    ),
    ("目标", "Target"),
    (
        "目标重名，已中止（未执行任何重命名）",
        "Duplicate targets detected; operation cancelled before any rename",
    ),
    (
        "检测到目标重名，已中止（未执行任何重命名）: {groups} 组目标、涉及 {files} 个文件",
        "Duplicate targets detected; operation cancelled before any rename: {groups} target groups involving {files} files",
    ),
    (
        "目标重名，已中止（未执行任何重命名）:",
        "Duplicate targets detected; operation cancelled before any rename:",
    ),
    ("无法读取撤销状态", "Could not read undo state"),
    (
        "恢复记录与撤销状态不匹配",
        "Restore entries do not match the undo state",
    ),
    (
        "撤销状态缺少当前会话",
        "Undo state is missing the current session",
    ),
    (
        "撤销身份数据校验失败，恢复已中止，文件移动数 0",
        "Undo identity validation failed; restore aborted; files moved: 0",
    ),
    (
        "身份校验失败，恢复已中止，文件移动数 0",
        "Identity validation failed; restore aborted; files moved: 0",
    ),
    (
        "系统或文件系统不支持无覆盖重命名",
        "The system or filesystem does not support renaming without replacement",
    ),
    (
        "无效的 Windows 路径段 {name:?}",
        "Invalid Windows path segment {name:?}",
    ),
    (
        "无法将父目录转换为常规绝对路径",
        "Could not convert the parent directory to a standard absolute path",
    ),
    (
        "源目录项已变化或不存在: {path:?}",
        "Source entry changed or does not exist: {path:?}",
    ),
    ("路径无法编码为 UTF-8", "Path cannot be encoded as UTF-8"),
    (
        "路径包含行分隔符或 NUL",
        "Path contains a line separator or NUL",
    ),
    (
        "路径包含日志分隔符 {separator}",
        "Path contains the log separator {separator}",
    ),
    (
        "名称段包含路径分隔符",
        "Name segment contains a path separator",
    ),
    (
        "路径使用了 Windows 设备或扩展命名空间",
        "Path uses a Windows device or extended namespace",
    ),
    (
        "路径包含 Windows 备用数据流分隔符",
        "Path contains a Windows alternate data stream separator",
    ),
    (
        "请填写完整的绝对路径和名称",
        "Enter a complete absolute path and name",
    ),
    (
        "路径包含 .. 段或以 . 结尾",
        "Path contains a .. segment or ends in .",
    ),
    (
        "根目录不能作为移动源",
        "A root directory cannot be used as a move source",
    ),
    (
        "无法确认规范化前后的源目录项相同",
        "Could not verify that the source entry is unchanged after normalization",
    ),
    (
        "父路径必须为绝对目录",
        "Parent path must be an absolute directory",
    ),
    (
        "活动日志必须是独立的普通文件",
        "The active log must be a standalone regular file",
    ),
    (
        "跨卷移动需要在同一卷内执行",
        "Cross-volume moves must be performed within the same volume",
    ),
    ("暂存项保留在", "Staged item retained at"),
    (
        "暂存恢复失败，恢复路径",
        "Restore staging failed; restore path",
    ),
    ("身份记录格式无效", "Identity record format is invalid"),
    ("身份侧车格式损坏", "Identity sidecar is corrupted"),
    ("身份侧车无法读取", "Identity sidecar could not be read"),
    (
        "日志没有身份侧车，按路径兼容恢复",
        "Log has no identity sidecar; restoring by path for compatibility",
    ),
    ("无法解析日志行", "Could not parse log line"),
    (
        "无变化项目的撤销状态更新失败",
        "Failed to update undo state for unchanged entries",
    ),
    ("项目已移动至", "Item moved to"),
    ("写入恢复日志失败", "Failed to write restore log"),
    (
        "日志初始化失败，未移动",
        "Log initialization failed; nothing was moved",
    ),
    ("源目录项不存在", "Source entry does not exist"),
    ("未创建编辑文件", "Edit file was not created"),
    ("临时文件行数", "Edit file line count"),
    ("文件数", "file count"),
    ("无效的配置", "Invalid configuration"),
    (
        "源目录项身份已变化，已跳过",
        "Source entry identity changed; skipped",
    ),
    (
        "旧日志兼容方式：缺少身份数据的记录按路径恢复",
        "Legacy log compatibility: restoring entries without identity data by path",
    ),
    (
        "部分日志记录没有身份数据，缺失项按路径兼容恢复",
        "Some log entries have no identity data; restoring missing entries by path for compatibility",
    ),
    (
        "日志目录必须是普通目录，不能是符号链接或重解析点",
        "The log directory must be a regular directory, not a symlink or reparse point",
    ),
    (
        "移动后的目录项不存在，无法记录身份",
        "Moved entry does not exist; cannot record identity",
    ),
    (
        "撤销状态缺少导入会话",
        "Undo state is missing the imported session",
    ),
    (
        "撤销状态版本或会话编号无效",
        "Undo state version or session ID is invalid",
    ),
    (
        "身份记录版本无法解释",
        "Unrecognized identity record version",
    ),
    ("身份记录缺少 old", "Identity record is missing 'old'"),
    ("身份记录缺少 new", "Identity record is missing 'new'"),
    (
        "身份侧车缺少对应记录",
        "Identity sidecar is missing matching entries",
    ),
    (
        "目标路径包含换行符或 NUL，无法安全写入日志",
        "Target path contains a newline or NUL and cannot be logged safely",
    ),
    (
        "源路径包含换行符或 NUL，无法安全写入日志",
        "Source path contains a newline or NUL and cannot be logged safely",
    ),
    ("目标路径不能为空", "Target path cannot be empty"),
    ("目标路径缺少文件名", "Target path is missing a file name"),
    (
        "目标文件名不能为空或指向目录",
        "Target file name cannot be empty or point to a directory",
    ),
    ("路径为空", "Path is empty"),
    ("源父目录已变化", "Source parent directory changed"),
    (
        "待移动的目标占用项暂存或放置失败",
        "Failed to stage or place an occupied target",
    ),
    (
        "待移动的目标占用项移动失败",
        "Failed to move an occupied target",
    ),
    (
        "待移动的目标占用项已变化",
        "Occupied target to move has changed",
    ),
    (
        "交换环中其他项目验证失败，已跳过",
        "Another item in the swap cycle failed verification; skipped",
    ),
    (
        "交换环中待移动项暂存失败，已跳过",
        "Failed to stage an item in the swap cycle; skipped",
    ),
    (
        "交换环中其他项目移动失败，已回滚",
        "Another item in the swap cycle failed to move; rolled back",
    ),
    (
        "交换环中其他项目验证失败，已回滚",
        "Another item in the swap cycle failed verification; rolled back",
    ),
    (
        "交换环中其他项目放置失败，已尝试回滚",
        "Another item in the swap cycle failed placement; rollback attempted",
    ),
    (
        "预览目标已被占用，请重新生成计划",
        "Preview target is already occupied; regenerate the plan",
    ),
    (
        "模板计划选择包含无效行",
        "Template plan selection contains an invalid row",
    ),
    (
        "缺少计划源身份快照",
        "Missing source identity snapshot for plan",
    ),
    ("模板源项目不存在", "Template source item does not exist"),
    ("没有可恢复的记录", "Nothing to restore"),
    (
        "部分恢复只能删除原始记录整行，已中止",
        "Partial restore may only delete original rows; operation cancelled",
    ),
    (
        "路径包含不能无损表示的非 UTF-8 名称，未执行任何移动",
        "A path cannot be represented as UTF-8; no files were moved",
    ),
    (
        "编辑器命令为空，请先配置（config set-editor / config set editor）",
        "Editor command is empty; configure one first (config set-editor / config set editor)",
    ),
    (
        "编辑器命令中的引号未闭合",
        "Unclosed quote in editor command",
    ),
    (
        "预设文件已被外部修改，请重新加载后再保存",
        "The preset file was modified externally; reload before saving",
    ),
    (
        "没有可回退的上一次预设备份",
        "No previous preset backup is available to restore",
    ),
    ("预设名称不能为空", "Preset name cannot be empty"),
    (
        "预设至少需要包含一条规则",
        "A preset must contain at least one rule",
    ),
    (
        "导入文件不包含任何预设",
        "Import file does not contain any presets",
    ),
    (
        "预设文件根节点必须是 JSON 对象",
        "Preset file root must be a JSON object",
    ),
    (
        "presets 字段必须是 JSON 数组",
        "The 'presets' field must be a JSON array",
    ),
    (
        "rules 字段必须是 JSON 数组",
        "The 'rules' field must be a JSON array",
    ),
    (
        "导入的规则数组不能为空",
        "Imported rule array cannot be empty",
    ),
    (
        "无法识别的预设导入格式，需要包含 presets 或 rules 的 JSON 对象或规则数组",
        "Unrecognized preset import format; expected a JSON object with 'presets' or 'rules', or a rule array",
    ),
];

pub fn translate_core_message(message: &str, language: Language) -> String {
    if language == Language::ZhCn {
        return message.to_owned();
    }
    message
        .split('\n')
        .map(translate_core_line_en)
        .collect::<Vec<_>>()
        .join("\n")
}

fn translate_core_line_en(line: &str) -> String {
    if let Some((_, translated)) = CLI_TRANSLATIONS
        .iter()
        .find(|(source, _)| !source.contains('{') && *source == line)
    {
        return (*translated).to_owned();
    }

    if let Some(rest) = line.strip_prefix("临时文件行数 ")
        && let Some((actual, rest)) = rest.split_once(" 与文件数 ")
        && let Some(expected) = rest.strip_suffix(" 不一致，已中止（防止错位改名）")
    {
        return Language::EnUs
            .text("临时文件行数 {actual} 与文件数 {expected} 不一致，已中止（防止错位改名）")
            .replace("{actual}", actual)
            .replace("{expected}", expected);
    }

    if let Some(rest) = line.strip_prefix("找不到可执行文件 ")
        && let Some(command) = rest.strip_suffix("，请检查 PATH 或配置编辑器完整路径")
    {
        return format!(
            "Executable {command} not found; check PATH or configure the full editor path"
        );
    }

    if let Some(rest) = line.strip_prefix("未知配置键 '")
        && let Some(key) = rest.strip_suffix('\'')
    {
        return Language::EnUs
            .text("未知配置键 '{key}'")
            .replace("{key}", key);
    }

    if let Some(rest) = line.strip_prefix("  目标: ") {
        return Language::EnUs
            .text("  目标: {target}")
            .replace("{target}", rest);
    }

    if let Some(rest) = line.strip_prefix("导入文件过大（")
        && let Some((actual, rest)) = rest.split_once(" 字节，上限 ")
        && let Some(max) = rest.strip_suffix(" 字节）")
    {
        return format!("Import file is too large ({actual} bytes; limit is {max} bytes)");
    }

    if let Some(rest) = line.strip_prefix("第 ")
        && let Some((index, reason)) = rest.split_once(" 条规则无效: ")
    {
        return format!(
            "Rule #{index} is invalid: {}",
            translate_core_line_en(reason)
        );
    }

    if let Some(rest) = line.strip_prefix("第 ")
        && let Some((row, rest)) = rest.split_once(" 行: ")
    {
        if let Some((old, new, reason)) = split_row_pair_error(rest) {
            return format!(
                "Line {row}: {old} -> {new}: {}",
                translate_core_line_en(reason)
            );
        }
        return format!("Line {row}: {}", translate_core_line_en(rest));
    }

    if let Some(rest) = line.strip_prefix("项目已移动至 \"")
        && let Some((path, err)) = rest.split_once("\"，写入恢复日志失败: ")
    {
        return format!(
            "Item moved to \"{path}\", failed to write restore log: {}",
            translate_core_line_en(err)
        );
    }

    if let Some(rest) = line.strip_prefix("目标路径包含日志分隔符 ")
        && let Some(separator) = rest.strip_suffix("，无法安全写入日志")
    {
        return format!(
            "Target path contains the log separator {separator} and cannot be logged safely"
        );
    }

    if let Some(rest) = line.strip_prefix("跨卷移动需要在同一卷内执行 (")
        && let Some(inner) = rest.strip_suffix(')')
    {
        return format!("Cross-volume moves must be performed within the same volume ({inner})");
    }

    if let Some((prefix, suffix)) = line.split_once("；暂存回滚失败 (")
        && let Some((rollback_err, retained)) = suffix.split_once(")，暂存项保留在: ")
    {
        return format!(
            "{}; staging rollback failed ({}); staged item retained at: {retained}",
            translate_core_line_en(prefix),
            translate_core_line_en(rollback_err)
        );
    }

    if let Some((prefix, retained)) = line.split_once("；暂存项保留在: ") {
        return format!(
            "{}; staged item retained at: {retained}",
            translate_core_line_en(prefix)
        );
    }

    if let Some(prefix) = line.strip_suffix("（暂存项已回滚至原路径）") {
        return format!(
            "{} (staged item rolled back to original path)",
            translate_core_line_en(prefix)
        );
    }

    if let Some((prefix, suffix)) = line.split_once("；回滚已移动项失败 (")
        && let Some((undo_err, current_path)) = suffix.split_once(")，当前路径: ")
    {
        return format!(
            "{}; failed to roll back moved item ({}), current path: {current_path}",
            translate_core_line_en(prefix),
            translate_core_line_en(undo_err)
        );
    }

    if let Some(rest) = line.strip_prefix("回滚已移动项失败 (")
        && let Some((undo_err, current_path)) = rest.split_once(")，当前路径: ")
    {
        return format!(
            "Failed to roll back moved item ({}), current path: {current_path}",
            translate_core_line_en(undo_err)
        );
    }

    for (zh_prefix, en_prefix, recurse_tail) in [
        (
            "身份校验失败，恢复已中止，文件移动数 0: ",
            "Identity validation failed; restore aborted; files moved: 0: ",
            true,
        ),
        (
            "撤销身份数据校验失败，恢复已中止，文件移动数 0: ",
            "Undo identity validation failed; restore aborted; files moved: 0: ",
            true,
        ),
        (
            "身份侧车无法读取: ",
            "Identity sidecar could not be read: ",
            true,
        ),
        (
            "身份侧车格式损坏: ",
            "Identity sidecar is corrupted: ",
            true,
        ),
        (
            "无变化项目的撤销状态更新失败: ",
            "Failed to update undo state for unchanged entries: ",
            true,
        ),
        ("写入错误日志失败: ", "Failed to write error log: ", true),
        (
            "日志初始化失败，未移动: ",
            "Log initialization failed; nothing was moved: ",
            true,
        ),
        (
            "源目录项已变化或不存在: ",
            "Source entry changed or does not exist: ",
            false,
        ),
        ("源目录项不存在: ", "Source entry does not exist: ", false),
        ("未知路径类型: ", "Unknown path type: ", false),
        ("路径缺少文件名: ", "Path is missing a file name: ", false),
        (
            "无效的 Windows 路径段 ",
            "Invalid Windows path segment ",
            false,
        ),
        (
            "路径包含日志分隔符 ",
            "Path contains the log separator ",
            false,
        ),
        ("无法解析日志行: ", "Could not parse log line: ", false),
        ("父目录已变化: ", "Parent directory changed: ", false),
        (
            "源项目已变化，请重新生成计划: ",
            "Source item changed; regenerate the plan: ",
            false,
        ),
        (
            "预览目标已被占用，请重新生成计划: ",
            "Preview target is already occupied; regenerate the plan: ",
            false,
        ),
        (
            "暂存恢复失败，恢复路径: ",
            "Restore staging failed; restore path: ",
            false,
        ),
        (
            "回滚已放置项失败，当前路径: ",
            "Failed to roll back placed item; current path: ",
            false,
        ),
        ("无法启动编辑器 ", "Could not launch editor ", false),
        (
            "无法检查临时文件: ",
            "Could not inspect temporary edit file: ",
            false,
        ),
        ("配置 I/O 错误: ", "Configuration I/O error: ", false),
        ("配置 JSON 错误: ", "Configuration JSON error: ", false),
        ("预设 I/O 错误: ", "Preset I/O error: ", false),
        ("预设 JSON 错误: ", "Preset JSON error: ", false),
        ("未找到预设: ", "Preset not found: ", false),
        (
            "预设名称或标识存在歧义: ",
            "Ambiguous preset name or ID: ",
            false,
        ),
        (
            "已存在同名预设: ",
            "A preset with this name already exists: ",
            false,
        ),
        (
            "内置预设为只读，不能修改或删除: ",
            "Built-in presets are read-only and cannot be modified or deleted: ",
            false,
        ),
        (
            "预设文件不是有效的 UTF-8 文本: ",
            "Preset file is not valid UTF-8 text: ",
            false,
        ),
        (
            "导入文件不是有效的 UTF-8 文本: ",
            "Import file is not valid UTF-8 text: ",
            false,
        ),
        ("未知规则种类: ", "Unknown rule kind: ", false),
        ("未知插入位置: ", "Unknown insertion position: ", false),
    ] {
        if let Some(rest) = line.strip_prefix(zh_prefix) {
            return if recurse_tail {
                format!("{en_prefix}{}", translate_core_line_en(rest))
            } else {
                format!("{en_prefix}{rest}")
            };
        }
    }

    line.to_owned()
}

fn split_row_pair_error(rest: &str) -> Option<(&str, &str, &str)> {
    if let Some(after_open) = rest.strip_prefix('"') {
        let (old_body, after_arrow) = after_open.split_once("\" -> \"")?;
        let old_end = 1 + old_body.len() + 1;
        let new_start = old_end + " -> ".len();
        let (new_body, reason) = after_arrow.split_once("\": ")?;
        let new_end = new_start + 1 + new_body.len() + 1;
        return Some((&rest[..old_end], &rest[new_start..new_end], reason));
    }
    let (old, after_arrow) = rest.split_once(" -> ")?;
    if old.contains(": ") {
        return None;
    }
    let (new, reason) = after_arrow.split_once(": ")?;
    Some((old, new, reason))
}

pub const ALL_LANGUAGES: [Language; 2] = [Language::ZhCn, Language::EnUs];

pub fn set_current(language: Language) {
    CURRENT_LANGUAGE.store(u8::from(language == Language::EnUs), Ordering::Relaxed);
}

pub fn current() -> Language {
    if CURRENT_LANGUAGE.load(Ordering::Relaxed) == 1 {
        Language::EnUs
    } else {
        Language::ZhCn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chooses_supported_catalog() {
        assert_eq!(Language::from_code("en_US"), Language::EnUs);
        assert_eq!(Language::EnUs.text("保存"), "Save");
        assert_eq!(Language::ZhCn.text("保存"), "保存");
    }

    #[test]
    fn every_cli_translation_has_an_english_entry() {
        for (source, english) in CLI_TRANSLATIONS {
            assert_eq!(
                Language::EnUs.text(source),
                *english,
                "missing CLI translation for {source}"
            );
            assert_eq!(Language::ZhCn.text(source), *source);
        }
    }

    #[test]
    fn cli_translations_has_no_duplicate_keys() {
        let mut seen = std::collections::HashSet::new();
        for (source, _) in CLI_TRANSLATIONS {
            assert!(
                seen.insert(*source),
                "duplicate CLI_TRANSLATIONS key: {source}"
            );
        }
    }

    #[test]
    fn translate_core_message_localizes_composed_core_errors_and_warnings() {
        assert_eq!(
            translate_core_message(
                "身份校验失败，恢复已中止，文件移动数 0: 身份侧车格式损坏: invalid json",
                Language::EnUs,
            ),
            "Identity validation failed; restore aborted; files moved: 0: Identity sidecar is corrupted: invalid json"
        );
        assert_eq!(
            translate_core_message(
                "项目已移动至 \"C:\\tmp\\b.txt\"，写入恢复日志失败: 活动日志必须是独立的普通文件",
                Language::EnUs,
            ),
            "Item moved to \"C:\\tmp\\b.txt\", failed to write restore log: The active log must be a standalone regular file"
        );
        assert_eq!(
            translate_core_message("日志没有身份侧车，按路径兼容恢复", Language::EnUs,),
            "Log has no identity sidecar; restoring by path for compatibility"
        );
        assert_eq!(
            translate_core_message("源目录项身份已变化，已跳过", Language::ZhCn),
            "源目录项身份已变化，已跳过"
        );
    }

    #[test]
    fn refactored_gui_strings_translate_to_non_cjk_english() {
        let is_cjk = |ch: char| {
            matches!(
                ch,
                '\u{3000}'..='\u{303F}' | '\u{4E00}'..='\u{9FFF}' | '\u{FF00}'..='\u{FFEF}'
            )
        };
        let cases = [
            ("文件", "Files"),
            ("自动规则", "Rules"),
            ("历史", "History"),
            ("设置", "Settings"),
            ("切换深色 / 浅色主题", "Toggle dark / light theme"),
            ("Git 忽略：开", "Git ignore: On"),
            ("Git 忽略：关", "Git ignore: Off"),
            (
                "点击切换本次会话的 .gitignore 过滤",
                "Toggle .gitignore filtering for this session",
            ),
            ("排序:", "Sort:"),
            ("升序", "Asc"),
            ("降序", "Desc"),
            ("内置编辑", "Quick edit"),
            ("模板计划 · 已冻结目标", "Template plan · Frozen targets"),
            ("内置批量编辑器", "Built-in Batch Editor"),
            ("生成确认计划", "Review & Apply"),
            ("预览计划", "Preview plan"),
            (
                "行数与文件数不一致，请保持每行对应一项",
                "Line count does not match file count; keep one line per item",
            ),
            ("自动规则管理", "Automatic Rules"),
            ("重命名历史", "Rename History"),
            ("恢复至原路径", "Restore to original"),
            ("通用与外部编辑器", "General & External Editor"),
            ("遵循 Git 忽略规则", "Respect .gitignore"),
            (
                "后台线程：正在生成内置编辑计划…",
                "Generating rename plan from built-in editor…",
            ),
            ("已移除 1 项", "Removed 1 item"),
            ("存为预设", "Save as preset"),
            ("撤销套用", "Undo apply"),
            ("预设库", "Presets"),
            ("全部", "All"),
            ("收藏", "Favorites"),
            ("常用预设", "Built-in"),
            ("我的预设", "My presets"),
            ("另存副本", "Save as copy"),
            ("覆盖已有预设", "Overwrite existing"),
            ("恢复上次预设库", "Restore previous"),
            ("重新加载预设库", "Reload presets"),
            ("确认删除", "Confirm delete"),
            (
                "未检测到 D-Bus 会话，系统文件对话框可能无法打开；您也可以直接拖入文件或文件夹",
                "No D-Bus session detected; the system file dialog may not open (you can also drag and drop files or folders)",
            ),
        ];

        for (source, expected) in cases {
            let translated = Language::EnUs.text(source);
            assert_eq!(translated, expected, "unexpected translation for {source}");
            assert!(
                !translated.chars().any(is_cjk),
                "translation for {source} still contains CJK characters: {translated}"
            );
            assert_eq!(Language::ZhCn.text(source), source);
        }
    }

    #[test]
    fn translate_core_message_localizes_preset_errors() {
        assert_eq!(
            translate_core_message("预设文件已被外部修改，请重新加载后再保存", Language::EnUs,),
            "The preset file was modified externally; reload before saving"
        );
        assert_eq!(
            translate_core_message("没有可回退的上一次预设备份", Language::EnUs),
            "No previous preset backup is available to restore"
        );
        assert_eq!(
            translate_core_message("已存在同名预设: Demo", Language::EnUs),
            "A preset with this name already exists: Demo"
        );
        assert_eq!(
            translate_core_message("导入文件过大（2048 字节，上限 1024 字节）", Language::EnUs,),
            "Import file is too large (2048 bytes; limit is 1024 bytes)"
        );
        assert_eq!(
            translate_core_message("第 2 条规则无效: 未知规则种类: bogus", Language::EnUs),
            "Rule #2 is invalid: Unknown rule kind: bogus"
        );
    }

    #[test]
    fn translate_core_message_localizes_row_errors_when_reason_contains_colon_space() {
        let cases = [
            (
                r#"第 1 行: "C:\a" -> "C:\b": 源目录项已变化或不存在: "C:\a""#,
                r#"Line 1: "C:\a" -> "C:\b": Source entry changed or does not exist: "C:\a""#,
            ),
            (
                r#"第 1 行: "C:\a" -> "": 源目录项已变化或不存在: "C:\a""#,
                r#"Line 1: "C:\a" -> "": Source entry changed or does not exist: "C:\a""#,
            ),
            (
                r#"第 1 行: "C:\a" -> "C:\dir\": 源目录项已变化或不存在: "C:\a""#,
                r#"Line 1: "C:\a" -> "C:\dir\": Source entry changed or does not exist: "C:\a""#,
            ),
            (
                r#"第 2 行: C:\a -> C:\b: 父目录已变化: C:\x"#,
                r#"Line 2: C:\a -> C:\b: Parent directory changed: C:\x"#,
            ),
            (
                r#"第 3 行: 源目录项已变化或不存在: "C:\a""#,
                r#"Line 3: Source entry changed or does not exist: "C:\a""#,
            ),
            (
                r#"第 1 行: "/tmp/a -> b: c" -> "/tmp/d": 源目录项已变化或不存在: "/tmp/a -> b: c""#,
                r#"Line 1: "/tmp/a -> b: c" -> "/tmp/d": Source entry changed or does not exist: "/tmp/a -> b: c""#,
            ),
            (
                r#"第 3 行: 源目录项已变化或不存在: "/tmp/a -> b: c""#,
                r#"Line 3: Source entry changed or does not exist: "/tmp/a -> b: c""#,
            ),
            (
                r#"第 4 行: "C:\dir\{new}.txt" -> "C:\dir\{reason}.txt": 父目录已变化: "C:\x""#,
                r#"Line 4: "C:\dir\{new}.txt" -> "C:\dir\{reason}.txt": Parent directory changed: "C:\x""#,
            ),
        ];
        for (input, expected) in cases {
            let translated = translate_core_message(input, Language::EnUs);
            assert_eq!(translated, expected, "{input}");
            assert!(
                !translated
                    .chars()
                    .any(|ch| ('\u{3400}'..='\u{9fff}').contains(&ch)),
                "CJK leaked into en-US translation: {translated}"
            );
        }
    }

    #[test]
    fn translate_core_message_localizes_swap_cycle_path_and_rollback_errors() {
        let cases = [
            (
                "目标文件名不能为空或指向目录",
                "Target file name cannot be empty or point to a directory",
            ),
            (
                "源路径包含换行符或 NUL，无法安全写入日志",
                "Source path contains a newline or NUL and cannot be logged safely",
            ),
            (
                "待移动的目标占用项移动失败",
                "Failed to move an occupied target",
            ),
            (
                "交换环中其他项目验证失败，已跳过",
                "Another item in the swap cycle failed verification; skipped",
            ),
            (
                "交换环中待移动项暂存失败，已跳过",
                "Failed to stage an item in the swap cycle; skipped",
            ),
            (
                "交换环中其他项目移动失败，已回滚",
                "Another item in the swap cycle failed to move; rolled back",
            ),
            ("路径为空", "Path is empty"),
            (
                "源目录项不存在: /tmp/missing.txt",
                "Source entry does not exist: /tmp/missing.txt",
            ),
            ("未知路径类型: bogus", "Unknown path type: bogus"),
            ("路径缺少文件名: /", "Path is missing a file name: /"),
            (
                "回滚已移动项失败 (permission denied)，当前路径: /tmp/b.txt",
                "Failed to roll back moved item (permission denied), current path: /tmp/b.txt",
            ),
            (
                "交换环中其他项目移动失败，已回滚；回滚已移动项失败 (源目录项身份已变化，已跳过)，当前路径: /tmp/b.txt",
                "Another item in the swap cycle failed to move; rolled back; failed to roll back moved item (Source entry identity changed; skipped), current path: /tmp/b.txt",
            ),
            (
                "交换环中其他项目移动失败，已回滚；回滚已移动项失败 (permission denied)，当前路径: /tmp/b.txt；暂存项保留在: /tmp/.tmp",
                "Another item in the swap cycle failed to move; rolled back; failed to roll back moved item (permission denied), current path: /tmp/b.txt; staged item retained at: /tmp/.tmp",
            ),
        ];
        for (input, expected) in cases {
            let translated = translate_core_message(input, Language::EnUs);
            assert_eq!(translated, expected, "{input}");
            assert!(
                !translated
                    .chars()
                    .any(|ch| ('\u{3400}'..='\u{9fff}').contains(&ch)),
                "CJK leaked into en-US translation: {translated}"
            );
            assert_eq!(translate_core_message(input, Language::ZhCn), input);
        }
    }
}
