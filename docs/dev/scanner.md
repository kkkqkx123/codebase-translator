# Scanner Module Design

## 概述

Scanner 模块提供文件系统扫描功能，根据 include/exclude 模式筛选文件，支持 `.gitignore` 规则，为翻译系统提供文件发现和过滤能力。

## 设计目的

1. **文件发现**：递归扫描目录树，发现候选文件
2. **模式过滤**：使用 glob 模式过滤文件
3. **Gitignore 集成**：尊重 `.gitignore` 规则
4. **高效扫描**：预编译模式，减少重复匹配开销

## 核心组件

### 1. Scanner Trait

**位置**：`src/scanner/trait.rs`

**职责**：
- 定义扫描器接口
- 提供统一的扫描方法

**关键类型**：
```rust
pub trait Scanner: Send + Sync {
    fn scan(&self, opts: ScanOptions) -> Result<Vec<FileEntry>>;
}

pub struct ScanOptions {
    pub root_path: String,
    pub include_patterns: Vec<String>,
    pub exclude_patterns: Vec<String>,
    pub follow_symlinks: bool,
    pub respect_gitignore: bool,
    pub gitignore_patterns: Vec<String>,
    pub gitignore_path: Option<PathBuf>,
}
```

### 2. FSScanner

**位置**：`src/scanner/walker.rs`

**职责**：
- 文件系统扫描器实现
- 递归遍历目录
- 预编译 include/exclude glob
- 应用 gitignore 与过滤规则

**关键结构**：
```rust
pub struct FSScanner;

struct CompiledPatterns {
    include: GlobSet,
    exclude: GlobSet,
    exclude_dir_prefixes: Vec<String>,
}
```

**主要 API**：
- `FSScanner::new()`
- `Scanner::scan(opts)`
- 单文件根路径时走 `scan_single_file`

**扫描流程**：
1. `canonicalize` 根路径并校验存在
2. 根路径是文件时只检查该文件
3. 根路径是目录时递归遍历：
   - 符号链接按 `follow_symlinks` 选择跳过/跟随
   - 目录按 exclude 与 gitignore 剪枝
   - 文件按 include/exclude 与 gitignore 过滤
4. 以 `FileEntry` 返回（含绝对路径、相对路径、大小、修改时间）

**设计要点**：
- 使用 `globset` 预编译 include/exclude，一次构建、整次扫描复用
- 排除模式以 `/**` 结尾时同时剪枝其基础目录（例如 `vendor/**` 会跳过 `vendor` 目录本身）
- include/exclude 优先匹配相对路径；匹配不到时回退到文件名匹配（兼容 `*.min.js` 这类模式）
- 目录 `canonicalize` 后记录 visited，避免符号链接成环

### 3. GitignoreMatcher

**位置**：`src/scanner/gitignore.rs`

**职责**：
- 解析和匹配 `.gitignore` 风格规则
- 自研实现，不依赖 `ignore` crate

**关键 API**：
```rust
pub struct GitignoreMatcher {
    patterns: Vec<GitignorePattern>,
    base_dir: PathBuf,
}

impl GitignoreMatcher {
    pub fn new(patterns: Vec<String>, base_dir: impl AsRef<Path>) -> Self;
    pub fn from_file(gitignore_path: impl AsRef<Path>) -> std::io::Result<Self>;
    pub fn from_path(gitignore_path: impl AsRef<Path>) -> std::io::Result<Self>;
    pub fn is_ignored(&self, path: &Path) -> bool;
}
```

**内部模式字段**：
```rust
struct GitignorePattern {
    original: String,
    negated: bool,   // 以 ! 开头
    dir_only: bool,  // 以 / 结尾
    anchored: bool,  // 以 / 开头
    globstar: bool,  // 含 **
}
```

**支持的模式**：
- 通配符：`*`、`**`、`?`
- 否定：`!pattern`（按顺序覆盖之前结果）
- 目录匹配：`pattern/`
- 锚定：`/pattern`
- 扩展名：`*.rs`

**设计要点**：
- `is_ignored` 将路径相对 `base_dir` 后再匹配
- 空行与 `#` 注释被忽略
- 否定规则在遍历过程中按顺序生效（后出现的规则覆盖前面的结果）
- `load_gitignore` 会把根目录 `.gitignore` 与 `opts.gitignore_patterns` 合并；
  若指定 `gitignore_path` 则使用该文件

### 4. FileEntry

**位置**：`src/core/models.rs`

**职责**：
- 表示扫描到的文件及其元数据

**关键字段**：
```rust
pub struct FileEntry {
    pub path: PathBuf,          // 绝对路径
    pub relative_path: PathBuf, // 相对于扫描根的路径
    pub size: u64,              // 文件大小（字节）
    pub modified: SystemTime,   // 最后修改时间
}
```

> 当前 `FileEntry` 不包含 `is_file` / `is_symlink` 字段；文件类型在遍历时由
> `std::fs::FileType` 判断。

## 技术选型

### Gitignore 解析
- **自研 `GitignoreMatcher`**
  - 支持常见 gitignore 语法
  - 无额外 crate 依赖
  - 便于控制相对路径语义

