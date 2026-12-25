use std::path::PathBuf;

use clap::{Parser, Subcommand};

mod artifacts;
mod build;
mod cache;
mod components;
mod counts;
mod diagnostics;
mod fonts;
mod gardens;
mod git;
mod icon;
mod js;
mod layout;
mod markdown;
mod og_image;
mod output;
mod paths;
mod previews;
mod resize;
mod route;
mod section;
mod serve;
mod session;
mod site;
mod styles;
mod syntax;
mod views;

/// Builds philpax.me.
#[derive(Parser)]
#[command(name = "paxsite")]
struct Cli {
    /// Show the timing of each step.
    #[arg(short, long, global = true)]
    verbose: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Build the site and exit. The default.
    Build {
        /// The directory to build into. The builder deletes anything else in it, so it must
        /// be empty, or one that paxsite built into before.
        #[arg(long, value_name = "DIR", default_value = layout::OUTPUT)]
        out: PathBuf,
        /// Include drafts.
        #[arg(long)]
        drafts: bool,
    },
    /// Look for errors in the site without building anything.
    Check {
        /// Include drafts.
        #[arg(long)]
        drafts: bool,
    },
    /// Serve the site as it is at each moment.
    Serve {
        #[arg(long, default_value_t = 8192)]
        port: u16,
        /// Accept connections from other machines.
        #[arg(short, long)]
        public: bool,
        /// Leave drafts out.
        #[arg(long)]
        no_drafts: bool,
    },
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command.unwrap_or(Command::Build {
        out: layout::OUTPUT.into(),
        drafts: false,
    }) {
        Command::Build { out, drafts } => build::build(&out, drafts, cli.verbose),
        Command::Check { drafts } => build::check(drafts, cli.verbose),
        Command::Serve {
            port,
            public,
            no_drafts,
        } => serve::serve(serve::Options {
            port,
            public,
            drafts: !no_drafts,
            verbose: cli.verbose,
        }),
    }
}
