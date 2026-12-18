//! Structured filter choices used by the port lookup state. These values are
//! stable enums: changing a language never changes what a filter means.
use super::model::{Row, Search, SortColumn};
use crate::i18n::port_lookup as tr;
use proxyfilter_engine::connections::{
    self, AddressFamilyQuery, EndpointQuery, SocketQuery, StateQuery,
};
use proxyfilter_engine::ConnectionTable;
use std::rc::Rc;

/// The complete set of inputs that can change the visible rows of one snapshot.
#[derive(PartialEq, Eq)]
pub(super) struct Filter {
    pub text: String,
    pub tcp: bool,
    pub udp: bool,
    pub side: Direction,
    pub family: Family,
    pub states: StateFilter,
    pub sort: SortColumn,
    pub desc: bool,
}

impl Filter {
    pub(super) fn apply(&self, table: &ConnectionTable) -> Result<Rc<Vec<Row>>, &'static str> {
        if !self.tcp && !self.udp {
            return Err(tr::both_protocols());
        }
        let search = Search::parse(&self.text)?;
        let mut query = SocketQuery {
            tcp: self.tcp,
            udp: self.udp,
            ..Default::default()
        };
        let states = self.states.queries();
        let family = self.family.query();
        let mut rows = Vec::new();
        for item in &table.items {
            let mut matches_side = |remote: bool| {
                let endpoint = EndpointQuery {
                    use_remote: remote,
                    family,
                    ..Default::default()
                };
                query.local = if remote {
                    EndpointQuery::default()
                } else {
                    endpoint
                };
                query.remote = if remote {
                    endpoint
                } else {
                    EndpointQuery::default()
                };
                let addr = if remote {
                    item.remote
                } else {
                    Some(item.local)
                };
                addr.is_some_and(|addr| {
                    states.iter().any(|state| {
                        query.state = *state;
                        connections::matches(item, &query)
                    }) && search.matches(item, addr)
                })
            };
            if (self.side != Direction::Remote && matches_side(false))
                || (self.side != Direction::Local && matches_side(true))
            {
                rows.push(Row::new(item));
            }
        }
        Ok(Rc::new(super::model::sorted(rows, self.sort, self.desc)))
    }
}

/// Which endpoint filter row is being edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum Direction {
    Both,
    Local,
    Remote,
}

/// Address family choice for the structured endpoint query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::ui) enum Family {
    #[default]
    Both,
    V4,
    V6,
}

impl Family {
    pub fn label(self) -> &'static str {
        match self {
            Self::Both => tr::family_both(),
            Self::V4 => tr::family_v4(),
            Self::V6 => tr::family_v6(),
        }
    }

    pub fn query(self) -> AddressFamilyQuery {
        match self {
            Self::Both => AddressFamilyQuery::Both,
            Self::V4 => AddressFamilyQuery::V4,
            Self::V6 => AddressFamilyQuery::V6,
        }
    }
}

/// TCP state choices are multi-select; UDP is its own protocol choice and
/// never gains a TCP state. `Any` clears all state narrowing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::ui) struct StateFilter {
    pub listen: bool,
    pub established: bool,
    pub active: bool,
    pub udp: bool,
}

impl StateFilter {
    /// Only one collapsed TCP state may be requested in one engine query; the
    /// UI ORs its own multi-select by applying several queries to one snapshot.
    pub(in crate::ui) fn queries(self) -> Vec<StateQuery> {
        if !self.any() {
            return vec![StateQuery::Any];
        }
        let mut queries = Vec::new();
        if self.listen {
            queries.push(StateQuery::Listen);
        }
        if self.established {
            queries.push(StateQuery::Established);
        }
        if self.active {
            queries.push(StateQuery::Active);
        }
        if self.udp {
            queries.push(StateQuery::Udp);
        }
        queries
    }

    pub(in crate::ui) fn any(self) -> bool {
        self.listen || self.established || self.active || self.udp
    }
}
