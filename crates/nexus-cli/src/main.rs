//! `nexus` binary: wires the real home, OS keychain and stdio into [`nexus_cli::run`].

use std::io::{self, BufRead, IsTerminal};
use std::process::ExitCode;
use std::sync::Arc;

use clap::Parser;
use nexus_cli::{Cli, EXIT_FAILURE, Io, run};
use nexus_protocol::NexusHome;
use nexus_security::KeyringStore;
use tracing_subscriber::filter::LevelFilter;

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .with_ansi(false)
        .with_max_level(if cli.verbose {
            LevelFilter::DEBUG
        } else {
            LevelFilter::WARN
        })
        .init();

    let home = match NexusHome::from_env() {
        Ok(h) => h,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(EXIT_FAILURE);
        }
    };
    let mut read_secret = |prompt: &str| {
        if io::stdin().is_terminal() {
            rpassword::prompt_password(prompt)
        } else {
            let mut line = String::new();
            io::stdin().lock().read_line(&mut line)?;
            Ok(line)
        }
    };
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let code = run(
        cli,
        &home,
        Arc::new(KeyringStore),
        Io {
            read_secret: &mut read_secret,
            input: &mut input,
            out: &mut io::stdout(),
            err: &mut io::stderr(),
        },
    )
    .await;
    ExitCode::from(code)
}
