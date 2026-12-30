//! Layer-by-layer test of hops that need not be saved. Layer N is this machine
//! through the first N hops to the test address, so the first layer that fails
//! is where the path stops. Nothing here touches the saved profile or the
//! health that routing uses.
use super::*;

/// One hop list's results, layer by layer.
#[derive(Default)]
pub(super) struct Trial {
    /// What the slots were measured for: the hops, the listener and the address.
    hops: Vec<chain::HopSpec>,
    local: Option<SocketAddr>,
    url: Option<LatencyTarget>,
    slots: Vec<Slot>,
    generation: u64,
}

enum Slot {
    Idle,
    Running(u64, AbortHandle),
    Done(Observation),
}

impl Slot {
    fn abort(&self) {
        if let Self::Running(_, task) = self {
            task.abort();
        }
    }
}

impl Trial {
    pub(super) fn clear(&mut self) {
        self.slots.iter().for_each(Slot::abort);
        self.slots.clear();
        self.hops.clear();
    }

    /// How many leading layers still describe `hops` as configured now.
    fn current(
        &self,
        hops: &[chain::HopSpec],
        local: Option<SocketAddr>,
        url: &Option<LatencyTarget>,
    ) -> usize {
        if self.local != local || &self.url != url {
            return 0;
        }
        self.hops
            .iter()
            .zip(hops)
            .take_while(|(old, new)| old == new)
            .count()
    }
}

/// What one layer of the editor's route shows.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Layer {
    Untested,
    Testing,
    Passed(u32),
    Failed(Problem),
}

impl UnifiedCore {
    /// Test the first `n` hops for every `n`, or only for `only` (the number of
    /// hops in that layer). Earlier results for unchanged layers stay.
    pub(crate) fn trial_chain(&self, hops: &[String], only: Option<usize>) -> Result<()> {
        let ctx = self.probe_context();
        let _gate = self.probe_gate()?;
        let (local, url, spec, routes) = {
            let cfg = self.config.read();
            let routes: Vec<_> = (1..=hops.len())
                .filter(|n| only.is_none_or(|only| only == *n))
                .map(|n| (n - 1, draft_route(&hops[..n], &cfg)))
                .collect();
            (
                listener(&cfg)?,
                cfg.latency_target(),
                chain::signature(hops, &cfg),
                routes,
            )
        };
        let mut trial = ctx.probes.trial.lock();
        let keep = trial.current(&spec, Some(local), &url);
        for slot in trial.slots.iter().skip(keep) {
            slot.abort();
        }
        trial.slots.truncate(keep);
        trial.slots.resize_with(hops.len(), || Slot::Idle);
        trial.hops = spec;
        trial.local = Some(local);
        trial.url = url.clone();
        for (layer, route) in routes {
            trial.generation += 1;
            let generation = trial.generation;
            let task = ctx.runtime.spawn(layer_task(
                ctx.clone(),
                (layer, generation),
                route,
                local,
                url.clone(),
            ));
            trial.slots[layer].abort();
            trial.slots[layer] = Slot::Running(generation, task.abort_handle());
        }
        Ok(())
    }

    /// The last results for `hops`, one per layer. A layer whose own hop or an
    /// earlier one changed since it was tested reads as untested.
    pub(crate) fn chain_trial(&self, hops: &[String]) -> Vec<Layer> {
        let (local, url, spec) = {
            // Views hold the profile's read lock while they build rows.
            let cfg = self.config.read_recursive();
            (
                listener(&cfg).ok(),
                cfg.latency_target(),
                chain::signature(hops, &cfg),
            )
        };
        let trial = self.lifecycle.probes.trial.lock();
        let current = trial.current(&spec, local, &url);
        (0..hops.len())
            .map(|i| match trial.slots.get(i).filter(|_| i < current) {
                None | Some(Slot::Idle) => Layer::Untested,
                Some(Slot::Running(..)) => Layer::Testing,
                Some(Slot::Done(seen)) => match *seen {
                    Observation::Reachable(ms, _)
                    | Observation::ChainReachable(ms)
                    | Observation::Delay(ms, _)
                    | Observation::ChainDelay(ms) => Layer::Passed(ms),
                    Observation::Failed(problem) => Layer::Failed(problem),
                },
            })
            .collect()
    }
}

/// Time the test address through one layer and keep the result, unless the
/// layer was asked again or dropped meanwhile.
async fn layer_task(
    ctx: ProbeContext,
    (layer, generation): (usize, u64),
    route: Option<UpstreamRoute>,
    local: SocketAddr,
    url: Option<LatencyTarget>,
) {
    let Ok(_permit) = ctx.probes.permits.clone().acquire_owned().await else {
        return;
    };
    let (_, _, seen) = chain::measure_chain(route, local, &ctx.guard, url.as_ref()).await;
    let mut trial = ctx.probes.trial.lock();
    let Some(slot) = trial.slots.get_mut(layer) else {
        return;
    };
    if matches!(slot, Slot::Running(asked, _) if *asked == generation) {
        #[cfg(feature = "console")]
        if let Observation::Failed(problem) = seen {
            notices::check_failed(&ctx.log, problem);
        }
        *slot = Slot::Done(seen);
    }
}
