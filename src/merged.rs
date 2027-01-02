//! What `merged` goes by: the PRs a ticket links, and what GitHub says of them, asked of `gh`, which
//! is logged in as whoever runs this.

use std::collections::BTreeMap;
use std::process::Stdio;

use ntwk_tickets::Change;

/// How many `gh` run at once
const AT_ONCE: usize = 8;

/// Whether a status says there's no more to do
pub fn finished(status: &str) -> bool {
    matches!(status, "done" | "closed")
}

/// What happened to a ticket since it was last finished: one that's opened again isn't done for the
/// PRs it had then
pub fn since_finished(changes: &[Change]) -> &[Change] {
    let last = changes.iter().rposition(|c| c.kind == "status" && finished(&c.text));
    &changes[last.map_or(0, |i| i + 1)..]
}

/// The PRs among these changes' links, each once
pub fn prs(changes: &[Change]) -> Vec<String> {
    let mut prs = Vec::new();
    for pr in changes.iter().filter(|c| c.kind == "link").filter_map(|c| pr(&c.text)) {
        if !prs.contains(&pr) {
            prs.push(pr);
        }
    }
    prs
}

/// A link's PR on GitHub, without what may follow it (`/files`, `#issuecomment-1`)
fn pr(link: &str) -> Option<String> {
    let mut parts = link.trim().strip_prefix("https://github.com/")?.split(['/', '?', '#']);
    let (owner, repo, pull, n) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let name = |x: &str| !x.is_empty() && x.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    let number = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    (name(owner) && name(repo) && pull == "pull" && number).then(|| format!("https://github.com/{owner}/{repo}/pull/{n}"))
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pr {
    Open,
    /// closed, and not merged
    Closed,
    /// by whom, if GitHub says
    Merged(Option<String>),
}

fn read(json: &[u8]) -> Result<Pr, String> {
    #[derive(serde::Deserialize)]
    struct Said {
        state: String,
        #[serde(rename = "mergedBy")]
        by: Option<By>,
    }
    #[derive(serde::Deserialize)]
    struct By {
        login: String,
    }
    let said: Said = serde_json::from_slice(json).map_err(|e| format!("gh said something else than expected: {e}"))?;
    match said.state.as_str() {
        "OPEN" => Ok(Pr::Open),
        "CLOSED" => Ok(Pr::Closed),
        "MERGED" => Ok(Pr::Merged(said.by.map(|b| b.login))),
        s => Err(format!("gh said it's {s}")),
    }
}

async fn ask(url: String) -> (String, Result<Pr, String>) {
    let out = tokio::process::Command::new("gh").args(["pr", "view", &url, "--json", "state,mergedBy"]).stdin(Stdio::null()).kill_on_drop(true).output().await;
    let said = match out {
        Err(e) => Err(format!("gh, which says whether a PR is merged: {e}")),
        Ok(o) if o.status.success() => read(&o.stdout),
        Ok(o) => Err(String::from_utf8_lossy(&o.stderr).lines().next().map_or(format!("gh: {}", o.status), |l| format!("gh: {l}"))),
    };
    (url, said)
}

/// What GitHub says of each of these PRs
pub async fn ask_all(urls: impl IntoIterator<Item = String>) -> BTreeMap<String, Result<Pr, String>> {
    let (mut asking, mut said) = (tokio::task::JoinSet::new(), BTreeMap::new());
    for url in urls {
        if asking.len() == AT_ONCE {
            said.extend(asking.join_next().await.and_then(|r| r.ok()));
        }
        asking.spawn(ask(url));
    }
    while let Some(r) = asking.join_next().await {
        said.extend(r.ok());
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(kind: &str, text: &str) -> Change {
        Change { id: String::new(), author: String::new(), kind: kind.into(), text: text.into(), targets: vec![], plan: None, verdict: None, parents: vec![], depth: 0 }
    }

    #[test]
    fn a_pr_is_known_by_its_url_and_nothing_else_is_one() {
        let url = "https://github.com/o/r.x/pull/12";
        for link in [url.to_string(), format!("{url}/files"), format!("{url}#issuecomment-1"), format!("{url}?w=1")] {
            assert_eq!(pr(&link).as_deref(), Some(url));
        }
        for link in ["r@branch", "agent:ab", "https://github.com/o/r/issues/12", "https://github.com/o/r/pull/", "https://github.com/o/r/pull/new", "https://github.com/o/r", "https://example.com/o/r/pull/1", "https://github.com/o/../pull/1x"] {
            assert_eq!(pr(link), None, "{link}");
        }
    }

    #[test]
    fn a_tickets_prs_are_the_ones_linked_since_it_was_last_finished() {
        let link = |n: u32| change("link", &format!("https://github.com/o/r/pull/{n}"));
        let mut all = vec![link(1), change("comment", "https://github.com/o/r/pull/9"), link(2), link(1)];
        assert_eq!(prs(since_finished(&all)).len(), 2);
        all.extend([change("status", "closed"), change("status", "open"), link(3), change("status", "in-progress")]);
        assert_eq!(prs(since_finished(&all)), ["https://github.com/o/r/pull/3"]);
    }

    #[test]
    fn what_gh_says_of_a_pr() {
        assert_eq!(read(br#"{"state":"MERGED","mergedBy":{"login":"a","name":"A"}}"#), Ok(Pr::Merged(Some("a".into()))));
        assert_eq!(read(br#"{"state":"MERGED","mergedBy":null}"#), Ok(Pr::Merged(None)));
        assert_eq!(read(br#"{"state":"CLOSED","mergedBy":null}"#), Ok(Pr::Closed));
        assert!(read(br#"{"state":"ELSE","mergedBy":null}"#).is_err() && read(b"").is_err());
    }
}
