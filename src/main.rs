#![cfg_attr(not(test), warn(clippy::unwrap_used))]

use clap::{CommandFactory, Parser as ClapParser, Subcommand};
use std::path::PathBuf;

use codebase_translate::{
    commands::{cache, clean, detect, init, status, translate, validate, verify, Command},
    config::loader::ConfigLoader,
    core::error::{Result, TranslateError},
    logger, set_log_mirror_enabled, set_quiet_mode,
};

/// Codebase Translate - Automatic code comment translator
#[derive(ClapParser)]
#[command(name = "translator")]
#[command(about = "Automatic code comment and documentation translator")]
#[command(version)]
struct Cli {
    /// Project config file path (alias: --config)
    #[arg(long, global = true, visible_alias = "config", value_name = "FILE")]
    project_config: Option<String>,

    /// Global config file path
    #[arg(long, global = true, value_name = "FILE")]
    global_config: Option<String>,

    /// Log level
    #[arg(long, global = true, value_name = "LEVEL")]
    log_level: Option<String>,

    /// Suppress all non-error output to terminal
    #[arg(short, long, global = true)]
    quiet: bool,

    /// Subcommand
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Translate files in a directory
    Translate(translate::TranslateArgs),

    /// Initialize configuration
    Init(init::InitArgs),

    /// Show cache statistics
    Cache(cache::CacheArgs),

    /// Validate configuration
    Validate(validate::ValidateArgs),

    /// Verify extraction rules
    Verify(verify::args::VerifyArgs),

    /// Clean cache and backup files
    Clean(clean::CleanArgs),

    /// Detect language content in files
    Detect(detect::DetectArgs),

    /// Show translation service status
    Status(status::StatusArgs),
}

/// Main entry point - synchronous
fn main() {
    if let Err(e) = run() {
        eprintln!("Error: {}", e);
        // Invalid CLI arguments are usage errors: exit 2 lets scripts and CI
        // distinguish a bad invocation from a runtime failure (exit 1).
        let exit_code = if matches!(e, TranslateError::InvalidArgument(_)) {
            2
        } else {
            1
        };
        std::process::exit(exit_code);
    }
}

/// Directory used to discover `.translator.toml` for commands that operate on
/// an explicit target path.
fn project_search_root(cli: &Cli) -> Option<PathBuf> {
    match &cli.command {
        Some(Commands::Translate(args)) => Some(PathBuf::from(&args.path)),
        Some(Commands::Verify(args)) => args.get_project_path().map(PathBuf::from),
        Some(Commands::Detect(args)) => args.get_project_path().map(PathBuf::from),
        _ => None,
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();

    let mut loader = ConfigLoader::new();

    if let Some(config_path) = &cli.project_config {
        loader = loader.with_project_config(config_path);
    }
    if let Some(global_config_path) = &cli.global_config {
        loader = loader.with_global_config(global_config_path);
    }
    if cli.project_config.is_none() {
        if let Some(root) = project_search_root(&cli) {
            loader = loader.with_project_search_root(root);
        }
    }

    let (mut global_config, project_config) = loader.load()?;

    // Apply quiet mode: suppress non-error output
    if cli.quiet {
        global_config.logging.level = "error".to_string();
        set_quiet_mode(true);
    }

    // Only override log level if explicitly provided by user via command line
    if let Some(log_level) = &cli.log_level {
        global_config.logging.level = log_level.clone();
    }

    // All commands share one logger initialization: commands operating on an
    // explicit target path place their logs next to the target project,
    // everything else uses the working directory.
    logger::init(&global_config.logging, project_search_root(&cli).as_deref())?;

    // Mirror user-facing result messages into the tracing log only when the
    // log stream is a file; with stderr/stdout logging the mirror would
    // duplicate every message on the terminal.
    set_log_mirror_enabled(global_config.logging.output == "file");

    match cli.command {
        Some(Commands::Translate(args)) => args.execute(&global_config, &project_config)?,
        Some(Commands::Init(args)) => args.execute(&global_config, &project_config)?,
        Some(Commands::Cache(args)) => args.execute(&global_config, &project_config)?,
        Some(Commands::Validate(args)) => args.execute(&global_config, &project_config)?,
        Some(Commands::Verify(args)) => args.execute(&global_config, &project_config)?,
        Some(Commands::Clean(args)) => args.execute(&global_config, &project_config)?,
        Some(Commands::Detect(args)) => args.execute(&global_config, &project_config)?,
        Some(Commands::Status(args)) => args.execute(&global_config, &project_config)?,
        None => {
            // Running without a subcommand used to implicitly translate the
            // current directory, which was easy to trigger by accident and
            // behaved differently from `translate` (no report, no reporter).
            // Require an explicit subcommand instead and show usage.
            eprintln!(
                "No command specified. Run `translator translate <PATH>` to start a \
                 translation, or `translator --help` for usage.\n"
            );
            let _ = Cli::command().print_help();
            // Usage error: exit non-zero so scripts and CI can detect a run
            // that did nothing but print help.
            std::process::exit(2);
        }
    }

    Ok(())
}
