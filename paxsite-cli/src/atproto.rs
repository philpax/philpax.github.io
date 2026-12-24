//! The site's standard.site records on its AT Protocol account, through `jacquard`. Nothing else
//! has to know of that.
//!
//! Uses a **localhost public OAuth client** (no private key, no hosted client
//! metadata) scoped to just the standard.site collections, so a compromised
//! machine can only touch `site.standard.*` records — nothing else on the
//! account. The rotating session is cached locally by jacquard's `FileAuthStore`
//! (plus a small sidecar recording the DID + session id so we can restore the
//! session on the next run without re-prompting), which keeps the repo itself
//! stateless: pull anywhere, run publish, log in once via the browser.

use std::{
    path::{Path, PathBuf},
    str::FromStr,
};

use anyhow::{Context, Result};
use jacquard::{
    api::{
        com_atproto::repo::{
            delete_record::DeleteRecord,
            get_record::{GetRecord, GetRecordError, GetRecordResponse},
            list_records::ListRecords,
            put_record::PutRecord,
        },
        site_standard::{document::Document, publication},
    },
    client::{Agent, FileAuthStore},
    common::{
        bos::DefaultStr as Str,
        types::{
            datetime::Datetime,
            did::Did,
            ident::AtIdentifier,
            nsid::Nsid,
            recordkey::{RecordKey, Rkey},
            string::UriValue,
            tid::Tid,
            value::{Data, from_data, to_data},
        },
        xrpc::{Response, XrpcError},
    },
    oauth::{
        atproto::AtprotoClientMetadata,
        client::{OAuthClient, OAuthSession},
        loopback::LoopbackConfig,
        scopes::Scopes,
        session::ClientData,
        types::AuthorizeOptions,
    },
    prelude::{JacquardResolver, XrpcClient},
};
use paxsite_content::standard_site::{DOCUMENT_NSID, PUBLICATION_NSID, PUBLICATION_RKEY, Record};
use serde::{Deserialize, Serialize};

/// What the record of a publication says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Publication {
    pub url: String,
    pub name: String,
    pub description: Option<String>,
}

/// An account that is logged in to.
pub(crate) struct Publisher {
    agent: Agent<Session>,
    did: Did<Str>,
}

impl Publisher {
    /// Logs in to the account `did`. The session is kept at `store_path`, and the browser is only
    /// needed if there is none that still works.
    pub async fn log_in(store_path: &Path, did: &str) -> Result<Self> {
        // `atproto` (required) plus write access limited to the two standard.site
        // collections — the entire blast radius of the grant.
        let scopes = format!("atproto repo:{PUBLICATION_NSID} repo:{DOCUMENT_NSID}");
        let scopes = Scopes::<Str>::new(Str::from(scopes)).context("invalid scope string")?;
        let oauth = OAuthClient::new(
            FileAuthStore::new(store_path),
            ClientData {
                keyset: None,
                config: AtprotoClientMetadata::new_localhost(None, Some(scopes)),
            },
            reqwest::Client::new(),
        );
        let session = restore_or_log_in(&oauth, store_path, did).await?;
        let (did, _) = session.session_info().await;
        Ok(Self {
            agent: Agent::from(session),
            did,
        })
    }

    /// The site's publication as it is now, or `None` if it has no record yet.
    pub async fn get_publication(&self) -> Result<Option<Publication>> {
        let request = GetRecord::new()
            .collection(nsid(PUBLICATION_NSID)?)
            .repo(self.repo())
            .rkey(record_key(PUBLICATION_RKEY)?)
            .build();
        read_publication(self.agent.send(request).await?)
    }

    /// Every publication of the account, with the rkey of its record.
    pub async fn list_publications(&self) -> Result<Vec<(String, Publication)>> {
        let mut publications = Vec::new();
        let mut cursor: Option<Str> = None;
        loop {
            let request = ListRecords::new()
                .collection(nsid(PUBLICATION_NSID)?)
                .repo(self.repo())
                .maybe_cursor(cursor.clone())
                .build();
            let page = self.agent.send(request).await?.into_output()?;
            for record in page.records {
                let rkey = rkey_of(record.uri.as_str())?.to_string();
                publications.push((rkey, Publication::read(&record.value)?));
            }
            // A cursor that doesn't advance would loop forever.
            match page.cursor {
                Some(next) if Some(&next) != cursor.as_ref() => cursor = Some(next),
                _ => return Ok(publications),
            }
        }
    }

