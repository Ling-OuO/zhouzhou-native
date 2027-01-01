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
本机使用 GNU 工具链时，先保证 MinGW 的 `gcc.exe` 与 `dlltool.exe`（binutils）在
`PATH` 中；CI 的 Windows MSVC 环境无需 MinGW。默认生成明确标为
`DEVELOPMENT BUILD - NOT FOR PUBLIC DISTRIBUTION` 的开发目录，内含二进制、
`assets`、许可/已知问题说明。此脚本生成独立的开发目录，排除用户数据。桌面自更新使用下文的正式便携 ZIP、发布校验值和包内清单。

脚本从 Cargo metadata 读取版本与 `target_directory`，兼容 `CARGO_TARGET_DIR` 和
`CARGO_BUILD_TARGET`，并在创建输出目录前检查 release 二进制、字体清单、资源与许可
文件；缺失时会明确报错，不会留下半成品目录。相对路径的 `-OutputDirectory` 以仓库
根目录为基准解析。

精简本地包可运行 `.\packaging\windows\build-release.ps1 -MainOnly`。保留 `bin` 与
`assets\fonts` 的相对位置。Release 二进制已内嵌网页资源与 Inter 字体，清单中的叠层
字体会按需从磁盘读取，缺失时回退到内置站酷快乐体；替换或补齐字体后重启程序。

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

脚本先读取 `GET /health` 与 `GET /diagnostics`，把服务端检查项
（`ok` / `warn` / `error`）与本机检查项合并输出，并给出每项的修复建议；
旧版服务没有 `/diagnostics` 时自动回退到 `/health` 兼容摘要。结果会写入
`diagnostics-summary.json`、`checks.json` 与 `repairs.json`。

`-Fix` 仅在条件明确匹配时执行安全的自动修复：DyHub 已配置且可达但状态异常时
调用 `POST /fix/reconnect`，OBS 已连接但叠层检查未通过时调用
`POST /obs/sync-bounds`；修复后自动重查一次并输出 `diagnostics-after-summary.json`。
脚本不会修改 `settings.json`、OBS 配置或强制重启进程。

`/diagnostics` 会明确区分采集连接与真实播放：`playback.confirmed` 始终为
`false`，`connector.*` 检查通过只代表已连接，`queue` 中的计数只代表已入队。
“已连接”“已入队”“状态机开始计时”都不等于真实播放已确认，仍需在
OBS/直播伴侣人工确认画面与声音。

默认输出到临时目录的 ZIP。脚本只记录白名单元数据：

- OS、CPU、内存、相关进程；
- 指定可执行文件版本与 SHA-256；
- 数据文件是否存在、大小、修改时间及哈希；
- 设置中的有限非敏感开关/数值与非空布尔状态；
- `/health` 与 `/diagnostics` 的白名单摘要、连接器能力/兼容性与检查项；
- OBS WebSocket 配置是否存在、端口与是否配置密码。

默认不复制 SQLite、设置/曲库/会话内容、用户上传图片、OBS 密码、Webhook
密钥或房间 ID；诊断接口只输出脱敏后的端点 origin 与固定错误分类码，不返回
原始异常文本、弹幕内容或签名。`-IncludeRawLogs` 是显式选项，只额外复制三个
诊断日志并写入醒目警告；日志仍可能包含房间/观众信息，分享前必须人工检查。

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

`.github/workflows/ci.yml` 在 `windows-latest` 上运行 PowerShell 打包脚本语法检查、
格式、Clippy、全 workspace 测试和 Release 构建。当前仓库处于迁移中时，任何未通过的
步骤都必须显示为失败，不能用 `continue-on-error` 掩盖；修复后相关门禁才能变成合并
必要条件。

## 发行边界

构建成功不是发行批准。正式发行还至少需要：

- 安装器/卸载、代码签名、版本升级/回滚策略；
- 完整传递依赖许可清单、SBOM 和 `cargo-deny` 或等效检查；
- 解决 Dock 图标、站酷字体、装饰与 Slint 署名的阻断项；
- 原生桌面/OBS/DyHub/迁移实测及性能、长稳报告；
- 发行包白名单扫描，确认不含用户数据、密钥或开发标记。

## 便携发行包 / Portable release

### 打包 / Build

在干净且已提交的 Windows x64 工作区使用 PowerShell 7（MSVC 或 GNU 工具链均可；
GNU 需 MinGW 的 `gcc.exe` 与 `dlltool.exe` 在 `PATH` 中）：

```powershell
./packaging/windows/package-portable.ps1
```

Run from a clean, committed Windows x64 checkout in PowerShell 7 (MSVC or GNU).
The existing command and output paths remain compatible:

- `dist/zhouzhou-native-v<version>-windows-x64/`：保留的独立解压目录，供启动检查；
- `dist/zhouzhou-native-v<version>-windows-x64.zip`：发布 ZIP，保留同名顶层目录；
- `dist/zhouzhou-native-v<version>-windows-x64.zip.sha256`：兼容原有格式的 ZIP 校验文件。