### 模式匹配
- **globset**（`glob` 也作为依赖保留）
  - 预编译 GlobSet
  - 跨平台路径分隔符归一化（匹配时把 `\` 转为 `/`）

### 文件系统操作
- **std::fs**
  - 跨平台
  - 使用 `canonicalize` 归一化目录，`metadata` 获取大小/时间

## 关键设计要点

### 1. 目录遍历

```rust
fn walk_dir(
    &self,
    dir: &Path,
    root: &Path,
    opts: &ScanOptions,
    entries: &mut Vec<FileEntry>,
    file_count: &mut usize,
    gitignore: &Option<GitignoreMatcher>,
    visited: &mut HashSet<PathBuf>,
    compiled: &CompiledPatterns,
) -> Result<()>
```

**要点**：
- 进入目录前先 `canonicalize` 并检查 `visited`
- `read_dir` 的每一项通过 `entry.file_type()` 判断类型，避免额外 `stat`
- 符号链接：不跟随则直接跳过；跟随则解析目标，目标为目录时递归、为文件时按规则纳入
- 目录先经 `should_exclude_dir`，文件再经 `should_include_file`

### 2. 模式过滤

```rust
fn include_file(&self, path: &Path, root: &Path) -> bool {
    let relative = path.strip_prefix(root).unwrap_or(path);
    let rel_str = relative.to_string_lossy().replace('\\', "/");

    if !self.include.is_empty() {
        let matched = self.include.is_match(&rel_str)
            || relative
                .file_name()
                .map(|n| self.include.is_match(n.to_string_lossy().as_ref()))
                .unwrap_or(false);
        if !matched {
            return false;
        }
    }

    !(self.exclude.is_match(&rel_str)
        || relative
            .file_name()
            .map(|n| self.exclude.is_match(n.to_string_lossy().as_ref()))
            .unwrap_or(false))
}
```

**设计要点**：
- include 为空表示不限制
- exclude 命中即排除
- 目录排除支持 `dir/**` 基础目录剪枝

### 3. 隐藏目录处理

当前实现**不维护固定隐藏目录黑名单**（如 `.git`、`node_modules`、`target`）。
这些目录通常通过以下方式排除：
- 项目配置的 `[exclude].patterns`
- 根目录 `.gitignore` 或 `[exclude].gitignore_patterns`

扫描器自身只做路径遍历与 include/exclude/gitignore 过滤。
如需默认忽略某些目录，请在配置中显式声明。

### 4. 路径归一化

- 根目录与遍历目录使用 `canonicalize`
- 单个文件扫描时，相对路径取文件名
- 目录扫描时，相对路径为 `path.strip_prefix(root)`
- glob 匹配前把 Windows 分隔符统一为 `/`

### 5. 符号链接处理

```rust
if file_type.is_symlink() {
    if !opts.follow_symlinks {
        continue;
    }

    let target_metadata = match std::fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(_) => continue, // 断链跳过
    };

    if target_metadata.is_dir() {
        if self.should_exclude_dir(&path, root, compiled, gitignore) {
            continue;
        }
        self.walk_dir(&path, root, opts, entries, file_count, gitignore, visited, compiled)?;
    } else if target_metadata.is_file()
        && self.should_include_file(&path, root, compiled, gitignore)
    {
        self.push_file_entry(&path, root, target_metadata, entries, file_count)?;
    }
    continue;
}
```

## 使用示例

### 基本扫描

```rust
use codebase_translate::scanner::{FSScanner, ScanOptions, Scanner};

let scanner = FSScanner::new();

let opts = ScanOptions {
    root_path: "/workspace".to_string(),
    include_patterns: vec!["**/*.rs".to_string(), "**/*.py".to_string()],
    exclude_patterns: vec!["**/target/**".to_string()],
    follow_symlinks: false,
    respect_gitignore: true,
    gitignore_patterns: vec![],
    gitignore_path: None,
};

let entries = scanner.scan(opts)?;
for entry in entries {
    println!("{}", entry.path.display());
}
```

### 自定义 Gitignore

```rust
let opts = ScanOptions {
    root_path: "/workspace".to_string(),
    include_patterns: vec!["**/*.rs".to_string()],
    exclude_patterns: vec![],
    follow_symlinks: false,
    respect_gitignore: true,
    gitignore_patterns: vec![
        "**/tests/**".to_string(),
        "**/examples/**".to_string(),
    ],
    gitignore_path: Some(Path::new("/custom/.gitignore").into()),
};
```

### 仅扫描单个文件

```rust
let opts = ScanOptions {
    root_path: "/workspace/src/main.rs".to_string(),
    include_patterns: vec!["**/*.rs".to_string()],
    exclude_patterns: vec![],
    follow_symlinks: false,
    respect_gitignore: true,
    gitignore_patterns: vec![],
    gitignore_path: None,
};
```

根路径为文件时，扫描器只判断该文件是否命中 include/exclude/gitignore。

## 性能考量

1. **并行扫描**（待实现）：
   - 多线程扫描不同子目录
   - 工作窃取调度
2. **模式编译**：
   - 每次扫描构建一次 `GlobSet`，不在每个文件上重复编译
3. **系统调用优化**：
   - 使用 `DirEntry::file_type()` 避免额外 `stat`
   - `canonicalize` 仅用于目录去环
4. **内存效率**：
   - 一次性返回 `Vec<FileEntry>`
   - `FileEntry` 只保存路径与基础元数据

## 扩展性

1. **新的扫描器**：
   - Git 仓库扫描器（使用 `git ls-files`）
   - 远程对象存储扫描器
2. **高级过滤**：
   - 文件内容过滤
   - 文件大小过滤（当前由工作流 `limits.max_file_size` 承担）
   - 修改时间过滤
3. **事件驱动**：
   - 文件发现事件
   - 进度回调
   - 取消支持
4. **缓存层**：
   - 文件列表缓存
   - 增量扫描
   - 文件监控