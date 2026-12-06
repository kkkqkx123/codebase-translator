//! Directory walker and file system scanner

use std::path::{Path, PathBuf};
use tracing::{debug, info};

use globset::{Glob, GlobSet, GlobSetBuilder};

use crate::core::error::Result;
use crate::core::models::FileEntry;
use crate::scanner::gitignore::GitignoreMatcher;
use crate::scanner::r#trait::{ScanOptions, Scanner};

/// Pre-compiled glob matchers for include/exclude patterns.
///
/// Built once per scan so pattern compilation is not repeated per file.
/// Exclusion patterns ending with `/**` additionally record their base path
/// so that the base directory itself can be pruned during traversal
/// (`vendor/**` also excludes the `vendor` directory).
struct CompiledPatterns {
    include: GlobSet,
    exclude: GlobSet,
    exclude_dir_prefixes: Vec<String>,
}

impl CompiledPatterns {
    fn from_options(opts: &ScanOptions) -> Self {
        let mut include_builder = GlobSetBuilder::new();
        for pattern in &opts.include_patterns {
            if let Ok(glob) = Glob::new(pattern) {
                include_builder.add(glob);
            }
        }

        let mut exclude_builder = GlobSetBuilder::new();
        let mut exclude_dir_prefixes = Vec::new();
        for pattern in &opts.exclude_patterns {
            if let Ok(glob) = Glob::new(pattern) {
                exclude_builder.add(glob);
            }
            let trimmed = pattern.trim_end_matches('/');
            if let Some(base) = trimmed.strip_suffix("/**") {
                if !base.is_empty() {
                    exclude_dir_prefixes.push(base.to_string());
                }
            }
        }

        let empty = || GlobSet::empty();
        Self {
            include: include_builder.build().unwrap_or_else(|_| empty()),
            exclude: exclude_builder.build().unwrap_or_else(|_| empty()),
            exclude_dir_prefixes,
        }
    }

    /// Match a file against the include/exclude glob sets.
    ///
    /// Falls back to filename-only matching so patterns like `*.min.js`
    /// match files in any directory (legacy behavior preserved).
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

    /// Match a directory for pruning: direct glob match or `dir/**` base.
    fn exclude_dir(&self, path: &Path, root: &Path) -> bool {
        let relative = path.strip_prefix(root).unwrap_or(path);
        let rel_str = relative.to_string_lossy().replace('\\', "/");

        if self.exclude.is_match(&rel_str) {
            return true;
        }

        self.exclude_dir_prefixes
            .iter()
            .any(|base| rel_str.as_str() == base || rel_str.starts_with(&format!("{}/", base)))
    }
}

/// File system scanner implementation
pub struct FSScanner;

impl FSScanner {
    pub fn new() -> Self {
        Self
    }

