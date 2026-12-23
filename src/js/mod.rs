/// The site's script. With `reload`, a page reloads when the development server restarts.
pub fn generate(reload: bool) -> String {
    reload
        .then_some(include_str!("reload.js"))
        .into_iter()
        .chain([
            include_str!("../../assets/scripts/website.js"),
            include_str!("../../assets/scripts/bluesky.js"),
            include_str!("../../assets/scripts/shader.js"),
        ])
        .collect::<Vec<_>>()
        .join("\n")
}
