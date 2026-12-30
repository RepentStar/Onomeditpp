# 自动规则

[返回 README](../README.md)

一次性改名可以用编辑器的查找替换、多光标或宏。需要反复执行相同操作时，可把规则写入 `auto_rules`，再用 `--no-editor` 直接应用

## 直接试用内置预设

以下 `rename` 命令都只预览本次改名，保留原扩展名和已有的自动规则配置。GUI 中可以在“自动规则 → 预设库 → 常用预设”找到这些规则

```powershell
# 给各相册的封面加上目录名，文件留在原目录中
# 春游\封面.jpg → 春游\春游-封面.jpg
onomedit rename ".\相册\**\封面.jpg" --preset parent_prefix --no-editor --dry-run

# 按文件名顺序给讲义编号，导读.pdf → 001-导读.pdf
onomedit rename "*.pdf" --sort-by name --preset seq_prefix --no-editor --dry-run

# 统一下载文件的分隔符，May__ - Final.v2.PDF → May-Final.v2.PDF
onomedit rename "*.PDF" --preset normalize_separators --no-editor --dry-run
```

### 按 EXIF 拍摄时间整理照片

要保留相机给的文件名，用 `taken_at_prefix`。要把不同相机的文件统一为“日期-序号”，用 `taken_at_daily_seq`，它会替换整个主文件名

```powershell
onomedit rename "*.jpg" "*.tif" --preset taken_at_prefix --sort-by name --no-editor --dry-run
onomedit rename "*.jpg" "*.tif" --preset taken_at_daily_seq --sort-by name --no-editor --dry-run
```

| 输入顺序 | 相机当地拍摄时间 | `taken_at_prefix` | `taken_at_daily_seq` |
| --- | --- | --- | --- |
| `a.jpg` | 2024-05-01 23:30:25 | `20240501-233025-a.jpg` | `20240501-001.jpg` |
| `b.tif` | 2024-05-02 00:00:01 | `20240502-000001-b.tif` | `20240502-001.tif` |
| `c.jpg` | 2024-05-01 08:00:01 | `20240501-080001-c.jpg` | `20240501-002.jpg` |

同一天的照片在本批次共用一个计数器，即使来自不同文件夹或不在相邻行。编号跟随行序，所以上表中早上拍的 `c.jpg` 排到 `002`。新批次会重新计数

