//! Integration tests for format extractors and the incremental additions.
//!
//! Upstream implements Markdown/Markup/KeyValue extractors; this suite also
//! covers the additions kept by this patch: rst/adoc/srt/vtt (`DocFormat`),
//! filename dispatch (Makefile/Dockerfile/.env) and JSON string values.

use std::path::PathBuf;
use std::sync::Arc;

use codebase_translate::config::project::ExtractionConfig;
use codebase_translate::core::models::File;
use codebase_translate::parser::coordinator::ParserCoordinator;
use codebase_translate::parser::filtering::{ContentFilter, FilterConfig};
use codebase_translate::parser::ParserConfig;

fn zh_filter() -> Arc<ContentFilter> {
    let config = FilterConfig::default();
    Arc::new(
        ContentFilter::with_language_settings(&config, vec!["ZH".to_string()], "EN".to_string())
            .expect("Failed to create filter"),
    )
}

fn coordinator_with(extraction: ExtractionConfig) -> ParserCoordinator {
    ParserCoordinator::with_extraction_config(ParserConfig::default(), extraction, zh_filter())
        .expect("Failed to create coordinator")
}

fn test_file(content: &str, name: &str) -> File {
    File::new(PathBuf::from(name), content.as_bytes().to_vec(), "utf-8")
}

#[test]
fn rst_prose_extracted_and_code_skipped() {
    let rst = "标题\n====\n\n正文段落\n\n.. code-block:: rust\n\n    // 代码中文\n";
    let units = coordinator_with(ExtractionConfig::default())
        .parse_file(&test_file(rst, "guide.rst"))
        .expect("parse rst");

    let texts: Vec<String> = units.iter().map(|u| u.content.clone()).collect();
    assert!(texts.iter().any(|t| t == "标题"), "texts={:?}", texts);
    assert!(texts.iter().any(|t| t == "正文段落"), "texts={:?}", texts);
    assert!(
        !texts.iter().any(|t| t.contains("代码中文")),
        "texts={:?}",
        texts
    );
}

#[test]
fn srt_subtitle_extracted() {
    let srt =
        "1\n00:00:01,000 --> 00:00:02,000\n字幕一\n\n2\n00:00:03,000 --> 00:00:04,000\n字幕二\n";
    let units = coordinator_with(ExtractionConfig::default())
        .parse_file(&test_file(srt, "movie.srt"))
        .expect("parse srt");

    let texts: Vec<String> = units.iter().map(|u| u.content.clone()).collect();
    assert!(
        texts.iter().any(|t| t.contains("字幕一")),
        "texts={:?}",
        texts
    );
    assert!(
        texts.iter().any(|t| t.contains("字幕二")),
        "texts={:?}",
        texts
    );
    assert!(
        !texts.iter().any(|t| t.contains("-->")),
        "timeline leaked: {:?}",
        texts
    );
}

#[test]
fn makefile_comment_extracted_by_filename() {
    let makefile = "# 构建目标\nbuild:\n\techo hi\n";
    let units = coordinator_with(ExtractionConfig::default())
        .parse_file(&test_file(makefile, "Makefile"))
        .expect("parse makefile");

    assert!(
        units.iter().any(|u| u.content.contains("构建目标")),
        "makefile comment not extracted"
    );
}

#[test]
fn json_string_value_extracted() {
    let content = r#"{"greeting": "你好世界", "code": "hello"}"#;
    let units = coordinator_with(ExtractionConfig {
        string_literals: true,
        ..Default::default()
    })
    .parse_file(&test_file(content, "data.json"))
    .expect("parse json");

    assert!(
        units.iter().any(|u| u.content.contains("你好世界")),
        "json string value not extracted"
    );
}

#[test]
fn markdown_body_extracted_by_upstream() {
    let content = "# 标题\n\n这是段落。\n\n- 第一项\n- 第二项\n";
    let units = coordinator_with(ExtractionConfig::default())
        .parse_file(&test_file(content, "readme.md"))
        .expect("parse markdown");

    let texts: Vec<String> = units.iter().map(|u| u.content.clone()).collect();
    assert!(
        texts.iter().any(|t| t.contains("标题")),
        "texts={:?}",
        texts
    );
    assert!(
        texts.iter().any(|t| t.contains("这是段落")),
        "texts={:?}",
        texts
    );
}

#[test]
fn json_keys_are_not_translated() {
    let content = r#"{"greeting": "你好世界", "code": "hello"}"#;
    let units = coordinator_with(ExtractionConfig {
        string_literals: true,
        ..Default::default()
    })
    .parse_file(&test_file(content, "data.json"))
    .expect("parse json");

    let texts: Vec<String> = units.iter().map(|u| u.content.clone()).collect();
    assert!(texts.iter().any(|t| t.contains("你好世界")));
    assert!(!texts.iter().any(|t| t == "greeting" || t == "code"));
}

#[test]
fn comments_disabled_skips_markdown_and_html_comments() {
    let extraction = ExtractionConfig {
        comments: false,
        ..Default::default()
    };
    let coordinator = coordinator_with(extraction);

    let markdown = "正文。\n\n<!-- 不应提取 -->\n";
    let md_units = coordinator
        .parse_file(&test_file(markdown, "readme.md"))
        .expect("parse markdown");
    assert!(
        !md_units.iter().any(|u| u.content.contains("不应提取")),
        "markdown comment leaked"
    );

    let html = "<p>正文</p><!-- 不应提取 -->";
    let html_units = coordinator
        .parse_file(&test_file(html, "page.html"))
        .expect("parse html");
    assert!(
        !html_units.iter().any(|u| u.content.contains("不应提取")),
        "html comment leaked"
    );
}

#[test]
fn properties_and_env_values_are_extracted() {
    let coordinator = coordinator_with(ExtractionConfig::default());

    let properties = "greeting=你好世界\n! 注释\n";
    let prop_units = coordinator
        .parse_file(&test_file(properties, "messages.properties"))
        .expect("parse properties");
    assert!(prop_units.iter().any(|u| u.content == "你好世界"));

    let env = "GREETING=你好世界\n";
    let env_units = coordinator
        .parse_file(&test_file(env, "config/.env"))
        .expect("parse env");
    assert!(env_units.iter().any(|u| u.content == "你好世界"));
}

#[test]
fn markdown_structural_prefix_is_not_part_of_content() {
    let content = "# 标题\n\n- 第一项\n";
    let units = coordinator_with(ExtractionConfig::default())
        .parse_file(&test_file(content, "readme.md"))
        .expect("parse markdown");

    assert!(units.iter().any(|u| u.content == "标题"));
    assert!(units.iter().any(|u| u.content == "第一项"));
    assert!(!units.iter().any(|u| u.content.starts_with("# ")));
    assert!(!units.iter().any(|u| u.content.starts_with("- ")));
}
