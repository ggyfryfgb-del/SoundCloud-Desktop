use scd_http::connect::ConnectPeerInfo;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const UI_CONNECT_KEY: &str = "ui.connect";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectUiView {
    pub open: bool,
    pub enabled: bool,
    pub running: bool,
    pub device_id: String,
    pub device_name: String,
    pub lan_ip: Option<String>,
    pub port: u16,
    pub pin: String,
    pub pair_url: Option<String>,
    pub active_target_id: Option<String>,
    pub peers: Vec<ConnectPeerInfo>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ConnectOpenArgs {
    pub open: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ConnectEnabledArgs {
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ConnectNameArgs {
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectRegenArgs {
    pub reset_paired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectTargetArgs {
    pub peer_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectTransferArgs {
    pub peer_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectRemoteCmdArgs {
    pub peer_id: String,
    pub action: String,
    #[ts(type = "number | null")]
    pub position_ms: Option<u64>,
    pub volume: Option<u32>,
    pub on: Option<bool>,
    pub mode: Option<String>,
}
