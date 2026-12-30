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
| `size`   | 整数   | 文件大小（字节）；目录大小以系统返回值为准         | `${size}` → `4096`                                               |
| `index`  | 整数   | 当前批次中的行号，从 1 开始                        | `${index}` → `1`、`2`……                                          |
| `count`  | 整数   | 当前批次总项数                                     | `${index}/${count}` → `1/2`                                      |
| `now`    | 日期   | 生成计划时的当前时间，整批固定为同一个值           | 需传给 `date` 使用                                               |
| `mtime`  | 日期   | 文件修改时间                                       | 需传给 `date` 使用                                               |
| `ctime`  | 日期   | 文件创建时间，系统不支持时回退为修改时间           | 需传给 `date` 使用                                               |
| `taken_at` | 日期 | [照片拍摄时间](#照片拍摄时间)，读取失败时回退到 `mtime` | 需传给 `date` 使用 |

示例：

```text
${parent}-${lower(stem)}
```

对 `C:\photos\IMG-001.jpg`，`stem` 模式下主文件名变为 `photos-img-001`，原扩展名 `.jpg` 自动保留，最终文件为 `photos-img-001.jpg`；若在 `name` 模式下希望保留原扩展名，则需显式写 `${parent}-${lower(stem)}${ext}`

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
| `lower(value)`      | 全部转为小写                               | `${lower("IMG-001")}` → `img-001`                                                              |
| `upper(value)`      | 全部转为大写                               | `${upper(stem)}` → `PHOTO-A`                                                                   |
| `capitalize(value)` | 只把首字符大写，其余保持原样               | `${capitalize("hELLO")}` → `HELLO`；`${capitalize("photoNAME")}` → `PhotoNAME`                 |
| `title(value)`      | 标题化（每个词的首字母大写）               | `${title("hello WORLD")}` → `Hello World`；`${title("my_photo")}` → `My_Photo`                 |
| `trim(value)`       | 去掉首尾空白                               | `${trim("  x  ")}` → `x`                                                                       |
| `fullwidth(value)`  | ASCII 可见字符和半角空格转全角             | `${fullwidth("A 1!")}` → `Ａ　１！`（空格变为全角空格）                                        |
| `halfwidth(value)`  | 全角 ASCII 范围和全角空格转半角            | `${halfwidth(fullwidth("A 1!"))}` → `A 1!`                                                     |
| `urldecode(value)`  | URL 百分号解码                             | `${urldecode("my%20photo")}` → `my photo`；`${urldecode("%E4%B8%AD%E6%96%87%20x")}` → `中文 x` |

`title` 会在空格、标点等非字母字符后重新大写，例如 `${title("they're hello")}` → `They'Re Hello`。无效的 `%` 编码会使 `urldecode` 报错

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

格式中的 `-`、`_`、`.`、空格和中文等字符会原样保留。英文字母必须使用上表中的占位符，且**区分大小写**（例如必须写 `yyyy`，写 `YYYY` 或不支持的字母会报错中止）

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

`taken_at` 读取 JPEG（`.jpg`、`.jpeg`）和 TIFF（`.tif`、`.tiff`）照片的 EXIF 拍摄时间（`DateTimeOriginal`）

- **时区**　保留相机记录的当地时间，不会按电脑所在时区自动换算
- **毫秒**　需要毫秒（`fff`）时会读取 EXIF 中的亚秒信息，不足三位右补零，缺失时为 `000`

以下情况会自动改用该文件的修改时间（`mtime`），不会因此中止整批重命名：

- 照片没有 EXIF 拍摄时间、元数据损坏或无法读取
- 文件夹、符号链接，以及其他格式的文件（如 PNG、WebP、HEIC、HEIF、AVIF 和 RAW 等）

也可以写 `${date(value=taken_at, format="yyyyMMdd")}`。直接输出 `${taken_at}` 或写错日期格式仍会中止整批。`--sort-by mtime` 始终按文件修改时间排序，`taken_at` 不改变编号顺序

想让每个拍摄日期从 `001` 开始编号，可以把日期作为 `seq` 的计数器名称。在 `stem` 模式下将每行改为下面的模板，或直接使用 [`taken_at_daily_seq` 预设](auto-rules.md#按-exif-拍摄时间整理照片)

```text
${date(taken_at, "yyyyMMdd")}-${seq(name=date(taken_at, "yyyyMMdd"), width=3)}
```

### `replace(value, find, replacement, ignore_case=false)`

字面量替换（不是正则），替换所有出现位置。`value`、`find`、`replacement` 为必填字符串，`ignore_case` 为可选布尔值，默认 `false`（设为 `true` 时忽略大小写）。`find` 为空字符串时，会在每个字符之间插入替换内容

```text
${replace(stem, " ", "-")}                                  → 空格换成 -
${replace("iMg IMG", "img", "photo", ignore_case=true)}     → photo photo
${replace(value=stem, find="IMG", replacement=parent)}      → 用父目录名替换 IMG
${replace("ab", "", "-")}                                   → -a-b-
```

### `pad(value, width, fill="0", align="left")`

按目标宽度补齐 `value`。`value` 可以是整数或字符串，`width` 为必填非负整数，原文本超过宽度时不会截断。`fill` 默认 `"0"`，必须是单个字符（支持中文字符如 `"界"`）。`align` 默认 `"left"`，只能是 `left`、`right`、`center`：

- `left`：填充加在左侧，文本靠右，如 `001`、`___x`
- `right`：填充加在右侧，如 `x___`
- `center`：左右分配填充，左侧少一个，如 `_x__`、`界x界界`

```text
${pad(index, width=3)}                       → 1 变成 001
${pad("x", 4, fill="_")}                     → ___x
${pad("x", 4, fill="_", align="right")}      → x___
${pad("x", 4, fill="_", align="center")}     → _x__
${pad(index, width=count)}                   → 用批次总数作为宽度
```

注意 `${seq(start=-1, width=3)}` 输出 `-01`（负号在零之前），而 `${pad("-1", width=3)}` 输出 `0-1`（把负号当普通字符填充）

### `seq(name="default", start=1, width=0, step=1)`

生成按行递增的编号，位置参数顺序为 `name, start, width, step`，全部可选：

| 参数    | 类型   | 默认        | 说明                                     |
| ------- | ------ | ----------- | ---------------------------------------- |
| `name`  | 字符串 | `"default"` | 计数器名称，不同名称互不影响             |
| `start` | 整数   | `1`         | 起始值，可为负                           |
| `width` | 整数   | `0`         | 补零到指定宽度，0 表示不补零             |
| `step`  | 整数   | `1`         | 步长，可为负，不能为 0                   |

规则：

- 按编辑器行顺序依次递增；不使用 `seq` 的普通行不会占用编号
- 同一行内多次调用同名 `seq` 得到相同的值，跨行才递增
- 同名 `seq` 的 `start`、`width`、`step` 必须全批一致，否则中止批次
- 编号顺序由行顺序决定，使用前先通过 `--sort-by`（以及 `--reverse`）调整排序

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
```

各行依次为 `plain`、`${seq(width=2)}-${stem}` 时，第二行输出 `01-IMG-002`，第一行不占用编号。计数器名称也可以用变量动态指定（例如 `${seq(name=parent, width=3)}` 按父目录分别编号），同名计数器的起始值、宽度和步长需保持一致

### `random_digits(length=8)`

生成指定长度的随机数字串（每位 0-9）。`length` 为可选整数，默认 8，范围 1 到 64。每次调用生成独立结果

```text
${random_digits(length=6)}                 → 例如 604317
${clipboard()}-${random_digits(length=6)}
```

### `uuid()`

无参数，每次调用生成唯一的随机 UUID

```text
${uuid()}                → 例如 550e8400-e29b-41d4-a716-446655440000
${uuid()}-${stem}
```

### `clipboard()`

无参数，在生成计划时读取一次剪贴板文本并在整批内保持不变（未使用 `${clipboard()}` 时不会读取剪贴板）。剪贴板为空、只有空白或包含换行时会报错。剪贴板中的文本不会再次当作模板解析，例如剪贴板内容是 `${uuid()}` 时会原样输出 `${uuid()}`

```text
${clipboard()}-${stem}
${clipboard()}-${random_digits(length=6)}
```

## 表达式语法

- 字符串只能用双引号包裹，支持转义 `\n`、`\t`、`\\`、`\"`
- 整数支持负号，不支持小数和 `+` 号
- 布尔值 `true`、`false` 可作为参数（如 `ignore_case=true`）；布尔值和日期不能直接作为最终输出
- 变量名、函数名、参数名只能使用英文、数字和下划线
- 参数可按位置书写，也可写成 `参数名=值`；位置参数需写在命名参数之前
- 表达式内允许空白，例如 `${ lower( stem ) }`、`${pad(index, width = 3)}`；函数调用支持多层嵌套
- 如果要在文件名中保留字面的 `$` 或 `${...}`，用 `$$` 转义：

```text
$${uuid()}       → 字面输出 ${uuid()}
价格$$100         → 价格$100
$${date(now, "yyyy")} → 字面输出 ${date(now, "yyyy")}
```

`$$` 转义只作用于表达式外的普通文本，双引号字符串里的 `$` 会原样保留

## 限制与报错

- 模板采用严格语法，任一表达式有误都会中止整个批次，并指出出错的行号和位置，例如 `row 2, columns 1..12: unknown function foo`
- 表达式展开的结果不会再次被当作模板解析：原文件名、剪贴板或随机值中出现的 `${...}` 都会按普通文本保留
- 参数限制：`random_digits` 的 `length` 范围为 1 到 64，`seq` 的 `step` 不能为 0，`pad` 的 `fill` 必须恰好一个字符且 `align` 只能是 `left`、`right`、`center`
- 常见错误：拼错函数或变量名（`${unknown()}`、`${foo}`）、参数类型不匹配（`${lower(index)}`）、日期格式大小写错误（`${date(now, "YYYY")}`）、步长为零（`${seq(step=0)}`）、缺少右花括号（`${date(now, "yyyy")`）、整行展开为空（`${""}`）

## 路径类型与排序

模板结果按当前路径类型应用到文件名或路径上，以 `C:\照片\a.tar.gz` 为例：

| 模式           | 编辑器原值（`${value}`） | 模板结果作用范围           | 示例                                                                           |
| -------------- | ------------------------ | -------------------------- | ------------------------------------------------------------------------------ |
| `stem`（默认） | `a.tar`                  | 替换主文件名，原扩展名保留 | 写 `${upper(stem)}-${seq(width=2)}` → `A.TAR-01.gz`                            |
| `name`         | `a.tar.gz`               | 替换整个文件名             | 写 `${lower(name)}` → `a.tar.gz`                                               |
| `ext`          | `.gz`                    | 替换扩展名                 | 写 `.${lower("ZIP")}` → `a.tar.zip`                                            |
| `full`         | `C:\照片\a.tar.gz`       | 替换完整路径               | 结果必须是完整绝对路径，可写 `C:\输出\${stem}\nested` 这类绝对路径前缀加模板段 |

`full` 模式以及 `--absolute`（未显式指定 `--path-type` 时默认本次启用 `full`，显式指定非 `full` 的 `--path-type` 时会被拒绝）下，模板目标必须是完整绝对路径，纯相对路径结果会被拒绝；安全清理开启时，各路径段中的非法字符替换为 `_`，`..` 父目录段会被拒绝

`${seq()}` 和 `${index}` 都按编辑器行顺序分配，排序决定这个顺序。例如先用 `--sort-by mtime` 按修改时间排序，再在每行写 `旅行-${seq(width=3)}`，就会依次得到 `旅行-001`、`旅行-002`……加 `--reverse` 可反转顺序。排序键见 [`--sort-by`](usage.md#--sort-by-键)

## 校验与确认

模板采用严格语法，任一表达式有误都会中止批次。含模板的批次必须先预览并确认，`--dry-run` 只显示计划；确认后沿用计划中已生成的日期、随机值、剪贴板和编号，不会重新计算

需要输出字面量 `${...}` 时写 `$${...}`。旧 `<n>`、`<d>` 等写法按普通文本处理，`enable_envvars` 不再控制新模板

补充说明：

- `apply_rules` 设为 `false` 时会关闭模板解析：所有 `${...}` 和 `$$` 都按普通文本保留，不会触发模板报错
- 只要任意一行包含未转义的 `${...}`，该批次就会进入预览与确认流程；仅包含 `$$` 转义的批次按普通重命名处理
- 自动规则（`auto_rules`）会在模板解析前执行，规则也可以插入 `${...}` 表达式，同样会进入模板确认流程
- 预览阶段生成的日期、拍摄时间、随机值、剪贴板内容和编号都会固定下来，确认执行时直接使用预览结果，不会重新计算或重新读取 EXIF
- 若目标文件已被占用，预览会提前给出带编号的替代文件名（如 `TARGET (1).txt`）；若多行产生重复目标或存在目录冲突，则会在执行前报错中止
