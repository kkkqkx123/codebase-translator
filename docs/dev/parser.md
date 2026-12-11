# Parser Module Design

## 概述

Parser 模块负责从源文件中提取可翻译内容，使用字符级扫描技术替代 tree-sitter，支持多种语言、文档型格式和自定义提取模式，提供精确的文本区域定位。

## 设计目的

1. **精确提取**：准确识别注释、文档注释、字符串字面量和文档型文本
2. **语言支持**：支持多种编程语言的特定语法结构
3. **自定义模式**：支持正则表达式和状态机自定义提取规则
4. **文本保护**：保护格式字符串和占位符不被破坏

## 核心组件

### 1. TextScanner

**位置**：`src/parser/scanner/character_scanner.rs`

**职责**：
- 字符级文本扫描
- 识别不同类型的文本区域
- 应用语言特定的注释/字符串配置

**关键设计**：
```rust
pub struct TextScanner {
    config: ScannerConfig,
    lang_config: ScannerLanguageConfig,
}
```

**主要 API**：
- `new(language, config)` / `from_extension(ext, config)`
- `scan(content) -> Vec<TextRegion>`
- `language() -> &ScannerLanguageConfig` / `config() -> &ScannerConfig`

**文本区域类型**（`src/parser/scanner/region.rs`）：
```rust
pub enum TextRegionType {
    LineComment,          // // ...
    BlockComment,         // /* ... */
    DocComment,           // /** ... */ 或 /// ...
    SingleQuotedString,   // '...'
    DoubleQuotedString,   // "..."
    TemplateString,       // `...`
    RawString,            // r#"..."#, r"..."
    MultiLineString,      // """...""" / '''...'''
    Text,                 // 格式提取器产生的自由文本（Markdown/HTML/配置值等）
}
```

### 2. 文档型格式提取器

**位置**：`src/parser/scanner/format.rs` 及 `format/` 子模块

**职责**：
- 补足通用字符扫描器无法识别的无分隔符正文
- 输出与字符扫描器一致的 `TextRegion`，复用后续过滤/翻译/写回链路

**分派规则**（`FormatExtractor::for_extension`）：
- `md` / `markdown` → Markdown 正文；标题、引用、列表结构前缀保留在 `TextRegion.prefix`，受 `extraction.markdown_text` 控制
- `html` / `htm` / `xml` / `svg` → 标签间文本，跳过 `script/style/pre/code/textarea`，受 `extraction.html_tag_text` 控制
- `yaml` / `yml` / `toml` / `ini` / `conf` / `properties` / `.env` → 配置值；YAML 块标量按行提取，受 `extraction.config_values` 控制
- `rst` / `adoc` / `asciidoc` / `srt` / `vtt` → reStructuredText/AsciiDoc/字幕正文，受 `extraction.doc_format_text` 控制
- `json` / `jsonc` / `json5` → 字符串**值**（键跳过），受 `extraction.string_literals` 控制
- Markdown/HTML 注释受 `extraction.comments` 控制

**设计要点**：
- 使用枚举 `FormatExtractor` 做静态分派，避免 `dyn`
- 每个提取器只负责定位区域，过滤规则仍由 `ContentFilter` 统一执行

### 3. ParserCoordinator

**位置**：`src/parser/coordinator.rs`

**职责**：
- 协调内置扫描器、自定义正则模式和状态机模式
- 合并、去重并排序翻译单元

**关键字段**：
```rust
pub struct ParserCoordinator {
    custom_pattern_matchers: Vec<CustomPatternMatcher>,
    extension_to_custom_patterns: HashMap<String, Vec<usize>>,
    state_machine_matchers: Vec<StateMachineMatcher>,
    extension_to_matchers: HashMap<String, Vec<usize>>,
    filter: Arc<ContentFilter>,
    scanner_config: ScannerConfig,
    format_config: FormatExtractionConfig,
}
```

**主要 API**：
- `with_defaults(config)` / `from_project_config(config, project_config)`
- `from_project_and_translator_config(...)`
- `with_parser_config(config)` / `for_verification(project_config)`
- `parse_file(&File) -> Result<Vec<TranslationUnit>>`
- `parse_files_parallel(...)` / `can_parse(filename)` / `supported_extensions()`