    fn load_gitignore(&self, opts: &ScanOptions) -> Option<GitignoreMatcher> {
        if !opts.respect_gitignore {
            return None;
        }

        let gitignore_path = if let Some(path) = &opts.gitignore_path {
            path.clone()
        } else {
            Path::new(&opts.root_path).join(".gitignore")
        };

        let path_display = gitignore_path.display().to_string();
        let base_dir = gitignore_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));

        let mut patterns: Vec<String> = Vec::new();
        if gitignore_path.exists() {
            match std::fs::read_to_string(&gitignore_path) {
                Ok(content) => patterns.extend(content.lines().map(|line| line.to_string())),
                Err(e) => {
                    debug!(
                        path = %path_display,
                        error = %e,
                        "Failed to read .gitignore"
                    );
                }
            }
        } else {
            debug!(path = %path_display, ".gitignore not found");
        }

        patterns.extend(opts.gitignore_patterns.iter().cloned());

        if patterns.is_empty() {
            return None;
        }

        let matcher = GitignoreMatcher::new(patterns, base_dir);
        debug!(
            path = %path_display,
            patterns_count = matcher.patterns.len(),
            "Loaded gitignore rules"
        );
        Some(matcher)
    }

    /// Scan a single file and return it as a FileEntry if it matches include/exclude patterns
    fn scan_single_file(&self, file_path: &Path, opts: &ScanOptions) -> Result<Vec<FileEntry>> {
        let gitignore = self.load_gitignore(opts);
        let compiled = CompiledPatterns::from_options(opts);
        let root = file_path.parent().unwrap_or_else(|| Path::new("."));

        // Check if file matches include/exclude patterns
        if !self.should_include_file(file_path, root, &compiled, &gitignore) {
            info!(path = %file_path.display(), "Single file excluded by patterns");
            return Ok(Vec::new());
        }

        let metadata = std::fs::metadata(file_path).map_err(|e| {
            crate::core::error::TranslateError::Io(format!(
                "failed to get file metadata for {}: {}",
                file_path.display(),
                e
            ))
        })?;

        // For single file, relative path is just the file name
        let relative_path = file_path
            .file_name()
            .map(|n| Path::new(n).to_path_buf())
            .unwrap_or_else(|| file_path.to_path_buf());

        let file_entry = FileEntry {
            path: file_path.to_path_buf(),
            relative_path,
            size: metadata.len(),
            modified: metadata.modified().map_err(|e| {
                crate::core::error::TranslateError::Io(format!(
                    "failed to get modified time for {}: {}",
                    file_path.display(),
                    e
                ))
            })?,
        };

        info!(
            path = %file_path.display(),
            size = file_entry.size,
            "Scanned single file"
        );

        Ok(vec![file_entry])
    }

    fn scan_directory(
        &self,
        dir: &Path,
        opts: &ScanOptions,
        entries: &mut Vec<FileEntry>,
        gitignore: &Option<GitignoreMatcher>,
        compiled: &CompiledPatterns,
    ) -> Result<()> {
        let abs_dir = dir.canonicalize().map_err(|e| {
            crate::core::error::TranslateError::Io(format!(
                "failed to get absolute path for {}: {}",
                dir.display(),
                e
            ))
        })?;

        info!("Starting directory scan: {}", abs_dir.display());

        let mut file_count = 0;
        let mut visited = std::collections::HashSet::new();
        self.walk_dir(
            &abs_dir,
            &abs_dir,
            opts,
            entries,
            &mut file_count,
            gitignore,
            &mut visited,
            compiled,
        )?;

        debug!(
            directory = %abs_dir.display(),
            files_found = file_count,
            "Scan completed"
        );

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_dir(
        &self,
        dir: &Path,
        root: &Path,
        opts: &ScanOptions,
        entries: &mut Vec<FileEntry>,
        file_count: &mut usize,
        gitignore: &Option<GitignoreMatcher>,
        visited: &mut std::collections::HashSet<PathBuf>,
        compiled: &CompiledPatterns,
    ) -> Result<()> {
        let canonical_dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
        if !visited.insert(canonical_dir) {
            debug!(dir = %dir.display(), "Skipping already visited directory");
            return Ok(());
        }

        let entries_iter = std::fs::read_dir(dir).map_err(|e| {
            crate::core::error::TranslateError::Io(format!(
                "failed to read directory {}: {}",
                dir.display(),
                e
            ))
        })?;

        for entry in entries_iter {
            let entry = entry.map_err(|e| {
                crate::core::error::TranslateError::Io(format!(
                    "error accessing path in {}: {}",
                    dir.display(),
                    e
                ))
            })?;

            let path = entry.path();

            let file_type = entry.file_type().map_err(|e| {
                crate::core::error::TranslateError::Io(format!(
                    "failed to get file type for {}: {}",
                    path.display(),
                    e
                ))
            })?;

            if file_type.is_symlink() {
                if !opts.follow_symlinks {
                    debug!(path = %path.display(), "Skipping symlink");
                    continue;
                }

                let target_metadata = match std::fs::metadata(&path) {
                    Ok(metadata) => metadata,
                    Err(e) => {
                        debug!(
                            path = %path.display(),
                            error = %e,
                            "Skipping broken symlink"
                        );
                        continue;
                    }
                };

                if target_metadata.is_dir() {
                    if self.should_exclude_dir(&path, root, compiled, gitignore) {
                        debug!(dir = %path.display(), "Skipping excluded symlink directory");
                        continue;
                    }
                    self.walk_dir(
                        &path, root, opts, entries, file_count, gitignore, visited, compiled,
                    )?;
                } else if target_metadata.is_file()
                    && self.should_include_file(&path, root, compiled, gitignore)
                {
                    self.push_file_entry(&path, root, target_metadata, entries, file_count)?;
                }
                continue;
            }

            if file_type.is_dir() {
                if self.should_exclude_dir(&path, root, compiled, gitignore) {
                    debug!(dir = %path.display(), "Skipping excluded directory");
                    continue;
                }
                self.walk_dir(
                    &path, root, opts, entries, file_count, gitignore, visited, compiled,
                )?;
            } else if file_type.is_file() {
                if !self.should_include_file(&path, root, compiled, gitignore) {
                    continue;
                }

                let metadata = entry.metadata().map_err(|e| {
                    crate::core::error::TranslateError::Io(format!(
                        "failed to get file metadata for {}: {}",
                        path.display(),
                        e
                    ))
                })?;

                self.push_file_entry(&path, root, metadata, entries, file_count)?;
            }
        }

        Ok(())
    }

    fn push_file_entry(
        &self,
        path: &Path,
        root: &Path,
        metadata: std::fs::Metadata,
        entries: &mut Vec<FileEntry>,
        file_count: &mut usize,
    ) -> Result<()> {
        let relative_path = path.strip_prefix(root).unwrap_or(path).to_path_buf();

        let file_entry = FileEntry {
            path: path.to_path_buf(),
            relative_path,
            size: metadata.len(),
            modified: metadata.modified().map_err(|e| {
                crate::core::error::TranslateError::Io(format!(
                    "failed to get modified time for {}: {}",
                    path.display(),
                    e
                ))
            })?,
        };

        debug!(
            path = %path.display(),
            size = file_entry.size,
            "Found file"
        );

        entries.push(file_entry);
        *file_count += 1;
        Ok(())
    }

    fn should_include_file(
        &self,
        path: &Path,
        root: &Path,
        compiled: &CompiledPatterns,
        gitignore: &Option<GitignoreMatcher>,
    ) -> bool {
        if !compiled.include_file(path, root) {
            return false;
        }

        if let Some(matcher) = gitignore {
            if matcher.is_ignored(path) {
                return false;
            }
        }

        true
    }

    fn should_exclude_dir(
        &self,
        path: &Path,
        root: &Path,
        compiled: &CompiledPatterns,
        gitignore: &Option<GitignoreMatcher>,
    ) -> bool {
        if compiled.exclude_dir(path, root) {
            return true;
        }

        if let Some(matcher) = gitignore {
            if matcher.is_ignored(path) {
                return true;
            }
        }

        false
    }
}

