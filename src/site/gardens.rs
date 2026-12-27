//! The gardens in the margins: what is to be grown, and with what.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use paxsite_content::files_below;
use paxsite_engine::{
    Cx, Diagnostic,
    files::{self, sources},
    query,
};

use super::{
    bundles::sheet,
    outputs::{File, Output},
    paths::OutputPath,
};
use crate::gardens::{self, Garden, Library, Names, Settings};

/// Every garden that can be grown. Reports what is wrong with the others.
#[query]
pub async fn gardens(cx: &Cx) -> Vec<File> {
    let (table, library, names) =
        futures_util::join!(cx.get(table()), cx.get(eglantine()), cx.get(garden_names()));
    let (Some(table), Some(library), Some(names)) = (&*table, &*library, &*names) else {
        return vec![];
    };
    let error = |error: String| cx.report(Diagnostic::error(gardens::TABLE, error));
    let mut files = Vec::new();
    for (name, settings) in table {
        if let Some(mistake) = settings.error(name) {
            error(format!("{name:?}: {mistake}"));
            continue;
        }
        let unknown = |what: &str, value: &str| {
            error(format!("{name:?}: Églantine has no {what} {value:?}"));
        };
        if !names.plants.contains(&settings.plant) {
            unknown("plant", &settings.plant);
            continue;
        }
        let figure = match &settings.guest {
            Some(guest) if !names.figures.contains(guest) => {
                unknown("figure", guest);
                continue;
            }
            Some(guest) => sources(cx, [gardens::figure_path(guest)]).await.pop(),
            None => None,
        };
        if let Some(figure) = figure.as_ref().filter(|figure| figure.is_missing()) {
            cx.report(Diagnostic::error(&figure.path, MISSING));
            continue;
        }
        let garden = Garden::new(name.clone(), settings.clone(), figure, Arc::clone(library));
        let table = Some(Path::new(gardens::TABLE));
        files.push(File::new(
            OutputPath::at(&gardens::url(name)),
            Output::made(garden),
            table,
        ));
    }
    files
}

/// Reports the gardens that the stylesheet names and the table doesn't have.
#[query]
pub async fn checked_garden_names(cx: &Cx) -> () {
    let (table, sheet) = futures_util::join!(cx.get(table()), cx.get(sheet()));
    let (Some(table), Some(sheet)) = (&*table, &*sheet) else {
        return;
    };
    for name in gardens::named_in(sheet) {
        if !table.contains_key(name) {
            let error = format!("the stylesheet names the garden {name:?}, which isn't here");
            cx.report(Diagnostic::error(gardens::TABLE, error));
        }
    }
}

// --- Private implementation details ---

const MISSING: &str = "it is part of a submodule, and isn't there. \
    Run `git submodule update --init` to get it";

/// The settings of each garden, or `None` if they can't be read.
#[query]
async fn table(cx: &Cx) -> Option<BTreeMap<String, Settings>> {
    let text = cx.get(files::text(gardens::TABLE)).await;
    let table = (text.as_ref().as_ref())
        .map_err(ToString::to_string)
        .and_then(|text| toml::from_str(text).map_err(|error| error.to_string()));
    table
        .map_err(|error| cx.report(Diagnostic::error(gardens::TABLE, error)))
        .ok()
}

/// The library that grows the gardens, or `None` if it can't be read.
#[query]
async fn eglantine(cx: &Cx) -> Option<Arc<Library>> {
    let root = Path::new(gardens::LIBRARY);
    let files = cx.get(files_below(root.join(gardens::CODE))).await;
    let is_code = |path: &&std::path::PathBuf| {
        let name = path.to_string_lossy();
        name.ends_with(".ts") && !name.ends_with(".d.ts")
    };
    let paths: Vec<_> = files.iter().filter(is_code).collect();
    if paths.is_empty() {
        cx.report(Diagnostic::error(root, MISSING));
        return None;
    }
    let texts = cx.all(paths.iter().map(files::text)).await;
    let mut library = BTreeMap::new();
    for (path, text) in paths.into_iter().zip(texts) {
        match &*text {
            Ok(text) => {
                let path = path.strip_prefix(root).unwrap_or(path);
                library.insert(path.to_string_lossy().into_owned(), text.clone());
            }
            Err(error) => {
                cx.report(Diagnostic::error(path, error.to_string()));
                return None;
            }
        }
    }
    let library = cx.blocking(move || Library::new(&library)).await;
    library.map(Arc::new).map_err(|error| cx.report(error)).ok()
}

