# Writer Module Design

## 概述

Writer 模块负责将翻译结果写回文件，支持原子写入、备份创建、预览模式和并发写入，并在写回时处理编码与换行符，确保文件写入的安全性和可靠性。

## 设计目的

1. **原子写入**：临时文件 + 重命名，避免写入过程中损坏原文件
2. **备份机制**：写回前自动创建备份，降低误翻译造成的损失
3. **预览模式**：不修改文件即可查看翻译差异
4. **并发写入**：支持多文件并发写回，并限制并发与超时

## 核心组件

### 1. TranslationApplier

**位置**：`src/writer/core.rs`

**职责**：
- 将翻译结果应用到文件内容
- 组合多行与单行替换

**关键 API**：
```rust
pub struct TranslationApplier;

impl TranslationApplier {
    pub fn apply_translations(
        content: &str,
        units: &[TranslationUnit],
    ) -> Result<String>;
}
```

**应用流程**：
1. 检测原始换行符（`detect_line_ending`）
2. 统一为 LF 后处理
3. 多行单元交给 `MultilineApplier::apply`（基于 `raw_match` 与 `translated`）
4. 单行单元逐行交给 `LineApplier::apply`
5. 恢复原始换行符（`normalize_line_ending`）

**关键设计要点**：
- 使用 `TranslationUnit.translated: Option<String>`，不存在 `translation` 字段
- 优先使用 `raw_match` 做整段替换，保留引号、注释前缀等格式
- 多行替换按起始偏移**逆序**应用，避免偏移漂移
- 单行替换按字符位置排序后一次性重建行内容

### 2. FileWriter

**位置**：`src/writer/file.rs`

**职责**：
- 异步文件写入
- 原子写入保证
- 备份创建
- 预览模式
- 写回时恢复原始编码

**关键结构**：
```rust
pub struct FileWriter {
    config: Arc<RwLock<WriterConfig>>,
    project_path: Option<PathBuf>,
}

pub struct WriterConfig {
    pub preview_only: bool,
    pub backup: bool,
    pub backup_dir: Option<PathBuf>,
    pub max_concurrent_writes: usize,
    pub preserve_formatting: bool,
    pub strict_encoding: bool,
}
```

**默认值**：
```rust
WriterConfig {
    preview_only: false,
    backup: true,
    backup_dir: None,
    max_concurrent_writes: 10,
    preserve_formatting: true,
    strict_encoding: false,
}
```

**关键 API**：
```rust
impl FileWriter {
    pub fn new(config: WriterConfig) -> Self;
    pub fn with_project_path(config: WriterConfig, project_path: PathBuf) -> Self;

    pub async fn write(&self, file: &File, units: &[TranslationUnit]) -> Result<()>;

    pub async fn set_preview_only_mode(&self, preview_only: bool);
    pub async fn set_backup_mode(&self, backup: bool);
    pub async fn config(&self) -> Result<WriterConfig>;
}
```

**写入流程**：
1. 读取 `File.content`（调用方已完成编码转换）
2. 在 `spawn_blocking` 中应用翻译，避免阻塞 Runtime
3. `preview_only` 时打印 diff 并返回，不写盘
4. 若内容无变化则跳过写盘
5. 按需创建备份
6. 生成同目录临时文件 `file.tmp.{随机数}`
7. 写入字节（按 `file.encoding` 重新编码）
8. 复制原文件权限到临时文件
9. `rename` 覆盖原文件
10. 整个过程有 30 秒超时

**编码处理**：
- `file.encoding` 为空或为 UTF-8 时直接写 UTF-8 字节
- 否则调用 `Encoder::from_utf8` 转回原始编码

### 3. ConcurrentWriter

**位置**：`src/writer/concurrent.rs`

**职责**：
- 并发文件写入
- 并发上限与单文件超时
- 结果聚合与统计

**关键结构**：
```rust
pub struct ConcurrentWriter {
    config: WriterConfig,
    max_concurrent: usize,
    project_path: Option<PathBuf>,
}

pub struct WriteResult {
    pub path: PathBuf,
    pub success: bool,
    pub error: Option<String>,
    pub units_written: usize,
}
```

**关键 API**：
```rust
impl ConcurrentWriter {
    pub fn new(config: WriterConfig, max_concurrent: usize) -> Self;
    pub fn with_project_path(
        config: WriterConfig,
        max_concurrent: usize,
        project_path: PathBuf,
    ) -> Self;

    pub async fn write_files(
        &self,
        files: Vec<(File, Vec<TranslationUnit>)>,
    ) -> Vec<WriteResult>;

    pub fn max_concurrent(&self) -> usize;
    pub fn set_max_concurrent(&mut self, max: usize);
}
```

