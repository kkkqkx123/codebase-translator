# Config Module Design

## 概述

Config 模块负责配置管理，包括全局配置、项目配置、环境变量处理和配置哈希计算，为整个翻译系统提供灵活的配置驱动设计。

## 设计目的

1. **配置驱动**：通过配置文件而非代码定义翻译行为，提高灵活性
2. **层次化管理**：区分全局配置和项目配置，项目配置可覆盖日志等局部设置
3. **环境变量集成**：支持环境变量替换，增强 CI/CD 集成能力
4. **类型安全**：使用 Rust 类型系统确保配置的正确性

## 核心组件

### 1. GlobalConfig

**位置**：`src/config/global.rs`

**职责**：
- 全局翻译服务配置
- 默认与启用的翻译提供商
- 日志配置
- 全局速率限制配置

**关键字段**：
```rust
pub struct GlobalConfig {
    pub provider: ProviderType,        // 默认提供商（deeplx/llm/tencent）
    pub enabled_providers: Vec<String>, // 启用的提供商，非空时优先于项目 provider
    pub deeplx: DeepLXConfig,
    pub llm: LLMGlobalConfig,
    pub tencent: TencentConfig,
    pub logging: LoggingConfig,
    #[serde(rename = "rate_limits", alias = "limits")]
    pub limits: LimitConfig,           // 类型为 LimitConfig
}
```

**设计要点**：
- `enabled_providers` 为空时回退到项目配置的 `translate.provider`
- `[rate_limits]` 是推荐 section 名，旧配置 `[limits]` 仍兼容
- DeepLX/LLM/Tencent 配置中的敏感字段支持 `${VAR}` 环境变量

### 2. ProjectConfig

**位置**：`src/config/project.rs`

**职责**：
- 项目级翻译配置
- 文件过滤规则（include/exclude）
- 提取、缓存、写入、编码配置
- 文件大小限制与可选的日志覆盖

**关键字段**：
```rust
pub struct ProjectConfig {
    pub translate: TranslateConfig,
    pub include: IncludeConfig,
    pub exclude: ExcludeConfig,
    pub filter: FilterConfig,
    pub cache: CacheConfig,
    pub writer: WriterConfig,
    pub encoding: EncodingConfig,
    pub limits: LimitsConfig,
    pub extraction: ExtractionConfig,
    pub logging: Option<LoggingConfigPatch>,
}
```

**设计要点**：
- `translate.provider` 在 `enabled_providers` 为空时生效
- `exclude` 支持 glob 模式、`.gitignore` 以及额外 gitignore 模式
- `logging` 是字段级补丁（`LoggingConfigPatch`），只覆盖显式设置的字段
- `limits.max_file_size` 在读取文件前生效，默认 2 MiB

### 3. EnvLoader

**位置**：`src/config/env.rs`

**职责**：
- 加载 `.env` 文件
- 替换字符串中的环境变量占位符
- 支持嵌套结构与默认值

**关键函数**：
```rust
pub fn expand_env_vars(input: &str) -> String;
pub fn replace_env_vars_in_map(map: &mut HashMap<String, String>);
pub fn replace_env_vars_in_nested_map(map: &mut HashMap<String, serde_json::Value>);

impl EnvLoader {
    pub fn new(env_files: Vec<String>) -> Self;
    pub fn with_default() -> Self;
    pub fn load(&self) -> Result<()>;
    pub fn load_with_override(&self) -> Result<()>;
    pub fn find_env_files_in_directory(dir: &Path) -> Vec<String>;
    pub fn load_from_directory(dir: &Path) -> Result<()>;
}
```

**设计要点**：
- 占位符格式：`${VAR_NAME}`、`$VAR_NAME`、`${VAR_NAME:-default}`
- 裸 `$VAR` 仅匹配全大写变量名，避免误伤正则或字面量
- 变量未设置且无默认值时保留原始占位符
- 默认值语法在变量为空字符串时同样生效

### 4. ConfigLoader

**位置**：`src/config/loader.rs`

