use std::path::{Path, PathBuf};

use crate::core::error::{Result, TranslateError};

use super::{env::EnvLoader, global::GlobalConfig, project::ProjectConfig};

/// Configuration loader
pub struct ConfigLoader {
    /// Global config file path
    global_config_path: Option<PathBuf>,
    /// Project config file path
    project_config_path: Option<PathBuf>,
}

impl ConfigLoader {
    /// Create a new config loader
    pub fn new() -> Self {
        Self {
            global_config_path: None,
            project_config_path: None,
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

        let mut config = GlobalConfig::default();

        // Step 1: Load .env files first to ensure environment variables are set before expanding config
        let env_files = Self::find_env_files();
        if !env_files.is_empty() {
            for env_file in &env_files {
                let env_loader = EnvLoader::new(vec![env_file.clone()]);
                if let Err(e) = env_loader.load() {
                    tracing::warn!("Failed to load .env file {}: {}", env_file, e);
                }
            }
        }

        // Step 2: Load the config file if one was found.
        //
        // A missing global config file is NOT an error: we fall back to the
        // built-in defaults (mirroring `load_project`). This lets bootstrap
        // commands such as `init` run on a fresh machine where no global config
        // exists yet, and allows purely environment-variable driven setups to
        // work without any config file.
        if let Some(path) = &path {
            if path.exists() {
                let content = std::fs::read_to_string(path)?;
                let expanded_content = super::env::expand_env_vars(&content);
                let file_config: GlobalConfig = toml::from_str(&expanded_content).map_err(|e| {
                    TranslateError::Config(format!("Failed to parse config file: {}", e))
                })?;
                config.merge(file_config);
            }
        }

        // Step 3: Expand environment variable placeholders in config (e.g., ${VAR})
        // This must be done before ApplyEnvVars, as config file uses placeholder syntax
        config.expand_env_vars();

        // Step 4: Apply environment variable overrides (supported env vars directly override config values)
        config.apply_env_vars();

        // Step 5: Validate configuration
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
        let path = self
            .project_config_path
            .clone()
            .or_else(|| Self::find_project_config(std::env::current_dir().ok()?.as_path()))
            .or_else(Self::find_project_config_in_exe_dir);

        // If no config file found, use default configuration
        let Some(path) = path else {
            return Ok(ProjectConfig::default());
        };

        if !path.exists() {
            return Ok(ProjectConfig::default());
        }

        let content = std::fs::read_to_string(&path)?;
        let expanded_content = super::env::expand_env_vars(&content);
        let mut config: ProjectConfig = toml::from_str(&expanded_content)?;
        config.normalize_patterns();
        if let Err(e) = config.validate() {
            return Err(TranslateError::Config(format!(
                "Project config validation failed: {}",
                e
            )));
        }
        Ok(config)
    }

    /// Find project config in executable directory
    fn find_project_config_in_exe_dir() -> Option<PathBuf> {
        let exe_path = std::env::current_exe().ok()?;
        let exe_dir = exe_path.parent()?;
        let config_path = exe_dir.join(".translator.toml");
        if config_path.exists() {
            Some(config_path)
        } else {
            None
        }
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
        }

        // Apply environment variable overrides (highest priority)
        global.apply_env_vars();

        Ok((global, project))
    }

    /// Find project config by searching up the directory tree (limited to 2 levels)
    fn find_project_config(start_dir: &Path) -> Option<PathBuf> {
        const MAX_SEARCH_DEPTH: usize = 2;
        let config_names = [".translator.toml"];

        let mut current = Some(start_dir);
        let mut depth = 0;
        while let Some(dir) = current {
            if depth > MAX_SEARCH_DEPTH {
                break;
            }
            for name in &config_names {
                let path = dir.join(name);
                if path.exists() {
                    return Some(path);
                }
            }
            current = dir.parent();
            depth += 1;
        }

        None
    }

    /// Get global config search paths (by priority)
    fn get_global_config_search_paths() -> Vec<PathBuf> {
        let mut paths = Vec::new();

        // 1. Directory specified by TRANSLATOR_CONFIG_HOME environment variable
        if let Ok(config_home) = std::env::var("TRANSLATOR_CONFIG_HOME") {
            paths.push(PathBuf::from(config_home.clone()).join("config.toml"));
            paths.push(PathBuf::from(config_home).join("translator.toml"));
        }

        // 2. Executable directory
        if let Ok(exe_path) = std::env::current_exe() {
            if let Some(exe_dir) = exe_path.parent() {
                paths.push(exe_dir.join("config.toml"));
                paths.push(exe_dir.join("translator.toml"));
            }
        }

        // 3. Current working directory
        if let Ok(cwd) = std::env::current_dir() {
            paths.push(cwd.join("config.toml"));
            paths.push(cwd.join("translator.toml"));
        }

        // 4. User config directory
        if let Some(config_dir) = dirs::config_dir() {
            paths.push(config_dir.join("codebase-translate").join("config.toml"));
            paths.push(
                config_dir
                    .join("codebase-translate")
                    .join("translator.toml"),
            );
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

        // 1. Executable directory
        if let Ok(exe_path) = std::env::current_exe() {
            if let Some(exe_dir) = exe_path.parent() {
                paths.push(exe_dir.to_path_buf());
            }
        }

        // 2. Current working directory
        if let Ok(cwd) = std::env::current_dir() {
            paths.push(cwd);
        }

        // 3. Global config file directory
        if let Some(global_path) = Self::find_global_config_path() {
            if let Some(global_dir) = global_path.parent() {
                paths.push(global_dir.to_path_buf());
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

    /// Test that project config in executable directory is found
    #[test]
    fn test_find_project_config_in_exe_dir() {
        // This test verifies that find_project_config_in_exe_dir works correctly
        // We can't easily test the actual exe directory, but we can test the logic
        let result = ConfigLoader::find_project_config_in_exe_dir();
        // The result depends on whether .translator.toml exists in the exe directory
        // We just verify the function doesn't panic
        let _ = result;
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

    /// Test that project config search is limited to 2 levels
    #[test]
    fn test_project_config_search_depth_limit() {
        // Create a directory structure: temp/a/b/c
        // Place config in temp, search from c
        // With depth limit 2, config should NOT be found (c -> b -> a, 2 levels up from c)
        let temp_dir = TempDir::new().expect("Failed to create temp directory");

        // Create nested directories
        let level1 = temp_dir.path().join("level1");
        let level2 = level1.join("level2");
        let level3 = level2.join("level3");
        std::fs::create_dir_all(&level3).expect("Failed to create nested dirs");

        // Place config at temp root (3 levels above level3)
        let config_path = temp_dir.path().join(".translator.toml");
        std::fs::write(&config_path, "[translate]\ntarget_lang = \"zh\"")
            .expect("Failed to write config");

        // Search from level3 without changing current directory
        let found = ConfigLoader::find_project_config(&level3);

        // Config should NOT be found due to depth limit
        assert_eq!(found, None, "Config should not be found beyond 2 levels");
    }
}
