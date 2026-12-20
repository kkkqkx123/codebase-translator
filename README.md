# Codebase Translate

一个用 Rust 开发的命令行工具，可自动翻译代码库中的注释、文档字符串和错误消息。集成了多种翻译 API（DeepLX、LLM、腾讯云），支持多种编程语言，提供智能增量翻译和 CI/CD 集成功能。

## 核心特性

- **CI/CD 友好**: 配置驱动的设计，无缝集成到自动化工作流
- **智能增量处理**: 基于文件哈希的缓存机制，只处理修改过的文件
- **精确提取**: 根据配置的语言设置，提取包含目标语言字符的文本
- **统一编码**: 内部以 UTF-8 解析，默认按原编码写回；可通过 `convert_to_utf8 = true` 统一输出为 UTF-8
- **类型安全**: 利用 Rust 类型系统提供编译时正确性保证

## 快速开始

### 安装

```bash
# 从源代码构建
cargo build --release

# 编译后的二进制文件位于 target/release/translator
```

### 初始化配置

```bash
# 初始化全局配置
translator init --global

# 初始化项目配置
cd your-project
translator init
```

### 配置 API 密钥

编辑全局配置目录下的 `.env` 文件：

```env
# DeepLX
DEEPLX_API_URL=https://api.deeplx.org
DEEPLX_API_KEY=your-api-key-here

# LLM Providers
SILCON_API_KEY=xxx
ZHIPU_API_KEY=xxx

# 腾讯云
TENCENT_SECRET_ID=xxx
TENCENT_SECRET_KEY=xxx
```

### 执行翻译

```bash
# 翻译当前目录到英语
translator translate . --target-lang en
```

## 主要命令

### translate

翻译目录中的文件。

```bash
translator translate [PATH] [OPTIONS]
```

**常用选项**:
- `--target-lang <LANG>`: 目标语言代码（如 `en`, `zh`）
- `--source-langs <LANGS>`: 源语言（逗号分隔）
- `--provider <PROVIDER>`: 翻译提供商（`deeplx`, `llm`, `tencent`），指定后本次运行仅使用该提供商
- `--include <PATTERNS>`: 包含模式（可重复或逗号分隔的 glob）
- `--exclude <PATTERNS>`: 排除模式（可重复或逗号分隔的 glob）
- `--concurrency <N>`: 并行处理的文件数
- `--batch-size <N>`: 每次翻译请求包含的文本条数
- `--dry-run`: 仅预览，不修改文件

**示例**:
```bash
# 翻译当前目录到英语
translator translate . --target-lang en

# 使用特定翻译器
translator translate . --provider llm

# 只翻译特定文件类型
translator translate . --include "*.rs,*.py"

# 可重复传参与逗号分隔等价
translator translate . --include "*.rs" --include "*.py"

# 预览修改并限制并发
translator translate . --dry-run --concurrency 2
```

### init

初始化配置文件。

```bash
translator init [OPTIONS]
```

**选项**:
- `--global`: 初始化全局配置而非项目配置
- `--force, -f`: 强制覆盖现有配置

### cache

查看翻译缓存统计（只读命令，清理缓存请使用 `clean --cache`）。

```bash
translator cache [OPTIONS]
```

**选项**:
- `--detailed`: 显示详细缓存条目

### validate

验证配置文件。

```bash
translator validate
```

### verify

验证提取规则，扫描文件并显示将要提取的内容。

```bash
translator verify [PATH] [OPTIONS]
```

**选项**:
- `--pattern <PATTERN>`: 按模式名称过滤
- `--extension <EXT>`: 按文件扩展名过滤
- `--category <CATEGORY>`: 按类别过滤（comment, docstring, error）
- `--search <TEXT>`: 搜索特定文本
- `--format <FORMAT>`: 输出格式（table, json, csv）
- `--output <FILE>`: 结果写入文件（默认 stdout）
- `--detailed <BOOL>`: 显示详细匹配信息（默认 true，`--detailed=false` 关闭）
- `--all, -a`: 显示解析器保留的全部潜在匹配（含将被管线过滤的项，标注 TRANSLATE yes/no；语言过滤器在提取层直接丢弃的项不会出现，故与默认输出通常一致）
- `--show-stats <BOOL>`: 显示统计摘要（默认 true，`--show-stats=false` 关闭）

### clean

清理缓存、备份和报告文件以释放磁盘空间。

