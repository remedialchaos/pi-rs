//! The `coding` plugin: registers the `coding` app (`AppChrome::Bar`).

use super::apps::{AppChrome, AppInfo};

pub fn coding_app_info() -> AppInfo {
    AppInfo {
        id: "coding".into(),
        title: "Coding".into(),
        chrome: AppChrome::Bar,
    }
}
