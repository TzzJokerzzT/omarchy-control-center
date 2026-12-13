//! Adapter registry: the only place that knows which integrations exist.
//!
//! Isolation rules enforced here:
//! * an adapter that is unavailable is recorded as such and contributes nothing;
//! * an adapter that errors or panics never stops the other adapters;
//! * two adapters may not describe the same identity;
//! * exactly one adapter may claim an operation, otherwise the request is refused.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::domain::{
    AdapterAvailability, AdapterError, AdapterStatus, Component, ComponentAdapter, ComponentId,
    DetailField, OperationKind, UpdateReport,
};

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum RegistryError {
    #[error("two adapters registered the same id: {id}")]
    DuplicateAdapterId { id: String },
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ProviderError {
    #[error("no adapter supports {} for {}", kind.label(), component)]
    NoProvider {
        component: String,
        kind: OperationKind,
    },
    #[error("{} for {} is ambiguous: {adapters}", kind.label(), component)]
    Ambiguous {
        component: String,
        kind: OperationKind,
        adapters: String,
    },
}

/// A failure attributed to one adapter and one stage. Never fatal for the run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterFailure {
    pub adapter: String,
    pub stage: &'static str,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateIdentity {
    pub id: ComponentId,
    pub kept: String,
    pub rejected: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InventorySnapshot {
    pub components: Vec<Component>,
    pub statuses: Vec<AdapterStatus>,
    pub failures: Vec<AdapterFailure>,
    pub duplicates: Vec<DuplicateIdentity>,
}

impl InventorySnapshot {
    pub fn failure_count(&self) -> usize {
        self.failures.len() + self.duplicates.len()
    }
}

/// What every integration could see about pending updates, plus the reason each one
/// that could not answer gave.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpdateSnapshot {
    pub reports: Vec<UpdateReport>,
    pub failures: Vec<AdapterFailure>,
}

impl UpdateSnapshot {
    /// How many components have a newer version waiting.
    pub fn pending(&self) -> usize {
        self.reports.iter().map(|report| report.updates.len()).sum()
    }

    /// How many sources answered without leaving anything unasked.
    pub fn conclusive(&self) -> usize {
        self.reports
            .iter()
            .filter(|report| report.is_conclusive())
            .count()
    }

    /// `true` when nothing is pending and every source answered, so the view can
    /// honestly call the machine up to date.
    pub fn is_up_to_date(&self) -> bool {
        self.failures.is_empty() && self.pending() == 0 && self.conclusive() == self.reports.len()
    }
}

pub struct AdapterRegistry {
    adapters: Vec<Box<dyn ComponentAdapter>>,
}

impl AdapterRegistry {
    pub fn new(adapters: Vec<Box<dyn ComponentAdapter>>) -> Result<Self, RegistryError> {
        let mut seen: BTreeMap<&'static str, ()> = BTreeMap::new();
        for adapter in &adapters {
            if seen.insert(adapter.id(), ()).is_some() {
                return Err(RegistryError::DuplicateAdapterId {
                    id: adapter.id().to_string(),
                });
            }
        }
        Ok(Self { adapters })
    }

    pub fn get(&self, id: &str) -> Option<&dyn ComponentAdapter> {
        self.adapters
            .iter()
            .find(|adapter| adapter.id() == id)
            .map(|adapter| adapter.as_ref())
    }

