# Unwrap / Panic 使用审计

## 范围（2026-12-09 调整）

规范仅约束**生产代码**；测试代码（`#[cfg(test)]` 单元测试与 `tests/` 集成测试）中的
`unwrap` 不纳入清理目标，测试内可用 `expect("...")` 获得更清晰的失败信息。

## 现状统计

- 生产代码（`src` 中 `#[cfg(test)]` 之外）`.unwrap()`：**0 处**；另有 2 处 `//!` 文档注释示例，
  不参与编译。
- `src` 测试模块 `.unwrap()`：101 处（保留）。
- `tests/` 集成测试 `.unwrap()`：452 处（保留，不清理）。
- 生产代码 `.expect()`：32 处，全部为编译期常量不变式（常量正则、`NonZeroU32::new(max(1))`、
  HMAC 密钥初始化），符合规范，不作豁免清理。
- `unsafe`：0 处（见 `unsafe.md`）；`dyn`：32 处（见 `dynamic.md`）。

## 规范要求（AGENTS.md）

> 生产代码避免 `unwrap`；`expect` 仅允许用于编译期常量不变式。
> 测试代码不受 `unwrap` 规则约束。

## 门禁

- `src/lib.rs`、`src/main.rs` 已启用
  `#![cfg_attr(not(test), warn(clippy::unwrap_used))]`。
  该属性只作用于本包生产构建，`tests/` 为独立 crate 不受影响；
  在 `cargo clippy -- -D warnings` 下，生产代码新增 `unwrap` 会直接失败。
- 不启用 `clippy::expect_used`：生产 `expect` 均为常量不变式，全面禁用会制造大量无意义豁免。

## 审计日期

2026-12-09