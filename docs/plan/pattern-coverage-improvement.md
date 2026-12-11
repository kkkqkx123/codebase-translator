# 模式匹配覆盖改进方案

> 基线：`main`（分析提交 `cf3be5c`）
> 目标：在保持现有默认行为兼容的前提下，修复会破坏源码/数据的提取问题，并补齐高价值的语言与格式语法。

## 1. 背景

当前提取链路由三层组成：

1. 字符扫描器（`src/parser/scanner/character_scanner.rs`）：识别注释、文档注释、普通字符串、模板字符串、raw string、多行字符串。
2. 格式提取器（`src/parser/scanner/format.rs`）：识别 Markdown、HTML/XML、YAML/TOML/INI、RST/AsciiDoc/字幕正文。
3. 用户自定义模式（`src/parser/regex/`）：单步正则与有限状态机。

分析发现的主要问题：

- Markdown 结构前缀随正文送翻，写回可能丢失 `#`、`-`、`>` 等标记。
- Python `doc_strings = false` 时三引号字符串完全丢失，即使开启 `string_literals`。
- 格式提取器绕过 `comments` 开关，关闭注释后 Markdown/HTML 注释仍被提取。
- SQL/C# 的双写引号转义被截断。
- FormatGuard 不保护 Markdown/HTML 结构标记、HTML 实体、Ruby/Swift/Shell 插值。
- YAML 块标量把缩进和换行整段送翻，存在破坏缩进风险。
- JSON 开启 `string_literals` 时会翻译键。
- Kotlin/Swift/Scala/Lua/PHP/Ruby/PowerShell/Batch/SQL 的语言特有语法缺失。
- 默认没有错误消息/日志消息的内置模式。

## 2. 设计原则

1. **默认兼容**：不改变默认配置下的提取范围（`comments/doc_strings=true`、`string_literals=false`）。
2. **最小侵入**：优先在扫描器/提取器内部修正，不改变 `TranslationUnit`、`TextRegion` 的公开结构。
3. **前缀保留**：凡是带语法前缀的区域，都通过 `TextRegion.prefix + content_range` 表达，写回时保留前缀。
4. **配置驱动**：新增行为复用现有开关（如 JSON 值复用 `string_literals`、格式注释复用 `comments`），避免引入大量配置项。
5. **分批验证**：每批修改都必须能通过 `cargo test --lib` 与相关集成测试。

## 3. 分批任务

### B0 基础设施

- [ ] 安装 Rust 工具链（环境默认未提供 cargo）。
- [ ] 建立修改前基线：`cargo test --lib parser::`、`cargo test --test parser_integration_tests`。

### B1 P0：破坏性修复

#### B1-1 Markdown 结构前缀与代码区

**问题**：`MarkdownExtractor` 以空行分块，区域包含 `#`、`-`、`>`、`1.` 等结构标记；写回时整段替换。

**方案**：

- 重写 `MarkdownExtractor` 的行处理：
  - 识别并剥离 ATX 标题、引用、无序/有序列表、任务列表前缀，写入 `TextRegion.prefix`。
  - 结构行逐行生成区域；连续普通行合并为段落，保留首行缩进。
  - 表格行暂不提取（避免破坏表格语法），在文档中标注。
  - 缩进代码块（4 空格或 tab）与 `+++` front matter 跳过。
- 保持 HTML 注释区域逻辑不变。

**验证**：

- 标题区域 `content` 不含 `# `。
- 列表区域 `content` 不含 `- `，写回后标记保留。
- 段落合并行为保持。
- 缩进代码块/`+++` front matter 不提取。

#### B1-2 Python 文档字符串与字符串开关解耦

**问题**：`TextScanner::scan` 先匹配 `"""`/`'''` 文档注释；`doc_strings=false` 时直接跳过整个区域。

**方案**：

- 在 `scan` 中增加 `fallback_region`：
  - 文档注释区域若 `doc_strings=false`：
    - `"""`/`'''` 且 `string_literals=true` → 改为 `MultiLineString`。
    - `/*` 形式且 `comments=true` → 改为 `BlockComment`。
    - `//` 形式且 `comments=true` → 改为 `LineComment`。
    - 否则跳过。
- 不改变 `try_scan_region` 的优先级。

**验证**：

- Python `doc_strings=false + string_literals=true` 时三引号字符串被提取为字符串。
- Python `doc_strings=false + comments=true` 时 `/**`/`///` 仍作为注释提取（对 C/Rust 风格）。
- 默认配置行为不变。

