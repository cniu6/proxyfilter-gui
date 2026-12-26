//! Moving a whole installation: gather everything into one bundle, or put a
//! confirmed bundle in place.

use super::{CommandState, UnifiedCore};
use anyhow::{ensure, Result};
use proxyfilter_core::{
    encode_bundle, encode_profile_toml, BundleProfile, ConfigBundle, RoutingProfile, MAX_PROFILES,
    MAX_PROFILE_NAME_CHARS,
};

impl UnifiedCore {
    /// Run on a background thread. The text holds proxy passwords in clear.
    pub fn export_bundle(&self, ui_prefs: String) -> Result<String> {
        self.sync(CommandState::Applying, |state, _| {
            let config = state.config.read().clone();
            let mut profiles = Vec::new();
            for info in state.profiles.list()? {
                // A damaged snapshot stays where it is; it cannot travel.
                if info.error.is_some() {
                    continue;
                }
                let active = config.active_profile.as_deref() == Some(info.id.as_str());
                let profile = if active {
                    config.routing_profile(&info.name)
                } else {
                    state.profiles.load(&info.id)?
                };
                profiles.push(BundleProfile { profile, active });
            }
            encode_bundle(&ConfigBundle {
                config,
                preferences: self.preferences(),
                profiles,
                ui_prefs,
            })
        })
    }

    /// Replace the configuration with the bundle's and add its profiles. A
    /// profile this computer already has, under the same name and with the
    /// same routing, is reused. Preferences are saved by the caller, which
    /// also switches the language.
    pub fn import_bundle(&self, bundle: ConfigBundle) -> Result<()> {
        self.sync(CommandState::Applying, |state, session| {
            let existing: Vec<(String, RoutingProfile)> = state
                .profiles
                .list()?
                .into_iter()
                .filter_map(|info| {
                    let profile = state.profiles.load(&info.id).ok()?;
                    Some((info.id, profile))
                })
                .collect();
            let mut names: Vec<String> = existing.iter().map(|(_, p)| p.name.clone()).collect();
            let mut created = Vec::new();
            let mut config = bundle.config.clone();
            let added = (|| {
                for entry in &bundle.profiles {
                    let wanted = encode_profile_toml(&entry.profile)?;
                    let same = existing
                        .iter()
                        .find(|(_, have)| {
                            encode_profile_toml(have).is_ok_and(|have| have == wanted)
                        })
                        .map(|(id, _)| id.clone());
                    let id = match same {
                        Some(id) => id,
                        None => {
                            ensure!(names.len() < MAX_PROFILES, super::notices::PROFILE_LIMIT);
                            let name = free_name(&entry.profile.name, &names);
                            let id = state.profiles.create(&name, &entry.profile)?;
                            names.push(name);
                            created.push(id.clone());
                            id
                        }
                    };
                    if entry.active {
                        config.active_profile = Some(id);
                    }
                }
                state.replace_routing_backup(&config)?;
                state.commit(session, config)?;
                Ok(())
            })();
            if added.is_err() {
                for id in &created {
                    let _ = state.profiles.delete(id);
                }
            }
            added
        })
    }
}

/// `name`, or `name (2)` and so on until nothing else folds to that name.
fn free_name(name: &str, taken: &[String]) -> String {
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    if !taken.iter().any(|other| same(other, name)) {
        return name.to_owned();
    }
    let base = name.trim();
    (2..)
        .map(|n| {
            let suffix = format!(" ({n})");
            let room = MAX_PROFILE_NAME_CHARS.saturating_sub(suffix.chars().count());
            format!("{}{suffix}", base.chars().take(room).collect::<String>())
        })
        .find(|candidate| !taken.iter().any(|other| same(other, candidate)))
        .unwrap_or_else(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::free_name;

    #[test]
    fn a_taken_profile_name_gets_a_number() {
        let taken = vec!["Office".to_owned(), "Office (2)".to_owned()];
        assert_eq!(free_name("Home", &taken), "Home");
        assert_eq!(free_name("Office", &taken), "Office (3)");
    }

    #[test]
    fn unicode_and_whitespace_folded_profile_names_get_a_number() {
        let taken = vec!["  работа  ".to_owned(), "Работа (2)".to_owned()];
        assert_eq!(free_name("Работа", &taken), "Работа (3)");
    }
}