    /// Deletes the publication record at `rkey`.
    pub async fn delete_publication(&self, rkey: &str) -> Result<()> {
        let request = DeleteRecord::new()
            .collection(nsid(PUBLICATION_NSID)?)
            .repo(self.repo())
            .rkey(record_key(rkey)?)
            .build();
        self.agent.send(request).await?.into_output()?;
        Ok(())
    }

    /// Writes the site's publication, whether or not it has a record yet, and gives its AT-URI.
    pub async fn upsert_publication(&self, publication: &Publication) -> Result<String> {
        let record = publication::Publication::<Str>::new()
            .url(uri(&publication.url)?)
            .name(publication.name.as_str())
            .maybe_description(publication.description.as_deref().map(Str::from))
            .build();
        self.put_record(PUBLICATION_NSID, PUBLICATION_RKEY, to_data(&record)?)
            .await
    }

    /// Writes the record of a post, over the one at `existing_uri` if it has one already, and
    /// gives its AT-URI.
    pub async fn upsert_document(
        &self,
        existing_uri: Option<&str>,
        record: &Record<'_>,
    ) -> Result<String> {
        let rkey = match existing_uri {
            Some(uri) => rkey_of(uri)?.to_string(),
            None => Tid::now_0().as_str().to_string(),
        };
        self.put_record(DOCUMENT_NSID, &rkey, to_data(&document(record)?)?)
            .await
    }
}

// --- Private implementation details ---

type Client = OAuthClient<JacquardResolver<reqwest::Client>, FileAuthStore>;
type Session = OAuthSession<JacquardResolver<reqwest::Client>, FileAuthStore>;

/// Which session in the store is the one to restore, in a file beside it.
#[derive(Serialize, Deserialize)]
struct Sidecar {
    did: String,
    session_id: String,
}

async fn restore_or_log_in(oauth: &Client, store_path: &Path, did: &str) -> Result<Session> {
    let mut sidecar_path = store_path.as_os_str().to_os_string();
    sidecar_path.push(".ref");
    let sidecar_path = PathBuf::from(sidecar_path);

    // Whatever is wrong with the last session, from a missing file to one that has expired, a new
    // one is the remedy.
    if let Ok(session) = restore(oauth, &sidecar_path).await {
        return Ok(session);
    }

    let session = oauth
        .login_with_local_server(did, AuthorizeOptions::default(), LoopbackConfig::default())
        .await
        .context("OAuth login failed")?;
    let (did, session_id) = session.session_info().await;
    let sidecar = Sidecar {
        did: did.as_str().to_string(),
        session_id: session_id.to_string(),
    };
    std::fs::write(&sidecar_path, serde_json::to_string(&sidecar)?)?;
    Ok(session)
}

async fn restore(oauth: &Client, sidecar_path: &Path) -> Result<Session> {
    let sidecar: Sidecar = serde_json::from_str(&std::fs::read_to_string(sidecar_path)?)?;
    let did = Did::new(sidecar.did.as_str())?;
    Ok(oauth.restore(&did, &sidecar.session_id).await?)
}

impl Publisher {
    /// Writes the record at `nsid/rkey`, whether or not there is one, and gives its AT-URI.
    async fn put_record(&self, collection: &str, rkey: &str, data: Data<Str>) -> Result<String> {
        let request = PutRecord::new()
            .collection(nsid(collection)?)
            .repo(self.repo())
            .rkey(record_key(rkey)?)
            .record(data)
            .build();
        let output = self.agent.send(request).await?.into_output()?;
        Ok(output.uri.as_str().to_string())
    }

    fn repo(&self) -> AtIdentifier<Str> {
        AtIdentifier::from(self.did.clone())
    }
}

impl Publication {
    fn read(record: &Data<Str>) -> Result<Self> {
        let record: publication::Publication<Str> = from_data(record)?;
        Ok(Self {
            url: record.url.as_str().to_string(),
            name: record.name.to_string(),
            description: record.description.map(|text| text.to_string()),
        })
    }
}

/// The publication in the answer to a request for its record. `None` only if the answer is that
/// there is no such record.
fn read_publication(response: Response<GetRecordResponse>) -> Result<Option<Publication>> {
    match response.into_output() {
        Ok(output) => Publication::read(&output.value).map(Some),
        Err(XrpcError::Xrpc(GetRecordError::RecordNotFound(_))) => Ok(None),
        Err(error) => Err(error).context("failed to read the publication"),
    }
}

