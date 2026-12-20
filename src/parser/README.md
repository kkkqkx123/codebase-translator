# Parser Module

从源码文件中提取可翻译文本的解析模块。实际实现为 **字符扫描（character scanner）+
分层过滤（layered filtering）** 两段式架构；早期的 tree-sitter 方案已被替换
（见 `scanner/mod.rs` 中"Advantages over tree-sitter"一节的说明）。

## 架构

```
src/parser/
├── core/           # 通用提取框架：Parser trait、注释/字符串清洗（StringProcessor）
├── filtering/      # 分层内容过滤系统（CompositeFilter），含语言检测
├── coordinator.rs  # 编排：扫描 → 清洗 → 过滤 → 自定义模式 → 去重
├── regex/          # 自定义正则匹配器与状态机匹配器（用户配置驱动）
└── scanner/        # 字符扫描器（主要提取方式）：注释/字符串区域 + 字节偏移
```

## 数据流（`ParserCoordinator::parse_file`）

```
源文件内容（UTF-8）
  → TextScanner::scan           按语言配置逐字节扫描，产出 TextRegion
  → regions_to_units            清洗注释标记 → CompositeFilter 过滤 → TranslationUnit
  → CustomPatternMatcher        用户自定义正则（可选）
  → StateMachineMatcher         用户自定义状态机（可选）
  → deduplicate_units           区间去重（显式模式优先于内置扫描）
  → 按 offset 排序输出
```

## scanner/ — 字符扫描器

- `character_scanner.rs`：`TextScanner` 单遍 O(n) 扫描，按优先级识别
  文档注释、块注释、行注释、原始字符串、多行字符串、模板字符串（记录
  `${...}` 占位符位置）、单/双引号字符串；支持 Rust 任意 `#` raw string、
  C++/PostgreSQL raw string、Java/C# 文本块、SQL 双写引号与 Rust/Kotlin/Swift/
  PostgreSQL 嵌套块注释；`ScannerConfig` 控制区域类型开关与长度上下限
  （**按字符数**统计）。
- `language.rs`：`ScannerLanguageConfig` 为 27 种语言/格式声明注释界定符、引号、
  原始字符串前缀等语法元素，按文件扩展名选择；MySQL 与 PostgreSQL 使用独立配置。
- `region.rs`：`TextRegion` 携带内容/全文字节偏移、前后缀与占位符区间，
  `extract_content`/`extract_full` 支撑后续精确替换。
- `placeholder.rs`：`PlaceholderProtector`/`FormatProtector`，占位符与格式
  说明符保护；`FormatProtector`（printf/Python/Rust/JS 模板 `${...}`）由
  `translator/batch.rs` 的 `FormatGuard` 在翻译前统一接入。
- `replacer.rs`：`TranslationReplacer` 按字节偏移写回翻译结果。

注意：生产路径中 `ScannerConfig.target_languages` 恒为空（`coordinator.rs`），
**语言过滤统一由 filtering 层执行**，扫描器不做语言判断。

## filtering/ — 分层过滤器

`CompositeFilter` 按复杂度递增顺序短路执行：

1. **LengthFilter**（O(1)）：空/纯空白、`min_length`/`max_length`（字符数）。
   在 `extract_languages`（language_only）模式下同样生效。
2. **LanguageFilter**（O(k)）：可翻译字符判定（`char::is_alphabetic` 等宽口径）、
   源语言匹配（`source_langs`，`AUTO` 表示过滤目标语言、保留其余）、
   目标语言判断（`target=EN` 时，先由启发式判定拉丁脚本，再由 whatlang
   做语言级识别，含变音符的拉丁文本不判为"已是英文"）。
3. **PatternFilter**（O(n)）：URL/Email、占位符（`allow_placeholders`）、
   `exclude_keywords`/`exclude_patterns`/`include_patterns`、
   `code_patterns`（对字符串启用；注释默认跳过，但纯代码注释会被
   coordinator 的 `is_pure_code_comment` 提前过滤）。
4. **ContentFilter**（O(len)）：纯符号/纯数字/数字+符号过滤，
   可翻译字符判定与 LanguageFilter 同口径（`is_alphabetic`）。

特殊模式：

- `extract_languages` 非空 → `LanguageOnlyFilter`：仅做语言字符匹配 +
  URL/占位符保护，跳过关键词与代码模式过滤（强制提取指定语言），
  但仍受长度闸门约束。
- verify 命令复用与 translate 完全相同的 CompositeFilter（F7 一致性视图）；
  `--all` 选项可展示被管线过滤掉的潜在匹配并逐项标注"是否会被实际翻译"。

## coordinator.rs — 编排

- `ParserCoordinator::from_project_config` 将项目配置（`[filter]`、
  `[translate]`、`[extraction]`）装配为扫描器配置与 CompositeFilter，
  保证 verify 与 translate 使用同一套规则。
- `deduplicate_units`：自定义/状态机模式优先于内置扫描结果，重叠区间被裁剪，
  同一源码区间不会被替换两次。
- 注释类区域不做通用代码模式检测（`check_code_patterns=false`），
  以保留注释中的代码示例（如 `items[0]`、`func()`）；但
  `is_pure_code_comment` 会拦截"整段都是代码"的注释：
  非 doc 注释命中强代码模式、或 doc 注释剥离 Markdown 代码围栏后
  无任何含字母内容的行 → 跳过不送翻。

## regex/ — 用户自定义模式

- `custom_pattern_matcher.rs`：简单单步正则（`[[extraction.custom_patterns]]`）。
- `state_machine.rs`：多步状态机匹配（`[[extraction.state_machine_patterns]]`），
  支持多种提取规则（remove_quotes/regex/remove_comment_markers/...）。

## 配置对照

| 配置项 | 作用位置 |
| --- | --- |
| `[extraction] comments/doc_strings/string_literals` | `ScannerConfig` 区域类型开关 |
| `[filter] min_length/max_length` | LengthFilter（字符数） |
| `[filter] extract_languages` | LanguageOnlyFilter 模式开关 |
| `[filter] exclude_keywords/patterns、include_patterns` | PatternFilter |
| `[filter] allow_placeholders、detect_code_patterns` | PatternFilter |
| `[translate] source_langs/target_lang` | LanguageFilter |

## 测试

```bash
cargo test --lib parser::
```

覆盖：扫描器区域识别、清洗、各过滤检查、语言检测、协调器去重与
`verify`/`translate` 一致性。

## 已知限制与后续方向

1. whatlang 对极短文本（少于 3 个字母词）判别力弱，此类文本回退到
   脚本级启发式判断。
2. 模板字符串占位符区间（`region.placeholders`）尚未传递到 writer 替换层；
   翻译阶段的占位符保护由 `FormatGuard`（`${...}`/`%s`/`{name}`/`{:?}`）
   在 batch 层统一完成。
