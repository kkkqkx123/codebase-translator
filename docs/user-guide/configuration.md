# 配置指南

Codebase Translate 使用两个配置文件：全局配置文件和项目配置文件。

## 配置文件位置

### 全局配置文件 (translator.toml)

全局配置文件存储 API 密钥和翻译器提供者设置。规范文件名为 `translator.toml`。按以下优先级搜索：

1. `--global-config` 命令行选项指定的**文件路径**
2. `TRANSLATOR_CONFIG_HOME` 环境变量指定的目录（`translator.toml`，兼容旧名 `config.toml`）
3. 当前工作目录（仅 `translator.toml`，不会读取其他工具的 `config.toml`）
4. 用户配置目录（`translator.toml`，兼容旧名 `config.toml`）：
   - Linux/Mac: `~/.config/codebase-translate/`
   - Windows: `%APPDATA%/codebase-translate/`
5. 可执行文件所在目录（`translator.toml`）

### 项目配置文件 (.translator.toml)

项目配置文件存储项目特定的翻译设置，应放置在要翻译的代码库根目录。

执行 `translate <path>`、`detect <path>`、`verify <path>` 时，以目标路径为起点向上查找 `.translator.toml`，最多 5 层，并在遇到 `.git`/`.hg`/`.svn` 仓库根时停止；显式 `--config <file>` 优先。

## 配置文件结构

### 全局配置文件 (translator.toml)

```toml
# 启用的翻译器列表
enabled_providers = ["deeplx", "llm", "tencent"]

# DeepLX 配置
[deeplx]
api_url = "${DEEPLX_API_URL}"
api_key = "${DEEPLX_API_KEY}"
proxy_url = "${DEEPLX_PROXY_URL}"
rate_limit = 10
max_retries = 3

# LLM 配置
[llm.health_check]
enabled = true
interval = 30
timeout = 5
failure_threshold = 3
recovery_interval = 60

[[llm.providers]]
id = "silicon"
name = "Siliconflow"
model_list = ["tencent/Hunyuan-MT-7B", "THUDM/GLM-4-9B-0414"]
max_tokens = 8192
temperature = 0.3
base_url = "https://api.siliconflow.cn/v1"
api_keys = ["${SILCON_API_KEY}"]
rate_limit = 40

# 腾讯云配置
[tencent]
secret_id = "${TENCENT_SECRET_ID}"
secret_key = "${TENCENT_SECRET_KEY}"
region = "ap-guangzhou"
rate_limit = 5
max_retries = 3

# 日志配置
[logging]
level = "info"
format = "pretty"
output = "file"
file = ".translator/translator.log"
```

### 项目配置文件 (.translator.toml)

```toml
# 翻译语言配置
[translate]
source_langs = ["AUTO"]
target_lang = "en"
batch_size = 50
concurrency = 5

# 包含文件模式
[include]
patterns = [
    "**/*.rs",
    "**/*.py",
    "**/*.js",
    "**/*.ts",
]

# 排除文件模式
[exclude]
patterns = [
    "vendor/**",
    "node_modules/**",
    "*.min.js",
]
respect_gitignore = true

# 过滤配置
[filter]
extract_languages = []
exclude_keywords = ["TODO", "FIXME", "HACK"]
exclude_patterns = [
    'https?://[^\s]+',
    '[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}',
]
# 长度单位为字符数（不是字节数）
min_length = 2
max_length = 1000
allow_placeholders = true
detect_code_patterns = true

# 大小限制配置
[limits]
# 单个文件最大处理体积（字节），超过则跳过；0 表示不限制
max_file_size = 2097152

# 缓存配置
[cache]
enabled = true
mode = "local"
directory = ".translator"
format = "binary"

# 写入配置
[writer]
preview_only = false
backup = true
backup_dir = ""
max_concurrent_writes = 10
preserve_formatting = true

# 提取配置
[extraction]
comments = true
doc_strings = true
string_literals = true
# Markdown 正文提取（段落/标题/列表项）
markdown_text = true
# HTML/XML 标签间文本节点提取（属性值默认不提取）
html_tag_text = true
# YAML/TOML/INI 无引号值提取
config_values = true

# 自定义提取模式
[[extraction.custom_patterns]]
name = "todo_pattern"
file_extensions = ["js", "ts", "py", "rs"]
category = "other"
regex = 'TODO:\s*(.+)'
group = 1

# 编码检测配置
[encoding]
detect_encodings = ["UTF-8"]
min_confidence = 0.7
convert_to_utf8 = true
```

