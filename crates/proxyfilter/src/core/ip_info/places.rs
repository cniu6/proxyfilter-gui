//! Asking where addresses are, and remembering the addresses of each endpoint.
use super::book::{key, now, trim, Kept, KeptPlace, DAY, KEEP, MAX_ENDPOINTS, MAX_PLACES};
use super::*;

/// A failed question is not repeated sooner than this.
const RETRY: Duration = Duration::from_secs(10 * 60);
const CONCURRENT: usize = 2;

impl IpCache {
    /// Where a public address is. Asks in the background when it is not known
    /// or has been kept for longer than allowed; the old answer stays meanwhile.
    pub(super) fn place(self: &Arc<Self>, ip: IpAddr, lang: &'static str) -> Place {
        let key = key(lang, ip);
        let answer = {
            let mut shelf = self.book.shelf.lock();
            let kept = shelf.pages.places.get(&key);
            let fresh = kept.is_some_and(|k| k.fresh(lang, now()));
            let kept = kept.map(KeptPlace::attribution);
            let failed = shelf.failed.get(&key).map(Instant::elapsed);
            if !fresh
                && failed.is_none_or(|ago| ago >= RETRY)
                && !shelf.asking.contains(&key)
                && shelf.queue.len() < MAX_ENDPOINTS
            {
                shelf.asking.insert(key);
                shelf.queue.push_back((ip, lang));
            }
            match kept {
                Some(attribution) => Place::Known(attribution),
                None if failed.is_some_and(|ago| ago < RETRY) => Place::Failed,
                None => Place::Pending,
            }
        };
        self.ask_next();
        answer
    }

    /// The place already on the shelf, fresh or not; nothing is asked.
    pub(super) fn kept_place(&self, ip: IpAddr, lang: &'static str) -> Option<Place> {
        let shelf = self.book.shelf.lock();
        let kept = shelf.pages.places.get(&key(lang, ip))?;
        Some(Place::Known(kept.attribution()))
    }

    fn ask_next(self: &Arc<Self>) {
        // Tests answer for the services themselves; they never go online.
        if cfg!(test) {
            return;
        }
        let Some((runtime, _)) = self.worker.get() else {
            return;
        };
        let mut shelf = self.book.shelf.lock();
        while shelf.running < CONCURRENT {
            let Some((ip, lang)) = shelf.queue.pop_front() else {
                break;
            };
            shelf.running += 1;
            let weak = Arc::downgrade(self);
            let providers = self.providers.clone();
            runtime.spawn(async move {
                let result = lookup_attribution(ip, providers, lang).await;
                if let Some(cache) = weak.upgrade() {
                    cache.found(ip, lang, result);
                }
            });
        }
    }

    /// Store a completed manual lookup in the language-keyed cache so switching
    /// back and forth avoids duplicate requests.
    pub(super) fn remember_place(
        self: &Arc<Self>,
        ip: IpAddr,
        lang: &'static str,
        attribution: &Attribution,
    ) {
        let key = key(lang, ip);
        {
            let mut shelf = self.book.shelf.lock();
            shelf.failed.remove(&key);
            shelf
                .pages
                .places
                .insert(key, KeptPlace::new(attribution, now()));
            trim(&mut shelf.pages.places, MAX_PLACES, |p| p.at);
        }
        self.save_soon();
    }

    pub(super) fn found(
        self: &Arc<Self>,
        ip: IpAddr,
        lang: &'static str,
        result: Result<Attribution, Problem>,
    ) {
        let key = key(lang, ip);
        {
            let mut shelf = self.book.shelf.lock();
            shelf.asking.remove(&key);
            shelf.running = shelf.running.saturating_sub(1);
            match &result {
                Ok(attribution) => {
                    shelf.failed.remove(&key);
                    shelf
                        .pages
                        .places
                        .insert(key, KeptPlace::new(attribution, now()));
                    trim(&mut shelf.pages.places, MAX_PLACES, |p| p.at);
                }
                Err(_) => {
                    if shelf.failed.len() >= MAX_PLACES {
                        shelf.failed.clear();
                    }
                    shelf.failed.insert(key, Instant::now());
                }
            }
        }
        match result {
            Ok(_) => self.save_soon(),
            Err(error) => notices::check_failed(&self.log, error),
        }
        self.ask_next();
    }

    /// Ask about these again on the next look: the user refreshed them.
    pub(super) fn forget(&self, ips: impl IntoIterator<Item = IpAddr>) {
        let ends: Vec<String> = ips.into_iter().map(|ip| format!(" {ip}")).collect();
        let mut shelf = self.book.shelf.lock();
        let hit = |key: &str| ends.iter().any(|end| key.ends_with(end.as_str()));
        shelf.failed.retain(|key, _| !hit(key));
        let mut stale = false;
        for (key, place) in &mut shelf.pages.places {
            if hit(key) {
                place.at = 0;
                stale = true;
            }
        }
        shelf.dirty |= stale;
    }

    pub(super) fn kept_exit(&self, print: &str) -> Option<Kept> {
        let shelf = self.book.shelf.lock();
        let kept = shelf.pages.exits.get(print).copied();
        kept.filter(|k| now().saturating_sub(k.at) < KEEP)
    }

    /// Remember the exit a refresh found, or drop it when the refresh failed.
    pub(super) fn keep_exit(self: &Arc<Self>, print: String, exit: Option<NodeIps>) {
        {
            let mut shelf = self.book.shelf.lock();
            match exit {
                Some(ips) => {
                    let kept = Kept {
                        v4: ips.v4,
                        v6: ips.v6,
                        at: now(),
                    };
                    shelf.pages.exits.insert(print, kept);
                    trim(&mut shelf.pages.exits, MAX_ENDPOINTS, |k| k.at);
                }
                None => {
                    shelf.pages.exits.remove(&print);
                }
            }
        }
        self.save_soon();
    }

    /// The server addresses to show for a node: what this run has reached, or
    /// else what an earlier one kept for the same endpoint.
    pub(crate) fn server_ips(
        self: &Arc<Self>,
        id: &str,
        live: (Option<Ipv4Addr>, Option<Ipv6Addr>),
    ) -> (Option<Ipv4Addr>, Option<Ipv6Addr>) {
        let Some(print) = self.inner.lock().prints.get(id).cloned() else {
            return live;
        };
        let at = now();
        {
            let mut shelf = self.book.shelf.lock();
            let kept = shelf.pages.servers.get(&print).copied();
            let kept = kept.filter(|k| at.saturating_sub(k.at) < KEEP);
            if live == (None, None) {
                return kept.map_or((None, None), |k| (k.v4, k.v6));
            }
            if kept.is_some_and(|k| (k.v4, k.v6) == live && at.saturating_sub(k.at) < DAY) {
                return live;
            }
            let (v4, v6) = live;
            shelf.pages.servers.insert(print, Kept { v4, v6, at });
            trim(&mut shelf.pages.servers, MAX_ENDPOINTS, |k| k.at);
        }
        self.save_soon();
        live
    }
}
