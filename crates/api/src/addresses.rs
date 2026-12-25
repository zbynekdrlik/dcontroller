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
    pub url: String,
}

impl Page {
    /// Its address as it is typed: without `http://`, port 80 and the last
    /// slash (`mbc.lan:8490`).
    pub fn words(&self) -> &str {
        let bare = self
            .url
            .split_once("://")
            .map_or(self.url.as_str(), |(_, r)| r);
        bare.trim_end_matches('/').trim_end_matches(":80")
    }
}
