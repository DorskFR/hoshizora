//! Passkey sign-in next to the client certificate, which keeps opening everything on its own.

use std::path::Path;

use anyhow::Context;
use axum::Router;
use clap::Subcommand;
use kagi_owner::kagi::Url;
use kagi_owner::{Command, FileStore, Owner};

#[derive(Debug, Subcommand)]
pub enum PasskeyCommand {
    /// Print the link that adds a passkey: good once, for 24 hours. It is a secret.
    Link {
        /// End the open link instead of making one.
        #[arg(long)]
        end: bool,
    },
    /// Show the passkeys.
    List,
    /// Remove a passkey and end its sessions.
    Remove { id: u64 },
}

fn store(data_dir: &Path) -> FileStore {
    FileStore::new(data_dir.join("passkeys.json"))
}

/// The sign-in routes. Without an address they answer 404, and so they do when it is no good:
/// the map must stay open then.
pub fn routes<S>(public_url: Option<&str>, data_dir: &Path) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    let Some(url) = public_url.filter(|url| !url.is_empty()) else {
        return kagi_owner::off();
    };
    let owner = || -> anyhow::Result<Owner<FileStore>> {
        Ok(Owner::new("hoshizora", &Url::parse(url)?, store(data_dir))?)
    };
    match owner() {
        Ok(owner) => {
            tracing::info!(url, "passkeys on");
            owner.router()
        }
        Err(error) => {
            tracing::error!(url, %error, "passkeys off");
            kagi_owner::off()
        }
    }
}

pub fn run(
    command: PasskeyCommand,
    public_url: Option<&str>,
    data_dir: &Path,
) -> anyhow::Result<()> {
    let command = match command {
        PasskeyCommand::Link { end: false } => Command::Link(
            public_url
                .context("HOSHIZORA_PUBLIC_URL is not set")?
                .parse()?,
        ),
        PasskeyCommand::Link { end: true } => Command::EndLink,
        PasskeyCommand::List => Command::List,
        PasskeyCommand::Remove { id } => Command::Remove(id),
    };
    let text = tokio::runtime::Runtime::new()?.block_on(command.run(&store(data_dir)));
    println!("{}", text.map_err(|e| anyhow::anyhow!(e))?);
    Ok(())
}