## 配置说明

### 翻译器配置

#### DeepLX

- `api_url`: API 地址，默认为 `https://api.deeplx.org`
- `api_key`: API 密钥（可选）
- `proxy_url`: 代理地址（可选）
- `rate_limit`: 每秒请求数限制
- `max_retries`: 最大重试次数

#### LLM

- `health_check.enabled`: 是否启用健康检查
- `health_check.interval`: 健康检查间隔（秒）
- `health_check.failure_threshold`: 连续失败次数标记为不可用
- `health_check.recovery_interval`: 恢复检查间隔（秒）

每个 LLM 提供者配置：
- `id`: 提供者唯一标识
- `name`: 提供者名称
- `model_list`: 模型列表（多模型轮询）
- `model`: 单一模型名称（仅在 model_list 为空时生效）
- `max_tokens`: 最大 token 数
- `temperature`: 温度参数 (0.0 - 2.0)
- `base_url`: API 基础 URL
- `api_keys`: API 密钥列表
- `rate_limit`: 每秒请求数限制

#### 腾讯云

- `secret_id`: 腾讯云 Secret ID
- `secret_key`: 腾讯云 Secret Key
- `region`: 区域，默认 `ap-guangzhou`
- `project_id`: 项目 ID
- `endpoint`: API 端点
- `rate_limit`: 速率限制（腾讯云要求不超过 5 次/秒）
- `max_retries`: 最大重试次数

### 翻译配置

- `source_langs`: 源语言列表，AUTO 表示自动检测
- `target_lang`: 目标语言代码
- `batch_size`: 批量翻译大小
- `concurrency`: 并发请求数

### 文件过滤配置

#### 包含模式

- `patterns`: Glob 模式列表，指定需要翻译的文件

#### 排除模式

- `patterns`: Glob 模式列表，指定不需要翻译的文件或目录
- `respect_gitignore`: 是否遵循 .gitignore 文件
- `gitignore_patterns`: 额外的 gitignore 风格模式

内置排除目录（`.git/**`、`.hg/**`、`.svn/**`、`node_modules/**`、`target/**`、`dist/**`、`build/**`、`out/**`、`vendor/**`）始终生效，并与用户配置合并（不会因为用户设置了 `patterns` 而失效）。

### 文本过滤配置

- `extract_languages`: 语言专用提取模式，提取包含指定语言字符的文本（旁路模式：绕过关键词/正则/内容过滤，仅保留 URL/占位符保护）
- `exclude_keywords`: 排除关键词列表
- `exclude_patterns`: 排除正则表达式列表
- `include_patterns`: 包含正则表达式列表（优先级高于排除）
- `min_length`: 最小文本长度（**字符数**，不是字节数；10 个汉字长度为 10）
- `max_length`: 最大文本长度（字符数）
- `allow_placeholders`: 是否允许包含占位符的文本
- `detect_code_patterns`: 是否检测并过滤代码模式

噪音治理配方（AUTO 模式 + `string_literals = true` 时短拉丁串可能被误提取）：

```toml
[filter]
exclude_patterns = [
    # 错误码/状态码
    '^[A-Z][A-Z0-9_]{2,}$',
    # MIME 类型
    '^\w+/[\w.+-]+$',
    # 日志级别
    '^(DEBUG|INFO|WARN|ERROR|TRACE)$',
]
```

