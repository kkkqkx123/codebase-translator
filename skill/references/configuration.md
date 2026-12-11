# Codebase Translate — Configuration Reference

Templates in this file are field-verified against `src/config/global.rs` and `src/config/project.rs`.

## Configuration File Locations

### Global config — search order (first hit wins, from `src/config/loader.rs`)

1. `$TRANSLATOR_CONFIG_HOME/translator.toml` (backward-compatible alias accepted: `config.toml`)
2. `<current working directory>/translator.toml` (a generic `config.toml` in CWD is intentionally NOT loaded)
3. User config dir: `~/.config/codebase-translate/translator.toml` (Linux/macOS), `%APPDATA%\codebase-translate\translator.toml` (Windows); `config.toml` kept for compatibility with existing installs
4. Executable directory: `translator.toml` (portable installs)

`translator init --global` creates `translator.toml` in the user config dir (path 3). A missing global config file is NOT an error — built-in defaults are used.

### Project config — `.translator.toml`

- Created by `translator init` in the current working directory.
- Discovery: starts at the command's target path, walks up at most 5 directory levels, and stops at a VCS repository root (`.git`/`.hg`/`.svn`) so a parent repo's config is never picked up.
- A missing project config is NOT an error — defaults apply.
- Environment variables override config values (highest priority).

## Project Configuration Template (.translator.toml)

Place this file in the **root directory of the target codebase** (not the root directory of the Codebase Translate tool itself):

```toml
# Translation Language Configuration
[translate]
source_langs = ["auto"]       # Source language; auto means auto-detect (codes are normalized to lowercase)
target_lang = "en"            # Target language code; required, must NOT be "auto"
# provider = "deeplx"         # Optional per-project provider (fallback when enabled_providers is empty)
batch_size = 50               # Batch translation size (default: 50)
concurrency = 5               # Number of concurrent requests (default: 5)

# Include File Patterns
[include]
patterns = [
    "**/*.rs",
    "**/*.py",
    "**/*.js",
    "**/*.ts",
    "**/*.go",
    "**/*.java",
    "**/*.c", "**/*.cpp", "**/*.h", "**/*.hpp",
    # ... other extensions
]

# Exclude File Patterns
[exclude]
patterns = [
    "vendor/**",
    "node_modules/**",
    "third_party/**",
    ".git/**",
    "dist/**",
    "build/**",
]
respect_gitignore = true      # Respect .gitignore files (default: true)
# follow_symlinks = false     # Follow symbolic links while scanning (default: false)
# gitignore_patterns = []     # Additional .gitignore-style patterns

# Note: built-in directory patterns (.git, node_modules, target, dist, build,
# out, vendor, .translator/**, .translator.toml) are ALWAYS merged into the
# effective exclude list and cannot be disabled.

# Filter Configuration
[filter]
# Languages to extract. Empty list uses standard filtering; ["ZH"] extracts only
# Chinese text (enables language-only filtering mode).
extract_languages = []

# Keywords to exclude
exclude_keywords = ["TODO", "FIXME", "NOTE", "XXX", "HACK", "Copyright", "License", "Author", "Licensed"]

# Regex patterns to exclude
exclude_patterns = [
    'https?://[^\s]+',                                  # URLs
    '[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}',  # Email addresses
]
# include_patterns = []       # Regex patterns to include (higher priority than exclude)
# min_length = 0              # Minimum text length (0 = no limit)
# max_length = 0              # Maximum text length (0 = no limit)
# allow_placeholders = true
# detect_code_patterns = true

# Cache Configuration
[cache]
enabled = true
mode = "local"                # local (project directory) or global
directory = ".translator"     # Cache directory name (default: ".translator")
format = "binary"             # json or binary (default: binary)

# Writer Configuration
[writer]
preview_only = false          # Preview mode only; do not modify files
backup = true                 # Create backups (default: true)
# backup_dir = ""             # Custom backup directory
max_concurrent_writes = 10
preserve_formatting = true

# Extraction Configuration
[extraction]
comments = true               # Extract comments (default: true)
doc_strings = true            # Extract docstrings (default: true)
string_literals = false       # Extract string literals (default: false)
markdown_text = true          # Extract Markdown body text (default: true)
html_tag_text = true          # Extract HTML/XML text nodes (default: true)
config_values = true          # Extract unquoted YAML/TOML/INI values (default: true)
doc_format_text = true        # Extract reStructuredText / AsciiDoc text (default: true)

# Encoding Detection
[encoding]
detect_encodings = ["UTF-8", "GBK", "Big5", "Shift_JIS"]
min_confidence = 0.7
convert_to_utf8 = true        # Default is false: keeps the original encoding on write.

# Size Limits
[limits]
max_file_size = 2097152       # Max file size in bytes allowed for processing (default: 2 MiB; 0 = unlimited)
```

String values in this file support `${VAR}` placeholders (optionally `${VAR:-default}`), expanded after TOML parsing.

## Global Configuration Template

**IMPORTANT**: API keys and credentials MUST be provided by the user. LLM should only provide example templates, NEVER include actual credentials.