另有 `ConcurrentWriteStats::from_results(&[WriteResult])` 计算成功数/成功率。

**并发控制**：
- `Semaphore::new(max_concurrent)`
- `JoinSet` 管理任务
- 单文件 60 秒超时
- 失败不会中断其他文件，统一在 `WriteResult` 中返回

### 4. 格式保护工具

**位置**：`src/writer/format/`

**职责**：
- `format/prefix.rs`：识别并重建注释前缀（`//`、`///`、`//!`、`/*`、`*`、`#`）
- `format/replacement.rs`：在 `raw_match` 中定位提取文本并替换，处理块注释、引号与字节/字符偏移

**关键 API**：
```rust
pub fn extract_comment_prefix(line: &str) -> String;

pub enum CommentPrefix {
    Line, Doc, ModuleDoc, Block, BlockDoc, Star, Hash, None,
}

impl CommentPrefix {
    pub fn detect(line: &str) -> (Self, String);
    pub fn is_block_marker(&self) -> bool;
    pub fn is_doc_comment(&self) -> bool;
}

pub fn replace_in_raw_match(raw_match: &str, extracted: &str, translated: &str) -> String;
pub fn byte_to_char_pos(s: &str, byte_pos: usize) -> usize;
```

**注意**：占位符/格式字符串保护（printf、Python、Rust、模板字符串）由
`src/parser/scanner/placeholder.rs` 的 `PlaceholderProtector` / `FormatProtector`
在解析阶段完成；writer 阶段只负责带格式替换。

### 5. LineApplier

**位置**：`src/writer/applier/line.rs`

**职责**：
- 单行翻译应用
- 精确的字符位置替换

**关键 API**：
```rust
pub struct LineApplier;

impl LineApplier {
    pub fn apply(line: &str, units: &[&TranslationUnit]) -> String;
}
```

**处理逻辑**：
- 过滤 `should_translate=false` 与缺少 `translated` 的单元
- 优先按 `raw_match` 与 `start_pos` 计算字符位置
- 回退到唯一匹配 `raw_match` / `content`
- 按起始位置排序后一次性重建行，避免多次 `replace_range` 的偏移问题

### 6. MultilineApplier

**位置**：`src/writer/applier/multiline.rs`

**职责**：
- 多行翻译应用
- 块注释/多行字符串处理

**关键 API**：
```rust
pub struct MultilineApplier;

impl MultilineApplier {
    pub fn apply(content: &str, units: &[&TranslationUnit]) -> String;
    pub fn format_translation(raw_match: &str, translated: &str, ...) -> String;
}
```

**处理逻辑**：
- 只处理同时具备 `raw_match` 与 `translated` 的单元
- 用偏移定位原文，按起始偏移**降序**应用替换
- 根据注释前缀重建每行格式（例如保留 ` * `）

## 技术选型

### 异步 I/O
- **Tokio fs**：异步读写、重命名、权限复制
- **spawn_blocking**：CPU 密集的文本应用

### 原子操作
- **临时文件 + 重命名**：同目录临时文件，`rename` 覆盖目标
- **权限保留**：写盘前复制原文件权限

### 并发控制
- **Tokio Semaphore**：并发上限
- **JoinSet**：任务管理与结果收集
- **Arc<RwLock<WriterConfig>>**：运行时切换预览/备份模式

### 唯一性
- **rand**：临时文件随机后缀
- **chrono**：备份文件名时间戳

## 关键设计要点

### 1. 原子写入

```rust
let temp_path = file_path.with_extension(format!("tmp.{}", rand::random::<u64>()));

tokio::fs::write(&temp_path, output_bytes).await
    .map_err(|e| {
        // 失败时清理临时文件
        TranslateError::Io(format!("Failed to write temporary file: {e}"))
    })?;

self.preserve_metadata(file_path, &temp_path).await?;
tokio::fs::rename(&temp_path, file_path).await?;
```

**优势**：
- 写入失败不影响原文件
- 重命名保证替换的原子性
- 保留原文件权限

### 2. 备份策略

