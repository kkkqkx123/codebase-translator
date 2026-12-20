# 日志与命令输出一致性整改计划

> 状态：已完成并经编译验证（2026-12-20）
> 范围：CLI 层输出通道（`main.rs`、`commands/`）、日志初始化（`logger.rs`）、默认配置（`config/global.rs`）、进度上报（`workflow/executor.rs`）；不改动翻译管线核心逻辑
> 基线：main 分支，`translator` v0.1.0
> 验证方式说明：已安装 Rust 工具链（rustc/cargo 1.100.1，rustup 走 USTC 镜像、crates 走 rsproxy 镜像）完成编译验证：
> - `cargo check --all-targets` 通过（期间发现并修复 1 处遗漏：`test_clean_command_with_all_target`
>   的 `CleanArgs` 字面量缺 `reports` 字段）
> - `cargo clippy --all-targets --all-features` 零告警
> - `cargo test --lib` 548 全通过（含新增 `test_clean_report_files_dry_run_and_delete`）
> - `cargo test --test logger_integration_tests` 23 全通过
> - `cargo test --test main_integration_tests project_logging` 5/6 通过（1 例
>   `test_config_with_project_logging` 为存量失败：fixture 需要的环境变量在验证环境
>   缺失，与基线 main 对照确认同样失败，与本次修改无关）
> - 二进制冒烟全部符合预期：无子命令退出码 2；默认 stderr 日志与 stdout 数据分流；
>   `clean --reports`（dry-run/实删）只清理报告文件；`--quiet` 抑制结果输出且日志级别
>   压至 error；`RUST_LOG=error` 接管过滤；`output = "file"` 时终端纯结果输出、日志
>   落盘 `.translator/translator.log` 且含 `result_message` 镜像事件。

## 背景

对命令输出与日志落盘做过一次全面走读，结论：输出体系"结果数据 / 结构化日志 / 文件落盘"
三分架构合理，quiet 语义与四级配置覆盖（CLI > env > 项目 > 全局）成熟；但存在
"输出原则未在全命令集贯彻"与"数据流和日志流未分离"两类 P1 问题，以及一批可观测性
与脚本友好性缺口。本计划按严重程度逐项整改。

## 任务清单

| 编号 | 严重度 | 问题 | 方案 | 涉及文件 | 状态 |
|---|---|---|---|---|---|
| L1 | 高 | `init`/`validate`/`clean` 的结果性输出只走 `tracing::info!`，当 `logging.output = "file"`（官方示例配置）时终端零输出；与 `cache.rs:42-44` 已确立的"命令 payload 直写 stdout"原则矛盾 | 结果性信息补 `quiet_print!` 直写 stdout（quiet 模式下自动抑制），过程性 `info!` 保留走日志 | `commands/init.rs`、`commands/validate.rs`、`commands/clean.rs` | ✅ |
| L2 | 高 | 默认日志输出为 stdout，与 `status`/`cache`/`detect`/`verify` 的 stdout 数据混流，`verify --format json` 等管道消费被日志事件污染 | `default_log_output` 改为 `"stderr"`：数据(stdout)与日志(stderr)天然分流；交互终端两者均可见，行为对用户透明 | `config/global.rs`、`tests/main_integration/project_logging_tests.rs` | ✅ |
| L3 | 中 | `translate` 报告保存失败仅 `info!`（quiet 下完全不可见）；且翻译失败后错误消息指向 `report_dir` 目录，保存成功时也未指向具体报告文件 | 保存失败升级为 `warn!`；错误消息指向已保存报告的具体文件路径（保存失败时回退目录） | `commands/translate.rs` | ✅ |
| L4 | 中 | 无子命令时打印提示 + help 后正常退出（exit 0），脚本/CI 无法检测误用 | 打印提示与 help 后以退出码 2 终止 | `main.rs` | ✅ |
| L5 | 中 | `report_{timestamp}.txt` 每次运行累积，`clean` 只清 cache/backup，报告文件无清理入口 | `clean` 新增 `--reports`（清理 `.translator/report_*` 文件，支持 `--older-than`/`--dry-run`）；`--all` 涵盖 cache+backup+reports | `commands/clean.rs` | ✅ |
| L6 | 中 | 配置加载阶段的日志事件（`.env` 加载、配置校验）在 `logger::init` 之前发出，全部丢失 | 记录为已知限制：tracing 全局 subscriber 仅能设置一次，两阶段初始化会让配置文件中的日志设置失效；`load()` 失败路径已有 `eprintln` 兜底 | （本文件记录，不改码） | ✅ |
| L7 | 低 | `EnvFilter` 硬编码 `codebase_translate`/`translator` 双 target，`--log-level trace` 也看不到 reqwest/hyper 等依赖库日志，网络问题排查受限 | `RUST_LOG` 环境变量非空时直接作为 EnvFilter 生效（旁路），未设置时保持原行为 | `logger.rs` | ✅ |
| L8 | 低 | stdout/stderr 日志层 ANSI 转义恒开，CI 重定向时日志文件混入转义码（文件层已 `with_ansi(false)`） | 用 `std::io::IsTerminal`（Rust 1.70+，项目 1.80）检测 TTY，终端开 ANSI、重定向关 ANSI | `logger.rs` | ✅ |
| L9 | 低 | `clean` 未指定目标时仅 `warn!`，quiet 模式下级别被压到 error，用户对"什么都没清理"无感知 | 无目标提示改为 `eprintln!` 直写 stderr（错误提示性质，不受 quiet/级别影响），`warn!` 保留 | `commands/clean.rs` | ✅ |
| L10 | 低 | 进度为"事后回放"：全部文件处理完后才逐个上报 `report_progress`，非实时 | 处理闭包内用 `AtomicUsize` 原子计数，每个文件处理完立即上报；事后循环只保留统计合并 | `workflow/executor.rs` | ✅ |
| L11 | 低 | README/示例/用户指南中日志路径示例 `logs/translator.log` 与代码默认值 `.translator/translator.log` 不一致 | 文档统一为 `.translator/translator.log` 并注明代码默认值；`.translator/` 与缓存同目录、受自动 `.gitignore` 保护 | `README.md`、`examples/translator.toml.example`、`docs/user-guide/configuration.md`、`docs/dev/config.md`、`docs/dev/logger.md` | ✅ |

