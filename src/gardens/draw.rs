//! Runs the library in QuickJS, and has it grow and draw.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};

use super::{Names, Settings};

/// Draws a garden as SVG, with `figure` as the PNG of its guest. `modules` are the library's, by
/// the path that the others import them by.
pub fn grow(
    modules: &BTreeMap<String, String>,
    name: &str,
    settings: &Settings,
    figure: Option<&[u8]>,
) -> anyhow::Result<String> {
    let figure = figure.map(|png| format!("data:image/png;base64,{}", STANDARD.encode(png)));
    run(modules, |driver| {
        let draw: rquickjs::Function = driver.get("draw")?;
        let arguments = (
            &settings.plant,
            name,
            settings.width,
            settings.guest.as_deref().unwrap_or_default(),
            figure.unwrap_or_default(),
            settings.t,
            settings.fullness,
        );
        caught(driver.ctx(), draw.call(arguments))
    })
}

/// What the library can grow.
pub fn names(modules: &BTreeMap<String, String>) -> anyhow::Result<Names> {
    run(modules, |driver| {
        let names: Vec<Vec<String>> = driver.get("names")?;
        let [plants, figures] = <[_; 2]>::try_from(names)
            .map_err(|_| anyhow::anyhow!("the driver gives two lists of names"))?
            .map(BTreeSet::from_iter);
        Ok(Names { plants, figures })
    })
}

// --- Private implementation details ---

/// How long the library may run, and with how much memory. Many times what it needs, so that
/// only a mistake in it gets there.
const TIME_LIMIT: Duration = Duration::from_secs(120);
const MEMORY_LIMIT: usize = 1 << 30;

/// Loads the library into a new QuickJS runtime, which is dropped again at the end, and
/// gives `f` what [`DRIVER`] made of it. Loading takes a moment, but this way gardens
/// share nothing and can grow side by side.
fn run<T>(
    modules: &BTreeMap<String, String>,
    f: impl for<'js> FnOnce(rquickjs::Object<'js>) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    use rquickjs::{
        Context, Module, Runtime,
        loader::{BuiltinLoader, BuiltinResolver},
    };

    let mut resolver = BuiltinResolver::default();
    let mut loader = BuiltinLoader::default();
    for (path, module) in modules {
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

/// A result from JavaScript, with the message of what it threw.
fn caught<T>(ctx: &rquickjs::Ctx<'_>, result: rquickjs::Result<T>) -> anyhow::Result<T> {
    use rquickjs::CatchResultExt as _;
    result
        .catch(ctx)
        .map_err(|error| anyhow::anyhow!("{error}"))
}

/// Grows a plant from the calendar, in a column 48 centimetres tall (more than twice the
/// library's 22, so it trails down a tall window; the sheet fits the drawing to the garden's width
/// and fades it out where a shorter window ends) and as wide as its garden asks, at its section's
/// moment, with its guest if it has one, in white ink on black paper. Every ink is white, so the
/// hatching and the pistils both show.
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
