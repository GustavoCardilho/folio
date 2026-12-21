//! Optional metadata enrichment from CrossRef. Only the DOI is sent.

use folio_core::model::Meta;
use std::time::Duration;

/// Fill missing title/authors/year from CrossRef. Existing values win.
pub fn enrich(meta: &mut Meta) -> Result<(), String> {
    let Some(doi) = meta.doi.clone() else {
        return Ok(());
    };
    let url = format!("https://api.crossref.org/works/{doi}");
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).build();
    let body = agent
        .get(&url)
        .set("User-Agent", "folio (https://github.com/GustavoCardilho/folio)")
        .call()
        .map_err(|e| format!("crossref: {e}"))?
        .into_string()
        .map_err(|e| format!("crossref: {e}"))?;
    let json: serde_json::Value = serde_json::from_str(&body).map_err(|e| format!("crossref: {e}"))?;
    let msg = &json["message"];

    if meta.title.is_none() {
        meta.title = msg["title"][0].as_str().map(str::to_owned);
    }
    if meta.authors.is_empty() {
        if let Some(list) = msg["author"].as_array() {
            meta.authors = list
                .iter()
                .filter_map(|a| {
                    let given = a["given"].as_str().unwrap_or("");
                    let family = a["family"].as_str()?;
                    Some(format!("{given} {family}").trim().to_owned())
                })
                .collect();
        }
    }
    if meta.year.is_none() {
        meta.year = msg["issued"]["date-parts"][0][0].as_u64().map(|y| y as u16);
    }
    Ok(())
}