两种预设都使用 [`taken_at`](templates.md#照片拍摄时间)，读取 JPEG 和经典 TIFF 的 EXIF `DateTimeOriginal`，保留相机当地时间。缺少有效拍摄时间或格式不支持时，会用该文件的**修改时间**。混合目录中请用通配符限定照片范围，其他文件也会按修改时间改名

### 自定义连拍照片的命名

要区分同一秒内连拍的照片，可以加上毫秒并保留原名。例如 `IMG_0042.JPG` 变成 `20240501-233025-123-IMG_0042.JPG`。如果 EXIF 只记录到秒，毫秒位为 `000`

将下面的内容保存为 UTF-8 文件 `burst.json`。条件只匹配 `IMG_` 加数字的主文件名，已加过前缀的照片会跳过

```json
{
  "name": "连拍时间前缀",
  "rules": [
    {
      "scope": "stem",
      "kind": "insert",
      "condition": "^IMG_[0-9]+$",
      "insert_at": "start",
      "insert": "${date(taken_at, \"yyyyMMdd-HHmmss-fff\")}-"
    }
  ]
}
```

```powershell
onomedit preset import burst.json
onomedit rename "*.JPG" --preset "连拍时间前缀" --no-editor --dry-run
```

也可用 `onomedit preset show taken_at_daily_seq` 查看按天编号的完整规则。组合规则时，先清理名称，再插入模板，避免后续替换改动表达式里的字符

## 规则字段

`auto_rules` 是 JSON 数组，规则按数组顺序执行

| 字段        | 取值                             | 说明                       |
| ----------- | -------------------------------- | -------------------------- |
| `scope`     | `full` / `name` / `stem` / `ext` | 作用范围                   |
| `kind`      | 见下方示例                       | 规则类型                   |
| `condition` | 正则表达式                       | 可选；当前字段不匹配时跳过 |
| `enabled`   | `true` / `false`                 | 是否启用，默认 `true`      |

每种规则的完整示例：

```powershell
# 区分大小写普通替换：old → new
onomedit config set auto_rules '[{"scope":"stem","kind":"replace","find":"old","replace":"new"}]'

# 忽略大小写替换：IMG、Img、img → photo
onomedit config set auto_rules '[{"scope":"stem","kind":"replace_icase","find":"img","replace":"photo"}]'

# 正则替换：img12 → photo-12；反向引用使用 Python re 语法
onomedit config set auto_rules '[{"scope":"stem","kind":"regex","find":"^img(\\d+)$","replace":"photo-\\1"}]'

# 转为小写
onomedit config set auto_rules '[{"scope":"stem","kind":"convert","convert":"lower"}]'

# 在主文件名开头插入前缀
onomedit config set auto_rules '[{"scope":"stem","kind":"insert","insert":"旅行-","insert_at":"start"}]'

# 仅处理 IMG 开头的名称，在末尾加入编号模板
onomedit config set auto_rules '[{"scope":"stem","kind":"insert","insert":"-${seq(width=3)}","insert_at":"end","condition":"^IMG"}]'
```

自动规则在模板解析前应用。规则可以插入 `${...}` 表达式，这类批次会进入[模板确认流程](templates.md#校验与确认)

## 大小写与字符转换

`convert` 支持：

| 值           | 作用                     | 示例                      |
| ------------ | ------------------------ | ------------------------- |
| `upper`      | 全部大写                 | `photo` → `PHOTO`         |
| `lower`      | 全部小写                 | `PHOTO` → `photo`         |
| `capitalize` | 只把首字符大写，其余保持 | `photoNAME` → `PhotoNAME` |
| `title`      | 标题化                   | `my photo` → `My Photo`   |
| `fullwidth`  | ASCII 半角转全角         | `ABC 12` → `ＡＢＣ　１２` |
| `halfwidth`  | ASCII 范围全角转半角     | `ＡＢＣ　１２` → `ABC 12` |
| `urldecode`  | URL 百分号解码           | `my%20photo` → `my photo` |

## 组合、暂停与清空

多条规则必须作为同一个 JSON 数组一次设置

```powershell
onomedit config set auto_rules '[
  {"scope":"stem","kind":"replace","find":" ","replace":"-"},
  {"scope":"stem","kind":"convert","convert":"lower"}
]'
onomedit rename "*.jpg" --no-editor --dry-run
```

PowerShell 外层建议使用单引号保护 JSON。Windows `cmd.exe` 的转义不同，复杂规则更适合直接编辑 `config.json`。无效正则会跳过该规则

`apply_rules` 是模板占位符解析与自动规则的总开关；将其设为 `false` 会同时关闭模板解析与 `auto_rules`。若只想暂停 `auto_rules` 而保留模板功能，可仅关闭 `enable_auto_rules`：

```powershell
onomedit config set enable_auto_rules false   # 仅暂停自动规则
onomedit config set apply_rules false         # 同时关闭模板解析与自动规则
onomedit config set auto_rules '[]'           # 清空规则
```

## 预设与收藏

对于反复使用的规则组合，可以直接使用内置常用预设，或把当前 `auto_rules` 存为自定义预设并加入收藏。详细命令语法见[命令参考 `preset`](commands.md#preset)，图形界面操作见 [GUI 自动规则管理](gui.md#自动规则管理)

### 内置常用预设

内置预设共 12 个，均为只读（不可修改或删除），但可随时收藏、导出或套用。CLI 中可用完整 ID、省略 `builtin.` 的短名、中文名或英文名指定（不区分大小写）：

| ID（短名） | 名称 | 效果说明 |
| --- | --- | --- |
| `builtin.space_to_hyphen_lower`（`space_to_hyphen_lower`） | 空格转连字符并小写 | 将主文件名中的空格替换为 `-` 并转为全小写 |
| `builtin.lowercase_ext`（`lowercase_ext`） | 扩展名统一小写 | 将文件扩展名转为小写（如 `.JPG` → `.jpg`） |
| `builtin.url_decode`（`url_decode`） | URL 百分号解码 | 将主文件名中的 `%20` 等百分号编码还原为正常字符 |
| `builtin.fullwidth_to_halfwidth`（`fullwidth_to_halfwidth`） | 全角字符转半角 | 将主文件名中的全角 ASCII 字母、数字与符号转为半角 |
| `builtin.normalize_whitespace`（`normalize_whitespace`） | 清理多余空格 | 合并主文件名中的连续空白并去除首尾空格 |
| `builtin.mtime_date_prefix`（`mtime_date_prefix`） | 添加修改日期前缀 | 在主文件名开头插入 `${date(mtime, "yyyyMMdd")}-` 修改日期模板 |
| `builtin.seq_suffix`（`seq_suffix`） | 追加三位序号后缀 | 在主文件名末尾追加 `-${seq(width=3)}` 递增编号模板 |
| `builtin.taken_at_prefix`（`taken_at_prefix`） | 添加 EXIF 拍摄时间前缀 | 在主文件名前插入 `${date(taken_at, "yyyyMMdd-HHmmss")}-` |
| `builtin.taken_at_daily_seq`（`taken_at_daily_seq`） | 按 EXIF 拍摄日期编号 | 用 `${date(taken_at, "yyyyMMdd")}-${seq(name=date(taken_at, "yyyyMMdd"), width=3)}` 替换主文件名 |
| `builtin.parent_prefix`（`parent_prefix`） | 添加父目录名前缀 | 在主文件名前插入 `${parent}-` |
| `builtin.seq_prefix`（`seq_prefix`） | 添加三位序号前缀 | 在主文件名前插入 `${seq(width=3)}-` |
| `builtin.normalize_separators`（`normalize_separators`） | 统一分隔符为连字符 | 把主文件名中连续的空白、下划线、连字符合并为一个 `-` |

> [!NOTE]
> 规则生成 `${...}` 模板表达式时，即使使用 `--no-editor`，执行前也会进入[模板预览与确认流程](templates.md#校验与确认)。去掉 `--dry-run` 执行模板批次时，需要在交互终端确认

### 存储方式与兼容性

- 预设库与收藏状态保存在配置目录的侧车文件 `rule_presets.json` 中（详见[配置文件位置](configuration.md#配置文件位置)），采用原子写入、文件锁与外部修改检测，兼容 UTF-8 BOM 并保留未知顶层字段
- `config.json` 保持 `version = 1` 格式不变，仍与 Python 版及旧版 Rust 版兼容；执行 `onomedit config reset` 只重置 `config.json`，不会清空 `rule_presets.json`
- 尚未保存任何自定义预设或收藏时不会创建 `rule_presets.json`；若该文件 JSON 损坏，加载时会先备份为 `rule_presets.json.bak` 并恢复干净的默认状态

### 保存、套用、收藏与导入导出

- **单次临时套用**：`onomedit rename ... --preset PRESET` 仅在本次运行覆盖 `auto_rules`，不写入 `config.json`（受 `apply_rules` 总开关控制）
- **应用到配置**：`onomedit preset apply PRESET` 默认将预设规则**追加**到当前 `auto_rules` 末尾；传入 `--replace` 可**替换**当前规则
- **保存自定义预设**：`onomedit preset save NAME` 保存当前 `config.json` 中的 `auto_rules`（可加 `--enabled-only` 仅保存已启用规则、`--favorite` 加入收藏）；重名时默认自动另存为副本（如 `名称 (2)`），显式传入 `--overwrite` 才覆盖同名自定义预设
- **收藏**：内置预设与自定义预设均可收藏（`onomedit preset favorite PRESET`，加 `--off` 取消），便于筛选与置顶展示
- **导入（3 种 JSON 格式，上限 1 MiB）**：`onomedit preset import FILE` 支持 UTF-8（可选 BOM），整批校验通过后才写入，不会覆盖已有自定义预设，重名自动另存为 `名称 (2)`、`名称 (3)` 副本（冲突或内置 ID 会自动重新分配 `user.<uuid>`）；规则内若含无效正则会保留并输出提示
  1. 预设包对象：`{"version": 1, "presets": [...]}`（与 `preset export` 导出格式一致）
  2. 单个预设对象：`{"name": "...", "description": "...", "favorite": false, "rules": [...]}`（未提供 `name` 时取导入文件名主干）
  3. 裸 `auto_rules` 规则数组：`[{"scope": "stem", "kind": "replace", ...}]`（可直接导入 `config.json` 中的 `auto_rules` 片段，预设名取文件名主干）
- **导出**：`onomedit preset export FILE` 默认导出全部自定义预设，传入 `--preset PRESET` 可导出单个指定预设（包括内置预设）

### 分层回退

1. **GUI 草稿撤销**：在 GUI 中点击预设的“追加”“替换”或“清空”“恢复初始”仅修改内存草稿，可通过“撤销套用”（最多 20 步）或“恢复初始”回退；点击“保存规则”前不会修改 `config.json`
2. **预设库备份回退**：在覆盖同名预设、删除自定义预设或导入预设前，程序会自动将改动前的 `rule_presets.json` 原子备份为 `rule_presets.json.prev`。运行 `onomedit preset rollback`（或在 GUI 点击“恢复上次预设库”）确认后即可恢复；再次回退会与 `.prev` 互换
3. **版本回退安全**：因 `config.json` 维持 v1 且预设独立存于 `rule_presets.json`，回退到旧版 Rust 或 Python 版 Onomedit 时无需迁移配置

### 常用 CLI 示例

```powershell
# 查看内置与自定义预设（加 --favorites 仅看收藏）
onomedit preset list

# 单次临时套用内置预设并预览（不改动 config.json）
onomedit rename "*.jpg" --preset space_to_hyphen_lower --no-editor --dry-run

# 将当前配置中的已启用规则存为预设并收藏
onomedit preset save "照片整理" --description "空格转连字符" --enabled-only --favorite

# 将预设追加或替换到 config.json 的 auto_rules
onomedit preset apply space_to_hyphen_lower
onomedit preset apply space_to_hyphen_lower --replace

# 导出、导入自定义预设与回退预设库
onomedit preset export presets.json
onomedit preset import presets.json
onomedit preset rollback
```
