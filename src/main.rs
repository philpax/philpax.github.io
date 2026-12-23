use clap::{Parser, Subcommand};
use paxhtml::RoutePath;

use crate::content::DocumentId;

mod build;
mod content;
mod elements;
mod fonts;
mod image_store;
mod js;
mod markdown;
mod og_image;
mod rss;
mod serve;
mod styles;
mod syntax;
mod timer;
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
        /// Include drafts.
        #[arg(long)]
        drafts: bool,
    },
    /// Check every link without building anything.
    Check {
        /// Include drafts.
        #[arg(long)]
        drafts: bool,
    },
    /// Build the site, then serve it.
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
    match cli.command.unwrap_or(Command::Build { drafts: false }) {
        Command::Build { drafts } => build::build(drafts, cli.verbose),
        Command::Check { drafts } => build::check(drafts, cli.verbose),
        Command::Serve {
            port,
            public,
            no_drafts,
        } => build::serve(!no_drafts, cli.verbose, port, public),
    }
}
