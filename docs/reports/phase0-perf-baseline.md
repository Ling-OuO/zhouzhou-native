# Phase 0 · 性能基线（本地 Node 服务）

> 审计基线：`zhouzhou-radio-pig` commit `fe013e8bde036a2dbdb12c4b1bb4e602b8ca2108`（2026-12-29）。
> 本次只测当前本机运行的 Node 服务进程；OBS、DyHub、AutoHotkey、Edge、直播伴侣均未运行，**不代表完整直播系统性能**。

## 1. 测量环境与口径

| 项 | 值 |
| --- | --- |
| 采样时间 | 2026-12-29 18:58:09.421–18:58:28.559（19.0 秒墙钟） |
| 采样点 | 20 点，间隔约 1 秒 |
| OS | Microsoft Windows 11 专业版 Insider Preview，`10.0.26300`，Build `26300`，显示版本 `26H2` |
| CPU | `x86_64`，6 物理核 / 12 逻辑处理器 |
| 内存 | 总可见 `49,429,832 KB`（约 47.1 GiB）；采样时可用 `30,812,140 KB`（约 29.4 GiB） |
| Node | `v24.24.0`；Codex 运行时内置 Node |
| 进程 | PID `15192`，启动于 `2026-12-29 18:41:32`，命令行 `node.exe server\server.mjs` |
| 构建模式 | 直接 `node server\server.mjs`，无打包/编译，零 npm 依赖 |
| 采样对象 | 仅该 Node 进程：`WorkingSet64`、`PrivateMemorySize64`、`CPU`、`Threads.Count`、`HandleCount` |
| CPU% 口径 | `(末点 CPU 秒 - 首点 CPU 秒) / 19.0 s × 100`，表示占**单个逻辑核**的百分比；12 逻辑核归一值需再除以 12 |

采样期间 `GET /health` 观测：`ok:true`、`clients:3`、`ahk:false`、`obs.reachable:false`、`dyhub.reachable:false`、`lastActionAt:null`、`lastDanmakuAt:null`。因此这不是严格零连接空闲：存在 3 个客户端连接，但没有新的业务动作或弹幕记录。

## 2. 原始采样与汇总

### 2.1 20 点采样表

下表保留 20 个采样点的内存读数。CPU 累计值受 0.01 s 量化影响；记录中前段为 `0.22 s`，20.518 s 后进入 `0.23→0.25 s` 区间，未将未单独落盘的中间点伪造成精确逐点值。线程全程为 13；句柄在约 13.472 s 由 245 变为 244。

| # | 相对时间（约 s） | WorkingSet (MiB) | PrivateMemory (MiB) | CPU 累计 (s，已记录区间) |
| ---: | ---: | ---: | ---: | --- |
| 1 | 0.0 | 56.00 | 62.36 | 0.22 |
| 2 | 1.0 | 56.00 | 62.36 | 0.22 |
| 3 | 2.0 | 56.00 | 62.36 | 0.22 |
| 4 | 3.0 | 56.00 | 62.36 | 0.22 |
| 5 | 4.0 | 56.00 | 62.36 | 0.22 |
| 6 | 5.0 | 56.00 | 62.36 | 0.22 |
| 7 | 6.0 | 56.00 | 62.36 | 0.22 |
| 8 | 7.0 | 56.00 | 62.36 | 0.22 |
| 9 | 8.0 | 56.00 | 62.36 | 0.22 |
| 10 | 9.0 | 56.00 | 62.36 | 0.22 |
| 11 | 10.0 | 56.00 | 62.36 | 0.22 |
| 12 | 11.1 | 56.13 | 62.62 | 0.23→0.25（后段区间） |
| 13 | 12.1 | 56.13 | 62.62 | 0.23→0.25（后段区间） |
| 14 | 13.1 | 56.13 | 62.62 | 0.23→0.25（后段区间） |
| 15 | 14.1 | 56.13 | 62.62 | 0.23→0.25（后段区间） |
| 16 | 15.1 | 56.13 | 62.62 | 0.23→0.25（后段区间） |
| 17 | 16.1 | 56.13 | 62.62 | 0.23→0.25（后段区间） |
| 18 | 17.1 | 56.13 | 62.62 | 0.23→0.25（后段区间） |
| 19 | 18.1 | 56.13 | 62.62 | 0.23→0.25（后段区间） |
| 20 | 19.0 | 56.13 | 62.62 | 0.23→0.25（后段区间） |

> 说明：第 12 点起的内存值为记录中可确认的阶跃值；统计结论以首尾 CPU 差（约 0.031 s）与完整 20 点内存值为准。

### 2.2 汇总

| 指标 | 结果 |
| --- | --- |
| WorkingSet64 | 平均 **56.06 MiB**；min 56.00，max 56.13 |
| PrivateMemorySize64 | 平均 **62.48 MiB**；min 62.36，max 62.62 |
| CPU 时间 | 0.22 s → 0.25 s；差分约 0.031 s（受 0.01 s 量化影响） |
| CPU 占单逻辑核 | 约 **0.16%**（0.031 / 19.0 × 100） |
| CPU 占 12 逻辑核 | 约 **0.013%** |
| 线程 | 13 |
| 句柄 | 244–245 |

