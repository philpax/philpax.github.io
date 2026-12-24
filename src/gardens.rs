//! The gardens in the margins of wide pages, grown and drawn by cadaeix's Églantine
//! (https://github.com/cadaeix/eglantine-marginalia), in its copperplate manner.
//!
//! The library is TypeScript, so its types are stripped with oxc and it runs in QuickJS. Each
//! garden is written with white ink on black paper, so the sheet can use it as a luminance mask
//! over the section's accent: the lines take the accent and the paper lets the page through,
//! still hiding whatever lies behind a leaf.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use paxsite_engine::Make;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::{
    artifacts::{self, Source},
    diagnostics::Diagnostic,
};

/// Which gardens to grow, by name, from the site root.
pub const TABLE: &str = "assets/source/gardens.toml";

/// Where the library is, from the site root. A submodule.
pub const LIBRARY: &str = "assets/source/eglantine";

/// A garden's entry in [`TABLE`], which describes the fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub plant: String,
    pub width: u32,
    pub guest: Option<String>,
    pub t: f64,
    pub fullness: f64,
}

impl Settings {
    /// What is wrong with a garden of this name, if anything is. A bad name could be written
    /// anywhere, and a number that JSON doesn't have would be mistaken for another in the cache.
    pub fn error(&self, name: &str) -> Option<String> {
        let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if name.is_empty() || !name.chars().all(is_plain) {
            return Some("a name can only have a-z, 0-9 and -".to_string());
        }
        if !WIDTHS.contains(&self.width) {
            let (least, most) = (WIDTHS.start(), WIDTHS.end());
            return Some(format!("width is not from {least} to {most}"));
        }
        let fields = [("t", self.t), ("fullness", self.fullness)];
        let outside = fields
            .iter()
            .find(|(_, value)| !(0.0..=1.0).contains(value));
        outside.map(|(field, _)| format!("{field} is not from 0 to 1"))
    }
}

/// The library as JavaScript.
#[derive(Debug, PartialEq, Eq)]
pub struct Library {
    /// Each module by its path in the library, as the others import it.
    modules: BTreeMap<String, String>,
    /// Identifies the modules.
    hash: String,
}

impl Library {
    /// Strips the types from the library's `sources`, given by their path in the library.
    pub fn new(sources: &BTreeMap<String, String>) -> Result<Self, Diagnostic> {
        let mut modules = BTreeMap::new();
        for (path, source) in sources {
            let module = strip_types(path, source).map_err(|error| {
                Diagnostic::error(Path::new(LIBRARY).join(path), format!("{error:#}"))
            })?;
            modules.insert(path.replace(".ts", ".js"), module);
        }
        let mut hasher = Sha256::new();
        for text in modules.iter().flat_map(|(path, module)| [path, module]) {
            hasher.update((text.len() as u64).to_le_bytes());
            hasher.update(text);
        }
        Ok(Self {
            modules,
            hash: artifacts::hex(&hasher.finalize()),
        })
    }

    /// Runs the library once to find out what it can grow.
    pub fn names(&self) -> anyhow::Result<Names> {
        self.run(|draw| {
            let names: Vec<Vec<String>> = draw.get("names")?;
            let [plants, figures] = <[_; 2]>::try_from(names)
                .map_err(|_| anyhow::anyhow!("the driver gives two lists of names"))?
                .map(BTreeSet::from_iter);
            Ok(Names { plants, figures })
        })
    }
}

/// The plants and figures that the library knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Names {
    pub plants: BTreeSet<String>,
    pub figures: BTreeSet<String>,
}

/// One garden, drawn as SVG.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Garden {
    name: String,
    settings: Settings,
    /// The drawing of its guest.
    figure: Option<Source>,
    library_hash: String,
    #[serde(skip)]
    library: Arc<Library>,
}

impl Garden {
    pub fn new(
        name: String,
        settings: Settings,
        figure: Option<Source>,
        library: Arc<Library>,
    ) -> Self {
        Self {
            name,
            settings,
            figure,
            library_hash: library.hash.clone(),
            library,
        }
    }
}

impl Make for Garden {
    const KIND: &'static str = "garden";
    const EXTENSION: &'static str = "svg";

    fn version() -> String {
        /// To raise when upgrading `rquickjs` or `oxc`.
        const DEPENDENCIES: u32 = 1;
        artifacts::version(&[include_str!("gardens.rs")], DEPENDENCIES)
    }

    fn make(&self, root: &Path) -> anyhow::Result<Vec<u8>> {
        let figure = match &self.figure {
            Some(figure) => {
                let png = STANDARD.encode(figure.read(root)?);
                format!("data:image/png;base64,{png}")
            }
            None => String::new(),
        };
        let settings = &self.settings;
        let svg: String = self
            .library
            .run(|driver| {
                let draw: rquickjs::Function = driver.get("draw")?;
                let arguments = (
                    &settings.plant,
                    &self.name,
                    settings.width,
                    settings.guest.as_deref().unwrap_or_default(),
                    figure,
                    settings.t,
                    settings.fullness,
                );
                caught(driver.ctx(), draw.call(arguments))
            })
            .with_context(|| format!("failed to grow the garden {:?}", self.name))?;
        Ok(svg.into_bytes())
    }
}