#### B1-3 格式提取器尊重 `comments` 开关

**问题**：Markdown/HTML 注释不受 `comments` 控制。

**方案**：

- `FormatExtractionConfig` 增加 `comments: bool`；协调器从 `ExtractionConfig.comments` 传入。
- `FormatExtractor::extract_regions` 接收配置，或在协调器内过滤 `region_type.is_comment()`。
- 选择在协调器内过滤，避免修改所有提取器签名；仅在 `!comments` 时过滤注释区域。

**验证**：

- `comments=false` 时 Markdown/HTML 的 `<!-- -->` 不产生翻译单元。
- `comments=true` 行为不变。

#### B1-4 双写引号转义

**问题**：SQL `''`、C# verbatim `""` 被首个同引号截断。

**方案**：

- `scan_quoted_string`：当语言为 `sql` 且引号为 `'`，遇到 `''` 时跳过两个字符继续。
- `scan_raw_string`：当前缀为 C# verbatim（`@"`/`@'`）时，遇到 `""`/`''` 跳过两个字符继续。
- 不全局启用，避免破坏 C/JS 相邻字符串语义。

**验证**：

- SQL `'It''s 中文'` 提取为完整内容。
- C# `@"a""b 中文"` 提取为完整内容。
- 普通 C/JS `"a""b"` 行为不变。

#### B1-5 FormatGuard 扩展

**问题**：结构标记、HTML 实体、部分语言插值未保护。

**方案**：

- `FormatGuard` 增加：
  - HTML 实体：`&name;`、`&#123;`、`&#x1F;`。
  - Markdown 行内代码：`` `...` ``。
  - Markdown 链接目标：`](...)`。
  - Ruby 插值：`#{...}`。
  - Swift 插值：`\(...)`。
  - Shell/PowerShell 变量：`$name`、`${name}`、`$()`。
- 保护顺序：实体 → Markdown → 插值 → printf → Python → Rust → 模板；恢复反向。
- 新增 marker 前缀，避免与现有 `__FMT_`/`__PYFMT_`/`__RUSTFMT_`/`__TPL_` 冲突。

**验证**：

- 实体、行内代码、链接目标、插值在翻译后原样恢复。
- 现有 FormatGuard 测试保持通过。

#### B1-6 YAML 块标量逐行提取

**问题**：块标量区域包含缩进与换行，整段替换可能破坏缩进。

**方案**：

- `KeyValueExtractor` 的块标量状态改为逐行输出 `Text` 区域：
  - `full` 覆盖当前行（不含换行），`prefix` 为行首缩进，`content` 为去掉缩进后的正文。
  - 空行跳过；缩进不大于基准行时结束块。
- 更新块标量测试为多区域断言。

**验证**：

- 两行块标量产生两个区域，内容不含缩进。
- 缩进在写回后保留。

#### B1-7 JSON 值提取（键值区分）

**问题**：JSON 走通用扫描器，开启 `string_literals` 时键和值都被翻译。

**方案**：

- 新增 `format/json.rs` 的 `JsonExtractor`：
  - 扫描字符串字面量（支持 `"` 与 JSON5 `'`），处理 `\"` 转义。
  - 字符串后跳过空白，若下一个字符为 `:` 判为键并跳过；否则判为值并生成区域。
  - 跳过 `//` 与 `/* */` 注释中的字符串。
  - 保留引号为 `prefix/suffix`，内容为去掉引号的正文。
- `FormatExtractor` 增加 `Json` 变体，`json/jsonc/json5` 在 `json_values=true` 时分派。
- `FormatExtractionConfig.json_values` 由 `ExtractionConfig.string_literals` 驱动，保持默认不提取。

**验证**：

- JSON 开启 `string_literals` 后只提取值，不提取键。
- 转义引号与 JSONC 注释不误提取。
- 默认配置行为不变。

### B2 P1：语言语法补齐

- [ ] Rust：`//!`、`/*!` 归为文档注释；任意 `#` 的 raw string（`r`/`br`/`cr` 前缀解析）；嵌套块注释。
- [ ] Python：`r"""..."""` 正确闭合；`rb`/`br` 前缀。
- [ ] C++：`R"delim(...)delim"` 及 `u8R`/`LR`/`uR`/`UR` 前缀。
- [ ] Java：文本块 `"""..."""`。
- [ ] C#：raw string `"""..."""`；verbatim `""` 转义。
- [ ] Kotlin/Swift/SQL(PostgreSQL)：嵌套块注释。
- [ ] Batch：`REM`/`rem` 大小写不敏感。
- [ ] 未闭合字符串/模板的安全处理（不越界、不吞后续内容）。

