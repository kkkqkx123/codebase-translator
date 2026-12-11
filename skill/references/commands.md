# Codebase Translate — Command Reference

All options listed here are verified against the CLI implementation (`src/main.rs` and `src/commands/*`). Options marked **global** can be placed before or after the subcommand.

## Global Options

| Option | Description |
|--------|-------------|
| `--project-config <FILE>` / `--config <FILE>` | Project config file path (**global**) |
| `--global-config <FILE>` | Global config file path (**global**) |
| `--log-level <LEVEL>` | Log level (**global**) |
| `-q, --quiet` | Suppress all non-error output to terminal (**global**) |

## 1. translate

Translate files in a directory.

```bash
translator translate [PATH] [OPTIONS]
```

| Option | Description |
|--------|-------------|
| `PATH` | Target directory (default: `.`) |
| `-t, --target-lang <LANG>` | Target language code (e.g. `en`, `zh`) |
| `-s, --source-langs <LANGS>` | Source languages (comma-separated) |
| `-p, --provider <PROVIDER>` | Restrict this run to one provider (`deeplx`, `llm`, `tencent`) |
| `--include <PATTERNS>` | Include glob patterns (repeatable or comma-separated) |
| `--exclude <PATTERNS>` | Exclude glob patterns (repeatable or comma-separated) |
| `--concurrency <N>` | Concurrent file processing (min 1) |
| `--batch-size <N>` | Texts per translation request (min 1) |
| `--dry-run` | Preview only (`writer.preview_only = true`) |

Behavior notes:

- An explicitly selected `--provider` scopes the run to that single provider; the on-disk global config is never modified.
- A text report is saved to `<PATH>/.translator/report_{timestamp}.txt`.
- If any file fails, the command exits non-zero and points to the report directory.

## 2. init

Initialize configuration.

```bash
translator init            # Project config: ./.translator.toml
translator init --global   # Global config: <user config dir>/codebase-translate/translator.toml
translator init -f         # -f/--force: overwrite existing config (USE WITH CAUTION)
```

- Without `--force`, existing configs are never overwritten; the command prints the existing path and exits.
- On Linux/macOS the global config lands in `~/.config/codebase-translate/translator.toml`; on Windows `%APPDATA%\codebase-translate\translator.toml`.

## 3. cache

Show translation cache statistics (read-only).

```bash
translator cache
translator cache --detailed   # List every cache entry (file hash → file path)
```

> **There is no `--clear` option.** Clearing the cache is handled by the `clean` command (`translator clean --cache`).

## 4. validate

Validate current configuration (global + project). Takes no subcommand-specific options — use the global `--config` / `--global-config` flags to point at specific files.

```bash
translator validate
translator --config /path/to/.translator.toml validate
```

Checks: target language non-empty and not `auto`; effective providers (respecting `enabled_providers` and project provider fallback) are known and at least one has valid credentials.

## 5. verify

Verify extraction rules against real files. By default it shows only units that the real translation pipeline would translate.

```bash
translator verify [PATH] [OPTIONS]
```

| Option | Description |
|--------|-------------|
| `PATH` | Target file or directory (default: `.`) |
| `--pattern <PATTERN>` | Filter by pattern name |
| `--extension <EXT>` | Filter by file extension |
| `--category <CATEGORY>` | Filter by category (`comment`, `docstring`, `error`) |
| `--search <TEXT>` | Search for specific text |
| `-f, --format <FORMAT>` | Output format (default: `table`) |
| `-o, --output <FILE>` | Write results to a file instead of stdout |
| `-d, --detailed [BOOL]` | Show detailed match info (default `true`; `--detailed=false` to disable) |
| `-a, --all` | Show ALL potential matches, each annotated with `TRANSLATE yes/no` |
| `--show-stats [BOOL]` | Show statistics summary (default `true`) |

Examples:

```bash
translator verify ./src
translator verify ./src --extension rs
translator verify ./src --search "TODO"
translator verify ./src --format json --output results.json
```

## 6. clean

Clean cache and backup files. At least one target (`--cache`, `--backup`, or `--all`) is required.

```bash
translator clean --cache            # Clear the translation cache
translator clean --backup           # Delete backup files (*.bak)
translator clean --all              # Both
translator clean --all --older-than 7   # Only entries/files older than 7 days
translator clean --all --dry-run        # Show what would be deleted
translator clean --backup --backup-dir /path/to/backups
```

| Option | Description |
|--------|-------------|
| `--cache` | Clean cache files |
| `--backup` | Clean backup files |
| `--all` | Clean both cache and backup files |
| `--older-than <N>` | Only clean files/entries older than N days |
| `--dry-run` | Show what would be deleted without deleting |
| `--backup-dir <DIR>` | Backup directory path (default: `.translator/backups` or `writer.backup_dir`) |

## 7. detect

Detect language script content in files and generate a report.

```bash
translator detect [PATH] [OPTIONS]
```

| Option | Description |
|--------|-------------|
| `PATH` | Target file or directory (default: `.`) |
| `-l, --language <SCRIPT>` | Language family/script: `cjk`, `cyrillic`, `latin`, `arabic`, `hebrew`, `greek` |
| `-o, --output <FILE>` | Output file for the report (default: stdout) |
| `--verbose` | Show line-by-line details |
| `--include <PATTERNS>` | Include glob patterns (repeatable or comma-separated) |
| `--exclude <PATTERNS>` | Exclude glob patterns (repeatable or comma-separated) |
| `--respect-gitignore [BOOL]` | Respect `.gitignore` (default `true`) |

## 8. status

Show translation service status (effective providers, per-provider configuration, cache status).

```bash
translator status
translator status --detailed   # Show detailed provider information
```

## Report File Format

After `translate` completes, a text report is written to `<PATH>/.translator/report_{timestamp}.txt`. Actual sections (from `src/reporter/generator.rs`):

```text
============================================================
Translation Report
============================================================

Time:
  Start:      <YYYY-MM-DD HH:MM:SS>
  End:        <YYYY-MM-DD HH:MM:SS>
  Duration:   <seconds>
  Speed:      <files/s>

Files:
  Total:      <n>
  Processed:  <n>
  Skipped:    <n>
  Failed:     <n>

Translation Units:
  Total:      <n>
  Translated: <n>
  Progress:   <percent>

API Calls:
  Total:      <n>

Cache:
  Hits:       <n>
  Misses:     <n>
  Hit Rate:   <percent>

[Errors (n)]            # only when errors occurred
[Translator Statistics] # per-provider call/char/latency stats
[LLM Provider Statistics]
```