**职责**：
- 配置文件加载
- TOML 解析与字段级环境变量展开
- 配置验证与项目日志覆盖

**支持格式**：
- `.toml`：唯一支持的配置格式

**加载流程**（`load`）：
1. `load_global`：先加载 `.env`，再解析 TOML，随后展开环境变量并应用环境变量覆盖，最后校验
2. `load_project`：从目标路径向上最多搜索 5 层 `.translator.toml`，遇到 VCS 根目录停止
3. 若项目配置带有 `logging` 补丁，则应用到全局日志配置
4. 校验运行时实际生效的提供商（`validate_effective_providers`）

**全局配置搜索顺序**：
1. `TRANSLATOR_CONFIG_HOME` 指定目录（`translator.toml`，兼容 `config.toml`）
2. 当前工作目录（仅 `translator.toml`）
3. 用户配置目录 `~/.config/codebase-translate/`（兼容 `config.toml`）
4. 可执行文件所在目录

### 5. Config Hash

**位置**：`src/config/hash.rs`

**职责**：
- 计算配置哈希值，用于缓存失效判断
- 仅计算影响翻译结果的配置项

**关键设计**：
```rust
calculate_config_hash(&ProjectConfig) -> String
```

**设计要点**：
- 序列化为统一格式后使用 SHA-256 哈希
- 忽略日志、缓存等不影响翻译结果的配置
- 哈希变化后缓存条目视为失效

## 技术选型

### 配置格式
- **TOML**：人类可读、Rust 生态原生支持、适合嵌套结构

### 序列化库
- **Serde**：类型安全、零成本抽象、支持多种格式

### 环境变量
- **dotenvy**：支持 `.env` 文件加载
- **regex**：解析 `${VAR}` 与 `$VAR` 占位符

## 关键设计要点

### 1. 配置层次结构

```
Global Config (全局配置)
  ├── 默认/启用的翻译提供商
  ├── 提供商配置（DeepLX / LLM / Tencent）
  ├── 日志配置
  └── 速率限制配置（[rate_limits]）

Project Config (项目配置)
  ├── 翻译配置（源语言、目标语言、提供商）
  ├── 文件过滤（include/exclude）
  ├── 内容过滤（filter）
  ├── 提取配置（comments/doc_strings/...）
  ├── 缓存、写入、编码配置
  ├── 文件大小限制（limits）
  └── 可选日志覆盖（logging）
```

### 2. 配置合并策略

当前实现**没有** `ProjectConfig::merge`。真实合并只发生在日志配置上：

```rust
// src/config/loader.rs
if let Some(ref project_logging) = project.logging {
    project_logging.apply(&mut global.logging);
    global.apply_env_vars();                 // 环境变量优先级最高
    logger::validate_config(&global.logging)?;
}
```

提供商选择由 `translator::resolve_provider_names` 统一决定：
`enabled_providers` 非空时使用它，否则使用 `project.translate.provider`。

### 3. 环境变量处理

```toml
[deeplx]
api_url = "${DEEPLX_API_URL}"
api_key = "${DEEPLX_API_KEY}"
```

**设计原则**：
- 先完成 TOML 解析，再按字段展开，避免含引号/换行的值破坏语法
- 支持 `${VAR:-default}` 默认值
- 未解析的敏感值会在验证阶段被识别（例如 DeepLX 的未解析 api_key）

### 4. 配置验证

实际校验内容包括：
- 至少启用一个合法提供商
- `target_lang` 非空且不能为 `auto`
- include/exclude glob 可编译
- filter 正则表达式可编译
- 日志级别、输出目标、格式合法
- 缓存模式/格式合法
- LLM provider 的 `custom_user_prompt` 必须包含 `{text}`

