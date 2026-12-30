"""Compare Rust/Python CLI localization using disposable configuration and files.

Run with Python 3.11+: python scripts/check_cli_i18n_parity.py --rust EXE
    --python PYTHON --python-repo REPO [--report report.json]
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass, field
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile


@dataclass(frozen=True)
class Case:
    name: str
    args: tuple[str, ...]
    code: int
    zh: str = ""
    en: str = ""
    stream: str = "stderr"
    stdin: str = ""
    config: dict = field(default_factory=dict)
    exact: bool = False
    other_stream: str = ""
    other_zh: str = ""
    other_en: str = ""
    preserve: tuple[str, ...] = ()


CASES = [
    Case("unknown-command", ("bogus",), 2, "未知子命令", "invalid choice"),
    Case("unknown-option", ("rename", "--bogus"), 2, "无法识别的参数", "unrecognized arguments"),
    Case("missing-shell", ("completion",), 2, "缺少必填参数", "required"),
    Case("invalid-shell", ("completion", "bogus"), 2, "无效选项", "invalid choice"),
    Case("parser-keywords-in-value", ("completion", "invalid choice argument usage: error:"), 2, "无效选项", "invalid choice", preserve=("invalid choice argument usage: error:",)),
    Case("invalid-action", ("config", "bogus"), 2, "无效选项", "invalid choice"),
    Case("missing-key-value", ("config", "set"), 2, "缺少必填参数", "required"),
    Case("missing-value", ("config", "set", "language"), 2, "缺少必填参数", "required"),
    Case("missing-editor", ("config", "set-editor"), 2, "缺少必填参数", "required"),
    Case("unknown-topic", ("help", "bogus"), 2, "未知子命令", "Unknown command", exact=True),
    Case("missing-depth", ("rename", "--depth"), 2, "参数", "argument"),
    Case("invalid-depth", ("rename", "--depth", "bad"), 2, "整数", "int"),
    Case("invalid-timeout", ("rename", "--timeout", "bad"), 2, "无效数值", "invalid float value"),
    Case("invalid-path-type", ("rename", "--path-type", "bad"), 2, "无效选项", "invalid choice"),
    Case("invalid-sort", ("rename", "--sort-by", "bad"), 2, "无效选项", "invalid choice"),
    Case("invalid-exclude", ("rename", "--exclude", "bad"), 2, "无效选项", "invalid choice"),
    Case("missing-exclude", ("rename", "--exclude"), 2, "参数", "argument"),
    Case("equals-path-type", ("rename", "--path-type=bad"), 2, "无效选项", "invalid choice"),
    Case("equals-timeout", ("rename", "--timeout=bad"), 2, "无效数值", "invalid float value"),
    Case("unknown-config-key", ("config", "set", "bogus", "true"), 1, "未知配置键", "unknown configuration key"),
    Case("invalid-boolean", ("config", "set", "exclude.hidden", "bad"), 1, "需要布尔值", "expected a boolean", exact=True),
    Case("unsupported-language", ("config", "set", "language", "fr-FR"), 1, "语言", "language"),
    Case("negative-config-depth", ("config", "set", "subdirs_depth", "-1"), 1, "整数", "integer"),
    Case("invalid-config-sort", ("config", "set", "sort_by", "bad"), 1, "sort_by", "sort_by"),
    Case("invalid-config-path", ("config", "set", "path_type", "bad"), 1, "path_type", "path_type"),
    Case("zero-config-timeout", ("config", "set", "editor_timeout", "0"), 1, "editor_timeout", "editor_timeout"),
    Case("invalid-auto-json", ("config", "set", "auto_rules", "not-json"), 1, "需要有效 JSON", "valid JSON", preserve=("not-json",)),
    Case("invalid-auto-rule", ("config", "set", "auto_rules", '[{"kind":"unknown"}]'), 1, "未知规则种类", "Unknown rule kind", exact=True, preserve=("unknown",)),
    Case("invalid-auto-rule-position", ("config", "set", "auto_rules", '[{"kind":"insert","insert_at":"middle"}]'), 1, "未知插入位置", "Unknown insertion position", exact=True, preserve=("middle",)),
    Case("config-set", ("config", "set", "preview.diff", "true"), 0, "preview.diff = true", "preview.diff = true", "stdout", exact=True),
    Case("config-set-editor", ("config", "set-editor", "nvim"), 0, "编辑器已设置为: nvim", "Editor set to: nvim", "stdout", exact=True),
    Case("config-reset", ("config", "reset"), 0, "配置已重置为默认值", "Configuration reset to defaults", "stdout", exact=True),
    Case("absolute-with-stem", ("rename", "a.txt", "--absolute", "--path-type", "stem"), 2, "--absolute 仅适用于 full 路径类型", "--absolute requires the full path type", exact=True),
    Case("empty-pipe", ("rename", "--no-editor"), 1, "管道未提供任何路径", "stdin did not provide any paths", exact=True),
    Case("no-files", ("rename", "missing.txt", "--no-editor"), 1, "没有可处理的文件", "No files to process", exact=True),
    Case("pipe-missing-file", ("rename", "--no-editor"), 1, "提示:", "Tip:", stdin="missing.txt\n"),
    Case("excluded-files", ("rename", "a.txt", "--no-editor", "--exclude", "file"), 1, "应用排除规则后没有可处理的文件", "No files remain after applying exclusion rules", exact=True),
    Case("dry-run", ("rename", "a.txt", "--no-editor", "--dry-run"), 0, "（dry-run 预览，共 1 项，未执行）", "(dry-run preview: 1 items; not applied)", "stdout", exact=True),
    Case("rename-unchanged", ("rename", "a.txt", "--no-editor"), 0, "重命名完成", "Rename complete", "stdout", exact=True),
    Case("empty-history", ("history",), 0, "（空）", "(empty)", "stdout", exact=True),
    Case("empty-history-all", ("history", "--all"), 0, "（空）", "(empty)", "stdout", exact=True),
    Case("empty-restore", ("restore",), 0, "没有可恢复的记录", "Nothing to restore", "stdout", exact=True),
    Case("missing-editor-executable", ("rename", "a.txt"), 1, "找不到可执行文件", "Executable", config={"editor": "onomedit_missing_editor_for_parity"}, other_stream="stdout", other_zh="已写入临时文件:", other_en="Edit file created:"),
]

for topic in ("", "help", "rename", "restore", "config", "completion", "history", "gui", "version"):
    CASES.append(Case("help-" + (topic or "root"), ("help", *([topic] if topic else [])), 0, "", "", "stdout"))
for shell in ("bash", "zsh", "pwsh", "fish", "psc"):
    CASES.append(Case("completion-" + shell, ("completion", shell), 0, "", "", "stdout"))


def config_path(root: Path) -> Path:
    if os.name == "nt":
        return root / "appdata" / "Onomedit" / "config.json"
    if sys.platform == "darwin":
        return root / "home" / "Library" / "Application Support" / "Onomedit" / "config.json"
    return root / "xdg" / "Onomedit" / "config.json"


def run_case(command: list[str], repo: Path, root: Path, language: str, case: Case) -> dict:
    root.mkdir(parents=True)
    (root / "a.txt").write_text("payload", encoding="utf-8")
    cfg_path = config_path(root)
    cfg_path.parent.mkdir(parents=True)
    cfg_path.write_text(json.dumps({"version": 1, "language": language, "editor": "nvim", **case.config}), encoding="utf-8")
    env = dict(os.environ, APPDATA=str(root / "appdata"), HOME=str(root / "home"), USERPROFILE=str(root / "home"), XDG_CONFIG_HOME=str(root / "xdg"), PYTHONPATH=str(repo / "src"), PYTHONIOENCODING="utf-8", NO_COLOR="1")
    result = subprocess.run([*command, *case.args], input=case.stdin, capture_output=True, encoding="utf-8", errors="strict", cwd=root, env=env, timeout=20)
    return {"code": result.returncode, "stdout": result.stdout, "stderr": result.stderr}


def normalized_output(output: dict, root: Path) -> dict:
    prefix = str(root)
    return {
        "code": output["code"],
        "stdout": output["stdout"].replace(prefix, "<TEMP>"),
        "stderr": output["stderr"].replace(prefix, "<TEMP>"),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rust", type=Path, required=True)
    parser.add_argument("--python", type=Path, required=True)
    parser.add_argument("--python-repo", type=Path, required=True)
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    python_repo = args.python_repo.resolve()
    failures = []
    results = []
    engines = {"rust": [str(args.rust.resolve())], "python": [str(args.python.resolve()), "-m", "onomedit"]}
    with tempfile.TemporaryDirectory(prefix="onomedit-cli-parity-") as temp:
        for language in ("zh-CN", "en-US"):
            for case in CASES:
                outputs = {}
                roots = {}
                for engine, command in engines.items():
                    root = Path(temp) / language / case.name / engine
                    output = run_case(command, python_repo, root, language, case)
                    outputs[engine] = output
                    roots[engine] = root
                    text = output[case.stream]
                    expected = case.en if language == "en-US" else case.zh
                    errors = []
                    if output["code"] != case.code:
                        errors.append(f"exit {output['code']} != {case.code}")
                    if expected and expected.lower() not in text.lower():
                        errors.append(f"missing {expected!r} in {case.stream}")
                    for dynamic_value in case.args:
                        if dynamic_value in {"bad", "fr-FR"} and dynamic_value not in text:
                            errors.append(f"dynamic value {dynamic_value!r} was lost")
                    for dynamic_value in case.preserve:
                        if dynamic_value not in text:
                            errors.append(f"dynamic value {dynamic_value!r} was changed")
                    other_stream = "stderr" if case.stream == "stdout" else "stdout"
                    if case.other_stream:
                        other_expected = case.other_en if language == "en-US" else case.other_zh
                        if other_expected.lower() not in output[case.other_stream].lower():
                            errors.append(f"missing {other_expected!r} in {case.other_stream}")
                    elif output[other_stream]:
                        errors.append(f"unexpected output on {other_stream}")
                    if language == "en-US" and re.search(r"[\u3400-\u9fff]", output["stdout"] + output["stderr"]):
                        errors.append("English output contains CJK text")
                    if case.name.startswith("completion-"):
                        if output["stderr"]:
                            errors.append("completion writes stderr")
                        if "\r" in text:
                            errors.append("completion contains CR characters")
                    if errors:
                        failures.append({"language": language, "case": case.name, "engine": engine, "errors": errors, **output})
                if case.exact and normalized_output(outputs["rust"], roots["rust"]) != normalized_output(outputs["python"], roots["python"]):
                    failures.append({"language": language, "case": case.name, "engine": "comparison", "errors": ["stable output differs"], "outputs": outputs})
                results.append({"language": language, "case": case.name, "outputs": outputs})
    report = {"scenarios": len(results), "invocations": len(results) * 2, "failures": failures, "results": results}
    if args.report:
        args.report.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"{len(results)} scenarios, {len(results) * 2} invocations, {len(failures)} failures")
    for failure in failures:
        print(f"{failure['language']} {failure['case']} {failure['engine']}: {'; '.join(failure['errors'])}")
    return int(bool(failures))


if __name__ == "__main__":
    raise SystemExit(main())