**解析流程**：
1. 按扩展名选择 `TextScanner` 或 `FormatExtractor`
2. 应用匹配当前扩展名的自定义正则模式
3. 应用匹配当前扩展名的状态机模式
4. 所有候选文本通过 `ContentFilter::should_translate`
5. 自定义模式/状态机结果优先于内置扫描结果，按区间去重
6. 按起始字节偏移排序

### 4. ContentFilter

**位置**：`src/parser/filtering/`

`ContentFilter` 是 `CompositeFilter` 的公开别名，按复杂度分层执行：

```rust
pub trait Filter: Send + Sync {
    fn should_translate(&self, text: &str) -> bool;
    fn name(&self) -> &str;
}

pub struct CompositeFilter {
    length: LengthFilter,
    language: LanguageFilter,
    pattern: PatternFilter,
    content: ContentFilter,      // checks::content::ContentFilter
    language_only: Option<LanguageOnlyFilter>,
}
```

**过滤顺序**：
1. `LengthFilter`：空文本、最大长度
2. `LanguageFilter`：源语言/目标语言匹配
3. `PatternFilter`：关键词、排除/包含正则、占位符、代码模式
4. `ContentFilter`：纯符号文本等深度检查

**language-only 模式**：
当 `filter.extract_languages` 非空时启用 `LanguageOnlyFilter`：
- 只保留包含指定语言字符的文本
- 跳过关键词/模式过滤
- 仍执行长度闸门和格式保护（URL/占位符）

### 5. LanguageDetector

**位置**：`src/parser/filtering/checks/language/`

**关键类型**：
```rust
pub enum Script {
    Unknown,
    Latin,
    Cjk,
    Arabic,
    Hebrew,
    Greek,
    Cyrillic,
}

pub struct LanguageInfo {
    pub script: Script,
    pub langs: Vec<String>,
    pub has_chars: bool,
    pub confidence: f64,
}
```

**检测策略**：
1. `QuickDetector`：基于字符范围的快速判断
2. `SampledDetector`：基于采样字符频率
3. `LanguageDetector`：完整检测，支持按语言代码/脚本限制
   - `detect(text) -> LanguageInfo`
   - `should_translate(text, source_langs, target_lang) -> bool`

### 6. TranslationReplacer

**位置**：`src/parser/scanner/replacer.rs`

**职责**：
- 基于字节偏移应用翻译
- 合并/校验翻译区域
- 生成内容差异

**关键 API**：
```rust
pub struct TranslationReplacer;

impl TranslationReplacer {
    pub fn apply(content: &str, regions: &[TranslatedRegion]) -> String;
    pub fn apply_single(content: &str, region: &TranslatedRegion) -> String;
    pub fn validate_regions(regions: &[TranslatedRegion]) -> Result<(), String>;
    pub fn merge_regions(regions: Vec<TranslatedRegion>) -> Vec<TranslatedRegion>;
    pub fn calculate_offset_change(original_len: usize, translated_len: usize) -> isize;
    pub fn adjust_offsets(regions: &mut [TranslatedRegion], position: usize, delta: isize);
}
```

另有 `ContentDiff` / `Change` 用于生成统一 diff。

### 7. PlaceholderProtector

**位置**：`src/parser/scanner/placeholder.rs`

**职责**：
- 保护格式字符串中的占位符
- 翻译后恢复并校验占位符完整性

**关键 API**：
```rust
pub struct PlaceholderProtector {
    prefix: String,
    suffix: String,
}

impl PlaceholderProtector {
    pub fn new() -> Self;
    pub fn with_markers(prefix: impl Into<String>, suffix: impl Into<String>) -> Self;
    pub fn prepare_for_translation(&self, region: &TextRegion, content: &str) -> String;
    pub fn restore_placeholders(&self, translated: &str, region: &TextRegion) -> String;
    pub fn contains_markers(&self, text: &str) -> bool;
    pub fn validate_placeholders(&self, original: &str, translated: &str) -> (bool, Vec<String>);
    pub fn extract_markers(&self, text: &str) -> Vec<(usize, usize, usize)>;
}
```

