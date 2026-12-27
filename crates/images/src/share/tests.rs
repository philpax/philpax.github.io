use std::path::PathBuf;

use paxsite_engine::{LocalDisk, sha256};

use super::*;
use crate::icon;

#[test]
fn a_card_is_drawn_in_its_sections_colours() {
    let root = paxsite_testing::repository();
    let disk = LocalDisk { root: root.into() };
    let source = |path: PathBuf| Source {
        hash: sha256(&std::fs::read(root.join(&path)).unwrap()),
        path,
    };
    let styles = paxsite_testing::site_styles();
    let theme = Theme::parse(&styles["tokens.css"]).unwrap();
    let canvas = theme.palette.canvas;
    let style = Arc::new(Style {
        author: "Someone".into(),
        theme,
        icon: source(icon::SOURCE.into()),
        fonts: font_paths().into_iter().map(source).collect(),
    });
    // How many of an image's pixels are nearly of a colour.
    let count = |image: &image::RgbaImage, colour: [f64; 3]| {
        let near = |a: u8, b: f64| (f64::from(a) - b * 255.0).abs() < 4.0;
        let is_near = |p: &&image::Rgba<u8>| (0..3).all(|i| near(p[i], colour[i]));
        image.pixels().filter(is_near).count()
    };
    let [post, tag] = ["blog", "tags"].map(|section| {
        let colours = Arc::new(
            Colours::parse(
                &[
                    &styles[&format!("sections/{section}.css")],
                    &styles["sections.css"],
                ]
                .map(String::as_str)
                .join("\n"),
            )
            .unwrap(),
        );
        let card = Card::Title(Title {
            text: "A title".into(),
            ..Default::default()
        });
        let og = ShareImage::new("/a.png", card, Arc::clone(&colours), Arc::clone(&style));
        let image = image::load_from_memory(&og.make(&disk).unwrap()).unwrap();
        (image.to_rgba8(), colours)
    });
    assert_eq!(post.0.dimensions(), (IMAGE_WIDTH, IMAGE_HEIGHT));
    for ((image, own), (_, other)) in [(&post, &tag), (&tag, &post)] {
        // The box behind the wordmark, and the field, which is half canvas.
        assert!(count(image, own.solid) > 1000);
        assert_eq!(count(image, other.solid), 0);
        assert!(count(image, canvas) > 100_000);
        let line = std::array::from_fn(|i| canvas[i] + (own.accent[i] - canvas[i]) * 0.5);
        assert!(count(image, line) > 500, "{}", count(image, line));
    }
}
