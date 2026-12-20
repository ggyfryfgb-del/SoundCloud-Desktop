use std::fs;
use std::path::Path;

use scd_http::connect::{DEFAULT_CONNECT_PORT, random_pin, random_token};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const FILE: &str = "connect.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConnectStored {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub device_name: String,
    #[serde(default)]
    pub pin: String,
    #[serde(default)]
    pub token: String,
}

fn default_true() -> bool {
    true
}

fn default_port() -> u16 {
    DEFAULT_CONNECT_PORT
}

fn default_device_name() -> String {
    for key in ["COMPUTERNAME", "HOSTNAME", "HOST"] {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return trimmed.chars().take(48).collect();
            }
        }
    }
    "SoundCloud Desktop".to_owned()
}

pub(crate) fn load(data_dir: &Path) -> ConnectStored {
    let path = data_dir.join(FILE);
    let mut dirty = false;
    let mut stored = fs::read(&path)
        .ok()
        .and_then(|raw| serde_json::from_slice::<ConnectStored>(&raw).ok())
        .unwrap_or_else(|| {
            dirty = true;
            ConnectStored {
                enabled: true,
                port: DEFAULT_CONNECT_PORT,
                device_id: String::new(),
                device_name: String::new(),
                pin: String::new(),
                token: String::new(),
            }
        });

    if stored.device_id.trim().is_empty() {
        stored.device_id = Uuid::new_v4().to_string();
        dirty = true;
    }
    if stored.device_name.trim().is_empty() {
        stored.device_name = default_device_name();
        dirty = true;
    }
    if stored.pin.len() != 6 || !stored.pin.chars().all(|c| c.is_ascii_digit()) {
        stored.pin = random_pin();
        dirty = true;
    }
    if stored.token.len() < 16 {
        stored.token = random_token();
        dirty = true;
    }
    if stored.port == 0 {
        stored.port = DEFAULT_CONNECT_PORT;
        dirty = true;
    }
    if dirty {
        save(data_dir, &stored);
    }
    stored
}

pub(crate) fn save(data_dir: &Path, stored: &ConnectStored) {
    let path = data_dir.join(FILE);
    let Ok(raw) = serde_json::to_vec_pretty(stored) else {
        return;
    };
    let temp = path.with_extension("tmp");
    let saved = fs::create_dir_all(data_dir)
        .and_then(|()| fs::write(&temp, raw))
        .and_then(|()| fs::rename(&temp, &path));
    if let Err(error) = saved {
        tracing::warn!(%error, "connect config was not saved");
        let _ = fs::remove_file(&temp);
    }
}
