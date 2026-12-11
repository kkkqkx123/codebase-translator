use std::path::{Path, PathBuf};

use crate::core::error::{Result, TranslateError};

use super::{env::EnvLoader, global::GlobalConfig, project::ProjectConfig};

/// Configuration loader
pub struct ConfigLoader {
    /// Global config file path
    global_config_path: Option<PathBuf>,
    /// Project config file path
    project_config_path: Option<PathBuf>,
    /// Directory from which project config discovery starts
    project_search_root: Option<PathBuf>,
}

impl ConfigLoader {
    /// Create a new config loader
    pub fn new() -> Self {
        Self {
            global_config_path: None,
            project_config_path: None,
            project_search_root: None,
        }
    }

    /// Set global config path
    pub fn with_global_config<P: AsRef<Path>>(mut self, path: P) -> Self {
        self.global_config_path = Some(path.as_ref().to_path_buf());
        self
    }

    /// Set project config path
    pub fn with_project_config<P: AsRef<Path>>(mut self, path: P) -> Self {
        self.project_config_path = Some(path.as_ref().to_path_buf());
        self
    }

    /// Set the directory from which project config discovery starts.
    ///
    /// Commands that operate on an explicit target path (for example
    /// `translate <path>`) use this so that `.translator.toml` is read from
    /// the target project rather than from the process working directory.
    pub fn with_project_search_root<P: AsRef<Path>>(mut self, path: P) -> Self {
        self.project_search_root = Some(path.as_ref().to_path_buf());
        self
    }

    /// Load global configuration
    ///
    /// Configuration priority (from high to low):
    /// 1. System environment variables
    /// 2. Environment variables from .env files
    /// 3. Values from global config file (supports ${VAR} placeholders)
    /// 4. Default values
    ///
    /// Config file search paths (by priority):
    /// 1. Directory specified by TRANSLATOR_CONFIG_HOME environment variable
    /// 2. Executable directory
    /// 3. Current working directory
    /// 4. User config directory
    pub fn load_global(&self) -> Result<GlobalConfig> {
        let path = self
            .global_config_path
            .clone()
            .or_else(Self::find_global_config_path);

        // Step 1: Load .env files first so that placeholders can be expanded.
        let env_files = Self::find_env_files();
        if !env_files.is_empty() {
            for env_file in &env_files {
                let env_loader = EnvLoader::new(vec![env_file.clone()]);
                if let Err(e) = env_loader.load() {
                    tracing::warn!("Failed to load .env file {}: {}", env_file, e);
                }
            }
        }

        // Step 2: Parse the config file. A missing global config file is NOT an
        // error: fall back to the built-in defaults. Parsing happens before
        // placeholder expansion so that a value containing quotes or newlines
        // cannot break the TOML document.
        let mut config: GlobalConfig = match path {
            Some(path) if path.exists() => {
                let content = std::fs::read_to_string(&path)?;
                toml::from_str(&content).map_err(|e| {
                    TranslateError::Config(format!(
                        "Failed to parse config file {}: {}",
                        path.display(),
                        e
                    ))
                })?
            }
            _ => GlobalConfig::default(),
        };

        // Step 3: Expand `${VAR}` placeholders on string fields.
        config.expand_env_vars();

        // Step 4: Apply environment variable overrides.
        config.apply_env_vars();

        // Step 5: Validate configuration.
        if let Err(e) = config.validate() {
            return Err(TranslateError::Config(format!(
                "Configuration validation failed: {}",
                e
            )));
        }

        Ok(config)
    }

    /// Load project configuration
    ///
    /// If no project config file is found, returns default configuration.
    /// This allows the tool to work without a project-level config file,
    /// using sensible defaults.
    pub fn load_project(&self) -> Result<ProjectConfig> {
        let path = self.project_config_path.clone().or_else(|| {
            let start = self
                .project_search_root
                .clone()
                .or_else(|| std::env::current_dir().ok())?;
            Self::find_project_config(&start)
        });

        // If no config file found, use default configuration
        let Some(path) = path else {
            return Ok(ProjectConfig::default());
        };

        if !path.exists() {
            return Ok(ProjectConfig::default());
        }

        let content = std::fs::read_to_string(&path)?;
        let mut config: ProjectConfig = toml::from_str(&content)?;
        config.expand_env_vars();
        config.normalize_patterns();
        if let Err(e) = config.validate() {
            return Err(TranslateError::Config(format!(
                "Project config validation failed: {}",
                e
            )));
        }
        Ok(config)
    }

