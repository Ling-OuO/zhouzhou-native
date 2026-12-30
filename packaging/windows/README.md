# Windows 构建、诊断与迁移脚本

本目录脚本只供开发、构建与排障使用。它们是工程工具，不是主程序运行依赖；
不得让 `zhouzhou-radio.exe` 启动 PowerShell/AHK/Node 才能工作。

## 预览性能回归 / Preview CPU regression

在仓库根目录使用 PowerShell 7。先关闭其他独立预览窗口，正式控制台可以继续运行。

Run from the repository root in PowerShell 7. Close other editor previews first. The main console can stay open.

```powershell
cargo build --locked --release -p zhouzhou-native
./packaging/windows/measure-preview.ps1 -Seconds 5
```

脚本在 target 下创建独立数据目录，启动随身听预览，开启 40 个环境粒子和 60 fps 目标帧率。
依次测量显示、最小化和恢复三个阶段。最小化期间会另取两帧 SVG 验证 OBS 输出仍在变化。
CPU 按单逻辑核计算，100% 表示占满一个逻辑核。不要在测试中手动切换窗口状态。

The script uses isolated data under target and a 60 fps Walkman preview with 40 particles.
It measures visible, minimized and restored CPU usage relative to one logical core, then checks
the working set in MiB. Two SVG samples must differ while minimized. Leave the window alone during measurement.

## 构建

```powershell
.\packaging\windows\build-release.ps1 -SkipTests -BuildOnly
```

`build-release.ps1` 使用 `--locked` 构建整个 workspace，默认先运行全部目标测试。
本机使用 GNU 工具链时，先保证 MinGW GCC 在 `PATH` 中；CI 的 Windows MSVC
环境无需 MinGW。默认生成明确标为
`DEVELOPMENT BUILD - NOT FOR PUBLIC DISTRIBUTION` 的开发目录，内含二进制、
`assets`、许可/已知问题说明。它不会生成 MSI、签名或自动更新，也不会把用户
数据目录带入。

精简本地包可运行 `.\packaging\windows\build-release.ps1 -MainOnly`。保留 `bin` 与 `assets\fonts` 的相对位置。叠层按需读取清单中的字体，缺失时回退到内置站酷快乐体。替换或补齐字体后重启程序。

可选参数：

- `-MainOnly` 仅打包主程序及所需资源，省去演示 EXE。
- `-Configuration Debug`：构建调试配置；
- `-BuildOnly`：只构建，不暂存开发目录；
- `-OutputDirectory <新目录>`：指定尚不存在的输出目录。

## 脱敏诊断

```powershell
.\packaging\windows\diagnose.ps1 -Port 8787 `
  -Executable .\target\debug\zhouzhou-radio.exe
```

默认输出到临时目录的 ZIP。脚本只记录白名单元数据：

- OS、CPU、内存、相关进程；
- 指定可执行文件版本与 SHA-256；
- 数据文件是否存在、大小、修改时间及哈希；
- 设置中的有限非敏感开关/数值与非空布尔状态；
- `/health` 的白名单摘要；
- OBS WebSocket 配置是否存在、端口与是否配置密码。

默认不复制 SQLite、设置/曲库/会话内容、用户上传图片、OBS 密码、Webhook
密钥或房间 ID。`-IncludeRawLogs` 是显式选项，只额外复制三个诊断日志并写入
醒目警告；日志仍可能包含房间/观众信息，分享前必须人工检查。

## 原版数据迁移

```powershell
.\packaging\windows\migrate-from-old.ps1 `
  -SourceRoot "E:\Old\zhouzhou-radio-pig" `
  -TargetDataDir "E:\New\ZhouzhouRadio"
```

脚本执行以下闭环：

1. 记录旧目录所有文件的相对路径、大小和 SHA-256；
2. 用独立数据目录和端口启动 `--headless --no-hotkeys --migrate-from ...`；
3. 等待 `/health`，调用 `/shutdown` 并确认正常退出；
4. 校验 `.migration-v1.json`、备份目录与备份清单存在；
5. 重新哈希旧目录并确认迁移未修改源文件；
6. 把前后清单与结果保存到 `migration-reports/run-*`。

目标目录与旧目录不能互相包含，目标已有数据时应用会拒绝覆盖，脚本会失败而
不会清理它。源目录只读策略仍要求用户先自行关闭原版服务，避免迁移期间文件
持续变动。此脚本验证的是文件哈希和迁移产物存在；真实旧库的业务回放仍需按
迁移验收用例逐项检查。

## CI

`.github/workflows/ci.yml` 在 `windows-latest` 上运行格式、Clippy、全 workspace
测试和 Release 构建。当前仓库处于迁移中时，任何未通过的步骤都必须显示为失败，
不能用 `continue-on-error` 掩盖；修复后相关门禁才能变成合并必要条件。

## 发行边界

构建成功不是发行批准。正式发行还至少需要：

- 安装器/卸载、代码签名、版本升级/回滚策略；
- 完整传递依赖许可清单、SBOM 和 `cargo-deny` 或等效检查；
- 解决 Dock 图标、站酷字体、装饰与 Slint 署名的阻断项；
- 原生桌面/OBS/DyHub/迁移实测及性能、长稳报告；
- 发行包白名单扫描，确认不含用户数据、密钥或开发标记。

## 便携发行包 / Portable release

在干净的 Windows x64 GNU 工作区使用 PowerShell 7 执行以下命令。脚本生成 dist 下的 ZIP 与 SHA-256 校验文件，保留打包后的独立目录用于启动检查。发布前请从解压目录测试启动、OBS 输出和退出。

Run from a clean Windows x64 GNU checkout in PowerShell 7. Test startup, OBS output and shutdown from the extracted ZIP before publishing.

    ./packaging/windows/package-portable.ps1

Cargo 包中缺少的许可文件来自对应版本的上游源码 / Supplemental upstream licenses

- https://github.com/DoumanAsh/clipboard-win/blob/f5c82a7986ab40b61fc11969cdc10a243e73c175/LICENSE
- https://github.com/nical/lyon/blob/db98d26a1a90076a7a894262dcb51117eef643c8/LICENSE-MIT
- https://github.com/DioxusLabs/taffy/blob/0064bd54cbe38bf1d8bcd6ec6ab0704d45fb048a/LICENSE
