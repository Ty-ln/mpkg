mod backend;
mod cli;
mod coverage;
mod doctor;
mod mapping;
mod migrate;
mod packagelist;
mod resolver;
mod selfupdate;
mod setup;
mod state;
mod vm;
mod vmboot;

use anyhow::Result;
use clap::{CommandFactory, Parser};
use cli::{Cli, Command, VmAction};

/// Rust ignores SIGPIPE, so `mpkg doctor | head` would crash with "failed printing to
/// stdout". The default action ends mpkg quietly, like other command-line tools.
fn restore_sigpipe() {
    unsafe extern "C" {
        fn signal(signum: i32, handler: usize) -> usize;
    }
    const SIGPIPE: i32 = 13;
    const SIG_DFL: usize = 0;
    // SAFETY: called once at startup before any other thread exists; SIG_DFL is valid.
    unsafe {
        signal(SIGPIPE, SIG_DFL);
    }
}

fn main() -> Result<()> {
    restore_sigpipe();
    let cli = Cli::parse();
    // Needs neither state nor mapping – must keep working even if those are broken.
    match cli.command {
        Command::SelfUpdate => return selfupdate::run(cli.dry_run),
        Command::Completions { shell } => {
            clap_complete::generate(shell, &mut Cli::command(), "mpkg", &mut std::io::stdout());
            return Ok(());
        }
        _ => {}
    }
    let mapping = mapping::MappingDb::load_default()?;
    let state = state::State::load()?;
    let resolver = resolver::Resolver::new(mapping, backend::available_backends(), state);

    match cli.command {
        Command::Install {
            packages,
            backend,
            cask,
        } => {
            let backend = if cask {
                Some("homebrew-cask")
            } else {
                backend.as_deref()
            };
            resolver.install(&packages, backend, cli.dry_run)
        }
        Command::Remove { packages } => resolver.remove(&packages, cli.dry_run),
        Command::Search { query } => resolver.search(&query),
        Command::Show { package } => resolver.show(&package),
        Command::List { all } => resolver.list(all),
        Command::Update => resolver.update(cli.dry_run),
        Command::Upgrade => resolver.upgrade(cli.dry_run),
        Command::Outdated => resolver.outdated(),
        Command::Pin { packages } => resolver.pin(&packages, true, cli.dry_run),
        Command::Unpin { packages } => resolver.pin(&packages, false, cli.dry_run),
        Command::Cleanup => resolver.cleanup(cli.dry_run),
        Command::Export => packagelist::export(&resolver),
        Command::Import { file } => packagelist::import(&resolver, &file, cli.dry_run),
        Command::SelfUpdate | Command::Completions { .. } => unreachable!("handled above"),
        Command::Setup => setup::run_setup(cli.dry_run),
        Command::Doctor => doctor::run(),
        Command::MigrateFromBrew => migrate::from_brew(&resolver, cli.dry_run),
        Command::MigrateMacports => migrate::macports(cli.dry_run),
        Command::Coverage {
            top,
            platform,
            intel,
            report,
        } => {
            let platform = if intel {
                Some("darwin_25.x86_64".to_owned())
            } else {
                platform
            };
            coverage::run(
                resolver.mapping(),
                top,
                platform.as_deref(),
                report.as_deref(),
            )
        }
        Command::Vm { action } => match action {
            VmAction::Create => vm::create(cli.dry_run),
            VmAction::Start => vm::ensure_running().map(|ip| println!("✓ VM running ({ip})")),
            VmAction::Stop => vm::stop(),
            VmAction::Status => vm::status(),
            VmAction::Memory { mb } => vm::memory(mb, cli.dry_run),
            VmAction::Exec { command } => std::process::exit(vm::exec(&command)?),
            VmAction::Shell => std::process::exit(vm::exec(&["bash".to_owned(), "-l".to_owned()])?),
        },
        Command::Backends => {
            resolver.print_backends();
            Ok(())
        }
    }
}