    /// Load both global and project configs
    ///
    /// Configuration priority (from high to low):
    /// 1. Environment variables
    /// 2. ProjectConfig.logging (only non-default values)
    /// 3. GlobalConfig.logging
    /// 4. Default values
    pub fn load(&self) -> Result<(GlobalConfig, ProjectConfig)> {
        let mut global = self.load_global()?;
        let project = self.load_project()?;

        // Merge logging configuration: project config overrides global config.
        // A patch type is used so that a project can override any field,
        // including setting it back to the default value.
        if let Some(ref project_logging) = project.logging {
            project_logging.apply(&mut global.logging);

            // The patch may contain invalid values, and environment variables
            // (the highest priority) may override it afterwards.
            global.apply_env_vars();
            crate::logger::validate_config(&global.logging).map_err(|e| {
                TranslateError::Config(format!("Logging configuration error: {}", e))
            })?;
        }

        // Validate the providers that the runtime will actually use. When
        // `enabled_providers` is empty this falls back to the project provider,
        // which `load_global` alone cannot see.
        global.validate_effective_providers(&project).map_err(|e| {
            TranslateError::Config(format!("Configuration validation failed: {}", e))
        })?;

        Ok((global, project))
    }

    /// Find project config by searching up the directory tree.
    ///
    /// The search starts at the target directory (or the parent directory when
    /// a file is given), walks up at most `MAX_SEARCH_DEPTH` levels, and stops
    /// at a VCS repository root so that a parent repository's config is never
    /// picked up by accident.
    fn find_project_config(start_dir: &Path) -> Option<PathBuf> {
        const MAX_SEARCH_DEPTH: usize = 5;
        const CONFIG_NAME: &str = ".translator.toml";

        let mut current = Some(Self::normalize_search_root(start_dir));
        let mut depth = 0;
        while let Some(dir) = current {
            if depth > MAX_SEARCH_DEPTH {
                break;
            }
            let path = dir.join(CONFIG_NAME);
            if path.exists() {
                return Some(path);
            }
            if Self::is_repo_root(&dir) {
                break;
            }
            current = dir.parent().map(Path::to_path_buf);
            depth += 1;
        }

        None
    }

    /// Resolve a search root to an absolute directory path.
    fn normalize_search_root(start: &Path) -> PathBuf {
        let dir = match std::fs::canonicalize(start) {
            Ok(path) => path,
            Err(_) => {
                if start.is_absolute() {
                    start.to_path_buf()
                } else {
                    std::env::current_dir()
                        .map(|cwd| cwd.join(start))
                        .unwrap_or_else(|_| start.to_path_buf())
                }
            }
        };
        if dir.is_file() {
            dir.parent().map(Path::to_path_buf).unwrap_or(dir)
        } else {
            dir
        }
    }

    /// Whether `dir` contains VCS metadata marking it as a repository root.
    fn is_repo_root(dir: &Path) -> bool {
        [".git", ".hg", ".svn"]
            .iter()
            .any(|marker| dir.join(marker).exists())
    }

    /// Get global config search paths (by priority)
    fn get_global_config_search_paths() -> Vec<PathBuf> {
        let mut paths = Vec::new();

        // 1. Explicit config home. `config.toml` is accepted here for
        // backwards compatibility with older installs.
        if let Ok(config_home) = std::env::var("TRANSLATOR_CONFIG_HOME") {
            let home = PathBuf::from(config_home);
            paths.push(home.join("translator.toml"));
            paths.push(home.join("config.toml"));
        }

        // 2. Current working directory: only the unambiguous file name, so a
        // generic `config.toml` belonging to another tool is never loaded.
        if let Ok(cwd) = std::env::current_dir() {
            paths.push(cwd.join("translator.toml"));
        }

        // 3. User config directory (`translator.toml` preferred, `config.toml`
        // kept for compatibility with existing installations).
        if let Some(config_dir) = dirs::config_dir() {
            let dir = config_dir.join("codebase-translate");
            paths.push(dir.join("translator.toml"));
            paths.push(dir.join("config.toml"));
        }

        // 4. Executable directory (portable installs).
        if let Ok(exe_path) = std::env::current_exe() {
            if let Some(exe_dir) = exe_path.parent() {
                paths.push(exe_dir.join("translator.toml"));
            }
        }

        paths
    }

