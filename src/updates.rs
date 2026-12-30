//! Looks for a newer version on GitHub, and says so. Installing it is up to
//! the user.

use std::{
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use gpui_kit::{App, AsyncApp, Global, Task};
use serde::{Deserialize, Serialize};

use crate::{files, preferences, ssh};

mod github;
mod version;

pub use version::Version;

/// After the window is up, which matters more.
const FIRST_CHECK: Duration = Duration::from_secs(5);
/// How often to see whether a day has passed.
const PAUSE: Duration = Duration::from_secs(60 * 60);
const DAY: u64 = 24 * 60 * 60;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub version: Version,
    /// What is new, as Markdown.
    pub notes: String,
}

impl Release {
    pub fn page(&self) -> String {
        github::page(self.version)
    }
}

/// What is remembered between runs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Memory {
    /// Seconds since 1970, of the last answer.
    checked_at: u64,
    release: Option<Release>,
    skipped: Option<Version>,
}

impl Memory {
    fn is_due(&self, now: u64) -> bool {
        // A clock that was ahead must not stop this for good.
        self.checked_at > now || now - self.checked_at >= DAY
    }

    /// The release, if it is newer than `current` and not skipped.
    fn news(&self, current: Version) -> Option<&Release> {
        let release = self.release.as_ref()?;
        (release.version > current && self.skipped != Some(release.version)).then_some(release)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// Nothing was asked since the start.
    #[default]
    Idle,
    Checking,
    Done,
    Failed(String),
}

pub struct Updates {
    path: PathBuf,
    memory: Memory,
    status: Status,
    checking: Option<Task<()>>,
    _daily: Task<()>,
}

impl Global for Updates {}

/// Checks every day from now on, while the user wants that.
pub fn init(cx: &mut App) {
    let path = files::data_dir().join("updates.json");
    // Without it the next check starts anew.
    let memory = std::fs::read(&path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let daily = cx.spawn(async move |cx: &mut AsyncApp| {
        cx.background_executor().timer(FIRST_CHECK).await;
        loop {
            cx.update(|cx| {
                let wanted = preferences::current(cx).check_updates;
                if wanted && cx.global::<Updates>().memory.is_due(now()) {
                    check(cx);
                }
            });
            cx.background_executor().timer(PAUSE).await;
        }
    });
    cx.set_global(Updates {
        path,
        memory: memory.unwrap_or_default(),
        status: Status::Idle,
        checking: None,
        _daily: daily,
    });
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs())
}

pub fn status(cx: &App) -> &Status {
    &cx.global::<Updates>().status
}

/// A newer version the user has not skipped.
pub fn news(cx: &App) -> Option<&Release> {
    cx.global::<Updates>().memory.news(Version::current())
}

/// The same, unless the user does not want to hear of it unasked.
pub fn reminder(cx: &App) -> Option<&Release> {
    news(cx).filter(|_| preferences::current(cx).check_updates)
}

/// A newer version the user does not want.
pub fn skipped(cx: &App) -> Option<Version> {
    cx.global::<Updates>().memory.skipped.filter(|version| *version > Version::current())
}

/// Because the user asked. A version skipped before counts again.
pub fn check_now(cx: &mut App) {
    cx.global_mut::<Updates>().memory.skipped = None;
    check(cx);
}

fn check(cx: &mut App) {
    if *status(cx) == Status::Checking {
        return;
    }
    let latest = ssh::run(github::latest());
    let checking = cx.spawn(async move |cx: &mut AsyncApp| {
        let latest = latest.await.unwrap_or_else(|_| Err("查询中断了".into()));
        cx.update(|cx| {
            let updates = cx.global_mut::<Updates>();
            updates.status = match latest {
                Ok(release) => {
                    updates.memory = Memory {
                        checked_at: now(),
                        release: Some(release),
                        skipped: updates.memory.skipped,
                    };
                    updates.save()
                }
                Err(reason) => Status::Failed(format!("没能检查：{reason}")),
            };
        });
    });
    let updates = cx.global_mut::<Updates>();
    updates.status = Status::Checking;
    updates.checking = Some(checking);
}

/// Says nothing more until there is a version after this one.
pub fn skip(version: Version, cx: &mut App) {
    let updates = cx.global_mut::<Updates>();
    updates.memory.skipped = Some(version);
    updates.status = updates.save();
}

impl Updates {
    fn save(&self) -> Status {
        let saved = serde_json::to_vec_pretty(&self.memory)
            .map_err(std::io::Error::from)
            .and_then(|bytes| files::write_private(&self.path, &bytes));
        match saved {
            Ok(()) => Status::Done,
            Err(error) => Status::Failed(format!("没能记住检查结果：{error}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        text.parse().unwrap()
    }

    fn found(text: &str) -> Memory {
        let release = Release { version: version(text), notes: String::new() };
        Memory { checked_at: 0, release: Some(release), skipped: None }
    }

    #[test]
    fn only_a_newer_version_is_news() {
        for (latest, is_news) in [("0.8.2", true), ("0.8.10", true), ("0.8.1", false), ("0.7.9", false)] {
            assert_eq!(found(latest).news(version("0.8.1")).is_some(), is_news, "{latest}");
        }
        assert_eq!(Memory::default().news(version("0.8.1")), None);
    }

    #[test]
    fn a_skipped_version_is_quiet_until_the_next() {
        let skipped = Some(version("0.8.2"));
        assert_eq!(Memory { skipped, ..found("0.8.2") }.news(version("0.8.1")), None);
        assert!(Memory { skipped, ..found("0.8.3") }.news(version("0.8.1")).is_some());
    }

    #[test]
    fn once_a_day_is_enough() {
        let memory = Memory { checked_at: 10 * DAY, ..Memory::default() };
        assert!(!memory.is_due(10 * DAY) && !memory.is_due(11 * DAY - 1));
        assert!(memory.is_due(11 * DAY));
        assert!(memory.is_due(9 * DAY), "the clock was set back");
        assert!(Memory::default().is_due(now()));
    }

    #[test]
    fn it_is_remembered() {
        let memory = Memory { skipped: Some(version("0.8.2")), ..found("0.8.3") };
        let bytes = serde_json::to_vec(&memory).unwrap();
        assert_eq!(serde_json::from_slice::<Memory>(&bytes).unwrap(), memory);
    }
}