脚本会拒绝脏工作区、非 Windows x64 目标以及任何已存在的同名输出，不会覆盖已有
`dist` 产物。构建前会核对版本、必需文档、字体清单和资源/许可输入，构建后核对 release
二进制；缺少产物或依赖许可文本时直接报错。失败时会清理本次临时 staging 与未完成
ZIP，不生成坏包。

包内新增两个可复查文件：

- `manifest.json`：记录 `schemaVersion`、`version`、`buildTimeUtc`、`sourceRevision`、
  `platform`、`packageRoot`、`entryPoint`、`hashAlgorithm`、`documents` 与 `files`。
  `files` 按路径 ordinal 排序，逐项记录大小和 SHA-256，但不包含自身与
  `SHA256SUMS.txt`；`documents` 记录 `quickStart`、`userGuide` 和 `pdf`（没有 PDF 时
  为空数组）。
- `SHA256SUMS.txt`：标准 `sha256sum` 文本格式，按路径 ordinal 排序，覆盖所有载荷文件
  以及 `manifest.json`，但不包含自身。

仓库根目录和 `docs` 下现有的 `*.pdf` 会自动复制到包的相对位置并写入
`documents.pdf`；`快速上手.md`、`docs/USER_GUIDE.md`、`README.md` 和
`docs/KNOWN_ISSUES.md` 是必需文档。ZIP 只写入文件条目，按完整路径 ordinal 排序，
保留 `zhouzhou-native-v<version>-windows-x64/` 顶层目录。包内包含 `zhouzhou-radio.exe`、
清单声明的叠层字体、`assets/licenses`、`legal` 下的项目/SDK/Slint/Lucide/依赖声明与
`VERSION.txt`；网页界面和 Inter 字体已编入 Release 二进制。

### 校验 / Verify

```powershell
./packaging/windows/verify-package.ps1 `
  -PackagePath ./dist/zhouzhou-native-v0.1.1-windows-x64.zip `
  -RequireZipChecksum

./packaging/windows/verify-package.ps1 `
  -PackagePath ./dist/zhouzhou-native-v0.1.1-windows-x64
```

`verify-package.ps1` 直接读取 ZIP，无需解压，也会重新计算每个条目的 SHA-256，并核对：

- ZIP 侧车 `.sha256` 与压缩包本体哈希；默认发现同名侧车就校验，`-RequireZipChecksum`
  要求侧车必须存在（侧车文件名需与 ZIP 文件名一致）；
- `manifest.json`、`SHA256SUMS.txt`、每个载荷文件的大小与 SHA-256，以及无遗漏、无额外
  未列文件；
- `VERSION.txt` 中的版本/源码 revision 与清单一致；
- 快速上手、用户指南、实际包含的 PDF 列表、字体清单与必需许可/法律文件；
- ZIP 顶层目录、文件名安全性和稳定的 ordinal 排序。

目录模式校验解压后的内容，不要求目录名仍与 `packageRoot` 相同。手工复核时仍可对照
`Get-FileHash -Algorithm SHA256` 与 `Get-Content *.zip.sha256`，或在有标准 `sha256sum`
工具的环境中对解压目录执行 `sha256sum -c SHA256SUMS.txt`。校验通过不等于运行验收，
发布前仍需从解压目录实测启动、OBS 输出和退出。

### 回退 / Rollback

“关于与许可”可下载 GitHub 上更高的稳定版。程序校验 ZIP、主程序和字体后，在同一目录暂存文件并备份旧版。替换或启动新进程失败时会尝试恢复旧文件。手动升级或回退可按以下步骤操作。

1. 从托盘右键选择退出，确认程序已完全关闭；不要覆盖正在使用的旧版本目录。
2. 升级前备份数据目录。默认位置是 `%LOCALAPPDATA%\ZhouzhouRadio`；使用
   `--data-dir` 时备份对应目录。备份应放在包外，例如：

   ```powershell
   $data = Join-Path $env:LOCALAPPDATA 'ZhouzhouRadio'
   Copy-Item -LiteralPath $data -Destination "$data.backup-20261231" -Recurse
   ```

3. 把新 ZIP 完整解压到新目录，先用 `verify-package.ps1` 校验，再启动并检查 OBS 输出。
   保留上一版已验证的目录、ZIP 和 `.zip.sha256`，不要删除或覆盖。
4. 需要回退时，先退出新版本，重新运行上一版目录中的 `zhouzhou-radio.exe`（或从保留的
   旧 ZIP 重新解压并校验）。如果版本涉及数据结构变化或不确定兼容性，先把当前数据目录
   改名留存，再把升级前备份恢复到原数据路径，然后启动旧版。确认稳定前不要清理备份。

### 补充许可来源 / Supplemental upstream licenses

Cargo 包中缺少的许可文件来自对应版本的上游源码 / Supplemental upstream licenses

- https://github.com/DoumanAsh/clipboard-win/blob/f5c82a7986ab40b61fc11969cdc10a243e73c175/LICENSE
- https://github.com/nical/lyon/blob/db98d26a1a90076a7a894262dcb51117eef643c8/LICENSE-MIT
- https://github.com/DioxusLabs/taffy/blob/0064bd54cbe38bf1d8bcd6ec6ab0704d45fb048a/LICENSE
