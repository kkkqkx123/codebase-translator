---
name: "codebase-translate-executor"
description: "Guide LLM to correctly use Codebase Translate build artifacts and configuration files for translation tasks. Invoke when user needs to execute code translation, verify configurations, clean cache, initialize project configuration, check provider status, or detect language content in a codebase."
---

# Codebase Translate Executor Guide

## Project Overview

Codebase Translate is a command-line tool developed in Rust, designed to automatically translate comments, docstrings, and error messages within codebases. It supports multiple translation APIs (DeepLX, LLM, Tencent Cloud), offers intelligent incremental translation, and provides CI/CD integration capabilities.

Workflow: `Scan directory → Check cache → Detect encoding → Parse file → Batch translation → Write back to file → Update cache`

## Build Artifacts

### Executable

The compiled executable is named `translator` (platform-dependent suffix):

```bash
# Development build
cargo build
# Output: target/debug/translator        (Linux/macOS)
#         target\debug\translator.exe    (Windows)

# Release build (Recommended)
cargo build --release
# Output: target/release/translator      (Linux/macOS)
#         target\release\translator.exe  (Windows)
```

### Using the Build Artifact

```bash
# Use the artifact directly
./target/release/translator --help

# Or add it to your PATH and use it
translator --help
```

## Configuration Check API

**CRITICAL**: Before creating any configuration, ALWAYS check if configuration already exists to avoid conflicts and environment management chaos.

```bash
# Check if global configuration exists
# `translator init --global` writes `translator.toml`; `config.toml` is only
# accepted for backward compatibility with older installs.
test -f ~/.config/codebase-translate/translator.toml && echo "Global config exists" || echo "Global config not found"

# Check if project configuration exists
test -f .translator.toml && echo "Project config exists" || echo "Project config not found"

# Or use the tool's validate command to check
translator validate
```

**Rules**:

1. If global config exists → Do NOT create new global config, guide user to edit existing one
2. If project config exists → Do NOT create new project config, guide user to edit existing one
3. Only create configs when they don't exist

## Core Commands (Quick Reference)

All commands come from the same binary. Global options (`--config`, `--global-config`, `--log-level`, `--quiet`) can be placed before or after the subcommand.

| Command | Purpose |
|---------|---------|
| `translator translate [PATH] [OPTIONS]` | Translate files in a directory |
| `translator init [--global] [-f/--force]` | Initialize project/global configuration |
| `translator cache [--detailed]` | Show cache statistics (read-only) |
| `translator validate` | Validate configuration |
| `translator verify [PATH] [OPTIONS]` | Verify extraction rules |
| `translator clean [--cache\|--backup\|--all] [OPTIONS]` | Clean cache and backup files |
| `translator detect [PATH] [OPTIONS]` | Detect language script content in files |
| `translator status [--detailed]` | Show translation service status |

> Running `translator` without a subcommand does NOT translate anything; it prints a hint and the usage help. An explicit subcommand is always required.

For full per-command options, see [references/commands.md](references/commands.md).
For configuration file templates and environment variables, see [references/configuration.md](references/configuration.md).

## Typical Workflows

### First-time Translation of a Codebase

```bash
# 1. Navigate to the target codebase
cd /path/to/target-project

# 2. Check if configuration already exists
if test -f .translator.toml; then
    echo "Project config exists, will use existing config"
else
    # Initialize project configuration
    translator init
fi

# 3. Edit configuration (adjust as needed)
# nano .translator.toml

# 4. Validate configuration
translator validate

# 5. Verify extraction content
translator verify --format table

# 6. Dry-run preview
translator translate --dry-run

# 7. Execute translation
translator translate
```

### Daily Incremental Translation

```bash
# Direct translation (cache handles increments automatically)
translator translate

# Check cache status
translator cache --detailed

# Periodically clean old backups
translator clean --backup --older-than 30
```

## Common Issues

### 1. Configuration File Not Found

Ensure you are running commands from the **root directory of the target codebase**, or specify the configuration file path via the global `--config` flag:

```bash
translator --config /path/to/project/.translator.toml translate /path/to/project
```

Project config discovery starts at the target path and walks up at most 5 directory levels, stopping at a VCS repository root (`.git`/`.hg`/`.svn`).

### 2. Translation Provider Configuration Error

Run the validation command to check the configuration:

```bash
translator validate
# Detailed provider information
translator status --detailed
```

### 3. Cache Not Working

Check if caching is enabled in the configuration:

```toml
[cache]
enabled = true
mode = "local"
```

### 4. Files Not Being Translated

Use the `verify` command to check extraction rules (default output only shows
what the real translation pipeline would pick):

```bash
translator verify --detailed
# Also show potential matches that were filtered out
translator verify --all
```

## Best Practices

1. **Before first use**: Always run `translator verify` to check extraction content.
2. **Check existing configs**: Use Configuration Check API before creating new configs.
3. **Production environment**: Use `--dry-run` to preview changes.
4. **CI/CD Integration**: Drive operations via configuration files rather than command-line arguments.
5. **Backup Strategy**: Enable `writer.backup = true` (default).
6. **Cache Management**: Use `clean --cache/--backup --older-than N` regularly; `cache` itself is read-only.
7. **API Security**: Never commit real API keys to version control; use environment variables or `${VAR}` placeholders resolved from `.env`.