    /// Loads every adapter, isolating failures, panics and duplicate identities.
    pub fn load_all(&self) -> InventorySnapshot {
        let mut snapshot = InventorySnapshot::default();
        let mut owners: BTreeMap<ComponentId, String> = BTreeMap::new();

        for adapter in &self.adapters {
            let Some(status) = guarded_status_opt(adapter.as_ref()) else {
                snapshot.failures.push(AdapterFailure {
                    adapter: adapter.id().to_string(),
                    stage: "status",
                    message: "adapter panicked while reporting its status".to_string(),
                });
                continue;
            };
            let available = status.available();
            snapshot.statuses.push(status);
            if !available {
                continue;
            }

            match catch_unwind(AssertUnwindSafe(|| adapter.list())) {
                Ok(Ok(components)) => {
                    for component in components {
                        match owners.get(&component.id) {
                            Some(kept) => snapshot.duplicates.push(DuplicateIdentity {
                                id: component.id.clone(),
                                kept: kept.clone(),
                                rejected: adapter.id().to_string(),
                            }),
                            None => {
                                owners.insert(component.id.clone(), adapter.id().to_string());
                                snapshot.components.push(component);
                            }
                        }
                    }
                }
                Ok(Err(error)) => snapshot.failures.push(AdapterFailure {
                    adapter: adapter.id().to_string(),
                    stage: "list",
                    message: error.to_string(),
                }),
                Err(_) => snapshot.failures.push(AdapterFailure {
                    adapter: adapter.id().to_string(),
                    stage: "list",
                    message: "adapter panicked while listing components".to_string(),
                }),
            }
        }

        snapshot
            .components
            .sort_by(|left, right| left.sort_key().cmp(&right.sort_key()));
        snapshot
    }

    /// Asks every integration which of its components have a newer version waiting.
    ///
    /// An integration that cannot be used still contributes its reason, and an
    /// integration that never checks says so, so neither can be mistaken for an
    /// up-to-date one. A failing or panicking check is recorded as a failure of
    /// this stage instead of ending the run.
    pub fn available_updates(&self) -> UpdateSnapshot {
        self.available_updates_filtered(None)
    }

    /// Asks one integration only.
    ///
    /// The restriction has to happen before the query, not after it: filtering the
    /// output of a full sweep would still run every other integration's commands,
    /// including the network. `None` means no adapter carries that id, which is a
    /// request that cannot be answered — never an empty answer that reads as
    /// "up to date".
    pub fn available_updates_for(&self, adapter: &str) -> Option<UpdateSnapshot> {
        self.get(adapter)?;
        Some(self.available_updates_filtered(Some(adapter)))
    }

    fn available_updates_filtered(&self, only: Option<&str>) -> UpdateSnapshot {
        let mut snapshot = UpdateSnapshot::default();

        for adapter in self
            .adapters
            .iter()
            .filter(|adapter| only.is_none_or(|wanted| adapter.id() == wanted))
        {
            let id = adapter.id();
            let Some(status) = guarded_status_opt(adapter.as_ref()) else {
                snapshot.failures.push(AdapterFailure {
                    adapter: id.to_string(),
                    stage: "updates",
                    message: "adapter panicked while reporting its status".to_string(),
                });
                continue;
            };
            if let AdapterAvailability::Unavailable { reason } = &status.availability {
                snapshot
                    .reports
                    .push(UpdateReport::not_checked(id, reason.clone()));
                continue;
            }

            match catch_unwind(AssertUnwindSafe(|| adapter.available_updates())) {
                Ok(Ok(mut report)) => {
                    // The report is attributed to the adapter that answered, whatever
                    // it put in the field: the provenance shown to the human is the
                    // one the registry resolved, never a self-declared one.
                    report.adapter = id.to_string();
                    snapshot.reports.push(report);
                }
                Ok(Err(error)) => snapshot.failures.push(AdapterFailure {
                    adapter: id.to_string(),
                    stage: "updates",
                    message: error.to_string(),
                }),
                Err(_) => snapshot.failures.push(AdapterFailure {
                    adapter: id.to_string(),
                    stage: "updates",
                    message: "adapter panicked while checking for updates".to_string(),
                }),
            }
        }

        snapshot
    }

    /// Re-reads one component from its source. `None` means it disappeared, which
    /// must cancel a pending operation instead of proceeding.
    pub fn reload(&self, id: &ComponentId) -> Result<Option<Component>, AdapterError> {
        let adapter = self.get(&id.adapter).ok_or_else(|| {
            AdapterError::unsupported(id.adapter.clone(), "inspect (unknown adapter)")
        })?;
        match catch_unwind(AssertUnwindSafe(|| adapter.details(&id.native_id))) {
            Ok(result) => result,
            Err(_) => Err(AdapterError::Other(format!(
                "{} panicked while refreshing {}",
                id.adapter, id.native_id
            ))),
        }
    }