结论：当前纯 Node 服务空载/近空载时内存非常稳定，CPU 极低；该结果可作为后续 Rust 服务的迁移对照，但**不能**当作含 OBS/CEF、弹幕抓取、浏览器控制台和直播伴侣的整机性能数字。

## 3. 未测范围与历史数据边界

本次未运行/未测：

- OBS Studio 与浏览器源 CEF/GPU、虚拟摄像头、推流和丢帧；
- DyHub（submodule 未初始化）及真实弹幕流；
- AutoHotkey 热键/托盘、Edge 控制台、直播伴侣；
- 真实开播、切歌、盲盒、长时间稳定性、内存泄漏和并发压力；
- 冷启动时间与安装包体积。

仓库 `STATUS.md`、工作日志 LOG-066/068 记录的历史 OBS 压测仅作背景，**不是本次测量**：

- LOG-068：`ambient.on=true`、`density=200`、4 个装饰，BrowserHWAccel 关→开，15 s `GetStats`：平均帧渲染 `0.753 → 0.483 ms`（约 -36%），OBS CPU `1.45% → 0.75%`（约 -48%），内存 `332.7 → 362.4 MB`（+约 30 MB），60 fps，新增丢帧 0。
- LOG-066：移除无效 `backdrop-filter`、轻量化动画、粒子/波形 DPR 上限 2、隐藏时停 rAF 等；记录平均渲染 `0.792 → 0.779 ms`、CPU `1.20% → 1.15%`、冷启动 FCP `596 → 528 ms`、视觉差异 0.53%。

## 4. 可复现命令

```powershell
$targetPid = 15192
$samples = 20
$clock = [System.Diagnostics.Stopwatch]::StartNew()
$rows = for ($i = 0; $i -lt $samples; $i++) {
  $p = Get-Process -Id $targetPid -ErrorAction Stop
  [pscustomobject]@{
    n          = $i + 1
    atSec      = [math]::Round($clock.Elapsed.TotalSeconds, 3)
    wsMiB      = [math]::Round($p.WorkingSet64 / 1MB, 2)
    privMiB    = [math]::Round($p.PrivateMemorySize64 / 1MB, 2)
    cpuSec     = [math]::Round($p.CPU, 3)
    threads    = $p.Threads.Count
    handles    = $p.HandleCount
  }
  if ($i -lt $samples - 1) { Start-Sleep -Milliseconds 1000 }
}
$rows | Format-Table -AutoSize
$wallSec = $rows[-1].atSec - $rows[0].atSec
$ws = $rows.wsMiB | Measure-Object -Average -Minimum -Maximum
$priv = $rows.privMiB | Measure-Object -Average -Minimum -Maximum
$cpuPctOneCore = [math]::Round(($rows[-1].cpuSec - $rows[0].cpuSec) / $wallSec * 100, 2)
"wallSec=$wallSec  WS(avg/min/max)=$($ws.Average)/$($ws.Minimum)/$($ws.Maximum) MiB"
"Priv(avg/min/max)=$($priv.Average)/$($priv.Minimum)/$($priv.Maximum) MiB  CPU(1-core)=$cpuPctOneCore%"
Invoke-RestMethod 'http://127.0.0.1:8787/health' | ConvertTo-Json -Depth 6
Get-CimInstance Win32_Process -Filter "ProcessId=$targetPid" |
  Select-Object ProcessId, CreationDate, CommandLine | Format-List
```

执行前确认 PID 与命令行，勿把 Codex/其他 Node 进程当作目标；采样前后各取一次 `/health`，并记录 OS/Node 版本、CPU、可用内存与是否有其他任务负载。

## 5. 后续同口径对比建议

1. **固定场景**：空载近零客户端、空闲但有 1 个控制台 SSE、真实动作/弹幕回放、ambient 压力四档；每档至少 60 秒、重复 3 次，先预热 30 秒。
2. **进程边界**：Node 版报告服务进程；Rust 原生版至少报告主进程及全部子进程的 Working Set/Private Bytes，整机另报 OBS/CEF、GPU、总 CPU 与丢帧。
3. **指标**：平均/P95 内存、CPU 单核归一与整机归一、句柄/线程、启动到可操作时间、请求延迟、SSE 端到端延迟、崩溃与泄漏；同时记录版本、配置、`/health.clients`。
4. **预算固化**：Phase 1 ADR 再定义原生目标（如安装包体积、常驻内存、空闲 CPU、启动时间、压测帧率）；不要先拍脑袋定数字，也不要把本次 56.06 MiB WS 当作完整应用上限。
5. **证据留存**：保存原始 CSV/JSON、命令、版本信息与图表到可追溯目录；历史 OBS 数据需重跑后再与原生版本直接比较。

