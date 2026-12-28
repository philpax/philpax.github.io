use std::process::ExitCode;

mod content;
mod create;
mod edit;
mod music;
mod notes;
mod prompts;
mod publish;
#[cfg(test)]
mod test_site;
mod util;

#[tokio::main]
async fn main() -> anyhow::Result<ExitCode> {
    let root = util::find_project_root()?;

    // The pre-push hook runs this, so it must not prompt.
    if std::env::args().nth(1).as_deref() == Some("check-standard-site") {
        return Ok(match publish::check_standard_site(&root).await? {
            true => ExitCode::SUCCESS,
            false => ExitCode::FAILURE,
        });
    }

    enum Action {
        Create,
        Edit,
        Publish,
        UpdateMusic,
        PublishOne,
        Backfill,
        UpdatePublication,
        CleanUpPublications,
    }
    let actions = vec![
        ("Create new content", Action::Create),
        ("Edit existing content", Action::Edit),
        ("Publish a draft", Action::Publish),
        ("Update music library", Action::UpdateMusic),
        ("Publish one post to standard.site", Action::PublishOne),
        (publish::BACKFILL, Action::Backfill),
        (
            "Update standard.site publication",
            Action::UpdatePublication,
        ),
        (
            "Delete outdated standard.site publications",
            Action::CleanUpPublications,
        ),
    ];
    match prompts::select("What would you like to do?", actions)? {
        Action::Create => create::create_content(&root).await?,
        Action::Edit => edit::edit_content(&root).await?,
        Action::Publish => publish::publish_content(&root).await?,
        Action::UpdateMusic => music::update_library(&root)?,
        Action::PublishOne => publish::publish_one_standard_site(&root).await?,
        Action::Backfill => publish::backfill_standard_site(&root).await?,
        Action::UpdatePublication => publish::update_publication(&root).await?,
        Action::CleanUpPublications => publish::clean_up_publications(&root).await?,
    }
    Ok(ExitCode::SUCCESS)
}