    /// Extra facts a secondary source can contribute about a component another
    /// adapter owns — for example AUR metadata for a foreign pacman package. A
    /// broken or panicking secondary source contributes nothing, because an
    /// enrichment must never cost the detail view.
    pub fn enrich(&self, component: &Component) -> Vec<DetailField> {
        let mut fields = Vec::new();
        for adapter in &self.adapters {
            match catch_unwind(AssertUnwindSafe(|| adapter.enrich(component))) {
                Ok(Some(more)) => fields.extend(more),
                Ok(None) => {}
                Err(_) => tracing::warn!(
                    adapter = adapter.id(),
                    component = %component.id,
                    "adapter panicked while enriching a component"
                ),
            }
        }
        fields
    }

    /// Finds the single adapter allowed to run `kind` for `component`.
    pub fn operation_provider(
        &self,
        component: &Component,
        kind: OperationKind,
    ) -> Result<&dyn ComponentAdapter, ProviderError> {
        let claims: Vec<&dyn ComponentAdapter> = self
            .adapters
            .iter()
            .filter(|adapter| adapter.supports(component, kind))
            .map(|adapter| adapter.as_ref())
            .collect();

        match claims.len() {
            0 => Err(ProviderError::NoProvider {
                component: component.id.to_string(),
                kind,
            }),
            1 => Ok(claims[0]),
            _ => Err(ProviderError::Ambiguous {
                component: component.id.to_string(),
                kind,
                adapters: claims
                    .iter()
                    .map(|adapter| adapter.id())
                    .collect::<Vec<_>>()
                    .join(", "),
            }),
        }
    }
}

