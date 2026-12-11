# deploy — 构建与部署

本目录集中承载 `codebase-translate`（一次性 CLI 工具）的**发布构建**、**安装/卸载**与**示例配置**，作为"从源码到可用"的单一入口。设计与问题分析见 `../docs/plan/16-部署与发布目录设计方案.md`。

> 说明：下列命令统一用 `bash deploy/xxx.sh` 调用，无需脚本具备可执行位；若已 `chmod +x deploy/*.sh`，也可直接 `./deploy/xxx.sh`。

## 目录内容

| 路径 | 说明 |
| --- | --- |
| `build.sh` | 构建 release 产物，可选 strip，并打包为 `dist/codebase-translate-<version>-<os>-<arch>.tar.gz`（含 `SHA256SUMS`） |
| `install.sh` | 安装二进制到 `<prefix>/bin`，并将示例配置落位到配置目录 |
| `uninstall.sh` | 卸载二进制；`--purge` 可清理配置目录 |
| `config/translator.toml.example` | 全局配置示例（安装为 `<config_dir>/translator.toml`） |
| `config/translator.project.toml.example` | 项目配置示例（复制到目标项目根 `.translator.toml`） |
| `config/env.example` | 环境变量示例（安装为 `<config_dir>/.env`） |

> 根目录的 `translator.toml` / `.translator.toml` / `.env.example` 是集成测试 fixture，本目录示例与之解耦、面向安装分发。

## 构建

```bash
# 默认：release 构建 + strip + 打包到 dist/
bash deploy/build.sh

# 只编译不打包
bash deploy/build.sh --no-package

# 指定目标三元组
bash deploy/build.sh --target aarch64-unknown-linux-gnu
```

## 安装

```bash
# 用户级安装（默认前缀 $HOME/.local，无需 sudo）
bash deploy/install.sh

# 系统级安装
sudo bash deploy/install.sh --prefix /usr/local

# 仅安装二进制，不落位示例配置
bash deploy/install.sh --no-config

# 指定配置目录
bash deploy/install.sh --config-dir /etc/codebase-translate
```

安装后默认配置目录与配置加载器的搜索路径一致（`~/.config/codebase-translate/`），因此 `translator validate` 可直接命中。

## 卸载

```bash
# 仅删除二进制
bash deploy/uninstall.sh

# 一并清理配置目录（交互确认；CI 用 --yes）
bash deploy/uninstall.sh --purge --yes
```

## 配置落位说明

- 全局配置：`<config_dir>/translator.toml`（默认 `~/.config/codebase-translate/translator.toml`）。
- 敏感密钥：`<config_dir>/.env`，安装时**不覆盖**已存在的 `.env`（除非 `--force`）。
- 项目配置：将 `config/translator.project.toml.example` 复制为目标项目根的 `.translator.toml`，按项目调整后运行 `translator translate`。
