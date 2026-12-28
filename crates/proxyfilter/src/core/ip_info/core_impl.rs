use super::*;

impl UnifiedCore {
    /// Only public IP literals may be sent to a provider. Local classification is offline.
    pub(crate) fn lookup_ip(&self, raw: &str) -> Result<()> {
        let raw = raw.trim();
        ensure!(
            raw.len() <= MAX_INPUT,
            Problem::new(tr::err_invalid_ip, "PF7001")
        );
        let ip = raw
            .parse::<IpAddr>()
            .map_err(|_| Problem::new(tr::err_invalid_ip, "PF7001"))?
            .to_canonical();
        let _gate = self.probe_gate()?;
        let cache = &self.lifecycle.ip_info;
        let mut inner = cache.inner.lock();
        if let ManualState::Running(handle) = &inner.manual {
            handle.abort();
        }
        let epoch = cache.next_generation();
        inner.manual_epoch = epoch;
        if is_local(ip) {
            inner.manual = ManualState::Local(ip);
            return Ok(());
        }
        let weak = Arc::downgrade(cache);
        let providers = cache.providers.clone();
        let lang = providers::language(crate::i18n::current());
        let task = self.runtime().spawn(async move {
            let result = lookup_attribution(ip, providers, lang).await;
            if let Some(cache) = weak.upgrade() {
                if let Ok(ref attribution) = result {
                    cache.remember_place(ip, lang, attribution);
                }
                cache.finish_manual(epoch, ip, result);
            }
        });
        inner.manual = ManualState::Running(task.abort_handle());
        Ok(())
    }

    pub(crate) fn ip_lookup(&self) -> LookupState {
        self.lifecycle.ip_info.manual_state()
    }

    /// IPv4 and IPv6 errors are independent and never stand in for one another.
    pub(crate) fn refresh_own_ips(&self) -> Result<()> {
        let _gate = self.probe_gate()?;
        let cache = &self.lifecycle.ip_info;
        let mut inner = cache.inner.lock();
        ensure!(
            inner.own_running.is_none(),
            Problem::new(tr::err_lookup_busy, "PF7011")
        );
        let epoch = cache.next_generation();
        inner.own_epoch = epoch;
        let weak = Arc::downgrade(cache);
        let providers = cache.providers.clone();
        let task = self.runtime().spawn(async move {
            let (v4, v6) = tokio::join!(
                fetch_echo(&ECHO_V4, true, providers.clone()),
                fetch_echo(&ECHO_V6, false, providers)
            );
            if let Some(cache) = weak.upgrade() {
                cache.finish_own(epoch, v4, v6);
            }
        });
        inner.own_running = Some(task.abort_handle());
        Ok(())
    }

    pub(crate) fn own_ips(&self) -> OwnIps {
        self.lifecycle.ip_info.own_state()
    }

    /// Explicit refresh only. Reject oversize batches as a whole without a silent partial refresh.
    pub(crate) fn refresh_node_ips(&self, ids: &[String]) -> Result<usize> {
        let cache = &self.lifecycle.ip_info;
        let _gate = self.probe_gate()?;
        cache
            .worker
            .get_or_init(|| (self.runtime().handle().clone(), self.loop_guard.clone()));
        let cfg = self.config.read();
        let mut inner = cache.inner.lock();
        let requested: std::collections::HashSet<_> = ids.iter().map(String::as_str).collect();
        let targets: Vec<_> = cfg
            .proxies
            .iter()
            .filter(|n| requested.is_empty() || requested.contains(n.id.as_str()))
            .collect();
        ensure!(
            requested.is_empty() || targets.len() == requested.len(),
            Problem::new(tr::err_node_missing, "PF7006")
        );
        let new = targets
            .iter()
            .filter(|n| !inner.nodes.contains_key(&n.id))
            .count();
        let evict = (inner.nodes.len() + new).saturating_sub(MAX_CACHED_NODES);
        if evict > 0 {
            let mut idle: Vec<_> = inner
                .nodes
                .iter()
                .filter(|(id, s)| {
                    s.cached.is_some()
                        && s.running.is_none()
                        && !requested.is_empty()
                        && !requested.contains(id.as_str())
                })
                .map(|(id, s)| (s.cached.as_ref().unwrap().observed_at, id.clone()))
                .collect();
            ensure!(
                evict <= idle.len(),
                Problem::new(tr::err_queue_full, "PF7012")
            );
            idle.sort_unstable();
            for (_, id) in idle.into_iter().take(evict) {
                inner.nodes.remove(&id);
            }
        }
        let mut queued = 0;
        for node in targets {
            if inner
                .nodes
                .get(&node.id)
                .is_some_and(|s| s.running.is_some() || s.cached.is_none())
            {
                continue;
            }
            inner.nodes.insert(
                node.id.clone(),
                NodeSlot {
                    endpoint: Endpoint::from_node(node),
                    epoch: cache.next_generation(),
                    running: None,
                    cached: None,
                },
            );
            inner.pending.push_back(node.clone());
            queued += 1;
        }
        drop(inner);
        drop(cfg);
        cache.pump();
        Ok(queued)
    }

    /// Where an address shown beside a node is. A public one that is not kept
    /// yet, or has been kept for 30 days, is asked about in the background.
    pub(crate) fn ip_place(&self, ip: IpAddr) -> Place {
        let ip = ip.to_canonical();
        if let Some(local) = local_place(ip) {
            return local;
        }
        let cache = &self.lifecycle.ip_info;
        cache
            .worker
            .get_or_init(|| (self.runtime().handle().clone(), self.loop_guard.clone()));
        cache.place(ip, providers::language(crate::i18n::current()))
    }

    /// The user refreshed these nodes' servers, so ask where they are again.
    pub(crate) fn relocate_servers(&self, ids: &[String]) -> Result<()> {
        let addresses: Vec<IpAddr> = ids
            .iter()
            .flat_map(|id| {
                let (v4, v6) = self.node_server_ips(id);
                [v4.map(IpAddr::V4), v6.map(IpAddr::V6)]
            })
            .flatten()
            .collect();
        self.lifecycle.ip_info.forget(addresses);
        Ok(())
    }

    pub(crate) fn node_ips(&self, id: &str) -> NodeIps {
        self.lifecycle.ip_info.node_state(id)
    }
    pub(crate) fn node_ip_problem(&self, id: &str) -> Option<Problem> {
        let inner = self.lifecycle.ip_info.inner.lock();
        match &inner.nodes.get(id)?.cached.as_ref()?.exit {
            CachedExit::Failed(problem) => Some(*problem),
            _ => None,
        }
    }
}
