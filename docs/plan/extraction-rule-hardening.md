# 提取规则配置加固方案

> 基线：`main`（分析提交 `aa7715e`）
> 目标：消除提取规则配置中"声明了但静默失效"与"死代码误导"两类问题，不改变任何默认提取行为。

## 1. 背景

对提取规则配置（`[extraction]` / `[filter]` / 自定义模式）的全链路分析发现以下缺口：

1. **自定义模式正则不校验（静默失效）**：`ProjectConfig::validate()` 只校验
   `filter.exclude_patterns` 等四类正则，不校验 `extraction.custom_patterns[].regex`
   与 `extraction.state_machine_patterns`（提取规则 regex、状态 regex、转移条件）。
   无效正则在 `ParserCoordinator::with_extraction_config` 中被
   `filter_map(...ok())` 静默丢弃，仅产生 debug 日志——用户配置错误无法感知，
   与 CI/CD fail-fast 目标冲突。
2. **内置模式函数为死代码**：`get_default_patterns_for_language`、
   `default_variable_patterns`、`default_property_patterns`（`src/config/project.rs`）
   定义完整但无任何调用方，误导读者以为内置错误消息/日志模式已生效。
3. **`category` 字段语义误导**：`CustomRegexPattern.category` 与
   `StateMachinePattern.category` 仅作为 `verify` 命令输出的分类标签，
   不影响提取行为；示例文件注释未说明，用户可能误以为是提取开关。

## 2. 设计原则

1. **默认兼容**：不改变默认配置下的提取范围与行为。
2. **最小侵入**：仅在既有校验入口与文档上扩展，不引入新配置项。
3. **Fail fast**：所有用户输入的正则在启动校验阶段报错，运行时不再静默跳过。
4. **文档诚实**：配置矩阵与示例文件必须反映真实行为。

## 3. 设计决策

### D1 — `validate()` 覆盖自定义模式正则（fail-fast）

在 `ProjectConfig::validate()` 中新增两类校验：

- `extraction.custom_patterns[]`：校验 `regex` 字段。
- `extraction.state_machine_patterns[]`：校验
  `extraction_rule.regex`（`type = "regex"` 时）、`states[].regex`、
  `states[].transitions[].condition`。

错误信息包含模式名与字段路径，格式沿用现有
`invalid regex in <field> '<pattern>': <error>` 风格。

**不做的事**：不在运行时改为报错——校验已保证入口合法性，运行时
`filter_map` 保留为防御性代码。

### D2 — 删除未使用的内置模式函数

删除 `get_default_patterns_for_language`、`default_variable_patterns`、
`default_property_patterns` 三个函数（共约 135 行，无调用方，经全仓检索确认）。

**理由**：接入内置模式会改变默认提取行为，违反
`pattern-coverage-improvement.md` 的"默认兼容"原则；该文档已将
"默认错误消息/日志消息内置模式"列为后续项，届时再按新设计实现。
`StringLiteralCategory` 枚举保留（`category` 字段仍被 verify 消费）。

### D3 — `category` 语义澄清（仅文档）

不改运行时行为。在示例文件与配置矩阵中明确：`category` 仅用于
`verify` 输出的分类统计与过滤（`--category`），对提取范围无影响。

### D4 — 文档同步

- `docs/user-guide/configuration-matrix.md`：
  - `extraction.custom_patterns / state_machine_patterns` 行补充"正则由 validate 校验（fail-fast）"。
  - 新增 `category` 语义说明条目。

## 4. 修改清单

| 文件 | 变更 |
| --- | --- |
| `src/config/project.rs` | `validate()` 扩展（D1）；删除三个死代码函数（D2）；新增 2 个单元测试 |
| `examples/.translator.toml.example` | `category` 注释澄清（D3） |
| `docs/user-guide/configuration-matrix.md` | 生效矩阵同步（D4） |
| `docs/plan/extraction-rule-hardening.md` | 本设计文档 |

## 5. 验收标准

1. `cargo test --lib config::` 全部通过，含新增的
   `test_validate_rejects_invalid_custom_pattern_regex` 与
   `test_validate_rejects_invalid_state_machine_regex`。
2. `cargo clippy --all-targets --all-features` 无新增告警（死代码告警消除）。
3. 全仓检索确认三个被删函数无残留引用。
4. 默认提取行为不变（`cargo test --lib parser::` 通过）。

## 6. 实施结果（2026-12-12）

已完成：

- D1：`ProjectConfig::validate()` 新增自定义模式正则校验——
  `extraction.custom_patterns[].regex`、`extraction.state_machine_patterns` 的
  `extraction_rule.regex`（`type = "regex"` 时）、`states[].regex`、
  `states[].transitions[].condition`，非法正则启动即报错，错误信息含模式名与字段路径。
- D2：删除 `get_default_patterns_for_language`、`default_variable_patterns`、
  `default_property_patterns` 三个无调用方函数（约 135 行），并在原位置留注释指向
  `pattern-coverage-improvement.md` 的后续项；`StringLiteralCategory` 枚举保留。
- D3：`examples/.translator.toml.example` 澄清 `category` 仅用于 verify 分类统计/过滤、
  不影响提取范围，并注明自定义模式正则启动即校验。
- D4：`docs/user-guide/configuration-matrix.md` 同步生效矩阵
  （custom_patterns 行补 fail-fast 说明；新增 `category` 行）。

验证：

- `cargo test --lib config::project`：14 通过，含新增
  `test_validate_rejects_invalid_custom_pattern_regex`、
  `test_validate_accepts_valid_custom_patterns`、
  `test_validate_rejects_invalid_state_machine_regex`（覆盖状态 regex 与转移条件两类非法输入）。
- `cargo test --lib`：540 通过，0 失败，默认提取行为无回归。
- `cargo clippy --all-targets --all-features`：无告警（死代码消除）。

