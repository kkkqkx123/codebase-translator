#![cfg_attr(not(test), warn(clippy::unwrap_used))]

use clap::{Parser as ClapParser, Subcommand};
use std::path::{Path, PathBuf};
use tracing::info;

use codebase_translate::{
    commands::{cache, clean, detect, init, status, translate, validate, verify, Command},
    config::loader::ConfigLoader,
    core::error::{Result, TranslateError},
    logger, set_quiet_mode,
    workflow::TranslationWorkflow,
};

/// Codebase Translate - Automatic code comment translator
#[derive(ClapParser)]
#[command(name = "translator")]
#[command(about = "Automatic code comment and documentation translator")]
#[command(version)]
struct Cli {
    /// Config file path
    #[arg(short, long, global = true)]
    config: Option<String>,

    /// Global config file path
    #[arg(long, global = true)]
    global_config: Option<String>,

    /// Log level
    #[arg(long, global = true)]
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
        std::process::exit(1);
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

    if let Some(config_path) = &cli.config {
        loader = loader.with_project_config(config_path);
    }
    if let Some(global_config_path) = &cli.global_config {
        loader = loader.with_global_config(global_config_path);
    }
    if cli.config.is_none() {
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

    match cli.command {
        Some(Commands::Translate(args)) => {
            let project_path = args.get_project_path();
            logger::init(&global_config.logging, project_path.map(Path::new))?;
            args.execute(&global_config, &project_config)?
        }
        Some(Commands::Init(args)) => {
            logger::init(&global_config.logging, None)?;
            args.execute(&global_config, &project_config)?
        }
        Some(Commands::Cache(args)) => {
            logger::init(&global_config.logging, None)?;
            args.execute(&global_config, &project_config)?
        }
        Some(Commands::Validate(args)) => {
            logger::init(&global_config.logging, None)?;
            args.execute(&global_config, &project_config)?
        }
        Some(Commands::Verify(args)) => {
            let project_path = args.get_project_path();
            logger::init(&global_config.logging, project_path.map(Path::new))?;
            args.execute(&global_config, &project_config)?
        }
        Some(Commands::Clean(args)) => {
            logger::init(&global_config.logging, None)?;
            args.execute(&global_config, &project_config)?
        }
        Some(Commands::Detect(args)) => {
            let project_path = args.get_project_path();
            logger::init(&global_config.logging, project_path.map(Path::new))?;
            args.execute(&global_config, &project_config)?
        }
        Some(Commands::Status(args)) => {
            logger::init(&global_config.logging, None)?;
            args.execute(&global_config, &project_config)?
        }
        None => {
            logger::init(&global_config.logging, None)?;
            info!("No command specified, translating current directory");
            info!(
                target_lang = %project_config.translate.target_lang,
                "Default translation target"
            );
            let workflow =
                TranslationWorkflow::from_configs_with_path(global_config, project_config, ".");
            let result = workflow.execute()?;
            if !result.success {
                return Err(TranslateError::Translation(format!(
                    "{} file(s) failed during translation",
                    result.stats.failed_files
                )));
            }
        }
    }

    Ok(())
}
