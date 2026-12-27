use paxhtml::{Element, html};
use serde::Deserialize;

use super::Component;
use crate::views::tree::{Loading, Picture, Rendering};

/// `<CityPoster image="city.png">A caption</CityPoster>`
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CityPoster {
    image: String,
}

impl Component for CityPoster {
    type Loaded = Picture;

    const IS_BLOCK: bool = true;
    const HOLDS_TEXT: bool = true;

    async fn load(&self, loading: &Loading<'_>) -> Result<Picture, String> {
        Ok(loading.picture(&self.image).await)
    }

    fn render<'a>(
        &self,
        Rendering { bump, .. }: Rendering<'a>,
        picture: &Picture,
        caption: Element<'a>,
    ) -> Element<'a> {
        html! { in bump;
            <figure class="city-poster embed">
                <a href={picture.full.as_str()}>
                    <img src={picture.small.as_str()} alt="" />
                </a>
                <figcaption><div class="prose">{caption}</div></figcaption>
            </figure>
        }
    }
}
