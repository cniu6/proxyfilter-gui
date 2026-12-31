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
        // No ids means every node and chain.
        let targets: Vec<_> = cfg
            .proxies
            .iter()
            .map(|n| n.id.as_str())
            .chain(cfg.proxy_chains.iter().map(|c| c.id.as_str()))
            .filter(|id| requested.is_empty() || requested.contains(id))
            .collect();
        ensure!(
            requested.is_empty() || targets.len() == requested.len(),
            Problem::new(tr::err_node_missing, "PF7006")
        );
        let new = targets
            .iter()
            .filter(|id| !inner.nodes.contains_key(**id))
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
        for id in targets {
            let Some(route) = route_to(&cfg, id) else {
                continue;
            };
            queued += usize::from(cache.enqueue(&mut inner, id, route));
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

    /// Where an address is, if it is local or some page has already asked.
    /// Unlike [`Self::ip_place`] this never sends a lookup.
    pub(crate) fn known_place(&self, ip: IpAddr) -> Option<Place> {
        let ip = ip.to_canonical();
        local_place(ip).or_else(|| {
            let lang = providers::language(crate::i18n::current());
            self.lifecycle.ip_info.kept_place(ip, lang)
        })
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

    /// Ask for the exit of hops that need not be saved. The answer is also kept
    /// for those endpoints, so the chain shows it once saved.
    #[cfg(feature = "console")]
    pub(crate) fn refresh_draft_exit(&self, hops: &[String]) -> Result<()> {
        let cache = &self.lifecycle.ip_info;
        let _gate = self.probe_gate()?;
        cache
            .worker
            .get_or_init(|| (self.runtime().handle().clone(), self.loop_guard.clone()));
        let route = crate::core::probes::draft_route(hops, &self.config.read());
        let mut inner = cache.inner.lock();
        cache.enqueue(&mut inner, DRAFT_EXIT, route);
        drop(inner);
        cache.pump();
        Ok(())
    }

    /// What is known about the exit of `hops` as they would be dialed now, and
    /// why the last question failed.
    #[cfg(feature = "console")]
    pub(crate) fn draft_exit(&self, hops: &[String]) -> (NodeIps, Option<Problem>) {
        let route = crate::core::probes::draft_route(hops, &self.config.read_recursive());
        let ips = self
            .lifecycle
            .ip_info
            .node_state(DRAFT_EXIT, Some(&path(route.as_ref())));
        let problem = ips
            .failed
            .then(|| self.cached_problem(DRAFT_EXIT))
            .flatten();
        (ips, problem)
    }

    /// The exit of a node or chain.
    pub(crate) fn node_ips(&self, id: &str) -> NodeIps {
        // Views hold the profile's read lock while they build rows.
        let current = {
            let cfg = self.config.read_recursive();
            cfg.proxy_chains
                .iter()
                .any(|c| c.id == id)
                .then(|| path(route_to(&cfg, id).flatten().as_ref()))
        };
        self.lifecycle.ip_info.node_state(id, current.as_deref())
    }
    pub(crate) fn node_ip_problem(&self, id: &str) -> Option<Problem> {
        if !self.node_ips(id).failed {
            return None;
        }
        self.cached_problem(id)
    }

    fn cached_problem(&self, id: &str) -> Option<Problem> {
        let inner = self.lifecycle.ip_info.inner.lock();
        match &inner.nodes.get(id)?.cached.as_ref()?.exit {
            CachedExit::Failed(problem) => Some(*problem),
            _ => None,
        }
    }
}
