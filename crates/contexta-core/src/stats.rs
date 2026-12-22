use std::collections::HashMap;
use std::fs;

use serde::{Deserialize, Serialize};

use crate::doc::now_rfc3339;
use crate::error::Result;
use crate::fsutil::{with_lock, write_text_atomic};
use crate::paths::Home;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DocUsage {
    pub reads: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_read: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UsageStats {
    #[serde(default)]
    pub docs: HashMap<String, DocUsage>,
}

impl UsageStats {
    pub fn load(home: &Home) -> UsageStats {
        let path = home.usage_stats_path();
        if !path.exists() {
            return UsageStats::default();
        }
        fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn record_read(home: &Home, uri: &str) -> Result<()> {
        with_lock(home, || {
            let mut stats = UsageStats::load(home);
            let entry = stats.docs.entry(uri.to_string()).or_default();
            entry.reads += 1;
            entry.last_read = Some(now_rfc3339());
            let json = serde_json::to_string_pretty(&stats)?;
            write_text_atomic(&home.usage_stats_path(), &format!("{json}\n"))
        })
    }

    pub fn reads_of(&self, uri: &str) -> u64 {
        self.docs.get(uri).map(|u| u.reads).unwrap_or(0)
    }
}
