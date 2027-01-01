//! Shared saved-profile cache. The rules quick bar and the profiles page read
//! the same snapshot; every mutation invalidates it and the next tick (or an
//! explicit `refresh`) refetches on the background executor.
use crate::core::UnifiedCore;
use crate::ui::ProxyFilterApp;
use gpui_kit::*;
use proxyfilter_core::profiles::ProfileInfo;
use std::sync::Arc;
use web_time::{Duration, Instant};

/// Directory reads run at most once every few seconds; `gen` drops stale
/// results that finish out of order. A failed read keeps the last good list.
#[derive(Default)]
pub(in crate::ui) struct ProfilesCache {
    profiles: Option<Vec<ProfileInfo>>,
    active: Option<String>,
    at: Option<Instant>,
    gen: u64,
    loading: bool,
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

    /// A directory read is in flight.
    pub(in crate::ui) fn loading(&self) -> bool {
        self.loading
    }

    /// ID of the profile the committed configuration belongs to, if any.
    pub(in crate::ui) fn active(&self) -> Option<&str> {
        self.active.as_deref()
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
        #[cfg(target_arch = "wasm32")]
        if self.at.is_none() {
            if let Some(list) = core.take_initial_profiles() {
                self.at = Some(Instant::now());
                self.active = core.active_profile();
                self.profiles = Some(list);
                return;
            }
        }
        self.at = Some(Instant::now());
        self.gen = self.gen.wrapping_add(1);
        self.loading = true;
        let generation = self.gen;
        let core = core.clone();
        #[cfg(target_arch = "wasm32")]
        {
            cx.spawn(async move |this, cx| {
                let result = core.list_profiles_async().await;
                let active = core.active_profile();
                let _ = this.update(cx, |app, cx| {
                    app.profiles_cache.finish(generation, active, result.ok());
                    cx.notify();
                });
            })
            .detach();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let task = cx
                .background_executor()
                .spawn(async move { (core.active_profile(), core.list_profiles()) });
            cx.spawn(async move |this, cx| {
                let (active, result) = task.await;
                let _ = this.update(cx, |app, cx| {
                    app.profiles_cache.finish(generation, active, result.ok());
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Apply one background read; stale generations are dropped so a slow
    /// earlier fetch cannot overwrite a newer mutation's refresh.
    fn finish(&mut self, generation: u64, active: Option<String>, list: Option<Vec<ProfileInfo>>) {
        if self.gen != generation {
            return;
        }
        self.loading = false;
        self.active = active;
        if let Some(list) = list {
            self.profiles = Some(list);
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
            error: None,
        };
        cache.finish(1, Some("old".into()), Some(vec![entry.clone()]));
        assert!(cache.list().is_none());
        assert!(cache.active().is_none());
        cache.loading = true;
        cache.finish(2, Some("p".into()), Some(vec![entry]));
        assert!(!cache.loading());
        assert_eq!(cache.list().unwrap().len(), 1);
        assert_eq!(cache.active(), Some("p"));
        // A failed read keeps the last good list.
        cache.gen = 3;
        cache.finish(3, None, None);
        assert_eq!(cache.list().unwrap().len(), 1);
        cache.gen = 4;
        cache.finish(4, None, Some(vec![]));
        assert!(cache.list().unwrap().is_empty());
    }
}
