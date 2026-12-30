# 模板占位符

[返回 README](../README.md)

在编辑后的行中写 `${...}`，可与普通文本混写。默认 `stem` 模式仍保留原扩展名

```text
IMG-${date(now, "yyyy-MM-dd")}-${seq(width=3)}
${date(mtime, "yyyyMMdd")}-${upper(stem)}
```

## 常用写法

| 写法                                        | 用途或示例结果                      |
| ------------------------------------------- | ----------------------------------- |
| `${seq(width=3)}`                           | 依次生成 `001`、`002`……             |
| `${seq(start=10, step=5, width=3)}`         | 依次生成 `010`、`015`……             |
| `${pad(index, width=3)}-${stem}`            | 用从 1 开始的行号给原主文件名加前缀 |
| `${parent}-${lower(stem)}`                  | 添加父目录名，并将主文件名转为小写  |
| `${replace(stem, " ", "-")}`                | 将主文件名中的空格替换为 `-`        |
| `${upper(replace(stem, "-", "_"))}`         | 嵌套使用函数：替换 `-` 后转为大写   |
| `${date(ctime, "yyyy-MM-dd")}-${stem}`      | 添加文件创建日期                    |
| `${date(taken_at, "yyyyMMdd-HHmmss")}-${stem}` | 添加照片拍摄时间，缺失时用修改时间 |
| `${clipboard()}-${random_digits(length=6)}` | 添加剪贴板文本和 6 位随机数字       |

