# 语言转换目标（source_langs / target_lang）加固方案

> 状态：已实施
> 日期：2026-12-12
> 范围：配置校验、语言过滤、翻译 Provider 语言代码映射、LLM 提示词

## 背景

语言转换目标的完整流转链路为：

```
配置入口（默认值 / .translator.toml / CLI）
    → loader.validate()（normalize 转小写 + target 禁止 auto）
    → CLI 覆盖（不重新校验）            ← 问题 P1
    → 消费点 A：LanguageFilter（决定哪些文本值得翻译）
    → 消费点 B：file_processor（决定传给翻译 API 的语言参数）← 问题 P2/P3
    → 消费点 C：config_hash（语言参数参与缓存键，行为正确）
```

经代码审查发现语言代码约定在最薄弱处（CLI 入口与 Provider 边界）缺乏统一的
归一化层，且存在一个会导致 LLM 收不到目标语言的实质缺陷。本文档记录问题清单
与已实施的修改方案。

## 问题清单

### P1（高）CLI 覆盖绕过 normalize / validate

- 位置：`src/commands/translate.rs:55-61`
- `--target-lang / --source-langs` 在 `loader.load()`（含 validate → normalize）
  之后直接赋值，不再经过任何归一化与校验。
- 后果：
  1. `--target-lang AUTO` 不会被"目标禁止 auto"校验拦截（配置文件写 `AUTO`
     会报错，CLI 却放行），AUTO 会一路传给翻译 API；
  2. `--target-lang EN` 保持大写，与配置文件路径归一化后的 `"en"` 产生
     不同的 config_hash，同一语义的两次运行缓存不命中；
  3. CLI 传大写 `"ZH"` 时与腾讯云声明的小写语言表冲突。

### P2（高）LLM AUTO 分支丢失目标语言（bug）

- 位置：`src/translator/llm/provider.rs`（`build_user_prompt`）
- AUTO 分支生成的提示词为
  `"Auto-detect the source language and translate:\n\n{text}"`，
  **不含 target_lang**，默认系统提示也没有目标语言——LLM 不知道要翻译成什么。
- 既有测试只断言 `prompt.contains("Auto-detect")`，未发现该缺陷。

### P3（中）语言代码大小写约定未在 Provider 层落地

- `TranslateConfig::normalize` 的注释明确约定：Tencent 要求小写、DeepLX
  接受大写、LLM 使用语言名；但实现只是"全局统一小写"，没有按 Provider 归一化。
- `DeepLXTranslator` 将小写（或 CLI 的大写）语言代码原样放入请求体；
  `TencentTranslator` 同样原样透传，完全依赖服务端宽容。
- `file_processor` 传小写 `"auto"`，而 LLM provider 判断 `== "AUTO"`（大写）
  → **永远不命中**；同时 `supported_source_langs()` 声明的是 `"AUTO"`，
  自相矛盾。
- `Translator` trait 暴露的 `supported_source_langs / supported_target_langs`
  没有任何调用方用于校验，未闭环。

### P4（中）"已译检测"仅覆盖 EN/ZH/JA/KO 四种目标语言

- 位置：`src/parser/filtering/checks/language.rs`（`is_target_language`）
- 其余目标语言走 `_ => false`：AUTO 模式 + 目标为 DE/FR/ES/IT/PT/RU 时，
  "已是目标语言"的文本不会被排除，会被反复送翻（翻译结果再翻译，
  存在幂等性风险）。

### P5（中）语言代码无白名单校验，拼写错误静默放行

- `LanguageFilter::contains_source_language` 与 `LanguageOnlyFilter` 对
  未识别语言代码 `_ => return true`（全部放行），用户拼错
  `--source-langs chiness` 不会有任何提示。
- 与本项目"glob / regex 启动即 fail fast"的校验哲学不一致。

### P6（低）细节不一致

- `ProjectConfig::get_source_langs()` 兜底返回大写 `"AUTO"`，而
  `TranslateConfig::default()` 是小写 `"auto"`，两处默认值表示法不统一。
- QuickDetector 仅采样前 128 字符，长注释后半段才出现的 CJK 会漏检
  （精度/性能折衷，已知限制，不在本次修改范围）。

## 修改方案（已实施）

### 1. 语言代码工具层（P3 / P5 基础）

新增 `src/translator/common.rs` 语言工具函数，作为配置校验与 Provider 映射
的唯一事实来源：

- `is_supported_target_lang(code)` — 目标语言白名单：en/zh/ja/ko/de/fr/es/it/pt/ru；
- `is_known_source_lang(code)` — 源语言白名单：上述 + auto + 区域/书写变体
  （en-us/en-gb/zh-cn/zh-tw/hans/hant）+ 仅参与本地过滤的 uk/bg/ar；
- `is_known_extract_lang(code)` — `filter.extract_languages` 白名单
  （语言专用提取仅支持脚本级判定）；