```rust
let timestamp = chrono::Utc::now().format("%Y%m%d_%H%M%S");
let ext = file_path.extension().and_then(|e| e.to_str()).unwrap_or("");
let base = file_path.file_stem().and_then(|s| s.to_str()).unwrap_or("backup");

// 备份路径
// 1. 配置了 backup_dir：backup_dir/<相对目录>/{base}_{timestamp}.bak.{ext}
// 2. 未配置但提供 project_path：project/.translator/backups/<相对目录>/{base}_{timestamp}.bak.{ext}
// 3. 都没有：与原文件同目录
```

**备份命名**：`{stem}_{YYYYMMDD_HHMMSS}.bak.{ext}`

**失败策略**：备份失败只记录警告，不阻止写回（与原实现一致）。

### 3. 换行符处理

```rust
pub fn detect_line_ending(content: &str) -> &str {
    if content.contains("\r\n") { "\r\n" } else { "\n" }
}

pub fn normalize_line_ending(content: &str, line_ending: &str) -> String {
    if line_ending == "\r\n" {
        content.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        content.replace("\r\n", "\n")
    }
}
```

**说明**：
- 只区分 CRLF 与 LF，**不单独处理 CR**
- `preserve_formatting=false` 时不做换行恢复

### 4. 字节偏移处理

翻译单元的位置信息同时包含字节偏移（`Position.offset`）与行列号。
`LineApplier` 在 `raw_match` 场景下优先使用字节位置，再转换为字符位置：

```rust
let (start_char, end_char) = Self::calculate_char_positions(line, unit);
```

**关键要点**：
- 字符串切片必须落在 UTF-8 字符边界
- 同一行存在重复文本时优先使用偏移，避免替换错位置
- 无法定位时跳过该单元，而不是错误替换

### 5. 并发写入

```rust
let semaphore = Arc::new(Semaphore::new(self.max_concurrent));
let mut join_set = JoinSet::new();

for (file, units) in files {
    let permit = semaphore.clone().acquire_owned().await.unwrap();
    join_set.spawn(async move {
        let _permit = permit;
        let writer = FileWriter::new(config);
        match tokio::time::timeout(FILE_WRITE_TIMEOUT, writer.write(&file, &units)).await {
            Ok(Ok(())) => WriteResult { success: true, .. },
            Ok(Err(e)) => WriteResult { success: false, error: Some(e.to_string()), .. },
            Err(_) => WriteResult { success: false, error: Some("timeout".into()), .. },
        }
    });
}
```

**并发控制**：
- 信号量限制并发数
- 单文件独立超时
- 结果聚合，不因单文件失败中断批次

## 使用示例

### 基本写入

```rust
use std::path::PathBuf;
use codebase_translate::writer::{FileWriter, WriterConfig};

let config = WriterConfig {
    preview_only: false,
    backup: true,
    backup_dir: Some(PathBuf::from(".translator/backups")),
    max_concurrent_writes: 10,
    preserve_formatting: true,
    strict_encoding: false,
};

let writer = FileWriter::with_project_path(config, PathBuf::from("/workspace/my-project"));
writer.write(&file, &units).await?;
```

### 预览模式

```rust
let config = WriterConfig {
    preview_only: true,
    ..WriterConfig::default()
};

let writer = FileWriter::new(config);
writer.write(&file, &units).await?;  // 打印 diff，不写入
```

### 并发写入

```rust
use codebase_translate::writer::ConcurrentWriter;

let writer = ConcurrentWriter::new(WriterConfig::default(), 4);

let results = writer.write_files(vec![
    (file1, units1),
    (file2, units2),
    (file3, units3),
]).await;

for result in results {
    println!("{:?}: success={}", result.path, result.success);
}
```

### 应用翻译

```rust
use codebase_translate::writer::TranslationApplier;

let content = "fn main() {\n    // 这是注释\n    println!(\"Hello\");\n}";
let translated = TranslationApplier::apply_translations(content, &units)?;
```

## 性能考量

1. **原子写入**：
   - 同目录临时文件避免跨文件系统重命名
   - 仅在内容变化时写盘
2. **并发优化**：
   - 信号量控制并发
   - `JoinSet` 汇总结果
   - 单文件超时防止卡死
3. **内存效率**：
   - 内容在 `spawn_blocking` 中处理
   - 应用器按需构建替换列表
4. **I/O 优化**：
   - 备份/写入均为异步 I/O
   - 写回使用一次 `write` + 一次 `rename`

## 扩展性

1. **新的写入策略**：增量写入、差异写入、压缩写入
2. **高级备份**：版本控制、增量备份、远程备份
3. **格式保护**：语法高亮、代码格式化、Lint 检查
4. **集成第三方**：Git、IDE、CI/CD