可使用 `stem`、`name`、`ext`、`parent`、`index`、`count`、`now`、`mtime` 等变量，以及 `seq`、`date`、`lower`、`upper`、`replace`、`pad`、`random_digits`、`uuid`、`clipboard` 等函数。编号按编辑器行顺序分配，可用 [`--sort-by`](usage.md#--sort-by-键) 调整顺序

## 变量

变量直接写名字，不带括号。除 `now`、`index`、`count` 描述批次信息外，其余变量都读取编辑前原文件的属性，不随编辑后的行变化

| 变量     | 类型   | 含义                                               | 示例                                                             |
| -------- | ------ | -------------------------------------------------- | ---------------------------------------------------------------- |
| `stem`   | 字符串 | 原主文件名（目录则为目录名），以最后一个扩展名为界 | `report.tar.gz` → `report.tar`；`.gitignore` → `.gitignore`      |
| `name`   | 字符串 | 原文件名（含所有扩展名）                           | `report.tar.gz` → `report.tar.gz`                                |
| `ext`    | 字符串 | 原扩展名（含 `.`），无扩展名时为空                 | `report.tar.gz` → `.gz`；`.gitignore` → 空                       |
| `path`   | 字符串 | 原完整路径                                         | `C:\photos\a.jpg`                                                |
| `parent` | 字符串 | 原父目录名，不含上级路径；位于根目录时为空         | `C:\photos\a.jpg` → `photos`                                     |
| `value`  | 字符串 | 编辑前当前路径类型下编辑器显示的原值               | `stem` 模式为主文件名，`ext` 模式为 `.gz`，`full` 模式为完整路径 |
| `size`   | 整数   | 文件大小（字节）；目录为系统统计值                 | `${size}` → `4096`                                               |
| `index`  | 整数   | 当前批次中的行号，从 1 开始                        | `${index}` → `1`、`2`……                                          |
| `count`  | 整数   | 当前批次总项数                                     | `${index}/${count}` → `1/2`                                      |
| `now`    | 日期   | 生成计划时的当前时间，整批固定为同一个值           | 需传给 `date` 使用                                               |
| `mtime`  | 日期   | 文件修改时间                                       | 需传给 `date` 使用                                               |
| `ctime`  | 日期   | 文件创建时间，系统不支持时回退为修改时间           | 需传给 `date` 使用                                               |
| `taken_at` | 日期 | [照片拍摄时间](#照片拍摄时间)，读取失败时回退到 `mtime` | 需传给 `date` 使用 |

示例：

```text
${parent}-${lower(stem)}${ext}
```

对 `C:\photos\IMG-001.jpg`，`stem` 模式下主文件名变为 `photos-img-001`，最终文件为 `photos-img-001.jpg`

```text
edited-${value}
```

原主文件名为 `source0` 时输出 `edited-source0`。`${value}` 始终是编辑前的原值，不会引用当前行自身

```text
${pad(index, width=count)}:${size}
```

两项批次中依次输出 `01:2048`、`02:4096`

`stem`、`name`、`ext`、`path`、`parent`、`value` 都可能为空串（例如无扩展名文件的 `ext`），可正常拼接，但整行展开结果不能为空。日期变量不能直接作为最终输出，必须写成 `date(now, "yyyy-MM-dd")` 这样的调用；布尔值同样不能作为最终输出

## 函数

函数写成 `name(参数...)`，参数可以是字面量、变量、上下文值或其他函数调用

### 文本转换

| 函数                | 作用                                       | 示例                                                                                           |
| ------------------- | ------------------------------------------ | ---------------------------------------------------------------------------------------------- |
| `lower(value)`      | 转小写（Unicode 感知）                     | `${lower("IMG-001")}` → `img-001`；`${lower("ΟΣ")}` → `ος`                                     |
| `upper(value)`      | 转大写（Unicode 感知）                     | `${upper(stem)}`；`${upper("straße")}` → `STRASSE`                                             |
| `capitalize(value)` | 只把首字符大写，其余保持原样               | `${capitalize("hELLO")}` → `HELLO`；`${capitalize("photoNAME")}` → `PhotoNAME`                 |
| `title(value)`      | 按 Python 风格标题化（每个词的首字母大写） | `${title("hello WORLD")}` → `Hello World`；`${title("élAN mIX")}` → `Élan Mix`                 |
| `trim(value)`       | 去掉首尾空白                               | `${trim("  x  ")}` → `x`                                                                       |
| `fullwidth(value)`  | ASCII 可见字符和半角空格转全角             | `${fullwidth("A 1!")}` → `Ａ　１！`（空格变为全角空格）                                        |
| `halfwidth(value)`  | 全角 ASCII 范围和全角空格转半角            | `${halfwidth(fullwidth("A 1!"))}` → `A 1!`                                                     |
| `urldecode(value)`  | URL 百分号解码，结果必须是合法 UTF-8       | `${urldecode("my%20photo")}` → `my photo`；`${urldecode("%E4%B8%AD%E6%96%87%20x")}` → `中文 x` |

`title` 会在非字母字符后重新大写，例如 `${title("they're ßTRAẞE")}` → `They'Re Sstraße`。无效的 `%` 转义或非 UTF-8 字节会使 `urldecode` 报错

### `date(value, format)`

把日期变量格式化为字符串。`value` 必须是日期变量（`now`、`mtime`、`ctime` 或 `taken_at`），`format` 为必填字符串

| token      | 含义                | 示例（假设时间为 2026-12-14 13:05:09.123） |
| ---------- | ------------------- | ------------------------------------------ |
| `yyyy`     | 四位年              | `2026`                                     |
| `yy`       | 两位年              | `26`                                       |
| `MM` / `M` | 两位或一位月        | `12` / `12`                                |
| `dd` / `d` | 两位或一位日        | `14` / `14`                                |
| `HH` / `H` | 24 小时制两位或一位 | `13` / `13`                                |
| `hh` / `h` | 12 小时制两位或一位 | `01` / `1`                                 |
| `mm` / `m` | 两位或一位分        | `05` / `5`                                 |
| `ss` / `s` | 两位或一位秒        | `09` / `9`                                 |
| `fff`      | 毫秒，三位          | `123`                                      |

格式中的非字母字符原样保留，包括 `-`、`_`、`.`、空格和中文等非 ASCII 字符。ASCII 字母必须组成上表中的 token，大小写敏感；例如 `YYYY` 或不支持的字母 `T` 会报 `unknown date token` 错误

```text
${date(now, "yyyy-MM-dd")}          → 2026-12-14
${date(now, "yyyyMMdd-HHmmss-fff")} → 20261214-130509-123
${date(now, "yy-M-d_h-m-s")}        → 26-12-14_1-5-9
${date(now, "yyyy年MM月dd日")}       → 2026年12月14日
${date(mtime, "yyyyMMdd")}-${stem}
${date(ctime, "yyyy-MM-dd")}-${stem}
${date(value=mtime, format="yyyy")}  → 命名参数写法
${date(now, lower("YYYY"))}         → 2026（嵌套调用，先转为 yyyy）
```

#### 照片拍摄时间

例如 `IMG_001.jpg` 于 2024 年 5 月 1 日 23:30:25 拍摄，2026 年 12 月 30 日修改。在默认 `stem` 模式下，两种模板会生成不同的文件名

| 编辑器中的模板 | 最终文件名 |
| --- | --- |
| `${date(taken_at, "yyyyMMdd-HHmmss")}-${stem}` | `20240501-233025-IMG_001.jpg` |
| `${date(mtime, "yyyyMMdd")}-${stem}` | `20261230-IMG_001.jpg` |

`taken_at` 读取 JPEG（`.jpg`、`.jpeg`）和经典 TIFF（`.tif`、`.tiff`）原文件主图的 EXIF `DateTimeOriginal`。扩展名不区分大小写，必须与文件格式匹配

- **时区**　保留相机当地时间。例如上图的 `OffsetTimeOriginal` 为 `-07:00`，即使电脑位于东八区，文件名仍保留 5 月 1 日 23 点 30 分。偏移量缺失或无效时也保留相机记录的时间，不推测时区
- **毫秒**　`fff` 取 `SubSecTimeOriginal` 的前三位，不足三位右补零，缺失或无效时为 `000`

以下情况自动使用同一行的 `mtime`，不会改用 EXIF `DateTime` 或 `DateTimeDigitized`，也不会因缺少照片信息中止整批

- 没有 EXIF、缺少拍摄时间、日期无效、元数据损坏或文件内容无法读取
- 目录、符号链接、扩展名与格式不匹配的文件，以及其他格式的文件（包括 PNG、WebP、HEIC、HEIF、AVIF 和 RAW）
- 无法从文件的前 4 MiB 解析 EXIF。程序只读取这个范围内的数据，以限制内存和读取量

也可以写 `${date(value=taken_at, format="yyyyMMdd")}`。直接输出 `${taken_at}` 或写错日期格式仍会中止整批。`--sort-by mtime` 始终按文件修改时间排序，`taken_at` 不改变编号顺序

想让每个拍摄日期从 `001` 开始编号，可以把日期作为 `seq` 的计数器名称。在 `stem` 模式下将每行改为下面的模板，或直接使用 [`taken_at_daily_seq` 预设](auto-rules.md#按-exif-拍摄时间整理照片)

```text
${date(taken_at, "yyyyMMdd")}-${seq(name=date(taken_at, "yyyyMMdd"), width=3)}
```

### `replace(value, find, replacement, ignore_case=false)`

字面量替换（不是正则），替换所有出现位置。`value`、`find`、`replacement` 为必填字符串，`ignore_case` 为可选布尔值，默认 `false`。`find` 可以为空字符串，此时在每个字符边界插入替换内容。忽略大小写时按 Python Unicode 规则匹配（如 `İ`、`ı`、`ſ`、`K` 等有特殊折叠，`ß` 不等于 `ss`）

```text
${replace(stem, " ", "-")}                                  → 空格换成 -
${replace("iMg IMG", "img", "photo", ignore_case=true)}     → photo photo
${replace(value=stem, find="IMG", replacement=parent)}      → 用父目录名替换 IMG
${replace("ab", "", "-")}                                   → -a-b-
```

### `pad(value, width, fill="0", align="left")`

按目标宽度补齐 `value`。`value` 可以是整数或字符串，`width` 为必填整数（0 到 65536），原文本超过宽度时不会截断。`fill` 默认 `"0"`，必须是恰好一个字符（可传多字节字符如 `"界"`）。`align` 默认 `"left"`，只能是 `left`、`right`、`center`：

- `left`：填充加在左侧，文本靠右，如 `001`、`___x`
- `right`：填充加在右侧，如 `x___`
- `center`：左右分配填充，左侧少一个，如 `_x__`、`界x界界`

```text
${pad(index, width=3)}                       → 1 变成 001
${pad("x", 4, fill="_")}                     → ___x
${pad("x", 4, fill="_", align="right")}      → x___
${pad("x", 4, fill="_", align="center")}     → _x__
${pad(index, width=count)}                   → 用批次总数作为宽度
${pad(9223372036854775808, width=20)}        → 09223372036854775808
```

注意 `${seq(start=-1, width=3)}` 输出 `-01`（负号在零之前），而 `${pad("-1", width=3)}` 输出 `0-1`（把负号当普通字符填充）

### `seq(name="default", start=1, width=0, step=1)`

生成按行递增的编号，位置参数顺序为 `name, start, width, step`，全部可选：

| 参数    | 类型   | 默认        | 说明                                     |
| ------- | ------ | ----------- | ---------------------------------------- |
| `name`  | 字符串 | `"default"` | 计数器名称，不同名称互不影响             |
| `start` | 整数   | `1`         | 起始值，可为负，支持任意精度大整数       |
| `width` | 整数   | `0`         | 补零到指定宽度，0 表示不补零，上限 65536 |
| `step`  | 整数   | `1`         | 步长，可为负，不能为 0                   |

规则：

- 按编辑器行顺序依次递增；不使用 `seq` 的普通行不会占用编号
- 同一行内多次调用同名 `seq` 得到相同的值，跨行才递增
- 同名 `seq` 的 `start`、`width`、`step` 必须全批一致，否则中止批次
- 编号顺序由行顺序决定，使用前先通过 `--sort-by`（以及 `--reverse`）调整排序
- 参数可使用变量或嵌套函数，但依赖上下文的值会在求值阶段校验一致性

```text
${seq(width=3)}                          → 001、002、003……
${seq(start=10, step=5, width=3)}        → 010、015、020……
${seq("a", 10, 3, 5)}                    → 010、015……（name=a, start=10, width=3, step=5）
${seq(start=10, step=-2)}                → 10、8、6……
${seq(start=-1, width=3)}                → -01
${seq(name="a", width=2)}-${seq(name="b", start=10, step=5, width=3)}
    → 第一行 01-010，第二行 02-015
${seq(width=3)}-${stem}-${seq(width=3)}
    → 第一行 001-IMG-001-001，第二行 002-IMG-002-002
${seq(start=9223372036854775808, step=2)} → 支持超大整数
```

各行依次为 `plain`、`${seq(width=2)}-${stem}` 时，第二行输出 `01-IMG-002`，第一行不占用编号。动态参数可使用如 `${seq(name=parent, start=index)}`，若不同行同名设置不一致会报错

### `random_digits(length=8)`

生成指定长度的随机数字串（每位 0-9）。`length` 为可选整数，默认 8，范围 1 到 64；超出范围报错。每次调用生成独立结果

```text
${random_digits(length=6)}                 → 例如 604317
${clipboard()}-${random_digits(length=6)}
${random_digits(length=index)}             → 行号作为长度，运行期仍需在 1..64 内
```

### `uuid()`

无参数，每次调用生成小写带连字符的 UUID v4

```text
${uuid()}                → 例如 550e8400-e29b-41d4-a716-446655440000
${uuid()}-${stem}
```

### `clipboard()`

无参数，在生成计划首次求值 `${clipboard()}` 时按需读取剪贴板文本，并在整批内冻结复用（未使用 `${clipboard()}` 的普通重命名不会访问系统剪贴板）。文本为空、只有空白或包含换行（`\n`、`\r`）时报错。剪贴板内容只展开一次，不会再次解析模板；剪贴板本身为 `${uuid()}` 时输出就是字面 `${uuid()}`

```text
${clipboard()}-${stem}
${clipboard()}-${random_digits(length=6)}
```

## 表达式语法

- 字符串只能用双引号包裹，支持转义 `\n`、`\t`、`\\`、`\"`；其它转义或未闭合会报错
- 整数支持任意精度十进制，可带负号，例如 `9223372036854775808`；不支持小数和 `+` 号
- 布尔值 `true`、`false` 可作为参数（如 `ignore_case=true`）；布尔值和日期不能作为整行最终输出
- 变量名、函数名、参数名只能由 ASCII 字母、数字和下划线组成，不能使用中文
- 参数可写位置形式或命名形式 `name=value`，命名参数可按任意顺序书写；位置参数必须写在命名参数之前。不能重复指定同一个命名参数，未知参数名会报错
- 表达式内允许空白，例如 `${ lower( stem ) }`、`${pad(index, width = 3)}`
- 函数调用可嵌套，嵌套深度上限 16 层。参数在求值阶段按源码书写顺序计算
- 字符串子串 `${...}` 之外，`$$` 表示一个字面 `$`，用于输出字面模板文本：

```text
$${uuid()}       → 字面输出 ${uuid()}
价格$$100         → 价格$100
$${date(now, "yyyy")} → 字面输出 ${date(now, "yyyy")}
```

`$$` 转义只作用于表达式外的普通文本，字符串字面量里的 `$` 原样保留。整行只有转义、没有真正表达式的批次按普通批次处理（仅做一次反转义，如 `$${uuid()}-$$` → `${uuid()}-$`）

- 旧写法 `<n>`、`<d>` 等现在按普通文本处理，`enable_envvars` 不再控制模板

## 限制与报错

- 单条表达式最长 4096 个字符；单行输入和整行展开结果最多 65536 个字符（UTF-8 字节数另有限制）
- `pad`、`seq` 的 `width` 范围为 0 到 65536；`random_digits` 的 `length` 范围为 1 到 64；`seq` 的 `step` 不能为 0
- `pad` 的 `fill` 必须恰好一个字符，`align` 只能是 `left`、`right`、`center`
- 表达式展开结果不会再次解析：文件名、剪贴板、随机值里出现的 `${...}` 都按字面保留
- 模板采用严格语法，任一表达式有误都会中止整个批次。错误会报告从 1 开始的行号和字符列范围，例如 `row 2, columns 1..12: unknown function foo`。静态可判定的错误在解析阶段报出，依赖上下文的错误在求值阶段报出
- 常见错误：`${unknown()}` 未知函数、`${foo}` 未知变量、`${lower(index)}` 类型错误、`${date(now, "YYYY")}` 非法日期 token、`${seq(step=0)}` 步长为零、`${pad(index, width=1000000000)}` 宽度超限、`${date(now, "yyyy")` 缺少右花括号、`${""}` 展开为空行
- 中间结果同样受长度限制，外层函数即使最终会缩短文本也不能掩盖超长的中间值（例如对超长字符串先 `replace` 再 `trim` 仍会报错）

## 路径类型与排序

模板结果按当前路径类型应用到文件名或路径上，以 `C:\照片\a.tar.gz` 为例：

| 模式           | 编辑器原值（`${value}`） | 模板结果作用范围           | 示例                                                                           |
| -------------- | ------------------------ | -------------------------- | ------------------------------------------------------------------------------ |
| `stem`（默认） | `a.tar`                  | 替换主文件名，原扩展名保留 | 写 `${upper(stem)}-${seq(width=2)}` → `A.TAR-01.gz`                            |
| `name`         | `a.tar.gz`               | 替换整个文件名             | 写 `${lower(name)}` → `a.tar.gz`                                               |
| `ext`          | `.gz`                    | 替换扩展名                 | 写 `.${lower("ZIP")}` → `a.tar.zip`                                            |
| `full`         | `C:\照片\a.tar.gz`       | 替换完整路径               | 结果必须是完整绝对路径，可写 `C:\输出\${stem}\nested` 这类绝对路径前缀加模板段 |

`full` 模式（以及隐含 `full` 的 `--absolute`）下，纯相对路径结果会被拒绝；安全清理开启时，各路径段中的非法字符替换为 `_`，`..` 父目录段会被拒绝

`${seq()}` 和 `${index}` 都按编辑器行顺序分配，排序决定这个顺序。例如先用 `--sort-by mtime` 按修改时间排序，再在每行写 `旅行-${seq(width=3)}`，就会依次得到 `旅行-001`、`旅行-002`……加 `--reverse` 可反转顺序。排序键见 [`--sort-by`](usage.md#--sort-by-键)

## 校验与确认

模板采用严格语法，任一表达式有误都会中止批次。含模板的批次必须先预览并确认，`--dry-run` 只显示计划；确认后沿用计划中已生成的日期、随机值、剪贴板和编号，不会重新计算

需要输出字面量 `${...}` 时写 `$${...}`。旧 `<n>`、`<d>` 等写法按普通文本处理，`enable_envvars` 不再控制新模板

补充说明：

- `apply_rules` 为 `false` 时关闭模板解析与 `$$` 反转义：所有 `${...}`（含非法或未闭合写法）和 `$$` 均按纯字面量保留，不触发模板报错，整批按普通重命名流程处理
- 只要任意一行包含未转义的 `${...}`，该批次就按模板批次处理并进入确认流程；只有 `$$` 转义的批次走普通流程
- 自动规则（`auto_rules`）在模板解析前应用，规则可以插入 `${...}` 表达式，这类批次同样进入模板确认流程；`${value}` 仍取原字段值
- `now`、`mtime`、`ctime`、`size` 在准备会话时捕获，外部编辑器打开前就已固定。GUI 内置编辑在提交内容生成计划时准备会话
- 生成计划时，仅对实际引用 `taken_at` 的行按需读取一次原文件。回退时使用会话已保存的 `mtime`。确认后仍复核源身份和目标，沿用预览中的文件名，不再读取 EXIF 或重新编号
- `${clipboard()}` 在生成计划首次求值时按需读取并在整批内冻结。未使用该函数的模板不会读取剪贴板。随机值、编号和展开结果在生成计划时冻结
- 模板行的目标若已被占用，计划会生成带编号的替代目标（如 `TARGET (1).txt`，预览状态为 `numbered conflict target`）；多行产生重复目标或目标目录存在依赖冲突时会报错
