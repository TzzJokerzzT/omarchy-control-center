//! Domain layer: models and rules that never spawn a process or touch the terminal.

mod adapter;
mod component;
mod error;
mod operation;
mod reclaim;
mod update;

pub use adapter::{AdapterAvailability, AdapterStatus, ComponentAdapter};
pub use component::{
    Component, ComponentCapability, ComponentCategory, ComponentId, ComponentSource,
    ComponentStatus, DetailField, DetectionConfidence, DetectionMethod, InstallScope, PacmanOrigin,
    ResourceKind, SourceGroup, UNAVAILABLE, ZshManager, format_size, shown,
};
pub use error::AdapterError;
pub use operation::{
    OperationKind, OperationOutcome, OperationPlan, OperationRequest, PlannedCommand, SUDO,
    tail_text,
};
pub use reclaim::{Quarantined, ReclaimError, ReclaimTarget, path_size};
pub use update::{
    AvailableUpdate, NOT_CHECKED_REASON, UpdateActionability, UpdateReport,
    parse_version_transitions, transitions_or_reason,
};