- `is_auto_lang(code)` — 大小写不敏感的 AUTO 判定；
- `normalize_lang_deeplx(code)` — 大写化；`auto`/空 → 空字符串（请求体中
  省略 `source_lang`，由服务端自动检测，避免上游 DeepL 收到非法源语言）；
- `normalize_lang_tencent(code)` — 小写化；
- `language_display_name(code)` — 语言代码 → 英文名（LLM 提示词使用，
  未知代码原样大写返回）。

### 2. Provider 侧归一化（P3）

- `deeplx.rs`：请求构建时 `source_lang / target_lang` 经
  `normalize_lang_deeplx` 归一化；
- `tencent.rs`：请求构建时经 `normalize_lang_tencent` 归一化；
- `llm/provider.rs`：
  - AUTO 判定改用 `is_auto_lang`（大小写不敏感，修复 `auto` 不命中）；
  - 默认提示词统一使用语言名：AUTO 分支改为
    `"Auto-detect the source language and translate to {语言名}"`
    （**修复 P2 丢失目标语言**）；显式分支为
    `"Translate from {源语言名} to {目标语言名}"`；
  - 自定义 `custom_user_prompt` 模板保持 `{source_lang}/{target_lang}`
    原样替换（向后兼容，不改变既有用户模板语义）。

### 3. "已译检测"补齐（P4）

- `strategy.rs`：新增 `is_one_of_languages(text, &[whatlang::Lang])`，
  复用与 `is_english` 相同的置信度策略（≥3 个字母且 confidence ≥ 0.1）；
- `language.rs` `is_target_language`：
  - `RU/UK/BG`：包含西里尔字符且非拉丁主导 → 视为已译；
  - `DE/FR/ES/IT/PT`：纯拉丁文本且 whatlang 高置信判定为对应语言 → 视为已译；
    低置信（短文本、纯 ASCII 短片段）保持既有行为继续送翻，不引入新的漏翻。
- 未识别源语言代码：保持放行作为运行时兜底，但增加 `warn!` 日志，
  使拼写错误在日志中可见（配置层同时 fail fast，见第 4 条）。

### 4. 配置层 fail fast（P1 / P5）

- `project.rs`：新增 `TranslateConfig::validate_lang()`（target 非空、
  禁止 auto、必须在目标语言白名单内；source_langs 每项必须在源语言
  白名单内），`ProjectConfig::validate()` 调用它并追加
  `filter.extract_languages` 白名单校验；
- `translate.rs`：CLI 覆盖后先 normalize（trim + 小写化，空项过滤），
  再调用 `validate_lang()` —— 与配置文件路径行为完全一致；
  CLI 的 `--target-lang EN` 与配置文件 `target_lang = "en"` 现在产生
  相同的 config_hash，缓存不再因大小写而失效。

### 5. 表示法统一（P6）

- `get_source_langs()` 兜底值由 `"AUTO"` 改为 `"auto"`，与默认配置一致
  （所有判定点均为大小写不敏感，行为不变）。

## 影响面与兼容性

| 场景 | 之前 | 之后 |
| --- | --- | --- |
| `--target-lang AUTO` | 放行，AUTO 传给 API | 启动报错（与配置文件一致） |
| `--target-lang EN` / 配置 `"en"` | config_hash 不同，缓存双份 | 统一归一化，同一缓存 |
| `--source-langs chiness` | 静默全放行 | 启动报错并列出支持的语言 |
| LLM + AUTO（默认提示词） | 提示词无目标语言 | 明确 "translate to Chinese" 等 |
| DeepLX + `auto` 源 | 请求体带 `source_lang: "auto"` | 省略字段，服务端自动检测 |
| DeepLX + 任意大小写 | 原样透传 | 统一大写（`ZH`） |
| 腾讯云 + 任意大小写 | 原样透传 | 统一小写（`zh`） |
| AUTO + target=DE，已译德语文本 | 反复送翻 | 高置信时跳过 |
| 自定义 LLM 提示词模板 | `{source_lang}`/`{target_lang}` 原样替换 | 不变 |

## 验证

```shell
cargo test --lib                          # 单元测试（common/language/project/provider）
cargo test --test translator_integration  # Provider 集成
cargo test --test parser_integration      # 语言过滤集成
cargo clippy --all-targets --all-features # lint
```

> 注意：本次修改在无 Rust 工具链的环境中完成，未经本地编译验证，
> 应用 patch 后请先执行上述命令确认。

## 已知限制（未修改，记录在案）

- QuickDetector 采样前 128 字符：长文本后半段才出现的 CJK 在
  `has_chinese/is_latin` 启发式中会漏检（`is_english` 的 whatlang 检测
  使用全文，不受影响）；
- 拉丁系目标的"已译检测"依赖 whatlang，纯 ASCII 短片段（少于 3 个字母或
  confidence < 0.1）无法可靠归属，保持继续送翻（与 README 中已知限制一致）；
- `supported_source_langs / supported_target_langs` 仍未接入运行时校验
  （配置层白名单已覆盖主要风险，trait 方法留作后续 Provider 能力协商使用）。