/// The record of a post in the form that the PDS takes.
fn document(record: &Record) -> Result<Document<Str>> {
    let tags: Vec<Str> = record
        .tags
        .iter()
        .map(|tag| Str::from(tag.as_str()))
        .collect();
    let text = record.text();
    let published_at = record.published_at.context("the post has no date")?;
    Ok(Document::new()
        .site(uri(&record.site)?)
        .title(record.title)
        .published_at(Datetime::from(published_at.fixed_offset()))
        .path(Str::from(record.location.url_path()))
        .maybe_description(record.description.map(Str::from))
        .maybe_tags((!tags.is_empty()).then_some(tags))
        .maybe_text_content((!text.is_empty()).then(|| Str::from(text)))
        .build())
}

fn uri(uri: &str) -> Result<UriValue<Str>> {
    UriValue::<Str>::new_owned(uri).map_err(|e| anyhow::anyhow!("invalid uri {uri:?}: {e}"))
}

fn nsid(nsid: &str) -> Result<Nsid<Str>> {
    Ok(Nsid::new(Str::from(nsid))?)
}

fn record_key(rkey: &str) -> Result<RecordKey<Rkey<Str>>> {
    RecordKey::from_str(rkey).context("invalid rkey")
}

/// The key of a record, which its AT-URI ends in.
fn rkey_of(uri: &str) -> Result<&str> {
    let (_, rkey) = uri.rsplit_once('/').unwrap_or_default();
    anyhow::ensure!(!rkey.is_empty(), "malformed AT-URI: {uri}");
    Ok(rkey)
}

#[cfg(test)]
mod tests {
    use paxsite_content::{Location, Source, standard_site::publication_uri};
    use serde_json::json;

    use super::*;

    /// The publication rkey is a hand-written constant and a PDS rejects any key
    /// that isn't a valid TID, so keep it honest. TIDs are base32-sortable, which
    /// rules out `0`, `1`, `8` and `9` — an easy slip when writing one by hand.
    #[test]
    fn publication_rkey_is_a_valid_tid() {
        Tid::new(PUBLICATION_RKEY).expect("publication rkey must be a valid TID");
    }

    #[test]
    fn only_a_missing_publication_counts_as_none() {
        let read = |status: u16, body: serde_json::Value| {
            let status = reqwest::StatusCode::from_u16(status).unwrap();
            read_publication(Response::new(body.to_string().into_bytes().into(), status))
        };
        let found = json!({
            "uri": "at://did:plc:test/site.standard.publication/3myqz2xqtxv22",
            "value": {"url": "https://a.test", "name": "A", "description": "B"},
        });
        let publication = Publication {
            url: "https://a.test".into(),
            name: "A".into(),
            description: Some("B".into()),
        };
        assert_eq!(read(200, found).unwrap(), Some(publication));

        let missing = json!({"error": "RecordNotFound", "message": "Could not locate record"});
        assert_eq!(read(400, missing).unwrap(), None);
        for (status, error) in [
            (400, "InvalidRequest"),
            (400, "ExpiredToken"),
            (401, "Other"),
        ] {
            let answer = json!({"error": error, "message": "No"});
            assert!(read(status, answer).is_err(), "{error}");
        }
    }

    #[test]
    fn a_post_is_published_with_all_that_its_record_has() {
        let publish = |text: &str| {
            let location = Location::of(Path::new("content/updates/a-post/index.md")).unwrap();
            let Source::Document(post) = Source::parse(text, &location).unwrap() else {
                panic!("it redirects");
            };
            document(&Record::of(&location, &post))
                .map(|record| serde_json::to_value(record).unwrap())
        };
        assert_eq!(
            publish(
                "+++\ntitle = \"A post\"\nshort = \"Short\"\ndatetime = 2025-02-02T00:00:00Z\n\
                 [taxonomies]\ntags = [\"a\", \"b\"]\n+++\n\nOne *two*.\n\n<!-- more -->\n\nThree."
            )
            .unwrap(),
            json!({
                "$type": "site.standard.document",
                "site": publication_uri(),
                "title": "A post",
                "publishedAt": "2025-02-02T00:00:00.000000Z",
                "path": "/updates/a-post/",
                "description": "Short",
                "tags": ["a", "b"],
                "textContent": "One two.\nThree.",
            })
        );
        assert_eq!(
            publish("+++\ntitle = \"A\"\ndatetime = 2025-02-02T00:00:00Z\n+++\n").unwrap(),
            json!({
                "$type": "site.standard.document",
                "site": publication_uri(),
                "title": "A",
                "publishedAt": "2025-02-02T00:00:00.000000Z",
                "path": "/updates/a-post/",
            })
        );
        // Any other date than the post's own would be made up.
        assert!(publish("+++\ntitle = \"A\"\n+++\n").is_err());
    }
}
