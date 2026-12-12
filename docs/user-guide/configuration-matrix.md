# 配置生效矩阵与已知限制

本文件补充说明各配置项在实际运行中是否生效及消费位置，以及当前已知限制，便于排查"配置写了不生效"类问题。

## 一、配置生效矩阵

| 配置项 | 是否生效 | 消费位置 / 说明 |
| --- | --- | --- |
| `translate.target_lang` | ✅ | `workflow/file_processor.rs` |
| `translate.source_langs` | ✅ | 过滤层按全集筛选；翻译请求：单一非 auto 用该值，多源/auto 统一用 `auto`（自动识别） |
| `translate.provider` | ✅（回退） | 仅当全局 `enabled_providers` 为空时作为有效 provider；见 `translator::resolve_provider_names` |
| `translate.batch_size` / `concurrency` | ✅ | `translator.rs` / `workflow/executor.rs` |
| `include.patterns` | ✅ | 为空时回退默认；`ProjectConfig::get_include_patterns` |
| `exclude.patterns` | ✅ | 始终并入内置排除（`.git`/`target`/`node_modules`…）；`get_exclude_patterns` |
| `exclude.respect_gitignore` / `follow_symlinks` | ✅ | `workflow/executor.rs` |
| `filter.*`（min_length / exclude_keywords / *_patterns） | ✅ | `parser/filtering`（regex 合法性由 `validate` 校验） |
| `cache.enabled` / `mode` / `directory` / `format` | ✅ | `cache/binary.rs` |
| `writer.preview_only` / `backup` / `backup_dir` | ✅ | `writer.rs` |
| `writer.max_concurrent_writes` | ✅ | 限制文件级并发（与 `concurrency` 取 min） |
| `writer.preserve_formatting` | ✅ | 写回时是否统一到原文件行尾（默认 true） |
| `encoding.*` / `convert_to_utf8` | ✅ | `workflow/builder.rs` / `file_processor.rs` |
| `[limits] max_file_size`（项目） | ✅ | `file_processor.rs` 读取前按大小跳过 |
| `[rate_limits]`（全局标准名；旧 `[limits]` 兼容） | ✅ | rate_limit / max_char_count / split_max_chars；`rate_limit=0` 表示不设全局上限 |
| `llm.health_check.enabled` / `failure_threshold` | ✅ | `translator/batch.rs` 控制 provider 失败标记与阈值 |
| `llm.health_check.interval` / `timeout` / `recovery_interval` | ⏸ 预留 | 暂无后台健康检查任务，配置保留但暂不生效 |
| `tencent.endpoint` | ✅ | `translator/tencent.rs` 作为 API host 与签名 host |
| `extraction.comments` / `doc_strings` / `string_literals` | ✅ | `parser/coordinator.rs` |
| `extraction.markdown_text` / `html_tag_text` / `config_values` / `doc_format_text` | ✅ | `parser/coordinator.rs`（已纳入配置哈希，改动会失效缓存） |
| `extraction.custom_patterns` / `state_machine_patterns` | ✅ | `parser/coordinator.rs`（已纳入配置哈希）；正则合法性由 `validate` 校验，非法正则启动即报错（fail-fast），不会运行时静默跳过 |
| `extraction.*.category` | ✅（仅分类标签） | 仅用于 `verify` 输出的分类统计与 `--category` 过滤，**不影响提取范围**（`commands/verify/*`） |
| `logging.*`（项目覆盖全局） | ✅ | `config/loader.rs`，使用 `LoggingConfigPatch` 显式覆盖 |

## 二、配置来源与优先级

全局配置优先级（高 → 低）：

1. 命令行参数（`--log-level`、`--quiet`、`--provider` 等）
2. 系统环境变量（如 `TRANSLATOR_PROVIDER`、`DEEPLX_API_URL`）
3. `.env` 文件
4. 全局配置文件值（解析后按字段展开 `${VAR}` / `${VAR:-default}`）
5. 默认值

全局配置搜索路径（高 → 低）：

1. `--global-config` 指定的文件
2. `TRANSLATOR_CONFIG_HOME` 目录下的 `translator.toml`（兼容 `config.toml`）
3. 当前工作目录下的 `translator.toml`
4. 用户配置目录下的 `translator.toml`（兼容 `config.toml`）
5. 可执行文件目录下的 `translator.toml`

用户配置目录：`~/.config/codebase-translate/`（Windows 为 `%APPDATA%/codebase-translate/`）。

项目配置 `.translator.toml` 以命令目标路径为起点向上查找（最多 5 层，遇到 `.git`/`.hg`/`.svn` 仓库根停止）；其中 `[logging]` 覆盖全局日志配置，其余项目配置独立生效，不覆盖全局凭据/限流。

## 三、已知限制

1. **`source_langs` 多源**：多个源语言不做逐条语言分组翻译，而是统一以 `auto` 交给 Provider 自动识别；过滤层仍按多源全集决定"哪些文本送翻"。若某自建 LLM 不支持自动识别源语言，请配置单一源语言。
2. **两处 `[limits]` 语义不同**：全局标准名为 `[rate_limits]`（旧 `[limits]` 仍兼容），
   表示请求限流/分块；项目 `[limits]` 仅表示 `max_file_size`。二者分属不同配置文件，互不影响。
3. **多 Provider 限流**：全局 `rate_limit=0`（默认）时不设全局上限，按启用 provider 的最大配额；
   显式设置全局限额时取各 provider 与全局的最小值。真正按 Provider 独立限流仍为后续演进。
4. **示例文件位置**：示例已迁移至 `examples/translator.toml.example` 与
   `examples/.translator.toml.example`，仓库根不再保留，运行工具不会自加载；
   测试使用 `tests/main_integration/fixtures/translator.toml`。
5. **占位符展开**：配置中 `${VAR}` 支持任意变量名；裸 `$VAR` 仅支持全大写命名
   （避免误伤正则/字面量中的 `$foo`、`$5` 等）。推荐统一使用 `${VAR}`。
