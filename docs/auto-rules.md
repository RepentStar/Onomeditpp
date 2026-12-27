# 自动规则

[返回 README](../README.md)

一次性改名可以用编辑器的查找替换、多光标或宏。需要反复执行相同操作时，可把规则写入 `auto_rules`，再用 `--no-editor` 直接应用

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
