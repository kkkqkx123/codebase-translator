# Unwrap / Panic 使用审计

## 现状统计

- `.unwrap()` 出现次数：约 103 处（含 `#[cfg(test)]` 测试代码）。
- `unsafe`：0 处（见 `unsafe.md`）。
- `dyn`：32 处，均已记录于 `dynamic.md`。

## 规范要求（AGENTS.md）

> Always avoid the use of unwrap. In testing, substitute with expect.

## 审计结论

1. **非测试路径的 `expect`**：仅用于编译期常量不变式（如 `Regex::new(r"...").expect("Invalid regex pattern")`，模式常量、必然合法），保留合理；不构成运行时 panic 风险。
2. **非测试路径的 `unwrap` 需逐步清理**：优先改 `?` / `unwrap_or*` / `expect("invariant: ...")`，主要集中在
   `cache/binary.rs`、`parser/filtering/checks/pattern.rs`、`config/env.rs` 等文件的测试段与少量工具函数。
3. **测试代码中的 `unwrap`**：按规范应替换为 `expect("...")`，属历史遗留，建议按文件分批处理，不影响运行时。

## 整治策略

- 分批 PR：按模块逐个将非测试 `unwrap` 收敛为零；测试 `unwrap` → `expect`。
- 门禁：CI 已启用 `cargo clippy --all-targets --all-features -- -D warnings`；
  后续可在 crate 根对非测试代码引入 `#![warn(clippy::unwrap_used)]`（`cfg(test)` 放宽），观察一段时间后再提升为 `deny`。
- 每次清理保持行为不变，并补充针对性测试。

## 审计日期

2026-12-09
