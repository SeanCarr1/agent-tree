use agent_tree::{event, hook, install, server, sim};
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "agent-tree",
    version,
    about = "See Claude Code agents, worktrees and merges as threads"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Claude Code hook entry point: reads one payload on stdin, appends to the log. Always exits 0.
    Hook {
        #[arg(long)]
        log: Option<PathBuf>,
    },
    /// Register the hook in ~/.claude/settings.json (or --settings).
    Install {
        #[arg(long)]
        settings: Option<PathBuf>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Remove the hook entries.
    Uninstall {
        #[arg(long)]
        settings: Option<PathBuf>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Run the collector and viewer.
    Serve {
        #[arg(long, default_value_t = 7878)]
        port: u16,
        #[arg(long)]
        log: Option<PathBuf>,
        #[arg(long)]
        viewer_dir: Option<PathBuf>,
        #[arg(long)]
        open: bool,
    },
    /// Serve a simulated swarm session.
    Demo {
        #[arg(long, default_value_t = 7878)]
        port: u16,
        #[arg(long, default_value_t = 9)]
        implementers: usize,
        #[arg(long, default_value_t = 20.0)]
        speed: f64,
        #[arg(long)]
        viewer_dir: Option<PathBuf>,
        #[arg(long)]
        open: bool,
    },
    /// Replay an events.jsonl file.
    Replay {
        file: PathBuf,
        #[arg(long, default_value_t = 7878)]
        port: u16,
        #[arg(long, default_value_t = 1.0)]
        speed: f64,
        #[arg(long)]
        viewer_dir: Option<PathBuf>,
        #[arg(long)]
        open: bool,
    },
}

fn settings_path(p: Option<PathBuf>) -> PathBuf {
    p.unwrap_or_else(|| {
        PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
            .join(".claude/settings.json")
    })
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Hook { log } => {
            let path = log.unwrap_or_else(event::default_log_path);
            // Never fail or print: a hook must not disturb the agent.
            let _ = hook::run_hook(&path, std::io::stdin().lock());
            Ok(())
        }
        Cmd::Install { settings, dry_run } => {
            let bin = std::env::current_exe()?;
            println!(
                "{}",
                install::install(&settings_path(settings), &bin, dry_run)?
            );
            Ok(())
        }
        Cmd::Uninstall { settings, dry_run } => {
            println!("{}", install::uninstall(&settings_path(settings), dry_run)?);
            Ok(())
        }
        Cmd::Serve {
            port,
            log,
            viewer_dir,
            open,
        } => run(server::ServeOpts {
            port,
            log_path: log.unwrap_or_else(event::default_log_path),
            viewer_dir,
            demo: None,
            speed: 1.0,
            replay: None,
            open,
        }),
        Cmd::Demo {
            port,
            implementers,
            speed,
            viewer_dir,
            open,
        } => run(server::ServeOpts {
            port,
            log_path: event::default_log_path(),
            viewer_dir,
            demo: Some(sim::SimConfig {
                implementers,
                ..Default::default()
            }),
            speed,
            replay: None,
            open,
        }),
        Cmd::Replay {
            file,
            port,
            speed,
            viewer_dir,
            open,
        } => run(server::ServeOpts {
            port,
            log_path: event::default_log_path(),
            viewer_dir,
            demo: None,
            speed,
            replay: Some(file),
            open,
        }),
    }
}

fn run(opts: server::ServeOpts) -> anyhow::Result<()> {
    tokio::runtime::Runtime::new()?.block_on(server::serve(opts))
}
