# Cache Module Design

## 概述

Cache 模块提供翻译缓存系统，基于文件内容哈希实现智能增量翻译，避免重复翻译未修改的文件，提高 CI/CD 环境中的效率。

## 设计目的

1. **智能增量处理**：通过文件哈希机制，仅翻译修改过的文件
2. **性能优化**：减少重复计算与翻译成本
3. **CI/CD 友好**：支持本地/全局两种缓存位置，便于在流水线中持久化
4. **高效率存储**：使用二进制序列化和定长索引优化存储与检索

## 核心组件

### 1. BinaryCache

**位置**：`src/cache/binary.rs`

**职责**：
- 单文件二进制缓存实现
- 使用 MessagePack 序列化存储缓存条目
- 文件由文件头、数据区和索引区三部分组成
- 使用 CRC32 校验数据完整性

**关键字段**：
```rust
pub struct BinaryCache {
    config: CacheConfig,
    project_fingerprint: String,
    cache_file_path: PathBuf,
    entries: Arc<RwLock<HashMap<String, EntryState>>>,
    dirty: Arc<RwLock<bool>>,
}
```

其中 `EntryState` 区分内存中尚未落盘的 `Pending(Vec<u8>)` 与已写入文件的
`Committed { offset: u32, size: u32 }`。

**文件结构**：
```
[CBCACHE\x00][版本 u32][索引偏移 u64][索引大小 u64][校验和 u32]   // 32 字节文件头
[数据区：MessagePack 序列化的 CacheEntry]
[索引区：每条 72 字节 = 64 字节文件哈希 + 4 字节偏移 + 4 字节长度]
```

**主要 API**：
- `new(config, project_dir)` / `try_load_from_dir(cache_dir)`
- `get(file_hash, config_hash)` / `get_raw(file_hash)`
- `set(entry)`（立即落盘）/ `set_deferred(entry)` + `flush()`（批量延迟落盘）
- `invalidate(file_hash)` / `clear()` / `close()`
- `list_entries()` / `cleanup_orphaned(existing_hashes)` / `stats()`
- `project_fingerprint()`

### 2. DirectoryCache

**位置**：`src/cache/hierarchical.rs`

**职责**：
- 基于目录的缓存封装
- 仅在当前执行目录（项目目录）存储和检索
- 不做跨目录的层次化查找

**关键设计**：
- 内部持有一个 `BinaryCache`
- 对外提供 `get` / `set` / `set_deferred` / `flush` / `stats` / `clear` / `close`
- 适合单项目翻译场景

### 3. CacheFactory

**位置**：`src/cache.rs`（Rust 2018 模块文件，不是 `src/cache/mod.rs`）

**职责**：
- 统一缓存实例创建

**关键 API**：
```rust
impl CacheFactory {
    pub fn create(config: &CacheConfig, project_path: &str) -> Result<BinaryCache>;
    pub fn create_directory(config: &CacheConfig, project_path: &str) -> Result<DirectoryCache>;
}
```

`create` 返回 `BinaryCache`，`create_directory` 返回 `DirectoryCache`（工作流使用后者）。

## 技术选型

### 序列化格式
- **MessagePack**（`rmp-serde`）：紧凑的二进制序列化
  - 比 JSON 更紧凑
  - 无需额外压缩即可获得较好空间效率
  - Rust 生态成熟

### 哈希算法
- **SHA-256**：文件内容哈希（64 位十六进制字符串，索引区按 64 字节存储）
- **CRC32**：缓存文件完整性校验

### 并发控制
- **RwLock**：缓存条目表和 dirty 标记均为 `Arc<RwLock<_>>`
  - 允许多个并发读取
  - 写入时独占
  - 适合读多写少的缓存场景

## 关键设计要点

### 1. 缓存键设计

```rust
pub struct CacheEntry {
    pub file_hash: String,           // SHA-256 文件内容哈希
    pub file_path: String,           // 文件路径
    pub last_modified: i64,          // 文件修改时间（Unix 秒）
    pub is_translated: bool,         // 是否已完成翻译
    pub translation_timestamp: i64,  // 翻译完成时间（Unix 秒）
    pub created_at: SystemTime,      // 条目创建时间
    pub cache_mode: String,          // local / global
    pub project_fingerprint: String, // 项目指纹
    pub config_hash: String,         // 配置哈希，配置变化时缓存失效
}
```

缓存只保存文件级元数据，命中后跳过整个文件；不保存翻译单元内容。

### 2. 缓存失效机制

- **文件内容变化**：文件哈希变化导致查找不到旧条目
- **文件修改时间变化**：`CacheEntry::is_valid(current_modified_time)` 要求 `last_modified` 一致
- **配置变化**：`CacheEntry::is_config_valid(config_hash)` 校验配置哈希
- **项目变化**：条目中的 `project_fingerprint` 必须与当前项目指纹一致
- **手动清除**：`clear` 删除整个缓存文件，`invalidate` 删除指定哈希条目

### 3. 存储优化

- **索引优化**：72 字节定长索引条目，可按哈希快速定位
- **延迟写入**：`set_deferred` 只把条目放入内存，工作流结束时统一 `flush`，避免每个文件都重写整个缓存文件
- **原子落盘**：先写入带随机后缀的临时文件，再 `rename` 覆盖缓存文件

### 4. 线程安全

```rust
// BinaryCache 内部共享状态
entries: Arc<RwLock<HashMap<String, EntryState>>>,
dirty: Arc<RwLock<bool>>,
```

- `BinaryCache` 自身不要求包在 `Arc<RwLock<BinaryCache>>` 中
- 并发读通过 `entries` 读锁完成
- 落盘前先取快照，文件 I/O 期间不持有锁

## 性能考量

1. **内存效率**：
   - 使用紧凑的二进制格式
   - 已落盘条目按偏移读取，不常驻内存
   - 定长索引（72 字节/条目）

2. **I/O 效率**：
   - 单文件结构减少文件系统开销
   - 延迟写入把多次小写入合并为一次整文件重写
   - 索引区快速定位

3. **并发性能**：
   - 读写锁支持并发读取
   - 延迟写入避免写放大
   - `cleanup_orphaned` 批量清理失效条目

## 使用示例

```rust
use codebase_translate::cache::{CacheConfig, CacheFactory, CacheMode};

let config = CacheConfig {
    enabled: true,
    mode: CacheMode::Local,
    directory: ".translator".to_string(),
    format: "binary".to_string(),
};

let cache = CacheFactory::create_directory(&config, "/project/path")?;

// 检查缓存（file_hash 与 config_hash 均为当前值）
if let Some(entry) = cache.get(&file_hash, &config_hash)? {
    if entry.is_translated {
        // 跳过该文件
    }
}

// 延迟写入，工作流结束时统一 flush
cache.set_deferred(&cache_entry)?;
cache.flush()?;
```

## 扩展性

1. **新的缓存模式**：
   - 远程缓存（Redis、S3）
   - 分布式缓存
   - 内存缓存加速

2. **缓存策略**：
   - LRU 淘汰策略
   - TTL 生命周期
   - 增量持久化

3. **监控和分析**：
   - 缓存命中率统计
   - 缓存大小监控
   - 性能指标收集