//! One lock protects admission and completion. Unrelated manual, local and
//! per-node operations cannot invalidate each other's outstanding results.
use super::*;

/// Every id an exit can be asked about.
fn ids(cfg: &AppConfig) -> impl Iterator<Item = &str> {
    cfg.proxies
        .iter()
        .map(|n| n.id.as_str())
        .chain(cfg.proxy_chains.iter().map(|c| c.id.as_str()))
}

impl IpCache {
    pub(crate) fn new(log: Arc<MemoryLogRing>) -> Self {
        Self {
            log,
            ..Self::default()
        }
    }

    pub(super) fn next_generation(&self) -> u64 {
        self.generation
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1)
    }

    pub(crate) fn cancel_all(&self) {
        let mut inner = std::mem::take(&mut *self.inner.lock());
        if let ManualState::Running(handle) = inner.manual {
            handle.abort();
        }
        if let Some(handle) = inner.own_running.take() {
            handle.abort();
        }
        for (_, slot) in inner.nodes.drain() {
            if let Some(handle) = slot.running {
                handle.abort();
            }
        }
    }

    /// Invalidate both observed and queued entries before replacing an endpoint.
    pub(crate) fn retain(self: &Arc<Self>, cfg: &AppConfig) {
        let mut inner = self.inner.lock();
        let valid: HashMap<_, _> = ids(cfg)
            .filter_map(|id| Some((id, path(route_to(cfg, id)?.as_ref()))))
            .collect();
        inner.nodes.retain(|id, slot| {
            let keep = valid.get(id.as_str()) == Some(&slot.path);
            if !keep {
                if let Some(handle) = slot.running.take() {
                    handle.abort();
                }
            }
            keep
        });
        inner
            .pending
            .retain(|job| valid.get(job.id.as_str()) == Some(&path(job.route.as_ref())));
        self.restore(&mut inner, cfg);
        drop(inner);
        self.pump();
    }

    /// Note each node's fingerprint, and give a node or chain that has no
    /// result yet the exit kept for the same endpoints.
    fn restore(&self, inner: &mut model::Inner, cfg: &AppConfig) {
        inner.prints.clear();
        for id in ids(cfg) {
            let Some(route) = route_to(cfg, id) else {
                continue;
            };
            let path = path(route.as_ref());
            if path.is_empty() {
                continue;
            }
            let fingerprint = path_print(&path);
            let kept = self.kept_exit(&fingerprint);
            // Server addresses are kept per node only.
            if path.len() == 1 {
                inner.prints.insert(id.to_owned(), fingerprint);
            }
            let Some(kept) = kept else { continue };
            if inner.nodes.len() >= MAX_CACHED_NODES || inner.nodes.contains_key(id) {
                continue;
            }
            let slot = NodeSlot {
                path,
                epoch: self.next_generation(),
                running: None,
                cached: Some(Cached {
                    exit: CachedExit::Ok(NodeIps {
                        v4: kept.v4,
                        v6: kept.v6,
                        ..Default::default()
                    }),
                    observed_at: Instant::now(),
                }),
            };
            inner.nodes.insert(id.to_owned(), slot);
        }
    }

    /// Queue one exit lookup. `false` when the same question is already waiting.
    pub(super) fn enqueue(
        &self,
        inner: &mut model::Inner,
        id: &str,
        route: Option<UpstreamRoute>,
    ) -> bool {
        let path = path(route.as_ref());
        if let Some(slot) = inner.nodes.get_mut(id) {
            let waiting = slot.running.is_some() || slot.cached.is_none();
            if waiting && slot.path == path {
                return false;
            }
            // The path goes another way now: the old question is moot.
            if let Some(handle) = slot.running.take() {
                handle.abort();
            }
            inner.pending.retain(|job| job.id != id);
        }
        inner.nodes.insert(
            id.to_owned(),
            NodeSlot {
                path,
                epoch: self.next_generation(),
                running: None,
                cached: None,
            },
        );
        inner.pending.push_back(Job {
            id: id.to_owned(),
            route,
        });
        true
    }

    pub(super) fn manual_state(&self) -> LookupState {
        match &self.inner.lock().manual {
            ManualState::Idle => LookupState::Idle,
            ManualState::Running(_) => LookupState::Running,
            ManualState::Found(result) => LookupState::Found(result.clone()),
            ManualState::Local(ip) => LookupState::Local(*ip),
            ManualState::Failed(problem) => LookupState::Failed(*problem),
        }
    }

    pub(super) fn own_state(&self) -> OwnIps {
        let inner = self.inner.lock();
        OwnIps {
            running: inner.own_running.is_some(),
            ..inner.own.clone()
        }
    }

    /// `current` is the path a chain has now: an answer for another one (a
    /// group hop that switched member) is not shown.
    pub(super) fn node_state(&self, id: &str, current: Option<&[Endpoint]>) -> NodeIps {
        let inner = self.inner.lock();
        let Some(slot) = inner.nodes.get(id) else {
            return NodeIps::default();
        };
        if current.is_some_and(|path| slot.path != path) {
            return NodeIps::default();
        }
        let running = slot.running.is_some() || slot.cached.is_none();
        match slot.cached.as_ref().map(|result| &result.exit) {
            Some(CachedExit::Ok(ips)) => NodeIps { running, ..*ips },
            Some(CachedExit::Failed(_)) => NodeIps {
                running,
                failed: true,
                ..Default::default()
            },
            None => NodeIps {
                running,
                ..Default::default()
            },
        }
    }

    pub(super) fn finish_manual(
        &self,
        epoch: u64,
        ip: IpAddr,
        result: Result<Attribution, Problem>,
    ) {
        let mut inner = self.inner.lock();
        if inner.manual_epoch != epoch || !matches!(inner.manual, ManualState::Running(_)) {
            return;
        }
        inner.manual = match result {
            Ok(attribution) => ManualState::Found(Lookup { ip, attribution }),
            Err(error) => {
                notices::check_failed(&self.log, error);
                ManualState::Failed(error)
            }
        };
    }

    pub(super) fn finish_own(
        &self,
        epoch: u64,
        v4: Result<IpAddr, Problem>,
        v6: Result<IpAddr, Problem>,
    ) {
        let mut inner = self.inner.lock();
        if inner.own_epoch != epoch || inner.own_running.is_none() {
            return;
        }
        inner.own_running = None;
        for problem in [v4.as_ref().err(), v6.as_ref().err()].into_iter().flatten() {
            notices::check_failed(&self.log, *problem);
        }
        inner.own = OwnIps {
            v4: v4.as_ref().ok().copied(),
            v6: v6.as_ref().ok().copied(),
            running: false,
            failed_v4: v4.err(),
            failed_v6: v6.err(),
        };
    }

    pub(super) fn finish_node(
        self: &Arc<Self>,
        id: String,
        path: Path,
        epoch: u64,
        result: Result<NodeIps, Problem>,
    ) {
        let mut inner = self.inner.lock();
        let Some(slot) = inner.nodes.get_mut(&id) else {
            return;
        };
        if slot.epoch != epoch || slot.path != path {
            return;
        }
        slot.running = None;
        let found = result.as_ref().ok().copied();
        let exit = match result {
            Ok(ips) => CachedExit::Ok(ips),
            Err(err) => {
                notices::check_failed(&self.log, err);
                CachedExit::Failed(err)
            }
        };
        slot.cached = Some(Cached {
            exit,
            observed_at: Instant::now(),
        });
        drop(inner);
        if let Some(ips) = found {
            let addresses = [ips.v4.map(IpAddr::V4), ips.v6.map(IpAddr::V6)];
            self.forget(addresses.into_iter().flatten());
        }
        if !path.is_empty() {
            self.keep_exit(path_print(&path), found);
        }
        self.pump();
    }

    /// Reserve a worker and store its handle in one critical section. Requests
    /// past the concurrency cap have no task until a worker actually finishes.
    pub(super) fn pump(self: &Arc<Self>) {
        let Some((runtime, guard)) = self.worker.get() else {
            return;
        };
        let mut inner = self.inner.lock();
        let running = inner.nodes.values().filter(|s| s.running.is_some()).count();
        for _ in running..MAX_CONCURRENT_NODE_LOOKUPS {
            let Some(Job { id, route }) = inner.pending.pop_front() else {
                break;
            };
            let Some(slot) = inner.nodes.get_mut(&id) else {
                continue;
            };
            let path = slot.path.clone();
            let epoch = slot.epoch;
            let weak = Arc::downgrade(self);
            let providers = self.providers.clone();
            let guard = guard.clone();
            let task = runtime.spawn(async move {
                let result = exit_through(route.as_ref(), &providers, &guard).await;
                if let Some(cache) = weak.upgrade() {
                    cache.finish_node(id, path, epoch, result);
                }
            });
            slot.running = Some(task.abort_handle());
        }
    }
}