/// Where a garden is served, from the root of the output.
pub fn output(name: &str) -> PathBuf {
    format!("{DIRECTORY}/{name}.svg").into()
}

/// The drawing of a figure, from the site root.
pub fn figure_path(figure: &str) -> PathBuf {
    Path::new(LIBRARY).join(format!("figures/{figure}.png"))
}

/// The gardens that a stylesheet uses.
pub fn named_in(sheet: &str) -> BTreeSet<&str> {
    sheet
        .split(&format!("/{DIRECTORY}/"))
        .skip(1)
        .filter_map(|rest| rest.split_once(".svg"))
        .map(|(name, _)| name)
        .collect()
}

// --- Private implementation details ---

const DIRECTORY: &str = "margins";

/// In centimetres. A wider garden takes minutes to grow.
const WIDTHS: std::ops::RangeInclusive<u32> = 1..=30;

/// How long the library may run, and with how much memory. Many times what it needs, so that
/// only a mistake in it gets there.
const TIME_LIMIT: Duration = Duration::from_secs(120);
const MEMORY_LIMIT: usize = 1 << 30;

/// One module's TypeScript as JavaScript, with nothing else lowered.
fn strip_types(path: &str, source: &str) -> anyhow::Result<String> {
    use oxc::{
        allocator::Allocator,
        codegen::Codegen,
        parser::Parser,
        semantic::SemanticBuilder,
        span::SourceType,
        transformer::{TransformOptions, Transformer},
    };

    let allocator = Allocator::default();
    let source_type = SourceType::from_path(path)?;
    let parsed = Parser::new(&allocator, source, source_type).parse();
    if let Some(error) = parsed.diagnostics.first() {
        anyhow::bail!("{error}");
    }
    let mut program = parsed.program;

    let scoping = SemanticBuilder::new()
        .with_enum_eval(true)
        .build(&program)
        .semantic
        .into_scoping();
    let transformed = Transformer::new(&allocator, Path::new(path), &TransformOptions::default())
        .build_with_scoping(scoping, &mut program);
    if let Some(error) = transformed.diagnostics.first() {
        anyhow::bail!("{error}");
    }

    Ok(Codegen::new().build(&program).code)
}

impl Library {
    /// Loads the library into a new QuickJS runtime, which is dropped again at the end, and
    /// gives `f` what [`DRIVER`] made of it. Loading takes a moment, but this way gardens
    /// share nothing and can grow side by side.
    fn run<T>(
        &self,
        f: impl for<'js> FnOnce(rquickjs::Object<'js>) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        use rquickjs::{
            Context, Module, Runtime,
            loader::{BuiltinLoader, BuiltinResolver},
        };

        let mut resolver = BuiltinResolver::default();
        let mut loader = BuiltinLoader::default();
        for (path, module) in &self.modules {
            resolver.add_module(path);
            loader.add_module(path, module.as_bytes());
        }
        let runtime = Runtime::new()?;
        runtime.set_loader(resolver, loader);
        runtime.set_memory_limit(MEMORY_LIMIT);
        let start = Instant::now();
        runtime.set_interrupt_handler(Some(Box::new(move || start.elapsed() > TIME_LIMIT)));
        Context::full(&runtime)?.with(|ctx| {
            let loaded = Module::evaluate(ctx.clone(), "driver.js", DRIVER)
                .and_then(|promise| promise.finish::<()>());
            caught(&ctx, loaded)?;
            f(ctx.globals().get("driver")?)
        })
    }
}

/// A result from JavaScript, with the message of what it threw.
fn caught<T>(ctx: &rquickjs::Ctx<'_>, result: rquickjs::Result<T>) -> anyhow::Result<T> {
    use rquickjs::CatchResultExt as _;
    result
        .catch(ctx)
        .map_err(|error| anyhow::anyhow!("{error}"))
}

/// Grows a plant from the calendar, in a column 48 centimetres tall (more than twice the
/// library's 22, so it trails down a tall window; the sheet fits the drawing to the garden's width
/// and fades it out where a shorter window ends) and as wide as its garden asks, at its section's moment, with its guest if it has one, in white ink on black
/// paper. Every ink is white, so the hatching and the pistils both show.
const DRIVER: &str = r##"
import { growGarden, renderGarden, withInks } from "src/index.js";
import { PLANTS } from "src/calendar/plants.js";
import { FIGURES, FIGURE_SIZE } from "src/calendar/index.js";

const names = [PLANTS.map(p => p.name), Object.keys(FIGURES)];

