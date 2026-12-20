# CLI Commands Reference

Codebase Translate provides a comprehensive command-line interface for translating code comments and documentation. This document describes all available commands and their options.

## Global Options

These options can be used with any command:

| Option | Short | Description | Default |
|--------|-------|-------------|---------|
| `--project-config` | - | Path to project configuration file (alias: `--config`) | `.translator.toml` |
| `--global-config` | - | Path to global configuration file | `~/.config/codebase-translate/translator.toml` |
| `--log-level` | - | Logging level (trace, debug, info, warn, error) | `info` |
| `--quiet` | `-q` | Suppress all non-error terminal output | `false` |

## Commands

### translate

Translate files in a directory. This is the main command for performing translations.

**Usage:**
```bash
translator translate [PATH] [OPTIONS]
```

**Arguments:**

| Argument | Description | Default |
|----------|-------------|---------|
| `PATH` | Directory path to translate | `.` (current directory) |

**Options:**

| Option | Short | Description | Default |
|--------|-------|-------------|---------|
| `--target-lang` | `-t` | Target language for translation | From config |
| `--source-langs` | `-s` | Source languages (comma-separated) | From config |
| `--provider` | `-p` | Translation provider (deeplx, llm, tencent) | From config |
| `--include` | - | Include patterns (comma-separated) | From config |
| `--exclude` | - | Exclude patterns (comma-separated) | From config |
| `--concurrency` | - | Number of files processed in parallel | From config |
| `--batch-size` | - | Number of texts per translation request | From config |
| `--dry-run` | - | Show what would be changed without writing files | `false` |

**Examples:**

```bash
# Translate current directory with default settings
translator translate

# Translate specific directory
translator translate ./src

# Translate to English using DeepLX
translator translate ./src --target-lang en --provider deeplx

# Translate only Python files
translator translate ./src --include "*.py"

# Exclude test files
translator translate ./src --exclude "*test*.py"

# Translate multiple source languages to English
translator translate ./src --source-langs "zh,ja,ko" --target-lang en
```

**Output:**

- Translation progress is logged to console
- Detailed translation report is saved to `.translator/report_{timestamp}.txt`
- Cache is automatically updated for translated files

**Dry run mode (`--dry-run`):**

With `--dry-run` (or `preview_only = true` in `[writer]`), the translation still runs
against the configured provider, but nothing is written to disk:

- Target files are **not** modified; instead a preview is printed to stdout with an
  `--- ORIGINAL ---` / `+++ TRANSLATED +++` diff per file plus per-block change details
- The cache is **not** updated (dry runs leave no cache entries behind)
- No report file is generated in the target directory

