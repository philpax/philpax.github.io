//! The gardens in the margins: what is to be grown, and with what.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use paxsite_engine::{Cx, Level, Query};

use super::files::{SOURCES_LEVEL, Text, files_in, sources};
use crate::{
    diagnostics::Diagnostic,
    gardens::{self, Garden, Library, Names, Settings},
};

/// Every garden that can be grown, and what is wrong with the others.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Gardens;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Plot {
    /// By the path of the file from the root of the output.
    pub gardens: BTreeMap<PathBuf, Garden>,
    pub errors: Vec<Diagnostic>,
    /// The name of every garden there should be, or `None` if the table can't be read.
    pub names: Option<BTreeSet<String>>,
}

impl Query for Gardens {
    type Output = Plot;
    const LEVEL: Level = Level::above(&[
        Table::LEVEL,
        Eglantine::LEVEL,
        GardenNames::LEVEL,
        SOURCES_LEVEL,
    ]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let (table, library, names) = (
            cx.get(Table).await,
            cx.get(Eglantine).await,
            cx.get(GardenNames).await,
        );
        let mut plot = Plot::default();
        if let Err(error) = &*table {
            plot.errors.push(error.clone());
        }
        if let (Err(error), _) | (_, Err(error)) = (&*library, &*names) {
            plot.errors.push(error.clone());
        }
        let Ok(table) = &*table else {
            return plot;
        };
        plot.names = Some(table.keys().cloned().collect());
        let (Ok(library), Ok(names)) = (&*library, &*names) else {
            return plot;
        };
        for (name, settings) in table {
            if let Some(error) = settings.error(name) {
                let error = format!("{name:?}: {error}");
                plot.errors.push(Diagnostic::error(gardens::TABLE, error));
                continue;
            }
            let unknown = |what: &str, value: &str| {
                let error = format!("{name:?}: Églantine has no {what} {value:?}");
                Diagnostic::error(gardens::TABLE, error)
            };
            if !names.plants.contains(&settings.plant) {
                plot.errors.push(unknown("plant", &settings.plant));
                continue;
            }
            let figure = match &settings.guest {
                Some(guest) if !names.figures.contains(guest) => {
                    plot.errors.push(unknown("figure", guest));
                    continue;
                }
                Some(guest) => sources(&cx, vec![gardens::figure_path(guest)]).await.pop(),
                None => None,
            };
            if let Some(figure) = figure.as_ref().filter(|figure| figure.is_missing()) {
                plot.errors.push(Diagnostic::error(&figure.path, MISSING));
                continue;
            }
            let library = Arc::clone(library);
            let garden = Garden::new(name.clone(), settings.clone(), figure, library);
            plot.gardens.insert(gardens::output(name), garden);
        }
        plot
    }
}

// --- Private implementation details ---

const MISSING: &str = "it is part of a submodule, and isn't there. \
    Run `git submodule update --init` to get it";

/// The settings of each garden, by name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Table;

impl Query for Table {
    type Output = Result<BTreeMap<String, Settings>, Diagnostic>;
    const LEVEL: Level = Level::above(&[Text::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let text = cx.get(Text(gardens::TABLE.into())).await;
        (text.as_ref().as_ref())
            .map_err(Clone::clone)
            .and_then(|text| toml::from_str(text).map_err(|e| e.to_string()))
            .map_err(|error| Diagnostic::error(gardens::TABLE, error))
    }
}

/// The library that grows them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Eglantine;

impl Query for Eglantine {
    type Output = Result<Arc<Library>, Diagnostic>;
    const LEVEL: Level = Level::above(&[Text::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let root = Path::new(gardens::LIBRARY);
        let mut paths = files_in(&cx, &root.join("src"));
        paths.retain(|path| {
            let name = path.to_string_lossy();
            name.ends_with(".ts") && !name.ends_with(".d.ts")
        });
        if paths.is_empty() {
            return Err(Diagnostic::error(root, MISSING));
        }
        let texts = cx.all(paths.iter().cloned().map(Text)).await;
        let mut library = BTreeMap::new();
        for (path, text) in paths.iter().zip(texts) {
            let text = text.as_ref().clone();
            let text = text.map_err(|error| Diagnostic::error(path, error))?;
            let path = path.strip_prefix(root).unwrap_or(path);
            library.insert(path.to_string_lossy().into_owned(), text);
        }
        cx.blocking(move || Library::new(&library).map(Arc::new))
            .await
    }
}

/// What the library can grow. Asked on its own, since it takes running the library to know.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct GardenNames;

impl Query for GardenNames {
    type Output = Result<Names, Diagnostic>;
    const LEVEL: Level = Level::above(&[Eglantine::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let library = cx.get(Eglantine).await;
        let library = Arc::clone(library.as_ref().as_ref().map_err(Clone::clone)?);
        let names = cx.blocking(move || library.names()).await;
        names.map_err(|error| Diagnostic::error(gardens::LIBRARY, format!("{error:#}")))
    }
}

#[cfg(test)]
mod tests {
    use paxsite_engine::artifact_hash;