impl Default for FSScanner {
    fn default() -> Self {
        Self::new()
    }
}

impl Scanner for FSScanner {
    fn scan(&self, opts: ScanOptions) -> Result<Vec<FileEntry>> {
        let root = Path::new(&opts.root_path);
        let abs_root = root.canonicalize().map_err(|e| {
            crate::core::error::TranslateError::Io(format!(
                "failed to get absolute path for {}: {}",
                opts.root_path, e
            ))
        })?;

        if !abs_root.exists() {
            return Err(crate::core::error::TranslateError::NotFound(format!(
                "path does not exist: {}",
                abs_root.display()
            )));
        }

        info!(
            path = %abs_root.display(),
            is_file = abs_root.is_file(),
            is_dir = abs_root.is_dir(),
            "Checking path type"
        );

        // Handle single file case
        if abs_root.is_file() {
            info!(path = %abs_root.display(), "Path is a file, using single file scanner");
            return self.scan_single_file(&abs_root, &opts);
        }

        if !abs_root.is_dir() {
            return Err(crate::core::error::TranslateError::InvalidArgument(
                format!("path is not a file or directory: {}", abs_root.display()),
            ));
        }

        let gitignore = self.load_gitignore(&opts);
        let compiled = CompiledPatterns::from_options(&opts);

        let mut entries = Vec::new();
        self.scan_directory(&abs_root, &opts, &mut entries, &gitignore, &compiled)?;
        Ok(entries)
    }
}
