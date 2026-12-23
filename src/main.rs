use std::path::PathBuf;

use clap::{Parser, Subcommand};
use paxhtml::RoutePath;
use paxsite_content::DocumentId;

mod artifacts;
mod build;
mod cache;
mod diagnostics;
mod elements;
mod fonts;
mod gardens;
mod git;
mod icon;
mod js;
mod markdown;
mod notes_tree;
mod og_image;
mod output;
mod previews;
mod resolved;
mod rss;
mod serve;
mod site;
mod styles;
mod syntax;
#[cfg(test)]
mod test_dir;
mod util;
mod views;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Index,
    Blog,
    BlogPost {
        post_id: DocumentId,
    },
    Updates,
    UpdatePost {
        post_id: DocumentId,
    },
    Note {
        note_id: DocumentId,
    },
    Tags,
    Tag {
        tag_id: String,
    },
    /// No longer in use: just the home page
    DeprecatedAbout,
    BlogRss,
    UpdatesRss,
    Credits,
    /// GitHub Pages serves this for unknown paths.
    NotFound,
    Styles,
    Scripts,
    Icon,
    Favicon,
}
impl Route {
    pub fn route_path(&self) -> RoutePath {
        match self {
            Route::Index => RoutePath::new([], None),
            Route::Blog => RoutePath::new(["blog"], None),
            Route::BlogPost { post_id } => RoutePath::new(
                ["blog"]
                    .iter()
                    .copied()
                    .chain(post_id.iter().map(|s| s.as_str())),
                None,
            ),
            Route::Updates => RoutePath::new(["updates"], None),
            Route::UpdatePost { post_id } => RoutePath::new(
                ["updates"]
                    .iter()
                    .copied()
                    .chain(post_id.iter().map(|s| s.as_str())),
                None,
            ),
            Route::Note { note_id } => RoutePath::new(
                ["notes"]
                    .iter()
                    .copied()
                    .chain(note_id.iter().map(|s| s.as_str())),
                None,
            ),
            Route::Tags => RoutePath::new(["tags"], None),
            Route::Tag { tag_id } => RoutePath::new(["tags", tag_id], None),
            Route::DeprecatedAbout => RoutePath::new(["about"], None),
            Route::BlogRss => RoutePath::new([], "blog.rss".to_string()),
            Route::UpdatesRss => RoutePath::new([], "updates.rss".to_string()),
            Route::Credits => RoutePath::new(["credits"], None),
            Route::NotFound => RoutePath::new([], "404.html".to_string()),
            Route::Styles => RoutePath::new([], "styles.css".to_string()),
            Route::Scripts => RoutePath::new([], "scripts.js".to_string()),
            Route::Icon => RoutePath::new([], "icon.png".to_string()),
            Route::Favicon => RoutePath::new([], "favicon.ico".to_string()),
        }
    }
    pub fn url_path(&self) -> String {
        self.route_path().url_path()
    }
    pub fn abs_url(&self, domain: &str) -> String {
        self.route_path().abs_url(domain)
    }
}
impl From<Route> for RoutePath {
    fn from(route: Route) -> Self {
        route.route_path()
    }
}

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
        #[arg(long, value_name = "DIR", default_value = output::DEFAULT)]
        out: PathBuf,
        /// Include drafts.
        #[arg(long)]
        drafts: bool,
    },
    /// Look for everything that would fail a build, without building anything.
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
        out: output::DEFAULT.into(),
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
