# Quality Audit

审查范围：`zhouzhou-native` 工作区

本次审查只写入本报告文件，没有修改 Rust、Slint、配置或测试源码。仓库在审查开始前已经存在其他未提交改动，本报告不对其归属做判断。

## 执行结果

### `cargo fmt --all -- --check`

- 退出码：`1`
- 结果：未通过
- 行为：仅执行检查，没有运行 `cargo fmt`，因此没有自动改写源码。

发现以下两个文件存在格式化差异：

- `crates/app/src/host.rs:581`
  - `runtime.danmaku_status().as_object().cloned().unwrap_or_default()` 需要按 rustfmt 拆分为多行链式调用。
- `crates/desktop-ui/src/console.rs:665-670`
  - 六个 `workflow_*_count` 的长行需要按 rustfmt 重新排版。

### `cargo clippy --workspace --all-targets`

- 首次运行：编译阶段曾报告 `crates/desktop-ui/src/backend.rs` 从 `zhouzhou_application` 导入私有 `StoredEvent`，并报告 `SystemRandom` 未使用。
- 复跑结果：退出码 `0`，完成全部 workspace 和 all-targets 检查。
- 说明：首次运行期间工作树处于并行修改状态。复跑时当前源码已将 `StoredEvent` 放在 `zhouzhou_domain` 导入中，因此未再出现私有项编译错误。

当前复跑仍有 4 个 warning：

1. `crates/desktop-ui/src/backend.rs:12`
   - 未使用导入 `SystemRandom`。
2. `crates/desktop-ui/src/backend.rs:14`
   - 未使用导入 `StoredEvent`。
3. `crates/app/src/host.rs:76-82`
   - `clippy::await_holding_lock`
   - 同步 `MutexGuard` 在 `task.await` 执行期间仍被持有。建议后续确认锁的生命周期，或改用适合异步场景的锁。
4. `crates/app/src/host.rs:476`
   - `clippy::useless_format`
   - `format!("{reason}")` 可以直接改为 `reason.to_string()`。

Clippy 输出中显示：

- `zhouzhou-desktop-ui` 生成 2 个 warning。
- `zhouzhou-native` 二进制及测试目标生成 2 个 warning，测试目标重复报告相同问题。
- 最终构建完成，未发现 Clippy error。

## 建议处理顺序

1. 先处理 `backend.rs` 的两个未使用导入，保持编译输出干净。
2. 检查 `host.rs` 中停止监听任务的锁生命周期，确保同步锁不会跨越异步等待。
3. 将 `format!("{reason}")` 简化为 `reason.to_string()`。
4. 在确认并行开发改动稳定后运行 `cargo fmt --all`，再重新执行格式化检查。
5. 修复或确认以上问题后重新运行 `cargo clippy --workspace --all-targets`。

## 本次变更边界

本次审查只新增或更新：

- `docs/agent-reports/quality-audit.md`

未执行自动修复，也未修改源码。