/// What the library can grow. A query of its own, because it takes running the library to know.
#[query]
async fn garden_names(cx: &Cx) -> Option<Names> {
    let library = Option::clone(&*cx.get(eglantine()).await)?;
    let names = cx.blocking(move || library.names()).await;
    names
        .map_err(|error| cx.report(Diagnostic::error(gardens::LIBRARY, format!("{error:#}"))))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::tests::{TestSite, errors_after, problems};

    /// What each garden is made from, by its path in the output.
    async fn keys(site: &TestSite) -> BTreeMap<OutputPath, String> {
        assert_eq!(problems(site, gardens()).await, [""; 0]);
        let key = |file: &File| match &file.output {
            Output::Made(garden) => (file.path.clone(), garden.hash().unwrap()),
            _ => panic!("a garden is made"),
        };
        site.get(gardens()).await.iter().map(key).collect()
    }

    const TWO: &str = "
        [one]\nplant = 'du lilas'\nwidth = 6\nt = 0.5\nfullness = 0.5
        [two]\nplant = 'de la rose'\nwidth = 6\nt = 0.5\nfullness = 0.5\nguest = 'abeille'";

    #[tokio::test(flavor = "multi_thread")]
    async fn one_change_keeps_the_other_keys() {
        let site = TestSite::fixture();
        site.save(gardens::TABLE, TWO);
        let [one, two] = ["/margins/one.svg", "/margins/two.svg"].map(OutputPath::at);
        let before = keys(&site).await;
        site.save(gardens::TABLE, TWO.replacen("0.5", "0.6", 1));
        let after = keys(&site).await;
        assert!(before[&one] != after[&one] && before[&two] == after[&two]);

        site.save(gardens::figure_path("abeille"), "another bee");
        let drawn = keys(&site).await;
        assert!(after[&one] == drawn[&one] && after[&two] != drawn[&two]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn library_change_changes_every_key() {
        let site = TestSite::fixture();
        site.save(gardens::TABLE, TWO);
        let before = keys(&site).await;
        let path = Path::new(gardens::LIBRARY).join("src/random.ts");
        let text = site.files().text(&path);
        // A comment would make no difference: it is stripped with the types.
        site.save(&path, format!("{text}\nexport const added: number = 1;"));
        let after = keys(&site).await;
        assert!(before.iter().all(|(path, key)| after[path] != *key));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_garden_that_cannot_be_grown_leaves_the_others() {
        let site = TestSite::fixture();
        for (name, instead, error, other) in [
            (
                "du lilas",
                "du plastique",
                "assets/source/gardens.toml: \"one\": Églantine has no plant \"du plastique\"",
                "/margins/two.svg",
            ),
            (
                "abeille",
                "dragon",
                "assets/source/gardens.toml: \"two\": Églantine has no figure \"dragon\"",
                "/margins/one.svg",
            ),
            // The library knows this one, but the fixture doesn't have its drawing.
            (
                "abeille",
                "pigeon",
                "assets/source/eglantine/figures/pigeon.png: it is part of a submodule",
                "/margins/one.svg",
            ),
        ] {
            site.save(gardens::TABLE, TWO.replace(name, instead));
            let errors = problems(&site, gardens()).await;
            assert_eq!(errors.len(), 1, "{errors:?}");
            let error = format!("error: {error}");
            assert!(errors[0].starts_with(&error), "{errors:?}");
            let grown = site.get(gardens()).await;
            let grown: Vec<_> = grown.iter().map(|garden| garden.path.to_string()).collect();
            assert_eq!(grown, [other]);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn missing_submodule_says_how_to_fetch_it() {
        let site = TestSite::fixture();
        site.remove(gardens::LIBRARY);
        let found = problems(&site, gardens()).await;
        assert_eq!(found.len(), 1);
        assert!(found[0].contains("git submodule update --init"));

        // One mistake doesn't hide the other.
        site.save(gardens::TABLE, "[");
        assert_eq!(problems(&site, gardens()).await.len(), 2);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sheet_names_only_known_gardens() {
        let errors = errors_after(|site| {
            let table = site.files().text(gardens::TABLE);
            site.save(gardens::TABLE, table.replace("[lilas]", "[lilac]"));
        })
        .await;
        assert_eq!(
            errors,
            ["error: assets/source/gardens.toml: \
                 the stylesheet names the garden \"lilas\", which isn't here"]
        );
        // Nothing is said of the stylesheet's gardens if the table can't be read.
        let errors = errors_after(|site| site.save(gardens::TABLE, "[")).await;
        assert_eq!(errors.len(), 1, "{errors:?}");
    }
}