Note: dry run is a "preview the translation" step — it still calls the translation
API (API key required). To preview *what would be extracted* for free, use
`translator verify` first (see the comparison under [verify](#verify)).

---

### init

Initialize configuration files. Creates default configuration for project or global settings.

**Usage:**
```bash
translator init [OPTIONS]
```

**Options:**

| Option | Short | Description | Default |
|--------|-------|-------------|---------|
| `--global` | - | Initialize global configuration instead of project | `false` |
| `--force` | `-f` | Force overwrite existing configuration | `false` |

**Examples:**

```bash
# Initialize project configuration in current directory
translator init

# Initialize global configuration
translator init --global

# Overwrite existing project configuration
translator init --force

# Overwrite existing global configuration
translator init --global --force
```

**Output:**

- Project config: Creates `.translator.toml` in current directory
- Global config: Creates `~/.config/codebase-translate/translator.toml`

---

### cache

Display cache statistics (read-only). To clear the cache, use `clean --cache`.

**Usage:**
```bash
translator cache [OPTIONS]
```

**Options:**

| Option | Short | Description | Default |
|--------|-------|-------------|---------|
| `--detailed` | - | Show detailed cache entries | `false` |

**Examples:**

```bash
# Show cache statistics
translator cache

# Show detailed cache entries
translator cache --detailed
```

**Output:**

```
Cache statistics:
  Total entries: 42
  Total size: 123456 bytes

  Detailed entries:
    - abc123def456: src/main.rs
    - xyz789uvw012: src/lib.rs
```

---

### validate

Validate configuration files to ensure they are correct and complete.

**Usage:**
```bash
translator validate
```

**Examples:**

```bash
# Validate current configuration
translator validate

# Validate with specific config file
translator validate --project-config .translator.toml
```

**Validation Checks:**

- Target language is not empty
- Translation provider is properly configured
- Required credentials are set for the chosen provider:
  - **DeepLX**: API URL is accessible
  - **LLM**: At least one provider is configured
  - **Tencent**: `secret_id` and `secret_key` are set

**Output:**

```
Validating configuration
Using DeepLX provider at: https://api-free.deepl.com/v2/translate
Configuration is valid
```

---

### verify

Verify extraction rules by scanning files and showing what would be extracted for translation.

**Usage:**
```bash
translator verify [PATH] [OPTIONS]
```

**Arguments:**

| Argument | Description | Default |
|----------|-------------|---------|
| `PATH` | Directory path to verify | `.` (current directory) |

**Options:**

| Option | Short | Description | Default |
|--------|-------|-------------|---------|
| `--pattern` | - | Filter by pattern name | All patterns |
| `--extension` | - | Filter by file extension | All extensions |
| `--category` | - | Filter by category (`comment`, `docstring`, `error`, `string`; `error` matches custom regex patterns from `[extraction.custom_patterns]`) | All categories |
| `--search` | - | Search for specific text | No filter |
| `--format` | `-F` | Output format (table, json, csv) | `table` |
| `--output` | `-o` | Write results to file | Console output |
| `--detailed` | `-d` | Show detailed match information (`--detailed=false` to disable) | `true` |
| `--all` | `-a` | Show all potential matches kept by the parser, including units the pipeline would filter out (annotated with TRANSLATE yes/no). Note: text rejected by the language filter at the extraction layer is never surfaced, so this mostly matters for format/custom-pattern matches | `false` |
| `--show-stats` | - | Show statistics summary (`--show-stats=false` to disable) | `true` |

**Examples:**

```bash
# Verify extraction in current directory
translator verify

# Verify specific directory
translator verify ./src

# Filter by file extension
translator verify ./src --extension rs

# Filter by pattern name
translator verify ./src --pattern "rust_doc_comment"

# Search for specific text
translator verify ./src --search "TODO"

# Output to JSON file
translator verify ./src --format json --output results.json

# Show only matches without statistics
translator verify ./src --show-stats false

# Filter by category
translator verify ./src --category docstring
```

**Output (table format, `--detailed=true` default):**

```
Pattern        | Type        | Category  | File        | Line | Extracted Text       | Raw Match            | Translate
---------------|-------------|-----------|-------------|------|----------------------|----------------------|----------
comment        | Builtin     | comment   | src/main.rs | 12   | This is a comment    | // This is a comment | yes
docstring      | Builtin     | docstring | src/lib.rs  | 45   | Function documentation| /// Function doc…   | yes
error_pattern  | CustomRegex | error     | src/utils.rs| 78   | File not found       | "File not found"     | yes

=== Summary ===
Total files: 3
Total matches: 15
Will be translated: 15
Skipped by filters: 0

Patterns used:
  - comment: 8
  - docstring: 5
  - error_pattern: 2

By category:
  - comment: 8
  - docstring: 5
  - error: 2

By file type:
  - rs: 15
```

With `--all`, matches that the real translation pipeline would filter out are also
shown and annotated with `Translate no`.

**verify vs translate --dry-run:**

| Aspect | `verify` | `translate --dry-run` |
|--------|----------|----------------------|
| Purpose | Shows which text blocks the extraction pipeline would extract (and which are filtered) | Shows the translated result (original/translation diff per file) |
| API key / network | Not required | Required (real translation calls) |
| Side effects | None (read-only scan) | No file writes, no cache updates, no report files |
| Output | `table`/`json`/`csv`, `--output FILE` | stdout text (original/translation diff + change details) |
| Best for | Zero-cost preview of extraction scope before spending API quota | Previewing translation quality after `verify` confirms the scope |

Recommended workflow: `verify` → `translate --dry-run` → `translate`.

---

### clean

Clean cache and backup files to free disk space.

**Usage:**
```bash
translator clean [OPTIONS]
```

**Options:**

| Option | Short | Description | Default |
|--------|-------|-------------|---------|
| `--cache` | - | Clean cache files | `false` |
| `--backup` | - | Clean backup files | `false` |
| `--all` | - | Clean both cache and backup files | `false` |
| `--older-than` | - | Only clean files older than N days | All files |
| `--dry-run` | - | Show what would be deleted without deleting | `false` |
| `--backup-dir` | - | Custom backup directory path | From config |

**Examples:**

```bash
# Clean cache files
translator clean --cache

# Clean backup files
translator clean --backup

# Clean both cache and backup files
translator clean --all

# Clean cache files older than 7 days
translator clean --cache --older-than 7

# Dry run to see what would be deleted
translator clean --all --dry-run

# Clean backups in a custom directory
translator clean --backup --backup-dir ./backups
```

**Output:**

```
Starting clean operation
  cache: true
  backup: true
  dry_run: false
  older_than_days: 7

Cleaning cache files...
Cache cleared successfully

Cleaning backup files...
Deleted 15 backup files

Clean operation completed
```

---

### detect

Detect files containing the target language script (cjk / cyrillic / latin / arabic / hebrew / greek).
This is a lightweight line-level probe: it does **not** go through the parser or content filters,
so any line containing the target script is reported. Use it for a quick survey, then use
`verify` for extraction-level semantics.

**Usage:**
```bash
translator detect <PATH> [OPTIONS]
```

**Options:**

| Option | Short | Description | Default |
|--------|-------|-------------|---------|
| `--language` | `-l` | Target script type (cjk, cyrillic, latin, arabic, hebrew, greek) | `cjk` |
| `--output` | `-o` | Write the report to a file | Console output |
| `--verbose` | - | Show per-line details | `false` |
| `--include` | - | Include patterns (repeatable; falls back to project config) | From config |
| `--exclude` | - | Exclude patterns (repeatable; falls back to project config) | From config |
| `--respect-gitignore` | - | Respect `.gitignore` rules | `true` |

**Examples:**

```bash
# Detect files containing CJK characters
translator detect ./src

# Detect Cyrillic with per-line details
translator detect ./src --language cyrillic --verbose

# Save the report to a file
translator detect ./src --output report.txt
```

**Output:**

```
Detection summary:
  files scanned: 12
  files matched: 3

Matched files:
  src/main.py (5 matching lines)
  docs/readme.md (42 matching lines)
  ...
```

---

### status

Show translation service status and the currently effective provider.

**Usage:**
```bash
translator status [OPTIONS]
```

**Options:**

| Option | Short | Description | Default |
|--------|-------|-------------|---------|
| `--detailed` | - | Show per-provider details | `false` |

**Examples:**

```bash
# Show current provider status
translator status

# Show details for every configured provider
translator status --detailed
```

---

## Default Behavior

When no command is specified, the tool prints usage help instead of running anything:

```bash
translator
```

This is a safety measure so that an accidental invocation never modifies files.
Start a translation explicitly with:

```bash
translator translate .
```

---

## Common Workflows

### Initial Setup

```bash
# Initialize project configuration
translator init

# Edit configuration if needed
nano .translator.toml

# Validate configuration
translator validate
```

### First Translation

```bash
# Verify what will be extracted
translator verify --format table

# Perform dry run to see changes
translator translate --dry-run

# Execute translation
translator translate
```

### Ongoing Development

```bash
# Translate only modified files (cache is automatic)
translator translate

# Check cache statistics
translator cache --detailed

# Clean old backups periodically
translator clean --backup --older-than 30
```

### Debugging

```bash
# Enable debug logging
translator translate --log-level debug

# Verify extraction rules
translator verify --search "specific text"

# Validate configuration
translator validate
```

---

## Exit Codes

- `0` - Success
- `1` - Error occurred (check error message for details)

---

## Configuration Priority

Configuration is loaded in the following priority order (highest to lowest):

1. Command-line arguments
2. Project configuration file (`.translator.toml`)
3. Global configuration file (`~/.config/codebase-translate/config.toml`)
4. Default values

---

## See Also

- [Configuration Guide](../config/README.md) - Detailed configuration options
- [Translation Providers](../translator/README.md) - Provider-specific settings
- [Cache Management](../cache.md) - Cache internals and best practices