### 缓存配置

- `enabled`: 是否启用缓存
- `mode`: 缓存模式（local 或 global）
- `directory`: 缓存目录名
- `format`: 缓存格式（json 或 binary）

### 写入配置

- `preview_only`: 是否仅预览，不实际修改文件
- `backup`: 是否在修改前创建备份文件
- `backup_dir`: 备份目录
- `max_concurrent_writes`: 最大并发写入数
- `preserve_formatting`: 保留原始格式

### 提取配置

- `comments`: 是否提取注释
- `doc_strings`: 是否提取文档字符串
- `string_literals`: 是否提取字符串字面量
- `markdown_text`: 是否提取 Markdown 正文（段落/标题/列表项，跳过围栏代码块与 front matter）
- `html_tag_text`: 是否提取 HTML/XML 标签间文本节点（属性值默认不提取）
- `config_values`: 是否提取 YAML/TOML/INI 无引号值（跳过注释行、键名、数字与布尔标量）

### 自定义提取模式

- `name`: 模式名称
- `file_extensions`: 适用的文件扩展名列表
- `category`: 类别（error_handling, output, variables, properties, other）
- `regex`: 正则表达式
- `group`: 捕获组索引

### 编码检测配置

- `detect_encodings`: 要检测的编码列表
- `min_confidence`: 最小置信度阈值 (0-1)
- `convert_to_utf8`: 是否自动转换为 UTF-8

### 大小限制配置

- `max_file_size`: 单个文件的最大处理体积（字节），默认 2 MiB；超过该值的文件在读入内存前被跳过并计入 skipped 统计，`0` 表示不限制

二进制文件（PNG/JPEG/PDF/ZIP/ELF 等）通过内容特征（magic number / NUL 字节）自动识别并跳过，无需配置。

## 环境变量

敏感信息（API 密钥等）应存储在 `.env` 文件中，与全局配置文件同目录。`.env` 搜索顺序为：当前工作目录 → 全局配置目录 → 可执行文件目录（先加载者优先，且不覆盖已存在的系统环境变量）。

配置中的占位符在 TOML 解析后按字段展开：`${VAR}` 在变量未设置时保留原样，`${VAR:-default}` 在未设置或为空时使用默认值；裸 `$VAR` 仅支持全大写变量名。

```env
# DeepLX
DEEPLX_API_URL=https://api.deeplx.org
DEEPLX_API_KEY=your-api-key-here

# LLM Providers
SILCON_API_KEY=xxx
ZHIPU_API_KEY=xxx
OPENAI_API_KEY=sk-xxx

# 腾讯云
TENCENT_SECRET_ID=xxx
TENCENT_SECRET_KEY=xxx
```

## 配置优先级

日志相关配置按以下优先级生效（从高到低）：

1. 命令行参数（`--log-level`、`--quiet`）
2. 系统环境变量 / `.env`（如 `TRANSLATOR_LOG_LEVEL`）
3. 项目配置文件 `.translator.toml` 的 `[logging]`（仅覆盖显式提供的字段）
4. 全局配置文件 `translator.toml` 的 `[logging]`
5. 默认值

其余配置按职责分层：全局配置负责凭据、provider 端点与全局限流；项目配置负责语言、文件筛选、提取、缓存与写入，二者不互相覆盖。provider 实际生效集合为：全局 `enabled_providers` 非空时以其为准，否则回退 `translate.provider`。

## 配置验证

使用以下命令验证配置：

```bash
translator validate
```

## 最佳实践

1. **安全**: 不要在配置文件中直接写入 API 密钥，使用环境变量占位符
2. **性能**: 根据项目大小调整 `batch_size` 和 `concurrency`
3. **准确性**: 使用 `extract_languages` 精确提取目标语言文本
4. **可靠性**: 启用缓存和备份功能
5. **调试**: 在开发时启用 debug 日志级别