### 5. 类型安全配置

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranslateConfig {
    #[serde(default)]
    pub source_langs: Vec<String>,          // 默认 ["auto"]
    pub target_lang: String,                // 默认 "en"
    #[serde(default)]
    pub provider: ProviderType,             // 默认 deeplx
    #[serde(default = "default_batch_size")]
    pub batch_size: usize,                  // 默认 50
    #[serde(default = "default_concurrency")]
    pub concurrency: usize,                 // 默认 5
}
```

**优势**：
- 编译时类型检查
- 默认值集中管理
- 语言代码在 `normalize()` 中统一转为小写

## 配置示例

### 全局配置 (`translator.toml`)

```toml
# 顶层字段：启用的翻译提供商
enabled_providers = ["deeplx", "llm", "tencent"]

[deeplx]
api_url = "${DEEPLX_API_URL:-http://localhost:1188}"
api_key = "${DEEPLX_API_KEY}"
proxy_url = "${DEEPLX_PROXY_URL}"
rate_limit = 10
max_retries = 3

[llm]
[llm.health_check]
enabled = true
failure_threshold = 3
interval = 30
timeout = 5

[[llm.providers]]
id = "openai"
name = "OpenAI"
base_url = "https://api.openai.com/v1"
api_keys = ["${OPENAI_API_KEY}"]
model = "gpt-4o-mini"
model_list = []
max_tokens = 4096
temperature = 0.3
timeout = 30
rate_limit = 10

[tencent]
secret_id = "${TENCENT_SECRET_ID}"
secret_key = "${TENCENT_SECRET_KEY}"
region = "ap-guangzhou"
project_id = 0
endpoint = "tmt.tencentcloudapi.com"
rate_limit = 5
max_retries = 3

[rate_limits]
rate_limit = 0          # 0 = 不设全局上限，按各 provider 配置
max_char_count = 0
split_max_chars = 1000

[logging]
level = "info"
output = "file"
format = "pretty"
file = ".translator/translator.log"
```

### 项目配置 (`.translator.toml`)

```toml
[translate]
source_langs = ["auto"]
target_lang = "en"
provider = "deeplx"
batch_size = 50
concurrency = 5

[include]
patterns = ["**/*.rs", "**/*.py"]

[exclude]
patterns = ["target/**", "**/*.min.js"]
respect_gitignore = true
follow_symlinks = false
gitignore_patterns = ["*.log", "*.tmp"]

[filter]
min_length = 0
max_length = 0
exclude_keywords = ["TODO", "FIXME"]
exclude_patterns = ["https?://[^\\s]+"]
include_patterns = []
extract_languages = []
allow_placeholders = true
detect_code_patterns = true

[cache]
enabled = true
mode = "local"
directory = ".translator"
format = "binary"

[writer]
preview_only = false
backup = true
backup_dir = ""
max_concurrent_writes = 10
preserve_formatting = true

[extraction]
comments = true
doc_strings = true
string_literals = false
markdown_text = true
html_tag_text = true
config_values = true
doc_format_text = true

[encoding]
detect_encodings = ["UTF-8", "GBK", "Big5", "Shift_JIS"]
min_confidence = 0.7
convert_to_utf8 = false

[limits]
max_file_size = 2097152   # 2 MiB；0 表示不限制
```

## 使用示例

```rust
use codebase_translate::config::{ConfigLoader, GlobalConfig, ProjectConfig};

// 加载全局配置（显式路径需为可被 std::path 解析的路径，不会自动展开 ~）
let global_config = ConfigLoader::new()
    .with_global_config("/home/me/.config/codebase-translate/translator.toml")
    .load_global()?;

// 加载项目配置（从目标路径向上发现）
let project_config = ConfigLoader::new()
    .with_project_search_root("./my-project")
    .load_project()?;

// 一次性加载并完成日志合并/提供商校验
let (global_config, project_config) = ConfigLoader::new()
    .with_project_search_root("./my-project")
    .load()?;

// 环境变量已自动替换
let api_key = &global_config.deeplx.api_key;
```

## 扩展性

1. **新的配置格式**：
   - 增加配置解析器（当前仅 TOML）
2. **配置验证增强**：
   - 更复杂的跨字段校验
   - 配置建议和警告
3. **配置热更新**：
   - 监控配置文件变化并重新加载
4. **配置管理工具**：
   - 配置生成器、校验工具、迁移工具