fn guarded_status_opt(adapter: &dyn ComponentAdapter) -> Option<AdapterStatus> {
    catch_unwind(AssertUnwindSafe(|| adapter.status())).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        AdapterAvailability, AvailableUpdate, ComponentCapability, ComponentCategory,
        ComponentSource, ComponentStatus, DetectionConfidence, DetectionMethod, NOT_CHECKED_REASON,
        OperationOutcome, OperationPlan, OperationRequest, PacmanOrigin, UpdateActionability,
    };

    struct Fake {
        id: &'static str,
        availability: AdapterAvailability,
        behaviour: Behaviour,
        claims_remove: bool,
        owns_foreign: bool,
        updates: UpdateBehaviour,
    }

    enum UpdateBehaviour {
        /// The default: a source that has no way to answer.
        NotChecked,
        /// A source that answered with one pending update.
        One,
        Fails,
        Panics,
        /// A report that names another adapter as its source.
        Misattributed,
    }

    enum Behaviour {
        Empty,
        /// Emits one component owned by this adapter.
        One,
        /// Emits a component claiming to belong to another adapter, which is how a
        /// second adapter can collide on an identity it does not own.
        ClaimsForeignIdentity,
        Fails,
        Panics,
    }

    impl Fake {
        fn new(id: &'static str) -> Self {
            Self {
                id,
                availability: AdapterAvailability::Available,
                behaviour: Behaviour::Empty,
                claims_remove: true,
                owns_foreign: false,
                updates: UpdateBehaviour::NotChecked,
            }
        }

        fn updates(mut self, updates: UpdateBehaviour) -> Self {
            self.updates = updates;
            self
        }

        fn behaviour(mut self, behaviour: Behaviour) -> Self {
            self.behaviour = behaviour;
            self
        }

        fn unavailable(mut self, reason: &str) -> Self {
            self.availability = AdapterAvailability::Unavailable {
                reason: reason.to_string(),
            };
            self
        }
    }

    fn sample(adapter: &'static str, name: &str) -> Component {
        Component {
            id: ComponentId::new(adapter, name),
            name: name.to_string(),
            version: Some("1.0-1".to_string()),
            description: None,
            category: ComponentCategory::Package,
            source: ComponentSource::Pacman {
                origin: PacmanOrigin::Foreign,
            },
            status: ComponentStatus::Installed,
            confidence: DetectionConfidence::Authoritative,
            capabilities: vec![ComponentCapability::Inspect],
            detection: DetectionMethod::command("pacman", vec!["-Q".to_string()]),
            installed_size: None,
            location: None,
            installed_at: None,
            depends_on: Vec::new(),
            required_by: Vec::new(),
            extra: Vec::new(),
        }
    }

    impl ComponentAdapter for Fake {
        fn id(&self) -> &'static str {
            self.id
        }

        fn display_name(&self) -> &'static str {
            self.id
        }

        fn description(&self) -> &'static str {
            "fake adapter"
        }

        fn capabilities(&self) -> Vec<ComponentCapability> {
            vec![ComponentCapability::Inspect]
        }

        fn status(&self) -> AdapterStatus {
            AdapterStatus {
                id: self.id.to_string(),
                display_name: self.id.to_string(),
                description: "fake adapter".to_string(),
                availability: self.availability.clone(),
                tool: None,
                tool_version: None,
                capabilities: vec![ComponentCapability::Inspect],
                commands: vec!["fake --list".to_string()],
                notes: Vec::new(),
            }
        }

        fn list(&self) -> Result<Vec<Component>, AdapterError> {
            match self.behaviour {
                Behaviour::Empty => Ok(Vec::new()),
                Behaviour::One => Ok(vec![sample(self.id, "shared-name")]),
                Behaviour::ClaimsForeignIdentity => Ok(vec![sample("pacman", "shared-name")]),
                Behaviour::Fails => Err(AdapterError::Other("boom".to_string())),
                Behaviour::Panics => panic!("adapter exploded"),
            }
        }

        fn details(&self, native_id: &str) -> Result<Option<Component>, AdapterError> {
            Ok(Some(sample(self.id, native_id)))
        }

        fn supports(&self, component: &Component, kind: OperationKind) -> bool {
            if !self.claims_remove || kind != OperationKind::Remove {
                return false;
            }
            let foreign = matches!(
                component.source,
                ComponentSource::Pacman {
                    origin: PacmanOrigin::Foreign
                }
            );
            if self.owns_foreign { foreign } else { !foreign }
        }

        fn plan_operation(
            &self,
            _request: &OperationRequest,
            _component: &Component,
        ) -> Result<OperationPlan, AdapterError> {
            Err(AdapterError::unsupported(self.id, "plan"))
        }

        fn execute(&self, _plan: &OperationPlan) -> Result<OperationOutcome, AdapterError> {
            Err(AdapterError::unsupported(self.id, "execute"))
        }

        fn available_updates(&self) -> Result<UpdateReport, AdapterError> {
            match self.updates {
                UpdateBehaviour::NotChecked => {
                    Ok(UpdateReport::not_checked(self.id, NOT_CHECKED_REASON))
                }
                UpdateBehaviour::One => {
                    let mut report = UpdateReport::new(self.id);
                    report.updates.push(AvailableUpdate {
                        component: ComponentId::new("pacman", "btop"),
                        name: "btop".to_string(),
                        installed_version: Some("1.4.0-1".to_string()),
                        available_version: Some("1.5.0-1".to_string()),
                        actionability: UpdateActionability::SystemWide {
                            provider: "pacman".to_string(),
                        },
                        detected_by: "checkupdates".to_string(),
                    });
                    Ok(report)
                }
                UpdateBehaviour::Fails => Err(AdapterError::Other("boom".to_string())),
                UpdateBehaviour::Panics => panic!("update check exploded"),
                UpdateBehaviour::Misattributed => {
                    Ok(UpdateReport::not_checked("someone-else", "invented"))
                }
            }
        }
    }

    fn registry(fakes: Vec<Fake>) -> AdapterRegistry {
        AdapterRegistry::new(
            fakes
                .into_iter()
                .map(|fake| Box::new(fake) as Box<dyn ComponentAdapter>)
                .collect(),
        )
        .expect("registry")
    }

    #[test]
    fn rejects_two_adapters_with_the_same_id() {
        let error = AdapterRegistry::new(vec![
            Box::new(Fake::new("pacman")) as Box<dyn ComponentAdapter>,
            Box::new(Fake::new("pacman")) as Box<dyn ComponentAdapter>,
        ])
        .err()
        .expect("duplicate id must be refused");
        assert_eq!(
            error,
            RegistryError::DuplicateAdapterId {
                id: "pacman".to_string()
            }
        );
    }

    #[test]
    fn a_missing_tool_does_not_stop_the_other_adapters() {
        let snapshot = registry(vec![
            Fake::new("pacman").behaviour(Behaviour::One),
            Fake::new("flatpak").unavailable("flatpak was not found"),
        ])
        .load_all();

        assert_eq!(snapshot.components.len(), 1);
        assert!(snapshot.failures.is_empty(), "unavailable is not a failure");
        let flatpak = snapshot
            .statuses
            .iter()
            .find(|status| status.id == "flatpak")
            .expect("status");
        assert!(!flatpak.available());
        assert_eq!(
            flatpak.availability,
            AdapterAvailability::Unavailable {
                reason: "flatpak was not found".to_string()
            }
        );
    }

    #[test]
    fn an_erroring_adapter_does_not_prevent_the_others_from_loading() {
        let snapshot = registry(vec![
            Fake::new("broken").behaviour(Behaviour::Fails),
            Fake::new("pacman").behaviour(Behaviour::One),
        ])
        .load_all();

        assert_eq!(snapshot.components.len(), 1);
        assert_eq!(snapshot.failures.len(), 1);
        assert_eq!(snapshot.failures[0].adapter, "broken");
        assert_eq!(snapshot.failures[0].stage, "list");
    }

    #[test]
    fn a_panicking_adapter_is_contained() {
        let snapshot = registry(vec![
            Fake::new("explosive").behaviour(Behaviour::Panics),
            Fake::new("pacman").behaviour(Behaviour::One),
        ])
        .load_all();

        assert_eq!(snapshot.components.len(), 1);
        assert_eq!(snapshot.failures.len(), 1);
        assert!(snapshot.failures[0].message.contains("panicked"));
    }

    #[test]
    fn the_same_identity_claimed_twice_is_reported_not_duplicated() {
        let snapshot = registry(vec![
            Fake::new("pacman").behaviour(Behaviour::One),
            Fake::new("aur").behaviour(Behaviour::ClaimsForeignIdentity),
        ])
        .load_all();

        assert_eq!(snapshot.components.len(), 1);
        assert_eq!(snapshot.duplicates.len(), 1);
        assert_eq!(snapshot.duplicates[0].id.to_string(), "pacman:shared-name");
        assert_eq!(snapshot.duplicates[0].kept, "pacman");
        assert_eq!(snapshot.duplicates[0].rejected, "aur");
    }

    #[test]
    fn the_same_name_in_two_ecosystems_is_two_components() {
        let snapshot = registry(vec![
            Fake::new("pacman").behaviour(Behaviour::One),
            Fake::new("flatpak").behaviour(Behaviour::One),
        ])
        .load_all();

        assert_eq!(snapshot.components.len(), 2);
        assert!(snapshot.duplicates.is_empty());
    }

    #[test]
    fn an_operation_has_exactly_one_provider() {
        let with_aur = registry(vec![
            Fake::new("pacman"),
            Fake {
                id: "aur",
                availability: AdapterAvailability::Available,
                behaviour: Behaviour::Empty,
                claims_remove: true,
                owns_foreign: true,
                updates: UpdateBehaviour::NotChecked,
            },
        ]);
        let foreign = sample("pacman", "some-aur-pkg");
        let provider = with_aur
            .operation_provider(&foreign, OperationKind::Remove)
            .expect("provider");
        assert_eq!(provider.id(), "aur");

        let ambiguous = registry(vec![Fake::new("pacman"), Fake::new("flatpak")]);
        let official = Component {
            source: ComponentSource::Pacman {
                origin: PacmanOrigin::Official {
                    repo: Some("extra".into()),
                },
            },
            ..sample("pacman", "btop")
        };
        let error = ambiguous
            .operation_provider(&official, OperationKind::Remove)
            .err()
            .expect("ambiguity");
        assert!(matches!(error, ProviderError::Ambiguous { .. }));
    }

    #[test]
    fn no_provider_means_the_action_is_not_offered() {
        let no_remove = registry(vec![Fake {
            claims_remove: false,
            ..Fake::new("pacman")
        }]);
        let error = no_remove
            .operation_provider(&sample("pacman", "btop"), OperationKind::Remove)
            .err()
            .expect("no provider");
        assert!(matches!(error, ProviderError::NoProvider { .. }));
    }

    #[test]
    fn a_source_that_does_not_check_updates_never_reads_as_up_to_date() {
        let snapshot = registry(vec![Fake::new("cargo")]).available_updates();

        assert_eq!(snapshot.pending(), 0);
        assert!(
            !snapshot.is_up_to_date(),
            "nothing was asked, nothing was found"
        );
        assert_eq!(snapshot.reports.len(), 1);
        assert_eq!(snapshot.reports[0].adapter, "cargo");
        assert_eq!(
            snapshot.reports[0].undetermined,
            vec![NOT_CHECKED_REASON.to_string()]
        );
    }

    #[test]
    fn an_unavailable_integration_contributes_its_own_reason() {
        let snapshot = registry(vec![
            Fake::new("flatpak").unavailable("flatpak was not found"),
        ])
        .available_updates();

        assert!(snapshot.failures.is_empty(), "unavailable is not a failure");
        assert_eq!(snapshot.reports.len(), 1);
        assert_eq!(
            snapshot.reports[0].undetermined,
            vec!["flatpak was not found".to_string()]
        );
        assert!(
            !snapshot.is_up_to_date(),
            "a missing integration cannot make the machine look current"
        );
    }

    #[test]
    fn a_failing_check_is_a_failure_of_this_stage_and_not_a_crash() {
        let snapshot = registry(vec![
            Fake::new("broken").updates(UpdateBehaviour::Fails),
            Fake::new("explosive").updates(UpdateBehaviour::Panics),
            Fake::new("pacman").updates(UpdateBehaviour::One),
        ])
        .available_updates();

        assert_eq!(snapshot.failures.len(), 2);
        assert!(
            snapshot
                .failures
                .iter()
                .all(|failure| failure.stage == "updates")
        );
        assert!(
            snapshot.failures[1].message.contains("panicked"),
            "a panic is contained, never propagated: {:?}",
            snapshot.failures[1]
        );
        assert_eq!(snapshot.pending(), 1, "the working source still answers");
    }

    #[test]
    fn a_restricted_query_asks_only_that_adapter() {
        let registry = registry(vec![
            Fake::new("pacman").updates(UpdateBehaviour::One),
            Fake::new("explosive").updates(UpdateBehaviour::Panics),
        ]);

        let snapshot = registry
            .available_updates_for("pacman")
            .expect("pacman is registered");
        assert!(
            snapshot.failures.is_empty(),
            "another adapter was queried: {:?}",
            snapshot.failures
        );
        assert_eq!(snapshot.reports.len(), 1);
        assert_eq!(snapshot.reports[0].adapter, "pacman");

        assert!(
            registry.available_updates_for("nope").is_none(),
            "an unknown id cannot be answered with an empty answer that reads as up to date"
        );
    }

    #[test]
    fn a_report_is_attributed_to_the_adapter_that_answered() {
        let registry = registry(vec![
            Fake::new("pacman").updates(UpdateBehaviour::Misattributed),
        ]);
        let snapshot = registry.available_updates();

        assert_eq!(
            snapshot.reports[0].adapter, "pacman",
            "provenance is what the registry resolved, not what the adapter declared"
        );
        assert_eq!(
            snapshot.reports[0].undetermined,
            vec!["invented".to_string()]
        );
    }
}