    /// Find global config path by searching in priority order
    /// Find global config path by searching in priority order
    pub fn find_global_config_path() -> Option<PathBuf> {
        Self::get_global_config_search_paths()
            .into_iter()
            .find(|path| path.exists())
    }

    /// Get .env file search paths (by priority)
    fn get_env_file_search_paths() -> Vec<PathBuf> {
        let mut paths = Vec::new();

        // 1. Current working directory: project-local secrets win over any
        // configuration installed elsewhere.
        if let Ok(cwd) = std::env::current_dir() {
            paths.push(cwd);
        }

        // 2. Global config file directory
        if let Some(global_path) = Self::find_global_config_path() {
            if let Some(global_dir) = global_path.parent() {
                paths.push(global_dir.to_path_buf());
            }
        }

        // 3. Executable directory (portable installs)
        if let Ok(exe_path) = std::env::current_exe() {
            if let Some(exe_dir) = exe_path.parent() {
                paths.push(exe_dir.to_path_buf());
            }
        }

        paths
    }

    /// Find all .env files in search paths
    fn find_env_files() -> Vec<String> {
        let mut files = Vec::new();
        let mut seen = std::collections::HashSet::new();

        for dir in Self::get_env_file_search_paths() {
            if seen.contains(&dir) {
                continue;
            }
            seen.insert(dir.clone());

            let env_file = dir.join(".env");
            if env_file.exists() {
                files.push(env_file.to_string_lossy().to_string());
            }
        }

        files
    }

    /// Save global configuration to a specific path
    ///
    /// NOTE: This method does NOT check if the file already exists.
    /// The caller is responsible for checking and confirming overwrite.
    pub fn save_global(&self, config: &GlobalConfig, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let content = toml::to_string_pretty(config)?;
        std::fs::write(path, content)?;
        Ok(())
    }

    /// Save project configuration
    pub fn save_project(&self, config: &ProjectConfig, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let content = toml::to_string_pretty(config)?;
        std::fs::write(path, content)?;
        Ok(())
    }
}

impl Default for ConfigLoader {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_load_project_config() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let config_path = temp_dir.path().join(".translator.toml");

        let config_content = r#"
[translate]
target_lang = "zh"
source_langs = ["en"]

[cache]
enabled = true
directory = ".translator"
"#;

        std::fs::write(&config_path, config_content).expect("Failed to write config file");

        let loader = ConfigLoader::new().with_project_config(&config_path);
        let config = loader
            .load_project()
            .expect("Failed to load project config");

        assert_eq!(config.translate.target_lang, "zh");
        assert_eq!(config.translate.source_langs, vec!["en"]);
        assert!(config.cache.enabled);
        assert_eq!(config.cache.directory, ".translator");
    }

    #[test]
    fn test_default_config() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let original_dir = std::env::current_dir().expect("Failed to get current dir");

        // Create an empty .translator.toml file to avoid searching up the directory tree
        let config_path = temp_dir.path().join(".translator.toml");
        std::fs::write(&config_path, "").expect("Failed to create empty config file");

        std::env::set_current_dir(temp_dir.path()).expect("Failed to set current dir");

        let loader = ConfigLoader::new();
        let config = loader
            .load_project()
            .expect("Failed to load project config");

        assert_eq!(config.translate.target_lang, "en");
        assert!(!config.writer.preview_only);
        assert!(config.writer.backup);

        // Restore original directory - temp_dir must stay alive until this succeeds
        let restore_result = std::env::set_current_dir(&original_dir);

        // Ensure temp_dir is not dropped before we restore the directory
        drop(temp_dir);

        restore_result.expect("Failed to restore current dir");
    }

    #[test]
    fn test_find_project_config() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let config_path = temp_dir.path().join(".translator.toml");

        std::fs::write(&config_path, "").expect("Failed to write config file");

        let found_path = ConfigLoader::find_project_config(temp_dir.path());
        assert_eq!(found_path, Some(config_path));
    }

    #[test]
    fn test_find_project_config_not_found() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");

        let found_path = ConfigLoader::find_project_config(temp_dir.path());
        assert_eq!(found_path, None);
    }

    #[test]
    fn test_project_config_validation() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let config_path = temp_dir.path().join(".translator.toml");

        let config_content = r#"