## 决策记录

1. **L2 默认改 stderr 而非给数据输出加过滤**：让"数据 → stdout、日志 → stderr"成为
   结构默认，比给每条数据输出包一层日志抑制更可靠；交互终端下 stderr 与 stdout 同屏
   显示，日常观感不变，仅重定向/管道行为改变（这正是期望的行为）。已同步
   `project_logging_tests.rs` 的默认值断言。
2. **L6 记录而不实现**：先以保守默认初始化、配置就绪后重建 subscriber 在 tracing 0.1
   单 subscriber 限制下需要 `set_global_default` 失败回退等脆弱手段，收益（配置阶段的
   debug 日志）远低于复杂度。`ConfigLoader::load` 失败已通过 `main()` 的
   `eprintln!("Error: ...")` + exit(1) 兜底，排障线索不缺失。
3. **L5 `--all` 涵盖 reports**：`--all` 的用户语义是"清理全部生成物"，报告文件属于
   生成物；保留 `--reports` 供单独清理。报告目录固定为 `<cwd>/.translator`（与缓存
   目录一致，见 `cache::util::resolve_cache_dir` 的 Local 模式行为），不提供
   `--report-dir` 覆盖，避免重蹈 `--cache-dir` "看起来生效实际不生效"的覆辙（见
   `cli-command-redesign.md` T2 决策记录）。
4. **L7 选择 `RUST_LOG` 而非自定义变量**：Rust 生态标准约定，用户零学习成本；
   显式设置时完全接管过滤（含依赖库 target），未设置时内置双 target 行为不变，
   默认体验（不会意外打开 hyper 海量日志）保持不变。
5. **L10 保留事后统计循环**：实时上报只负责进度事件；stats 合并与失败统计仍在
   处理完成后的单线程循环中进行，避免在 rayon 并行闭包里引入有锁统计竞争，
   `SharedStats` 的既有合并路径不变。
6. **L1 保留 info!**：结果性信息同时走 `quiet_print!`（终端）与 `info!`（日志文件），
   保证 `output = "file"` 场景下日志文件仍完整记录命令结果；冗余可接受，正确性优先。

## 同步范围

- `tests/main_integration/project_logging_tests.rs`：默认 `logging.output` 断言 stdout → stderr。
- `src/commands/clean.rs` 内部测试：`CleanArgs` 字面量构造补 `reports` 字段。
- `README.md`：`[logging]` 示例路径、clean 选项表（`--reports`）。
- `examples/translator.toml.example`、`docs/user-guide/configuration.md`、`docs/dev/config.md`：日志路径示例。
- `docs/dev/logger.md`：默认输出、RUST_LOG 旁路、TTY ANSI 行为说明。

## 验证计划

1. `cargo check --all-targets`（编译通过）
2. `cargo clippy --all-targets --all-features`（无新增告警）
3. `cargo test --lib logger`、`cargo test --test main_integration_tests project_logging`（默认值断言）
4. 实机冒烟：
   - `translator validate`（默认配置下终端应输出 "Configuration is valid"）
   - `translator clean`（无目标应 stderr 提示，退出码 0）
   - `translator`（无子命令应打印帮助且退出码非 0）
   - `RUST_LOG=debug translator cache`（应看到依赖库 debug 日志）
   - `translator translate . --dry-run | jq .` 等价场景：日志不再进入 stdout 管道
   - `translator clean --reports --dry-run`（列出将删除的报告文件）