同文件还提供 `FormatProtector`，分别保护/恢复：
- printf 风格：`%s`、`%d`、`%1$s`
- Python 风格：`{}`、`{name}`、`{0}`
- Rust 风格：`{}`、`{name}`、`{:?}`
- 模板字符串：`${name}`

**保护策略**：
- 用带前后缀的临时标记替换占位符
- 翻译后恢复原始占位符
- 通过 `validate_placeholders` 检查数量/内容是否一致

## 技术选型

### 扫描技术
- **字符级扫描**：O(n) 单次遍历，精确的字节偏移，不需要重构格式

### 语言检测
- **内置字符/脚本检测**：按 Unicode 范围识别 CJK、阿拉伯、西里尔等脚本

### 正则表达式
- **regex**：高性能、Unicode 支持，用于自定义模式

### 状态机
- **自定义状态机**：`StateMachineMatcher` / `StateMachineBuilder`
  - 多步骤匹配
  - 状态追踪
  - 从 `ExtractionConfig.state_machine_patterns` 构建

## 关键设计要点

### 1. 语言特定配置

```rust
pub struct ScannerLanguageConfig {
    pub line_comment_prefixes: Vec<&'static str>,
    pub block_comment_delimiters: Vec<(&'static str, &'static str)>,
    pub doc_comment_prefixes: Vec<&'static str>,
    pub string_quotes: Vec<char>,
    pub template_quote: Option<char>,
    pub raw_string_prefixes: Vec<&'static str>,
    pub multiline_delimiters: Vec<&'static str>,
    pub name: &'static str,
    pub extensions: Vec<&'static str>,
}
```

**示例配置**：
```rust
// Rust
ScannerLanguageConfig {
    line_comment_prefixes: vec!["//"],
    block_comment_delimiters: vec![("/*", "*/")],
    doc_comment_prefixes: vec!["///", "//!"],
    string_quotes: vec!['"'],
    template_quote: None,
    raw_string_prefixes: vec!["r", "r#", "r##"],
    multiline_delimiters: vec![],
    name: "rust",
    extensions: vec!["rs"],
}

// Python
ScannerLanguageConfig {
    line_comment_prefixes: vec!["#"],
    block_comment_delimiters: vec![],
    doc_comment_prefixes: vec![],
    string_quotes: vec!['"', '\''],
    template_quote: None,
    raw_string_prefixes: vec!["r", "R", "b", "f"],
    multiline_delimiters: vec!["\"\"\"", "'''"],
    name: "python",
    extensions: vec!["py"],
}
```

### 2. 文本区域表示

```rust
pub struct TextRegion {
    pub region_type: TextRegionType,
    pub content_start: usize,   // 内容起始字节偏移（不含前缀）
    pub content_end: usize,     // 内容结束字节偏移（不含后缀）
    pub full_start: usize,      // 完整区域起始字节偏移（含前缀）
    pub full_end: usize,        // 完整区域结束字节偏移（含后缀）
    pub prefix: String,         // 例如 "// "、"/* "、"\""
    pub suffix: String,         // 例如 " */"、"\""
    pub placeholders: Vec<PlaceholderSpan>,
}
```

**关键设计**：
- 使用字节偏移而非字符偏移
- 支持多字节字符（如 UTF-8 中文）
- 通过 `extract_content` / `extract_full` 从源文本切片
- 保留位置信息用于错误报告和写回

### 3. 自定义提取模式

**正则模式**从 `CustomRegexPattern` 构建：
```rust
let matcher = CustomPatternMatcher::from_config(&CustomRegexPattern {
    name: "error_message".to_string(),
    file_extensions: vec!["rs".to_string()],
    category: StringLiteralCategory::ErrorHandling,
    regex: r#"panic!\("([^"]+)"\)"#.to_string(),
    group: 1,
})?;
```

