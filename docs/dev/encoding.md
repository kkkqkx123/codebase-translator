# Encoding Module Design

## 概述

Encoding 模块提供文件编码检测和转换功能，支持常见的多字节编码自动检测与 UTF-8 转换，确保翻译系统在统一的 UTF-8 文本环境下运行，并在写回时按配置恢复原始编码。

## 设计目的

1. **统一处理**：解析前尽可能把输入转换为 UTF-8 文本
2. **自动检测**：通过 BOM 与字节模式启发式减少用户配置
3. **BOM 处理**：识别并移除 UTF-8/UTF-16 BOM
4. **可恢复写回**：写回时可按原始编码重新编码（由 writer 负责）

## 核心组件

### 1. Detector

**位置**：`src/encoding/detector.rs`

**职责**：
- 检测文件的字符编码
- 提供置信度评分
- 支持 BOM 检测
- 支持多文件并行检测

**关键 API**：
```rust
pub struct Detector {
    config: DetectorConfig,
}

impl Detector {
    pub fn new(config: DetectorConfig) -> Self;
    pub fn default() -> Self;
    pub fn with_encodings(encodings: Vec<String>) -> Self;
    pub fn with_min_confidence(min_confidence: f64) -> Self;

    pub fn detect_file(&self, path: &Path) -> Result<EncodingResult>;
    pub fn detect_bytes(&self, data: &[u8]) -> Result<EncodingResult>;
    pub fn detect_files_parallel(
        &self,
        paths: &[PathBuf],
    ) -> Result<Vec<(PathBuf, EncodingResult)>>;
}
```

**检测流程**：
1. **空数据**：直接返回 UTF-8，置信度 1.0
2. **BOM 检测**：UTF-8 BOM (`EF BB BF`)、UTF-16LE (`FF FE`)、UTF-16BE (`FE FF`)
3. **纯 ASCII**：返回 UTF-8，置信度 1.0
4. **合法 UTF-8**：返回 UTF-8，置信度 0.90~0.95
5. **启发式检测**：按配置的候选编码做字节对合法性/密度评分，取最高分
6. **低置信度**：低于 `min_confidence` 时返回 `Error::LowConfidence`

**支持的编码**：
- UTF-8（含 BOM）
- UTF-16LE / UTF-16BE
- GBK / GB18030
- Big5
- Shift_JIS

> 当前实现**不支持** EUC-JP、ISO-8859-1/Latin-1，也不返回候选编码列表。

### 2. Encoder

**位置**：`src/encoding/encoder.rs`

**职责**：
- 编码转换
- BOM 移除
- 严格模式验证
- 从 UTF-8 编码回原始编码

**关键 API**：
```rust
pub struct Encoder {
    config: EncoderConfig,
}

impl Encoder {
    pub fn new(config: EncoderConfig) -> Self;
    pub fn default() -> Self;

    pub fn to_utf8(&self, data: &[u8], from_encoding: &str) -> Result<String>;
    pub fn from_utf8(&self, text: &str, to_encoding: &str) -> Result<Vec<u8>>;
    pub fn convert_file_to_utf8(&self, path: &Path, from_encoding: &str) -> Result<bool>;
}
```

`convert_file_to_utf8` 返回 `bool`，表示文件是否实际发生了改写（UTF-8 文件仅移除 BOM 时也可能改写）。

**转换流程**：
1. 解析编码名（空字符串视为 UTF-8）
2. UTF-8 路径：移除 BOM 后做 UTF-8 校验
3. 其他编码：通过 `encoding_rs` 解码
4. 严格模式：解码结果包含 `U+FFFD` 时返回 `Error::InvalidData`
5. 写回时由 writer 调用 `from_utf8` 恢复原编码

**关键设计要点**：
- 使用 `encoding_rs`（Firefox 的编码实现）
- 支持严格模式
- 自动 BOM 处理
- **不做换行符规范化**（换行符由 writer 的 `normalize_line_ending` 处理）

### 3. 配置

**DetectorConfig**（`src/encoding/types.rs`）：
```rust
pub struct DetectorConfig {
    pub detect_encodings: Vec<String>,  // 候选编码列表，默认 UTF-8/GBK/Big5/Shift_JIS
    pub min_confidence: f64,            // 最小置信度阈值，默认 0.7
}
```

**EncoderConfig**：
```rust
pub struct EncoderConfig {
    pub remove_bom: bool,   // 默认 true
    pub strict_mode: bool,  // 默认 false
}
```

### 4. 类型定义

**位置**：`src/encoding/types.rs`

```rust
pub struct EncodingResult {
    pub encoding: String,   // 编码名称（如 "UTF-8"、"GBK"）
    pub confidence: f64,    // 置信度 0.0-1.0
}

pub enum EncodingType {
    UTF8,
    UTF16LE,
    UTF16BE,
    GBK,
    Big5,
    ShiftJIS,
    GB18030,
}
```

`EncodingType` 提供 `from_str`、`as_str`、`to_encoding_rs` 与 `Display`。
`EncodingResult` 提供 `new` 与 `is_confident(threshold)`。

## 技术选型

### 编码检测
- **内置启发式检测**（无第三方编码检测库）
  - BOM 优先
  - UTF-8 合法性校验
  - GBK/GB18030、Big5、Shift_JIS 字节对模式评分
  - 轻量、无系统依赖