[translate]
target_lang = "AUTO"
"#;

        std::fs::write(&config_path, config_content).expect("Failed to write config file");

        let loader = ConfigLoader::new().with_project_config(&config_path);
        let result = loader.load_project();

        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("target language cannot be auto"));
    }

    #[test]
    fn test_normalize_patterns() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let config_path = temp_dir.path().join(".translator.toml");

        let config_content = r#"
[include]
patterns = ["  **/*.rs  ", "  **/*.go  "]

[exclude]
patterns = ["  vendor/**  "]
"#;

        std::fs::write(&config_path, config_content).expect("Failed to write config file");

        let loader = ConfigLoader::new().with_project_config(&config_path);
        let config = loader
            .load_project()
            .expect("Failed to load project config");

        assert_eq!(config.include.patterns, vec!["**/*.rs", "**/*.go"]);
        assert_eq!(config.exclude.patterns, vec!["vendor/**"]);
    }

    /// Test that project logging config with default values doesn't override global config
    #[test]
    fn test_project_logging_default_not_override_global() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let global_config_path = temp_dir.path().join("config.toml");
        let project_config_path = temp_dir.path().join(".translator.toml");

        // Global config with custom logging settings
        let global_config_content = r#"
provider = "DeepLX"

[logging]
level = "debug"
format = "json"
output = "file"
file = "custom.log"
"#;
        std::fs::write(&global_config_path, global_config_content)
            .expect("Failed to write global config");

        // Project config with empty/missing logging section
        let project_config_content = r#"
[translate]
target_lang = "zh"
"#;
        std::fs::write(&project_config_path, project_config_content)
            .expect("Failed to write project config");

        let loader = ConfigLoader::new()
            .with_global_config(&global_config_path)
            .with_project_config(&project_config_path);
        let (global, _project) = loader.load().expect("Failed to load config");

        // Global logging settings should be preserved
        assert_eq!(global.logging.level, "debug");
        assert_eq!(global.logging.format, "json");
        assert_eq!(global.logging.output, "file");
        assert_eq!(global.logging.file, Some("custom.log".to_string()));
    }

    /// Test that project logging config with explicit values overrides global config
    #[test]
    fn test_project_logging_explicit_override_global() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let global_config_path = temp_dir.path().join("config.toml");
        let project_config_path = temp_dir.path().join(".translator.toml");

        // Global config with custom logging settings
        let global_config_content = r#"
provider = "DeepLX"

[logging]
level = "debug"
format = "json"
output = "file"
file = "global.log"
"#;
        std::fs::write(&global_config_path, global_config_content)
            .expect("Failed to write global config");

        // Project config with explicit logging settings
        let project_config_content = r#"
[translate]
target_lang = "zh"

