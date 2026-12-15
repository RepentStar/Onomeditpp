# 模板占位符

[返回 README](../README.md)

在编辑后的行中写 `${...}`，可与普通文本混写。默认 `stem` 模式仍保留原扩展名

```text
IMG-${date(now, "yyyy-MM-dd")}-${seq(width=3)}
${date(mtime, "yyyyMMdd")}-${upper(stem)}
```

## 常用写法

| 写法 | 用途或示例结果 |
| ---- | -------------- |
| `${seq(width=3)}` | 依次生成 `001`、`002`…… |
| `${seq(start=10, step=5, width=3)}` | 依次生成 `010`、`015`…… |
| `${pad(index, width=3)}-${stem}` | 用从 1 开始的行号给原主文件名加前缀 |
| `${parent}-${lower(stem)}` | 添加父目录名，并将主文件名转为小写 |
| `${replace(stem, " ", "-")}` | 将主文件名中的空格替换为 `-` |
| `${upper(replace(stem, "-", "_"))}` | 嵌套使用函数：替换 `-` 后转为大写 |
| `${date(ctime, "yyyy-MM-dd")}-${stem}` | 添加文件创建日期 |
| `${clipboard()}-${random_digits(length=6)}` | 添加剪贴板文本和 6 位随机数字 |

可使用 `stem`、`name`、`ext`、`parent`、`index`、`count`、`now`、`mtime` 等变量，以及 `seq`、`date`、`lower`、`upper`、`replace`、`pad`、`random_digits`、`uuid`、`clipboard` 等函数。编号按编辑器行顺序分配，可用 [`--sort-by`](usage.md#--sort-by-键) 调整顺序

## 校验与确认

模板采用严格语法，任一表达式有误都会中止批次。含模板的批次必须先预览并确认，`--dry-run` 只显示计划；确认后沿用计划中已生成的日期、随机值、剪贴板和编号，不会重新计算

需要输出字面量 `${...}` 时写 `$${...}`。旧 `<n>`、`<d>` 等写法按普通文本处理，`enable_envvars` 不再控制新模板