```toml
# ============================================
# Global Configuration Template
# Location: ~/.config/codebase-translate/translator.toml
# (created by `translator init --global`)
# ============================================
# DO NOT commit this file with real credentials to version control

# Default translation provider
# Options: "deeplx", "llm", "tencent"
provider = "deeplx"

# Enabled providers list (when empty, falls back to `provider`)
enabled_providers = ["deeplx"]

# --------------------------------------------
# DeepLX Configuration
# --------------------------------------------
[deeplx]
api_url = "http://localhost:1188"   # Default: http://localhost:1188
api_key = ""                        # Optional; an unresolved ${VAR} placeholder fails validation
proxy_url = ""                      # Optional proxy
rate_limit = 10                     # Requests per second (default: 10)
max_retries = 3

# --------------------------------------------
# Tencent Cloud Configuration
# --------------------------------------------
[tencent]
secret_id = "${TENCENT_SECRET_ID}"
secret_key = "${TENCENT_SECRET_KEY}"
region = "ap-guangzhou"             # Default region
project_id = 0
endpoint = "tmt.tencentcloudapi.com"
proxy_url = ""
timeout = 30
rate_limit = 5                      # Tencent Cloud caps this API at 5 requests/second
max_retries = 3
untranslated_text = []
term_repo_id_list = []
sent_repo_id_list = []

# --------------------------------------------
# LLM Configuration
# --------------------------------------------
[llm.health_check]
enabled = true
failure_threshold = 3

[[llm.providers]]
# Required fields: id, name, base_url, api_keys (model/model_list or validation fails)
id = "silicon"
name = "Siliconflow"
base_url = "https://api.siliconflow.cn/v1"
api_keys = ["${SILCON_API_KEY}"]
# Multi-model rotation: when model_list is non-empty, `model` is ignored and each
# model gets its own provider instance.
model_list = ["tencent/Hunyuan-MT-7B", "Qwen/Qwen2.5-7B-Instruct"]
model = ""                          # Single model, used only when model_list is empty
max_tokens = 8192
temperature = 0.3
timeout = 20
rate_limit = 40
extra_headers = {}
extra_params = {}
# custom_system_prompt = "..."      # Optional, overrides the default system prompt
# custom_user_prompt = "Translate from {source_lang} to {target_lang}:\n\n{text}"
#                                   # {text} placeholder is REQUIRED in custom_user_prompt

# Example: second LLM provider (optional)
[[llm.providers]]
id = "openai"
name = "OpenAI"
base_url = "https://api.openai.com/v1"
api_keys = ["${OPENAI_API_KEY}"]
model = "gpt-4o-mini"
max_tokens = 4096
rate_limit = 10
timeout = 60
temperature = 0.3

# --------------------------------------------
# Logging Configuration
# --------------------------------------------
[logging]
level = "info"                # trace, debug, info, warn, error
output = "stdout"             # stdout (default), stderr, file
format = "pretty"             # pretty (default), json, compact
# file = "logs/translator.log"  # Required when output = "file"

# --------------------------------------------
# Rate Limiting Configuration
# (preferred section name: [rate_limits]; legacy [limits] accepted for
#  backward compatibility in the GLOBAL config only)
# --------------------------------------------
[rate_limits]
rate_limit = 0                # Global requests/second cap; 0 = no explicit cap
max_char_count = 0            # Max characters per request (0 = unlimited)
split_max_chars = 1000        # Max characters per split chunk
```

> **Note**: In a PROJECT config (`.translator.toml`), `[limits]` has a DIFFERENT
> meaning: it configures `max_file_size` (see the project template above).

## Environment Variable Support

Environment variables have the highest priority and override all config values. They can also come from `.env` files (searched in: current working directory → global config directory → executable directory).

```bash
# Provider selection
export TRANSLATOR_PROVIDER=deeplx

# DeepLX
export DEEPLX_API_URL=https://api.example.com/translate
export DEEPLX_API_KEY=your-key

# Tencent
export TENCENT_SECRET_ID=your-id
export TENCENT_SECRET_KEY=your-key

# LLM (format: TRANSLATOR_LLM_<PROVIDER_ID>_<KEY>, provider id uppercased)
export TRANSLATOR_LLM_OPENAI_API_KEY=your-key
export TRANSLATOR_LLM_OPENAI_BASE_URL=https://api.openai.com/v1
export TRANSLATOR_LLM_OPENAI_MODEL=gpt-4o-mini

# Logging
export TRANSLATOR_LOG_LEVEL=debug
export TRANSLATOR_LOG_OUTPUT=stderr
export TRANSLATOR_LOG_FORMAT=compact
export TRANSLATOR_LOG_FILE=/path/to/translator.log

# Override global config home (search path 1)
export TRANSLATOR_CONFIG_HOME=/path/to/config/dir
```

`${VAR}` placeholders written inside config files are expanded after parsing; `${VAR:-default}` provides a fallback value.

## Validation Rules (what `translator validate` checks)

- Target language must be non-empty and must NOT be `auto` (case-insensitive).
- Effective providers must be `deeplx`, `llm`, or `tencent`, and at least one must have valid configuration:
  - `deeplx`: positive `rate_limit`; an unresolved `${...}` `api_key` placeholder is an error.
  - `llm`: at least one provider with non-empty `base_url`, `api_keys`, `model` (or `model_list`), positive `max_tokens` and `rate_limit`. Placeholder keys (`${...}`, `xxx`, `your-api-key`, `placeholder`, `test`, ...) are filtered out as invalid.
  - `tencent`: non-empty `secret_id` and `secret_key` (unresolved `${...}` placeholders rejected), positive `rate_limit`.
- When `enabled_providers` is empty, the effective provider falls back to `project.translate.provider`.
- Glob patterns and filter regexes in the project config are validated at load time.