### B3 P1：格式补齐

- [ ] `.properties`/`.env` 走 KeyValue 提取无引号值；跳过 `!` 注释。
- [ ] HTML `<pre>/<code>/<textarea>` 内容跳过。
- [ ] Markdown `+++` front matter、缩进代码块跳过。
- [ ] 文档一致性：更新 `README.md`、`src/parser/README.md` 的语言/格式表。

### B4 P2：测试与文档

- [ ] 按语言/格式补 fixture：Kotlin、Swift、Scala、Lua、PHP、Ruby、PowerShell、Batch、SQL、HTML、YAML、TOML、JSON。
- [ ] 为每个 P0 修复增加回归测试。
- [ ] `cargo fmt`、`cargo clippy --all-targets --all-features`、`cargo test`。

## 4. 兼容性与风险

- **Markdown 区域粒度变化**：列表从“整块”变为“逐行”，翻译上下文变短，但结构安全。需更新相关测试。
- **YAML 块标量粒度变化**：从“整块”变为“逐行”，上下文变短，但缩进安全。需更新测试。
- **JSON 行为变化**：开启 `string_literals` 后不再翻译键，属于修复而非兼容性破坏。
- **raw string 解析**：新增 `r` 前缀可能带来误匹配，但后续字符校验会返回 `None`，不影响非 raw 文本。
- **FormatGuard 新 marker**：需确保 marker 不与原文冲突；新增正则均限制长度，避免灾难性回溯。

## 5. 验收标准

1. 默认配置下，Rust/Python/Go/JS/Java/C# 现有测试全部通过。
2. P0 每项都有新增回归测试。
3. `comments=false`、`doc_strings=false`、`string_literals=false/true` 的开关组合行为符合预期。
4. `cargo fmt` 无差异，`cargo clippy` 无新增告警，`cargo test` 通过。
5. 文档中的语言/格式覆盖表与实现一致。

## 6. 实施结果（2026-12-11）

已完成：

- B0：安装 Rust 1.100.1 工具链并完成依赖预取。
- B1-1：Markdown 结构前缀（标题、引用、列表、任务列表）剥离到 `TextRegion.prefix`；表格行、缩进代码块、`+++` front matter 跳过。
- B1-2：`doc_strings=false` 时 Python 三引号回退为字符串，`/ **` 与 `//` 文档注释回退为普通注释。
- B1-3：`FormatExtractionConfig.comments` 接入协调器，关闭注释后 Markdown/HTML 注释不再提取。
- B1-4：SQL 家族 `''` 与 C# verbatim `""` 双写转义。
- B1-5：FormatGuard 增加 HTML 实体、Markdown 行内代码/链接目标、Ruby/Swift/Shell 插值保护。
- B1-6：YAML 块标量逐行提取，缩进保留在前缀。
- B1-7：新增 JSON 提取器，只提取值、不翻译键；由 `string_literals` 驱动。
- B2：Rust `//!`/`/*!`、任意 `#` raw string、嵌套块注释；Python `r"""` 与 `rb`/`br`；C++ `R"delim(...)delim"`；Java/C# 三引号文本块；C# verbatim；MySQL `#` 注释；PostgreSQL 嵌套块注释与 dollar-quoted 字符串；Batch `REM` 大小写不敏感。
- B3：`.properties`/`.env` 无引号值；HTML `<pre>/<code>/<textarea>` 跳过；Markdown 缩进代码块与 `+++` front matter；README 与 parser README 更新。
- B4：每个修复增加单元/集成测试；`cargo fmt --check`、`cargo clippy --all-targets --all-features`、`cargo test --lib`、parser/writer/verify 集成测试通过。

未纳入本次（保持为后续项）：

- JSX/TSX 文本节点、Vue/Svelte/Astro、Dart/Perl/Elixir/Haskell/Clojure/R/Julia/Objective-C、CSS/SCSS/Less、HCL/Protobuf/GraphQL/Solidity。
- `.po/.pot` 的 msgid/msgstr 专门提取器。
- 默认错误消息/日志消息内置模式（当前仍需 `string_literals` 或自定义模式）。
- `main_integration` 中依赖真实翻译 provider 的 E2E 测试；本环境未配置 API key，相关用例不在本次验证范围内。