//! Shared saved-profile cache. The rules quick bar and the profiles page read
//! the same snapshot; every mutation invalidates it and the next tick (or an
//! explicit `refresh`) refetches on the background executor.
use crate::core::UnifiedCore;
use crate::problem::Problem;
use crate::ui::ProxyFilterApp;
use gpui_kit::*;
use proxyfilter_core::profiles::ProfileInfo;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Directory reads run at most once every few seconds; `gen` drops stale
/// results that finish out of order. A failed read keeps the last good list
/// and reports `read_error` so the page can offer 【重试】.
#[derive(Default)]
pub(in crate::ui) struct ProfilesCache {
    profiles: Option<Vec<ProfileInfo>>,
    active: Option<String>,
    read_error: Option<String>,
    at: Option<Instant>,
    gen: u64,
}

impl ProfilesCache {
    /// Force the next `poll` to refetch, e.g. right after a profile mutation.
    pub(in crate::ui) fn invalidate(&mut self) {
        self.at = None;
    }

    /// Last good directory listing; `None` until the first read completes.
    pub(in crate::ui) fn list(&self) -> Option<&[ProfileInfo]> {
        self.profiles.as_deref()
    }

    /// ID of the profile the committed configuration belongs to, if any.
    pub(in crate::ui) fn active(&self) -> Option<&str> {
        self.active.as_deref()
    }

    /// Failure text of the most recent read, if it failed.
    #[allow(dead_code)]
    pub(in crate::ui) fn error(&self) -> Option<&str> {
        self.read_error.as_deref()
    }

    /// Same throttled background fetch the quick bar used to own; now shared
    /// so both pages observe one cache and one generation counter.
    pub(in crate::ui) fn poll(
        &mut self,
        core: &Arc<UnifiedCore>,
        cx: &mut Context<ProxyFilterApp>,
    ) {
        let stale = self
            .at
            .is_none_or(|at| at.elapsed() > Duration::from_secs(10));
        if !stale {
            return;
        }
        self.at = Some(Instant::now());
        self.gen = self.gen.wrapping_add(1);
        let generation = self.gen;
        let core = core.clone();
        let task = cx
            .background_executor()
            .spawn(async move { (core.active_profile(), core.list_profiles()) });
        cx.spawn(async move |this, cx| {
            let (active, result) = task.await;
            let _ = this.update(cx, |app, cx| {
                // Convert failures to a safe, re-translatable notice with an
                // event code. Never keep an anyhow chain in the cache.
                app.profiles_cache.finish(
                    generation,
                    active,
                    result.map_err(|err| {
                        let problem = Problem::from_error(&err);
                        format!("{} · {}", problem, problem.code())
                    }),
                );
                cx.notify();
            });
        })
        .detach();
    }

    /// Apply one background read; stale generations are dropped so a slow
    /// earlier fetch cannot overwrite a newer mutation's refresh.
    fn finish(
        &mut self,
        generation: u64,
        active: Option<String>,
        result: Result<Vec<ProfileInfo>, String>,
    ) {
        if self.gen != generation {
            return;
        }
        self.active = active;
        match result {
            Ok(list) => {
                self.profiles = Some(list);
                self.read_error = None;
            }
            Err(err) => self.read_error = Some(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ProfilesCache;
    use proxyfilter_core::profiles::ProfileInfo;

    #[test]
    fn stale_generations_are_dropped() {
        let mut cache = ProfilesCache {
            gen: 2,
            ..Default::default()
        };
        let entry = ProfileInfo {
            id: "p".into(),
            name: "档案".into(),
            summary: None,
            modified_ms: None,
            error: None,
        };
        cache.finish(1, Some("old".into()), Ok(vec![entry.clone()]));
        assert!(cache.list().is_none());
        assert!(cache.active().is_none());
        cache.finish(2, Some("p".into()), Ok(vec![entry]));
        assert_eq!(cache.list().unwrap().len(), 1);
        assert_eq!(cache.active(), Some("p"));
        // A failed read keeps the last good list and exposes the error.
        cache.gen = 3;
        cache.finish(3, None, Err("读取失败".into()));
        assert_eq!(cache.list().unwrap().len(), 1);
        assert_eq!(cache.error(), Some("读取失败"));
        cache.gen = 4;
        cache.finish(4, None, Ok(vec![]));
        assert!(cache.list().unwrap().is_empty());
        assert_eq!(cache.error(), None);
    }
}