const draw = (name, id, width, guest, guestFigure, t, fullness) => {
  const plant = PLANTS.find(p => p.name === name);
  if (!plant) throw new Error(`no plant named ${name}`);
  const spec = { seed: 1793, form: plant.form, variant: plant.variant, width, height: 48 };
  if (guest) {
    const figure = FIGURES[guest];
    if (!figure) throw new Error(`no figure named ${guest}`);
    spec.guest = { kind: figure.kind, aspect: figure.aspect, size: FIGURE_SIZE[figure.kind] };
  }
  const garden = growGarden(spec);
  const options = { manner: "taille-douce", id, scale: 30 };
  if (guest) options.guestFigure = guestFigure;
  const svg = renderGarden(garden, { t, fullness }, options);
  return withInks(svg, { ink: "#fff", paper: "#000", accent: "#fff", wash: "#fff" });
};

globalThis.driver = { names, draw };
"##;

#[cfg(test)]
mod tests {
    use super::*;

    /// Slow: it grows all of the site's own. Run it with
    /// `cargo test --release -- --ignored grows_every_garden`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "slow, and a build of the site grows them too"]
    #[allow(clippy::disallowed_methods)]
    async fn grows_every_garden() {
        use crate::site::{Disk, Gardens, Site, SiteReport};
        use paxsite_engine::Limits;

        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let io = Arc::new(Disk { root: root.into() });
        let settings = Default::default();
        let (site, _) = Site::scan(io, root, settings, Limits::all_cores(), |_| {});
        let report = site.engine().get(SiteReport).await.unwrap();
        assert!(!report.iter().any(Diagnostic::is_error), "{report:?}");

        let plot = site.engine().get(Gardens).await.unwrap();
        assert!(plot.gardens.len() > 10);
        let grown = plot
            .gardens
            .values()
            .cloned()
            .map(|garden| tokio::task::spawn_blocking(move || garden.make(root).unwrap()));
        for garden in grown.collect::<Vec<_>>() {
            let svg = String::from_utf8(garden.await.unwrap()).unwrap();
            assert!(svg.starts_with("<svg") && svg.len() > 10_000);
        }
    }

    fn settings() -> Settings {
        Settings {
            plant: "du trèfle".into(),
            width: 6,
            guest: None,
            t: 0.6,
            fullness: 0.0,
        }
    }

    #[test]
    fn settings_out_of_range_are_errors() {
        assert_eq!(settings().error("a-garden-2"), None);
        for name in ["", "../escaped", "a/b", "A", "a.b"] {
            assert!(settings().error(name).is_some(), "{name:?}");
        }
        let wrong: [fn(&mut Settings); 6] = [
            |settings| settings.t = f64::NAN,
            |settings| settings.t = -0.1,
            |settings| settings.fullness = f64::INFINITY,
            |settings| settings.fullness = 1.1,
            |settings| settings.width = 0,
            |settings| settings.width = 5000,
        ];
        for wrong in wrong {
            let mut settings = settings();
            wrong(&mut settings);
            assert!(settings.error("a").is_some(), "{settings:?}");
        }
    }

    /// The site's copy of the library.
    fn library() -> BTreeMap<String, String> {
        fn read(root: &Path, directory: &Path, sources: &mut BTreeMap<String, String>) {
            for entry in std::fs::read_dir(root.join(directory)).unwrap() {
                let entry = entry.unwrap();
                let path = directory.join(entry.file_name());
                if entry.path().is_dir() {
                    read(root, &path, sources);
                } else {
                    let source = std::fs::read_to_string(entry.path()).unwrap();
                    sources.insert(path.to_str().unwrap().to_string(), source);
                }
            }
        }
        let mut sources = BTreeMap::new();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(LIBRARY);
        read(&root, Path::new("src"), &mut sources);
        sources
    }

    #[test]
    fn each_setting_changes_the_drawing() {
        let library = Arc::new(Library::new(&library()).unwrap());
        let grow = |settings: Settings| {
            let garden = Garden::new("a".into(), settings, None, Arc::clone(&library));
            String::from_utf8(garden.make(Path::new("")).unwrap()).unwrap()
        };
        let plain = grow(settings());
        assert!(plain.starts_with("<svg"));
        let later = grow(Settings {
            t: 0.75,
            ..settings()
        });
        let fuller = grow(Settings {
            fullness: 1.0,
            ..settings()
        });
        assert!(plain != later && plain != fuller && later != fuller);
    }

    #[test]
    fn enums_in_the_library_are_understood() {
        let source = "export enum Kind { A = 1, B = A * 2 }\nexport const b: Kind = Kind.B;";
        let module = strip_types("src/a.ts", source).unwrap();
        assert!(
            !module.contains("enum") && module.contains("Kind"),
            "{module}"
        );
    }

    #[test]
    fn gardens_are_found_in_a_sheet() {
        let sheet = ".a{--x:url(/margins/rose.svg)}.b{--x:url('/margins/vesce-wide.svg')}\
                     .c{--x:url(/margins/rose.svg)}";
        assert_eq!(named_in(sheet), BTreeSet::from(["rose", "vesce-wide"]));
    }
}