[logging]
level = "warn"
output = "stderr"
"#;
        std::fs::write(&project_config_path, project_config_content)
            .expect("Failed to write project config");

        let loader = ConfigLoader::new()
            .with_global_config(&global_config_path)
            .with_project_config(&project_config_path);
        let (global, _project) = loader.load().expect("Failed to load config");

        // Project logging settings should override global
        assert_eq!(global.logging.level, "warn"); // overridden by project
        assert_eq!(global.logging.format, "json"); // not set in project, keep global
        assert_eq!(global.logging.output, "stderr"); // overridden by project
        assert_eq!(global.logging.file, Some("global.log".to_string())); // not set in project, keep global
    }

    /// Test that no project config returns default configuration instead of error
    #[test]
    fn test_no_project_config_returns_default() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let original_dir = std::env::current_dir().expect("Failed to get current dir");
        std::env::set_current_dir(temp_dir.path()).expect("Failed to set current dir");

        // Don't create any config file - should use defaults
        let loader = ConfigLoader::new();
        let config = loader
            .load_project()
            .expect("Should return default config instead of error");

        // Restore original directory before temp_dir is dropped
        std::env::set_current_dir(&original_dir).expect("Failed to restore current dir");

        // Verify default values
        assert_eq!(config.translate.target_lang, "en");
        assert_eq!(config.translate.source_langs, vec!["auto"]);
        assert!(!config.writer.preview_only);
        assert!(config.writer.backup);
        assert!(config.cache.enabled);
        assert_eq!(config.cache.directory, ".translator");

        // Explicitly drop temp_dir after restoring directory
        drop(temp_dir);
    }

    /// Regression: a missing global config file must not be a fatal error.
    /// `load_global` falls back to the built-in defaults so that bootstrap
    /// commands such as `init` and purely env-var driven setups still work
    /// without any global config file present.
    #[test]
    fn test_load_global_missing_file_returns_default() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let missing = temp_dir.path().join("does-not-exist.toml");
        let loader = ConfigLoader::new().with_global_config(&missing);
        let global = loader
            .load_global()
            .expect("Missing global config should fall back to defaults, not error");
        // Default provider is DeepLX and its default rate_limit is positive.
        assert_eq!(global.provider.to_string(), "deeplx");
        assert!(global.deeplx.rate_limit > 0);
    }

    /// Test that project config search is bounded by the depth limit
    #[test]
    fn test_project_config_search_depth_limit() {
        // Create a directory structure: temp/level1/.../level6
        // Place config in temp, search from level6.
        // With a limit of 5 parent hops, temp is 6 levels up and must NOT be reached.
        let temp_dir = TempDir::new().expect("Failed to create temp directory");

        let mut level = temp_dir.path().to_path_buf();
        for i in 1..=6 {
            level = level.join(format!("level{}", i));
        }
        std::fs::create_dir_all(&level).expect("Failed to create nested dirs");

        let config_path = temp_dir.path().join(".translator.toml");
        std::fs::write(&config_path, "[translate]\ntarget_lang = \"zh\"")
            .expect("Failed to write config");

        let found = ConfigLoader::find_project_config(&level);
        assert_eq!(
            found, None,
            "Config should not be found beyond the depth limit"
        );
    }

    /// Project config discovery starts at an explicit target directory.
    #[test]
    fn test_find_project_config_from_nested_target() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let nested = temp_dir.path().join("a").join("b").join("c");
        std::fs::create_dir_all(&nested).expect("Failed to create nested dirs");
        let config_path = temp_dir.path().join(".translator.toml");
        std::fs::write(&config_path, "[translate]\ntarget_lang = \"zh\"")
            .expect("Failed to write config");

        let found = ConfigLoader::find_project_config(&nested);
        assert_eq!(found, Some(config_path));
    }

    /// Search stops at a VCS repository root instead of leaking into a parent repo.
    #[test]
    fn test_find_project_config_stops_at_repo_root() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let repo = temp_dir.path().join("repo");
        let nested = repo.join("src").join("deep");
        std::fs::create_dir_all(&nested).expect("Failed to create nested dirs");
        std::fs::create_dir_all(repo.join(".git")).expect("Failed to create .git dir");
        let outer_config = temp_dir.path().join(".translator.toml");
        std::fs::write(&outer_config, "[translate]\ntarget_lang = \"zh\"")
            .expect("Failed to write config");

        let found = ConfigLoader::find_project_config(&nested);
        assert_eq!(found, None, "must not escape the repository root");
    }

    /// The generic `config.toml` in the CWD must never be treated as the
    /// global config; only `translator.toml` is unambiguous.
    #[test]
    fn test_global_search_ignores_generic_config_toml_in_cwd() {
        let paths = ConfigLoader::get_global_config_search_paths();
        let cwd = std::env::current_dir().expect("Failed to get current dir");
        assert!(paths.contains(&cwd.join("translator.toml")));
        assert!(!paths.contains(&cwd.join("config.toml")));
    }

    /// Placeholders in project config are expanded after TOML parsing.
    #[test]
    fn test_project_config_expands_env_vars() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let config_path = temp_dir.path().join(".translator.toml");
        std::fs::write(
            &config_path,
            "[translate]\ntarget_lang = \"${PROJECT_TARGET_LANG_TEST}\"",
        )
        .expect("Failed to write config");
        std::env::set_var("PROJECT_TARGET_LANG_TEST", "ZH");

        let config = ConfigLoader::new()
            .with_project_config(&config_path)
            .load_project()
            .expect("Failed to load project config");
        std::env::remove_var("PROJECT_TARGET_LANG_TEST");
        assert_eq!(config.translate.target_lang, "zh");
    }
}