### 编码转换
- **encoding_rs**：Firefox 使用的编码实现
  - 广泛的编码支持
  - 高效的解码/编码

### 并行处理
- **Rayon**：仅用于多文件并行检测（`detect_files_parallel`）
  - 单文件内部**不**并行尝试多个编码

## 关键设计要点

### 1. 检测策略

**优先级顺序**：
1. **BOM 检测**（最高优先级，置信度 1.0）
   - UTF-8 BOM: `EF BB BF`
   - UTF-16LE BOM: `FF FE`
   - UTF-16BE BOM: `FE FF`
2. **ASCII / UTF-8 校验**
3. **启发式字节模式**
4. **低置信度即错误**：调用方需要显式处理 `Error::LowConfidence`

**示例**：
```rust
let result = detector.detect_file(Path::new("file.txt"))?;
println!("编码: {}, 置信度: {:.2}", result.encoding, result.confidence);
```

### 2. 转换保证

```rust
// GBK -> UTF-8
encoder.to_utf8(&gbk_bytes, "GBK")?;

// 自动 BOM 移除
encoder.to_utf8(&utf8_with_bom, "UTF-8")?;

// UTF-8 -> 原始编码
let bytes = encoder.from_utf8("你好", "GBK")?;

// 严格模式
let strict_encoder = Encoder::new(EncoderConfig {
    remove_bom: true,
    strict_mode: true,
});
```

**错误类型**（`src/encoding/error.rs`）：
```rust
pub enum Error {
    Io(std::io::Error),
    DetectionFailed(String),
    LowConfidence { encoding: String, confidence: f64, threshold: f64 },
    ConversionFailed { from_encoding: String, to_encoding: String, message: String },
    UnsupportedEncoding(String),
    InvalidBOM(String),
    InvalidUtf8(std::string::FromUtf8Error),
    FileNotFound(String),
    InvalidData(String),
}
```

### 3. 性能优化

- 多文件检测使用 Rayon 并行
- 单文件检测为 O(n) 字节扫描
- 转换依赖 `encoding_rs` 的高效实现

### 4. BOM 处理

**检测 BOM**：
```rust
fn detect_bom(data: &[u8]) -> Option<String> {
    if data.len() >= 3 && data[0..3] == [0xEF, 0xBB, 0xBF] {
        return Some("UTF-8".to_string());
    }
    if data.len() >= 2 && data[0..2] == [0xFF, 0xFE] {
        return Some("UTF-16LE".to_string());
    }
    if data.len() >= 2 && data[0..2] == [0xFE, 0xFF] {
        return Some("UTF-16BE".to_string());
    }
    None
}
```

**移除 BOM**：
```rust
fn remove_bom(data: &[u8]) -> Vec<u8> {
    if data.starts_with(&[0xEF, 0xBB, 0xBF]) {
        data[3..].to_vec()
    } else if data.starts_with(&[0xFF, 0xFE]) || data.starts_with(&[0xFE, 0xFF]) {
        data[2..].to_vec()
    } else {
        data.to_vec()
    }
}
```

### 5. 换行符处理（不在本模块）

编码模块只负责字符集转换。换行符规范化/恢复由 `src/writer/file.rs` 的
`detect_line_ending` 与 `normalize_line_ending` 完成，避免编码层改变文件结构。

## 使用示例

### 基本使用

```rust
use std::path::Path;
use codebase_translate::encoding::{Detector, Encoder};

let detector = Detector::default();
let result = detector.detect_file(Path::new("test.txt"))?;

println!("编码: {}", result.encoding);
println!("置信度: {:.2}", result.confidence);

let encoder = Encoder::default();
encoder.convert_file_to_utf8(Path::new("test.txt"), &result.encoding)?;
```

### 高级使用

```rust
use codebase_translate::encoding::{Detector, Encoder, DetectorConfig, EncoderConfig};

let detector = Detector::new(DetectorConfig {
    detect_encodings: vec!["UTF-8".to_string(), "GBK".to_string()],
    min_confidence: 0.7,
});

let encoder = Encoder::new(EncoderConfig {
    remove_bom: true,
    strict_mode: true,
});
```

### 批量处理

```rust
let detector = Detector::default();
let results = detector.detect_files_parallel(&file_paths)?;

let encoder = Encoder::default();
for (path, result) in results {
    encoder.convert_file_to_utf8(&path, &result.encoding)?;
}
```

## 性能考量

1. **检测速度**：
   - BOM 检测：O(1)
   - ASCII/UTF-8 校验：O(n)
   - 启发式检测：O(n × 候选编码数)
2. **转换速度**：
   - `encoding_rs` 高效解码/编码
3. **内存使用**：
   - 整文件读入内存；超大文件由工作流的 `limits.max_file_size` 提前跳过

## 扩展性

1. **新的编码支持**：
   - 在 `EncodingType` 增加变体
   - 实现对应检测与 `to_encoding_rs` 映射
2. **高级检测**：
   - 基于文件扩展名的先验
   - 用户自定义检测规则
3. **增强验证**：
   - 混合编码检测
   - 语法/声明校验
4. **缓存机制**：
   - 检测结果缓存