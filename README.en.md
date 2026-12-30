<div align="center">

# <img src="docs/banner.svg" alt="Onomedit" width="410">

[![Release](https://img.shields.io/github/v/release/RepentStar/Onomeditpp)](https://github.com/RepentStar/Onomeditpp/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/RepentStar/Onomeditpp/total)](https://github.com/RepentStar/Onomeditpp/releases)
[![CI](https://github.com/RepentStar/Onomeditpp/actions/workflows/ci.yml/badge.svg)](https://github.com/RepentStar/Onomeditpp/actions/workflows/ci.yml)
[![GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)

**Batch rename files and folders in your favorite text editor**

Edit a list of names in Notepad, VS Code or Vim using Replace All, multiple cursors or macros. Preview the changes and undo renames from the command line

[Download for Windows](https://github.com/RepentStar/Onomeditpp/releases/latest/download/onomedit.exe) · [All releases](https://github.com/RepentStar/Onomeditpp/releases) · [Quick start](#quick-start) · [简体中文](README.md)

![Replace a prefix in Vim, inspect the history and undo the rename](demos/rename-restore.gif)

The demo uses the `onomedit` command from the full build

</div>

## Download

| Windows file | Use it for | Launch |
| --- | --- | --- |
| [onomedit.exe](https://github.com/RepentStar/Onomeditpp/releases/latest/download/onomedit.exe) | **Recommended**, CLI and GUI | `.\onomedit.exe version` or run without arguments for the GUI with a console |
| [onomedit-cli.exe](https://github.com/RepentStar/Onomeditpp/releases/latest/download/onomedit-cli.exe) | Terminal and scripts only | `.\onomedit-cli.exe version` |
| [onomedit-gui.exe](https://github.com/RepentStar/Onomeditpp/releases/latest/download/onomedit-gui.exe) | GUI only | Double-click to launch without a console |

| Linux CLI archive | Use it for | Launch |
| --- | --- | --- |
| [onomedit-cli-linux-x86_64.tar.gz](https://github.com/RepentStar/Onomeditpp/releases/latest/download/onomedit-cli-linux-x86_64.tar.gz) | Linux x86_64 standalone CLI | `tar -xzf onomedit-cli-linux-x86_64.tar.gz && ./onomedit-cli version` |
| [onomedit-cli-linux-aarch64.tar.gz](https://github.com/RepentStar/Onomeditpp/releases/latest/download/onomedit-cli-linux-aarch64.tar.gz) | Linux ARM64 standalone CLI | `tar -xzf onomedit-cli-linux-aarch64.tar.gz && ./onomedit-cli version` |

For Windows, download one file and run it directly — no installation or `PATH` setup required. If Windows reports a missing `VCRUNTIME140.dll`, install Microsoft's [Visual C++ v14 x64 Redistributable](https://aka.ms/vc14/vc_redist.x64.exe). The GUI also requires a graphics driver with OpenGL 2.0 or later.

The Linux packages are standalone CLI-only archives that work across common distributions without extra runtime dependencies (they do not include the `gui` subcommand). To run the GUI on Linux, build from source per the [development guide](docs/development.md).

## Quick start

### 1. Preview three new names

Put `onomedit.exe` in an empty folder and open PowerShell there. The interface defaults to Chinese. To switch to English, run `.\onomedit.exe config set language en-US`

Check the version, create three empty files and start a preview

```powershell
.\onomedit.exe version
New-Item -ItemType File -Path photo-a.jpg, photo-b.jpg, photo-c.jpg
.\onomedit.exe rename "photo-*.jpg" --sort-by name --dry-run
```

In the editor, use **Replace All** to change `photo-` to `旅行-`. Keep all three lines, save and close. The default `stem` mode preserves the extension. The preview shows the new names while the files on disk keep their original names

| Original | Preview |
| --- | --- |
| photo-a.jpg | 旅行-a.jpg |
| photo-b.jpg | 旅行-b.jpg |
| photo-c.jpg | 旅行-c.jpg |

### 2. Apply the changes

To apply the changes, run the command again without `--dry-run` and repeat the edit. **An ordinary rename runs as soon as you save and close the editor**

```powershell
.\onomedit.exe rename "photo-*.jpg" --sort-by name
```

After a successful rename, run `.\onomedit.exe history`. If the latest session lists those three files and you want to undo the changes, run `.\onomedit.exe restore` and confirm

> A dry run creates no undo entry, so restoring after a preview could undo an earlier batch. Undo relies on the log and the current files. It cannot recover lost file contents

### 3. Use your preferred editor

Onomedit detects your editor automatically. For VS Code, run `.\onomedit.exe config set-editor code -w` so that Onomedit waits for the file to close

If the program directory is on `PATH`, use `onomedit` as shown below. Otherwise keep using `.\onomedit.exe`. The CLI-only build uses `onomedit-cli` and does not support the `gui` command

## Examples

- **Number photos** with `onomedit rename "*.jpg" --sort-by mtime --dry-run`. Enter `旅行-${seq(width=3)}` on each line to get `旅行-001.jpg`, `旅行-002.jpg` and so on. Numbers follow line order. Modification time may differ from the EXIF capture time. Applying a template requires interactive confirmation
- **Add the capture time** with `${date(taken_at, "yyyyMMdd-HHmmss")}-${stem}` to get `20240501-233025-IMG_001.jpg`. For JPEG and TIFF, `taken_at` preserves the camera's local time. If the EXIF capture time is unavailable, it uses the file modification time (`mtime`). See [photo templates](docs/templates.md#照片拍摄时间)
- **Preview EXIF presets** with `onomedit rename "*.jpg" --preset taken_at_prefix --no-editor --dry-run`. Use `--preset taken_at_daily_seq --sort-by name` instead to replace the stem with a date and a counter, such as `20240501-001.jpg`. Each date has its own counter within the batch. Numbers follow filename order in this example
- **Rename episodes or source files** with `onomedit rename "*.txt" --dry-run`. Use a regular expression or a Vim macro to replace a common prefix. Git-ignored files are skipped by default, while files already tracked by Git remain included. Always review the preview first
- **Move files** with `onomedit rename "*.jpg" --path-type full --dry-run` to edit paths such as `.\archive\photo-a.jpg` relative to the working directory, or run `onomedit rename "*.jpg" --absolute --dry-run` to edit full absolute paths directly (`--absolute` defaults this run to `full`, still works with `--path-type full`, and rejects any other explicit `--path-type`). Templates in `full` / `--absolute` mode require absolute targets
- **Undo part of a batch** after checking `onomedit history`. Run `onomedit restore --partial` and keep only the complete, unchanged lines you want to undo. Saving and closing confirms the selection. The remaining entries stay available
- **Use the GUI** with `onomedit gui`. Drag in files, edit them in an external editor or the built-in editor, and use Preview to inspect a read-only plan. Ordinary batches can skip confirmation, while template execution and restore always ask for confirmation
- **Reuse rules with presets** via `onomedit preset` or `onomedit rename "*.jpg" --preset space_to_hyphen_lower --no-editor --dry-run`, or manage built-in presets, favorites, and JSON import/export in the GUI auto-rules view

## Documentation

The [Chinese guide](README.md#详细文档) covers [paths](docs/usage.md), [templates](docs/templates.md), [automatic rules](docs/auto-rules.md), [commands and completions](docs/commands.md), [configuration](docs/configuration.md), [the GUI](docs/gui.md), [recovery](docs/safety.md), [troubleshooting](docs/troubleshooting.md) and [building from source](docs/development.md)

The Rust implementation in this repository receives new features. The [Python version](https://github.com/RepentStar/Onomedit) receives security fixes only. Both use the command name `onomedit` and share the configuration and log directory. Back up that directory before switching versions and check `onomedit version` for the Rust build's `R` prefix

Licensed under [GPL-3.0-or-later](LICENSE)