```bash
translator clean [OPTIONS]
```

**选项**:
- `--cache`: 清理缓存文件
- `--backup`: 清理备份文件
- `--reports`: 清理翻译报告文件（`.translator/report_*`）
- `--all`: 清理缓存、备份和报告文件
- `--older-than <DAYS>`: 只清理超过 N 天的文件
- `--dry-run`: 预览将删除的内容
- `--backup-dir <DIR>`: 备份目录路径（默认回退项目配置）

### status

查看翻译服务状态与当前生效的 Provider。

```bash
translator status [OPTIONS]
```

**选项**:
- `--detailed`: 显示各 Provider 的详细信息

### detect

检测文件中包含的目标语言脚本（cjk / cyrillic / latin / arabic / hebrew / greek）。

```bash
translator detect <PATH> [OPTIONS]
```

**选项**:
- `--language, -l <SCRIPT>`: 目标脚本类型
- `--output, -o <FILE>`: 输出报告到文件（默认 stdout）
- `--verbose`: 输出逐行明细
- `--include <PATTERN>`: 包含模式（可重复；未指定时回退项目配置）
- `--exclude <PATTERN>`: 排除模式（可重复；未指定时回退项目配置）
- `--respect-gitignore <BOOL>`: 是否遵循 `.gitignore`（默认 true）

## 配置

### 全局配置文件

全局配置文件（`translator.toml`）包含 API 设置和提供商配置。
仓库内的完整示例位于 `examples/translator.toml.example` 与 `examples/.translator.toml.example`。

**搜索路径（按优先级）**:
1. `--global-config` 命令行选项指定的文件
2. `TRANSLATOR_CONFIG_HOME` 环境变量指定的目录（`translator.toml`，兼容 `config.toml`）
3. 当前工作目录（仅 `translator.toml`）
4. 用户配置目录（`translator.toml`，兼容 `config.toml`）
5. 可执行文件所在目录（`translator.toml`）

用户配置目录：`~/.config/codebase-translate/`（Linux/Mac）或 `%APPDATA%/codebase-translate/`（Windows）。

**配置结构**:

```toml
# 启用的翻译提供商
enabled_providers = ["deeplx", "llm", "tencent"]

# DeepLX 配置
[deeplx]
api_url = "${DEEPLX_API_URL}"
api_key = "${DEEPLX_API_KEY}"
rate_limit = 10
max_retries = 3

# LLM 配置
[llm.health_check]
enabled = true               # 是否启用 provider 失败标记
failure_threshold = 3        # 连续失败次数达到后标记不健康
interval = 30                # 预留：定期健康检查暂未实现
timeout = 5                  # 预留：健康检查超时暂未实现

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
endpoint = "tmt.tencentcloudapi.com"
rate_limit = 5
max_retries = 3

# 全局限流（0 表示不设全局上限，按 provider 配额）
[rate_limits]
rate_limit = 0
max_char_count = 5000
split_max_chars = 1000

# 日志配置（未配置 output 时默认 stderr，`translator init` 生成的默认值即 stderr，
# 保证 stdout 只承载命令结果数据）
[logging]
level = "info"
format = "pretty"
output = "file"
file = ".translator/translator.log"   # 默认值；相对路径基于目标项目目录
```

### 项目配置文件

项目配置文件（`.translator.toml`）包含项目特定的翻译设置。

**配置结构**:

```toml
[translate]
source_langs = ["AUTO"]
target_lang = "en"
batch_size = 50
concurrency = 5

[include]
patterns = [
    "**/*.rs",
    "**/*.py",
    "**/*.js",
]

[exclude]
patterns = [
    "vendor/**",
    "node_modules/**",
]

[filter]
extract_languages = []
exclude_keywords = ["TODO", "FIXME"]
exclude_patterns = ['https?://[^\s]+']
min_length = 2
max_length = 1000
allow_placeholders = true

[cache]
enabled = true
mode = "local"
directory = ".translator"
format = "binary"
# 创建缓存目录时自动写入 .gitignore，避免 cache.bin / 日志等缓存文件
# 进入 git 历史（默认开启；global 模式缓存目录不在 git 仓库内，不生效）
gitignore = true

[writer]
preview_only = false
backup = true
backup_dir = ""

[extraction]
comments = true
doc_strings = true
# 默认关闭：开启后字符串常量（map key、错误码、路径等）也会被翻译，
# 可能破坏程序行为。确需开启时请配合 include_patterns 白名单使用。
string_literals = false
```

