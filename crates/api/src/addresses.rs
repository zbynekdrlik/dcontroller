use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// `GET /api/addresses` (#345, owner 25.12.2026: a PC says its address and
/// the name it answers to, a service its page): the names the venue's DNS
/// gives the rig's addresses, and the pages of its services.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Addresses {
    /// An IPv4 address → the name it answers to (`mbc.lan`).
    #[serde(default)]
    pub names: BTreeMap<String, String>,
    #[serde(default)]
    pub pages: Vec<Page>,
}

/// A web page of a box of the Map.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    /// The box: a machine, a Dante device or a rig service (its id).
    pub on: String,
    /// What it is, said on a machine's own pages (`AbleSet`); empty for a
    /// row's page: its row says it.
    #[serde(default)]
    pub name: String,
    /// The published address people use; empty when there is none: the Map
    /// draws no link then (owner 25.12.2026).
    #[serde(default)]
    pub url: String,
    /// The same page inside the rig's own network, for when the published
    /// name does not answer: by its machine's name, then by its IP address
    /// (the names come from the same DNS).
    #[serde(default)]
    pub local: Vec<String>,
}

impl Page {
    /// Its published address as it is typed ([`typed`]).
    pub fn words(&self) -> &str {
        typed(&self.url)
    }

    /// Every way to it, the published one first.
    pub fn ways(&self) -> impl Iterator<Item = &str> {
        let published = (!self.url.is_empty()).then_some(self.url.as_str());
        published
            .into_iter()
            .chain(self.local.iter().map(String::as_str))
    }
}

/// A way inside the rig's network as it is typed: a browser takes a bare
/// address there for `http`, so `https` is said.
pub fn typed_inside(url: &str) -> &str {
    if url.starts_with("https://") {
        url.trim_end_matches('/')
    } else {
        typed(url)
    }
}

/// An address as it is typed: `http://mbc.lan:80/` is `mbc.lan`.
pub fn typed(url: &str) -> &str {
    let bare = url.split_once("://").map_or(url, |(_, r)| r);
    bare.trim_end_matches('/').trim_end_matches(":80")
}