    use super::*;
    use crate::site::testing::TestSite;

    async fn keys(site: &TestSite) -> BTreeMap<PathBuf, String> {
        let plot = site.get(Gardens).await;
        assert_eq!(plot.errors, []);
        let keys = plot.gardens.into_iter();
        keys.map(|(path, garden)| (path, artifact_hash(&garden).unwrap()))
            .collect()
    }

    const TWO: &str = "
        [one]\nplant = 'du lilas'\nwidth = 6\nt = 0.5\nfullness = 0.5
        [two]\nplant = 'de la rose'\nwidth = 6\nt = 0.5\nfullness = 0.5\nguest = 'abeille'";

    #[tokio::test(flavor = "multi_thread")]
    async fn one_change_keeps_the_other_keys() {
        let site = TestSite::fixture();
        site.save(gardens::TABLE, TWO);
        let before = keys(&site).await;
        site.save(gardens::TABLE, TWO.replacen("0.5", "0.6", 1));
        let after = keys(&site).await;
        assert_ne!(
            before[Path::new("margins/one.svg")],
            after[Path::new("margins/one.svg")]
        );
        assert_eq!(
            before[Path::new("margins/two.svg")],
            after[Path::new("margins/two.svg")]
        );

        site.save(gardens::figure_path("abeille"), "another bee");
        let drawn = keys(&site).await;
        assert_eq!(
            after[Path::new("margins/one.svg")],
            drawn[Path::new("margins/one.svg")]
        );
        assert_ne!(
            after[Path::new("margins/two.svg")],
            drawn[Path::new("margins/two.svg")]
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn library_change_changes_every_key() {
        let site = TestSite::fixture();
        site.save(gardens::TABLE, TWO);
        let before = keys(&site).await;
        let path = Path::new(gardens::LIBRARY).join("src/random.ts");
        let text = site.io().text(&path);
        // Comments go with the types.
        site.save(&path, format!("{text}\nexport const added: number = 1;"));
        let after = keys(&site).await;
        assert!(before.iter().all(|(path, key)| after[path] != *key));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unknown_plant_is_an_error() {
        let site = TestSite::fixture();
        site.save(gardens::TABLE, TWO.replace("du lilas", "du plastique"));
        let plot = site.get(Gardens).await;
        let errors: Vec<_> = plot.errors.iter().map(ToString::to_string).collect();
        assert_eq!(
            errors,
            ["error: assets/source/gardens.toml: \"one\": Églantine has no plant \"du plastique\""]
        );
        // The other still grows.
        assert!(plot.gardens.keys().eq([Path::new("margins/two.svg")]));

        site.save(gardens::TABLE, TWO.replace("abeille", "dragon"));
        let plot = site.get(Gardens).await;
        assert!(plot.errors[0].message.contains("no figure \"dragon\""));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn missing_submodule_says_how_to_fetch_it() {
        let site = TestSite::fixture();
        site.io().remove_all(gardens::LIBRARY);
        site.rescan([gardens::LIBRARY.into()]);
        let plot = site.get(Gardens).await;
        assert_eq!(plot.errors.len(), 1);
        assert!(
            plot.errors[0]
                .message
                .contains("git submodule update --init")
        );

        // One mistake doesn't hide the other.
        site.save(gardens::TABLE, "[");
        assert_eq!(site.get(Gardens).await.errors.len(), 2);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_missing_figure_is_an_error() {
        let site = TestSite::fixture();
        site.save(gardens::TABLE, TWO.replace("abeille", "pigeon"));
        let plot = site.get(Gardens).await;
        assert_eq!(plot.errors.len(), 1);
        let path = Some(gardens::figure_path("pigeon"));
        assert_eq!(plot.errors[0].source, path);
        assert!(plot.gardens.keys().eq([Path::new("margins/one.svg")]));
    }
}