**状态机模式**可从配置构建，也可使用 builder：
```rust
let matcher = StateMachineBuilder::new()
    .name("log_message")
    .initial_state("start")
    .state_with_capture("start", r#"println!\("#, 0)
    .transition("content")
    .state_with_capture("content", r#"([^)]+)"#, 1)
    .accepting_state("content")
    .build()?;
```

> `PatternType` 只有 `Builtin`、`CustomRegex`、`StateMachine`，不存在
> `ErrorMessage`、`LogMessage` 等分类变体。

### 4. 语言验证

语言验证由 `LanguageFilter` / `LanguageOnlyFilter` 完成，不再通过
`contains_target_language` 手写分支：

```rust
// 普通模式：要求文本包含源语言字符且不已经是目标语言
filter.should_translate(text);

// language-only 模式：只保留指定语言的文本
let filter = LanguageOnlyFilter::new(vec!["ZH".to_string(), "JA".to_string()]);
```

### 5. 内容过滤

```rust
pub fn should_translate_with_options(&self, text: &str, check_code_patterns: bool) -> bool {
    if let Some(ref lang_filter) = self.language_only {
        if !self.length.should_translate(text) {
            return false;
        }
        return lang_filter.should_translate(text);
    }

    if !self.length.should_translate(text) { return false; }
    if !self.language.should_translate(text) { return false; }
    if !self.pattern.should_translate_with_options(text, check_code_patterns) { return false; }
    if !self.content.should_translate(text) { return false; }
    true
}
```

**注意**：`filter.allow_placeholders` 控制是否允许文本包含占位符，而不是简单地
“发现占位符就丢弃”；真正的占位符保护在解析/写回阶段完成。

## 使用示例

### 基本使用

```rust
use std::path::PathBuf;
use codebase_translate::core::models::File;
use codebase_translate::parser::{ParserConfig, ParserCoordinator};

let coordinator = ParserCoordinator::with_defaults(ParserConfig {
    extract_comments: true,
    extract_docstrings: true,
    extract_strings: false,
    min_content_length: 0,
    max_content_length: 100000,
    trim_content: true,
})?;

let file = File::new(
    PathBuf::from("test.rs"),
    "fn main() {\n    // 这是注释\n    println!(\"Hello\");\n}",
    "utf-8",
);

let units = coordinator.parse_file(&file)?;
```

### 自定义过滤

```rust
use codebase_translate::parser::filtering::{from_project_config, FilterConfig};

let filter_config = FilterConfig {
    min_length: 3,
    max_length: 10000,
    exclude_patterns: vec![r#"TODO|FIXME|XXX"#.to_string()],
    include_patterns: vec![],
    placeholder_patterns: vec![],
    code_patterns: vec![r#"https?://[^\s]+"#.to_string()],
    ..Default::default()
};
```

> 工程内更常用 `from_project_config(&project_config.filter, &project_config.translate)`，
> 这样能同时应用 `extract_languages` 等字段。

### 自定义提取模式

```rust
use codebase_translate::config::project::CustomRegexPattern;
use codebase_translate::parser::regex::CustomPatternMatcher;

let matcher = CustomPatternMatcher::from_config(&CustomRegexPattern {
    name: "error_message".to_string(),
    file_extensions: vec!["rust".to_string()],
    category: Default::default(),
    regex: r#"error!\("([^"]+)"\)"#.to_string(),
    group: 1,
})?;
```

## 性能考量

1. **扫描性能**：
   - 单次线性遍历 O(n)
   - 最小化正则表达式使用
   - 格式提取器按扩展名分派，避免全量尝试
2. **内存效率**：
   - 区域只保存偏移与前缀/后缀，不复制整段文本
   - 按需提取内容
3. **并行处理**：
   - `parse_files_parallel` 文件级并行
   - 每个任务使用独立 `File`，解析器内部无跨文件共享可变状态

## 扩展性

1. **新的语言支持**：
   - 增加 `ScannerLanguageConfig` 构造函数
   - 注册扩展名
2. **新的提取规则**：
   - 正则表达式模式
   - 状态机模式
3. **高级过滤**：
   - 语义过滤
   - 上下文感知
4. **性能优化**：
   - 缓存扫描结果
   - 增量扫描