### 环境变量

敏感数据（API 密钥等）应存储在同目录的 `.env` 文件中。

**示例 `.env` 文件**:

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

## 翻译提供商

### DeepLX

基于 DeepL 的免费翻译服务。

- **费用**: 完全免费
- **质量**: 高
- **速度**: 快
- **限制**: 最大 5000 字符/次

详细说明: [DeepLX 翻译器](docs/translator/deeplx.md)

### LLM

支持多种大语言模型提供商（OpenAI、Anthropic、SiliconFlow、智谱等），提供智能路由和负载均衡。

- **费用**: 按使用量收费
- **质量**: 可配置（低-高）
- **速度**: 慢
- **限制**: 依赖模型

详细说明: [LLM 翻译器](docs/translator/llm.md)

### 腾讯云

腾讯云机器翻译服务。

- **费用**: 500 万字符/月免费
- **质量**: 高
- **速度**: 快
- **限制**: 最大 6000 字符/次，5 请求/秒

详细说明: [腾讯云翻译器](docs/translator/tencent.md)

## 支持的语言

### 编程语言与提取能力

| 语言 | 扩展名 | 注释 | 文档字符串 | 字符串 | 正文/键值 |
| --- | --- | :---: | :---: | :---: | :---: |
| Rust | rs | ✓ | ✓ | ✓ | — |
| Go | go | ✓ | — | ✓ | — |
| Java | java | ✓ | ✓ | ✓ | — |
| C/C++ | c/h/cpp/cc/hpp... | ✓ | ✓ (C++/C#) | ✓ | — |
| C# | cs | ✓ | ✓ | ✓ | — |
| Python | py/pyw/pyi | ✓ | ✓ | ✓ | — |
| JavaScript/TypeScript | js/ts/jsx/tsx/... | ✓ | ✓ | ✓ | — |
| Kotlin / Swift | kt/kts/swift | ✓ | ✓ | ✓ | — |
| Ruby / PHP / Lua / Scala | rb/rake/php/lua/scala | ✓ | 部分 | ✓ | — |
| Shell / PowerShell / Batch | sh/bash/zsh/.../bat | ✓ | — | ✓ | — |
| SQL / MySQL / PostgreSQL | sql/mysql/pgsql | ✓ | — | ✓ | — |
| HTML/XML/SVG | html/htm/xml/svg | ✓ | — | — | ✓ 标签文本 |
| Markdown | md/markdown | ✓ | — | — | ✓ 正文 |
| YAML/TOML/INI | yaml/yml/toml/ini/conf | ✓ | — | ✓ | ✓ 无引号值 |
| JSON/JSONC/JSON5 | json/jsonc/json5 | — | — | ✓（需 `string_literals`） | ✓ 仅值，键不翻译 |
| Properties/.env | properties | ✓ | — | — | ✓ 无引号值 |
| RST/AsciiDoc/字幕 | rst/adoc/asciidoc/srt/vtt | — | — | — | ✓ 正文 |

说明：

- Markdown 正文提取会跳过围栏代码块、缩进代码块、`---`/`+++` front matter 与表格行；标题、列表、引用和任务列表的结构前缀会保留在原文中，只翻译正文。HTML/XML 默认不提取属性值，并跳过 `<script>`、`<style>`、`<pre>`、`<code>`、`<textarea>` 内容。
- YAML/TOML 跳过键名、注释行与数字/布尔标量；YAML 块标量按行提取，缩进保留在原文中。JSON 值受 `string_literals` 控制，键不会被翻译。
- 字符串字面量与错误消息默认不翻译（`extraction.string_literals = false`）；错误消息需开启字符串提取或配置 `[extraction.custom_patterns]`。
- 长度过滤（`min_length`/`max_length`）的单位为**字符数**，对中文与英文语义一致。

### 翻译语言

- 英语 (EN)
- 中文 (ZH)
- 日语 (JA)
- 韩语 (KO)
- 德语 (DE)
- 法语 (FR)
- 西班牙语 (ES)
- 意大利语 (IT)
- 葡萄牙语 (PT)
- 俄语 (RU)

AUTO 模式会对以上全部目标语言排除"已是目标语言"的文本；拉丁系语言（DE/FR/ES/IT/PT）基于特征词与变音符启发式识别，纯 ASCII 的短片段无法可靠归属（详见配置指南中的已知限制）。

## 文档

- [安装指南](docs/user-guide/installation.md) - 详细的安装步骤
- [快速开始](docs/user-guide/quick-start.md) - 5 分钟快速入门
- [配置指南](docs/user-guide/configuration.md) - 详细的配置选项
- [工作流指南](docs/user-guide/workflow.md) - 常见工作流程
- [命令参考](docs/user-guide/cli-commands.md) - 所有命令的详细说明
- [翻译器选择指南](docs/translator/provider-selection.md) - 如何选择合适的翻译器
- [DeepLX 翻译器](docs/translator/deeplx.md) - DeepLX 翻译器详情
- [LLM 翻译器](docs/translator/llm.md) - LLM 翻译器详情
- [腾讯云翻译器](docs/translator/tencent.md) - 腾讯云翻译器详情

## 开发

### 质量验证

```bash
# 代码检查
cargo clippy --all-targets --all-features

# 代码格式化
cargo fmt
```

### 构建

```bash
# 构建发布版本
cargo build --release
```

### 一键构建与安装（deploy/）

项目提供 `deploy/` 目录统一承载构建、安装/卸载与示例配置，详见 [deploy/README.md](deploy/README.md)。

```bash
# 构建发布包（release + strip + 打包到 dist/）
bash deploy/build.sh

# 安装到用户目录并落位示例配置（无需 sudo）
bash deploy/install.sh

# 卸载（--purge 同时清理配置）
bash deploy/uninstall.sh
```

### 测试

```bash
# 运行所有测试
cargo test --all

# 运行库测试
cargo test --lib -- --nocapture

# 运行特定测试
cargo test <test_name>

# 运行集成测试
cargo test --test <integration_test_file>
```

## 最佳实践

1. **版本控制**: 翻译前提交所有更改，使用 Git 追踪翻译结果
2. **测试验证**: 翻译后运行测试确保代码没有破坏
3. **预演模式**: 使用 `--dry-run` 预览翻译结果
4. **启用缓存**: 使用缓存避免重复翻译
5. **备份文件**: 启用备份功能以便回滚
6. **配置验证**: 使用 `translator validate` 验证配置
7. **日志监控**: 使用 `--log-level debug` 调试问题

## 故障排查

### 常见问题

1. **翻译失败**
   - 检查 API 密钥是否正确
   - 检查网络连接
   - 查看详细日志: `translator translate --log-level debug`

2. **翻译质量不佳**
   - 尝试不同的翻译器
   - 调整过滤规则
   - 使用语言专用提取

3. **性能问题**
   - 减少并发数: `--concurrency 2`
   - 减少批量大小: `--batch-size 20`
   - 查看缓存统计: `translator cache --detailed`

## 示例

### 翻译特定语言

```bash
# 将中文翻译为英语
translator translate . --source-langs zh --target-lang en

# 将多种语言翻译为英语
translator translate . --source-langs "zh,ja,ko" --target-lang en
```

### 使用语言专用提取

```toml
# .translator.toml
[filter]
extract_languages = ["ZH"]
```

```bash
# 只翻译包含中文的文本
translator translate .
```

### CI/CD 集成

```yaml
name: Translate Codebase

on:
  push:
    branches: [ main ]

jobs:
  translate:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v3

      - name: Install Codebase Translate
        run: cargo install codebase-translate

      - name: Translate
        env:
          DEEPLX_API_KEY: ${{ secrets.DEEPLX_API_KEY }}
        run: |
          translator translate . --target-lang en --log-level error
```

## 贡献

欢迎贡献！请先阅读 [CONTRIBUTING.md](CONTRIBUTING.md) 了解详情。

## 许可证

MIT License - 详见 [LICENSE](LICENSE) 文件

## 致谢

- [DeepL](https://www.deepl.com/) - 翻译服务
- [OpenAI](https://openai.com/) - LLM API
- [腾讯云](https://cloud.tencent.com/) - 机器翻译服务

## 联系方式

- 问题反馈: [GitHub Issues](https://github.com/your-org/codebase-translate/issues)
- 功能建议: [GitHub Discussions](https://github.com/your-org/codebase-translate/discussions)

---

注意：使用 DeepLX 可能存在法律风险，请自行评估并遵守相关法律法规。建议在生产环境中使用官方的 DeepL API 或其他合法的翻译服务。