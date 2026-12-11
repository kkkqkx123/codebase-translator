# CLI 命令与参数设计整改计划

> 状态：实施中
> 范围：仅 `src/main.rs` 与 `src/commands/` 层，不改动核心管线（parser/translator/writer 等）
> 基线：main 分支，`translator` v0.1.0

## 背景

对 CLI 层做了一次完整的命令划分与参数设计审查，结论：命令生命周期闭环完整
（init → validate → detect/verify → translate → status/cache → clean），参数覆盖链
（CLI > env > 项目配置 > 全局配置 > 默认值）成熟；但存在两处"参数与实际行为不一致"的
高危缺陷、一处参数冲突/死参数，以及一批一致性问题。本计划按严重程度逐项整改。

## 任务清单

| 编号 | 严重度 | 问题 | 方案 | 涉及文件 | 状态 |
|---|---|---|---|---|---|
| T1 | 高 | `clean --cache --older-than N` 非 dry-run 时被忽略，实际全量清除（`cache.clear()`）；且 `filter_by_age` 用缓存目录拼接条目路径检查 mtime，几乎永远过滤失败 | 非 dry-run 且指定 `--older-than` 时改为逐条 `cache.invalidate(&hash)`；`filter_by_age` 的基准目录改为**项目根**（检查源文件 mtime） | `commands/clean.rs` | ✅ |
| T2 | 高 | `clean --cache-dir` 只影响 exists 检查与 dry-run 列表，实际清理由 `resolve_cache_dir`（Local 模式固定 `<project>/.translator`）决定，用户以为清 A 实际清 B | **移除 `--cache-dir` 参数**。`cache.directory` 配置字段目前不参与路径解析（已知待办，见"决策记录"），新增覆盖参数只会制造假象 | `commands/clean.rs` | ✅ |
| T3 | 高 | `verify` 自带 `--quiet/-q` 与全局 `--quiet/-q`（`global = true`）同名同短标志冲突风险；且 `VerifyArgs.quiet` 在 execute 中从未被使用（死参数） | 删除该字段，统一由全局 `--quiet` 控制 | `commands/verify/args.rs` | ✅ |
| T4 | 中 | `include/exclude` 传参风格不一致：translate 为逗号分隔单值 `Option<String>`，detect 为可重复 `Vec<String>` | 统一为 `Vec<String>` + `value_delimiter = ','`，`--include "*.rs,*.py"` 与 `--include "*.rs" --include "*.py"` 两种写法都支持 | `commands/translate.rs`、`commands/detect.rs` | ✅ |
| T5 | 中 | bool-with-default 反模式：`detect --respect-gitignore`、`verify --detailed/--show-stats` 默认 true，关闭必须写 `--flag=false` | 改为 `ArgAction::Set` + `default_missing_value = "true"` + `num_args = 0..=1`，`--detailed` 与 `--detailed=false` 均可 | `commands/detect.rs`、`commands/verify/args.rs` | ✅ |
| T6 | 中 | `--config` 实际是项目配置路径，命名歧义 | 更名 `--project-config`，保留 `visible_alias = "config"` 向后兼容 | `main.rs` | ✅ |
| T7 | 中 | `translate --provider` 同时改写 `project.translate.provider` 与 `global.enabled_providers`，副作用跨两层配置 | **保留行为，补充注释**。CLI 显式选择 provider 语义就是"本次运行仅使用该 provider"；`global_config` 为运行时拷贝，无持久化污染 | `commands/translate.rs` | ✅ |
| T8 | 中 | `status`/`cache` 输出走 `tracing::info!`，当 `logging.output = "file"` 或级别过滤时终端看不到结果；verify/detect 已直写 stdout | 观测类命令输出统一改为 `quiet_print!` 直写 stdout，`debug!` 诊断信息保留走日志 | `commands/cache.rs`、`commands/status.rs` | ✅ |
| T9 | 低 | 无子命令默认执行 `translate .`：交互场景有误触改文件风险，且该路径不落报告，与 `translate` 行为不一致 | 改为打印使用提示 + 帮助，CI 中显式写 `translate` | `main.rs` | ✅ |
| T10 | 低 | `verify` 过滤类短标志不可读：`-P/-E/-k/-s/-S`，`-s/-S` 易混，`-k` 无记忆关联 | 移除过滤类短标志，只保留长标志；`-F/-o/-a/-d` 等高频标志保留 | `commands/verify/args.rs` | ✅ |
| T11 | 低 | `main.rs` 8 个 match 分支重复 `logger::init` 样板 | 统一为一次 `logger::init`（复用 `project_search_root`），match 分支只留 `execute` | `main.rs` | ✅ |
| T12 | 低 | `detect <PATH>` 必填，与 `translate`/`verify` 默认 `.` 不一致 | 加 `default_value = "."` | `commands/detect.rs` | ✅ |
| T13 | 低 | `cache --clear` 与 `clean --cache` 职责重叠且行为分裂（前者立即全清，后者支持过滤） | `cache` 收敛为只读观测命令，清理统一归 `clean`；`--clear` 移除（v0.1.0 无兼容负担） | `commands/cache.rs` | ✅ |

## 决策记录

1. **T2 移除而非实现 `--cache-dir`**：`cache::util::resolve_cache_dir` 在 Local 模式下
   忽略 `cache_config.directory`，直接使用 `<project>/.translator`。若保留该参数需要改
   `BinaryCache` 的路径解析并牵连项目指纹逻辑，超出本次 CLI 层整改范围；诚实的做法是
   删除一个"看起来生效实际不生效"的参数。
   - 遗留待办（不在本计划内）：`cache.directory` 配置字段当前不参与路径解析，应在后续
     版本让 `resolve_cache_dir` 尊重该配置，或从配置结构中移除。
2. **T7 保留 `--provider` 覆盖 `enabled_providers`**：`resolve_provider_names` 优先取
   `global.enabled_providers`；若 CLI 只改 `project.translate.provider`，全局配置了
   provider 池时 CLI 选择会被忽略。显式覆盖为单 provider 池即"本次运行仅用它"，语义
   明确且只影响本次运行（`global_config` 是值拷贝）。
3. **T9 行为变更**：无参运行不再翻译。影响面评估：README 与 CI 示例全部使用显式
   `translate` 子命令；无参用法仅在隐式约定中存在。收益是消除误触改文件与双实现分叉。
4. **T13 兼容性**：`cache --clear` 为 v0.1.0 未发布特性，直接移除；如已有脚本使用，
   替换为 `translator clean --cache`。
5. **T5 语法选择**：`ArgAction::Set` + `default_missing_value` 是 clap 4 官方推荐的
   "可带值开关"写法，兼容 `--flag` / `--flag=true|false` 两种形式。

## 同步范围

- `README.md`：verify/clean/cache 选项表、include/exclude 用法、全局选项 `--project-config`、无参行为。
- `docs/user-guide/cli-commands.md`：全局选项表、cache/verify/clean 章节、Default Behavior 章节。

## 验证计划

1. `cargo check --all-targets`（编译通过）
2. `cargo clippy --all-targets --all-features`（无新增告警）
3. `cargo test clean_cache tests_verify detect_args` 及相关单元测试
4. 实机冒烟：
   - `translator clean --cache --older-than 7`（非 dry-run 应只删过期条目）
   - `translator verify --detailed=false --show-stats=false`
   - `translator detect`（无 PATH 默认 `.`）
   - `translator --project-config /` 与 `translator --config /` 等价
   - `translator`（无子命令应打印帮助）
