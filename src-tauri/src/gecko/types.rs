//! What the Gecko view is and has, in the words the channel, the commands and the frontend
//! share. This file is compiled on every platform; only Windows has a view to describe.

use serde::{Deserialize, Serialize};

/// An extension the host loaded for this session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Extension {
    pub id: String,
    pub name: String,
    pub version: String,
    /// The directory it was loaded from.
    pub path: String,
    pub active: bool,
}

/// An extension the host was asked to load and could not.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtensionFailure {
    /// The directory it was to be loaded from.
    pub path: String,
    pub error: String,
}

/// What the Gecko view is doing. Empty when no host is running.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// A host is starting or running.
    pub running: bool,
    /// The host has answered on the channel.
    pub ready: bool,
    /// The Firefox version the host runs.
    pub runtime: String,
    /// The host's tab the page fields below belong to.
    pub tab: String,
    pub url: String,
    pub title: String,
    pub loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub extensions: Vec<Extension>,
    /// What the host could not load, by directory.
    pub extension_errors: Vec<ExtensionFailure>,
}
