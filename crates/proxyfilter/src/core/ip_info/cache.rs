//! One lock protects admission and completion. Unrelated manual, local and
//! per-node operations cannot invalidate each other's outstanding results.
use super::*;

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
        let valid: HashMap<_, _> = cfg
            .proxies
            .iter()
            .map(|node| (node.id.as_str(), node))
            .collect();
        inner.nodes.retain(|id, slot| {
            let keep = valid
                .get(id.as_str())
                .is_some_and(|node| slot.endpoint == Endpoint::from_node(node));
            if !keep {
                if let Some(handle) = slot.running.take() {
                    handle.abort();
                }
            }
            keep
        });
        inner.pending.retain(|node| {
            valid
                .get(node.id.as_str())
                .is_some_and(|n| Endpoint::from_node(n) == Endpoint::from_node(node))
        });
        self.restore(&mut inner, cfg);
        drop(inner);
        self.pump();
    }

    /// Note each node's fingerprint, and give a node that has no result yet
    /// the exit kept for the same endpoint.
    fn restore(&self, inner: &mut model::Inner, cfg: &AppConfig) {
        inner.prints.clear();
        for node in &cfg.proxies {
            let endpoint = Endpoint::from_node(node);
            let fingerprint = print(&endpoint);
            let kept = self.kept_exit(&fingerprint);
            inner.prints.insert(node.id.clone(), fingerprint);
            let Some(kept) = kept else { continue };
            if inner.nodes.len() >= MAX_CACHED_NODES || inner.nodes.contains_key(&node.id) {
                continue;
            }
            let slot = NodeSlot {
                endpoint,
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
            inner.nodes.insert(node.id.clone(), slot);
        }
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

    pub(super) fn node_state(&self, id: &str) -> NodeIps {
        let inner = self.inner.lock();
        let Some(slot) = inner.nodes.get(id) else {
            return NodeIps::default();
        };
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
        endpoint: Endpoint,
        epoch: u64,
        result: Result<NodeIps, Problem>,
    ) {
        let mut inner = self.inner.lock();
        let Some(slot) = inner.nodes.get_mut(&id) else {
            return;
        };
        if slot.epoch != epoch || slot.endpoint != endpoint {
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
        self.keep_exit(print(&endpoint), found);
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
            let Some(node) = inner.pending.pop_front() else {
                break;
            };
            let id = node.id.clone();
            let Some(slot) = inner.nodes.get_mut(&id) else {
                continue;
            };
            let endpoint = slot.endpoint.clone();
            let epoch = slot.epoch;
            let weak = Arc::downgrade(self);
            let providers = self.providers.clone();
            let guard = guard.clone();
            let task = runtime.spawn(async move {
                let result = exit_through_node(&node, &providers, &guard).await;
                if let Some(cache) = weak.upgrade() {
                    cache.finish_node(id, endpoint, epoch, result);
                }
            });
            slot.running = Some(task.abort_handle());
        }
    }
}
