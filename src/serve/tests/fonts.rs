//! Fonts that are cut again while the site is served, and what the next start knows of them.

use super::*;
use crate::{
    cache,
    site::{FontCut, HashIndex},
};

#[tokio::test(flavor = "multi_thread")]
async fn the_next_start_has_the_hashes_and_the_fonts() {
    let server = TestServer::start().await;
    let root = server.directory.path();
    let fonts = || cache::load::<FontCut>(root);
    let waiting = Instant::now();
    while fonts().is_none() {
        assert!(waiting.elapsed() < Duration::from_secs(20));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let hashes = cache::load::<HashIndex>(root).unwrap();
    assert!(hashes.len() > 10);

    let io = Arc::new(Disk { root: root.into() });
    let next = start(root, io, OPTIONS).await.unwrap();
    // From the start, and not only once the site has been looked at.
    let engine = next.server.site.engine();
    let cut = engine.input(&FontCut).unwrap();
    assert_eq!(Some(Vec::clone(&cut)), fonts());
    assert_eq!(engine.input(&HashIndex).as_deref(), Some(&hashes));
}

/// Emoji, for one, come from the reader's own fonts.
#[tokio::test(flavor = "multi_thread")]
async fn character_no_font_has_cuts_once() {
    let server = TestServer::start().await;
    let cut = || server.running.server.site.engine().input(&FontCut).unwrap();
    let before = cut();
    let mut tab = server.open(ENGINE_URL).await;
    server.replace(ENGINE, "There are some.", "There are some 🦀.");
    tab.reloads().await;
    server.settles().await;
    let after = cut();
    assert_ne!(before, after);
    let mut tab = server.open(ENGINE_URL).await;
    let sheet = server.text("/styles.css").await;
    for font in after.iter() {
        let path = format!("/{}", font.output().display());
        assert!(sheet.contains(&path));
        assert_eq!(server.get(&path).await.status(), StatusCode::OK);
    }

    server.replace(ENGINE, "There are some 🦀.", "There are some 🦀🦀.");
    tab.reloads().await;
    server.settles().await;
    server.replace(ENGINE, "There are some 🦀🦀.", "There are some.");
    tab.reloads().await;
    server.settles().await;
    tab.stays().await;
    assert_eq!(cut(), after);
}

#[tokio::test(flavor = "multi_thread")]
async fn fonts_that_cannot_be_cut_leave_the_last_ones() {
    let server = TestServer::start().await;
    let cut = || server.running.server.site.engine().input(&FontCut).unwrap();
    let before = cut();
    let font = "assets/source/fonts/figtree/Figtree[wght].ttf";
    let good = std::fs::read(server.file(font)).unwrap();
    let mut tab = server.open(ENGINE_URL).await;
    server.write(font, "not a font");
    while !tab.here.iter().any(|error| error.contains("failed to cut")) {
        let news = timeout(Duration::from_secs(20), tab.message()).await;
        if news.expect("nothing is said of it").unwrap()["type"] == "reload" {
            tab = server.open(ENGINE_URL).await;
        }
    }
    assert_eq!(cut(), before);
    server.write(font, good);
    tab.shows(&[], 0).await;
    assert_eq!(cut(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn fonts_keep_their_characters_and_names_during_errors() {
    let server = TestServer::start().await;
    let cut = || {
        let cut = server.running.server.site.engine().input(&FontCut).unwrap();
        serde_json::to_string(&*cut).unwrap()
    };
    let mut tab = server.open(POST_URL).await;
    let engine = server.read(ENGINE);
    server.write(ENGINE, engine.replace("There are some.", "There are ẞome."));
    while !cut().contains('ẞ') {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // The only page with that character can't say so any more.
    server.write(ENGINE, "+++\n<nonsense>\n+++\n");
    server.write(POST, server.read(POST) + "\n\nЖ\n");
    tab.reloads().await;
    while !cut().contains('Ж') {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(cut().contains('ẞ'));

    // The last good sheet names the fonts it was made with.
    server.settles().await;
    let sheet = "assets/styles/site/page.css";
    let (css, before) = (server.read(sheet), cut());
    server.write(sheet, "@media {");
    server.write(POST, server.read(POST) + "\n\nЩ\n");
    tab.shows(&[sheet], 1).await;
    server.settles().await;
    assert_eq!(cut(), before);
    let served = server.text("/styles.css").await;
    for font in served.split("url(/fonts/").skip(1) {
        let font = font.split(')').next().unwrap();
        let status = server.get(&format!("/fonts/{font}")).await.status();
        assert_eq!(status, StatusCode::OK, "{font}");
    }
    server.write(sheet, css);
    while !cut().contains('Щ') {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
