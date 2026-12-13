//! Pending updates: which installed components have a newer version, how that fact
//! was obtained, and who is allowed to apply it.
//!
//! The model exists to keep three things apart that look alike in a terminal:
//! "there is nothing pending", "this source cannot tell", and "this source can see
//! it, but no command here applies it". Collapsing any two of them into an empty
//! list would be a lie the interface could not warn about later.

use serde::{Deserialize, Serialize};

use crate::domain::ComponentId;

/// The reason an integration gives when it has no way to answer at all. It is a
/// shared constant so the interface can collapse every such source into one line
/// without losing the fact that they were considered.
pub const NOT_CHECKED_REASON: &str = "this integration does not check for updates";

/// How a pending update can actually be applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum UpdateActionability {
    /// The owning adapter updates this component on its own, one component at a
    /// time, with its own plan and its own confirmation.
    PerComponent { provider: String },
    /// Only a whole-system upgrade applies it. Arch does not support partial
    /// upgrades, so offering a per-package update would misdescribe the command
    /// that would actually run.
    SystemWide { provider: String },
    /// Visible for information only: nothing in this program applies it.
    Informational,
}

impl UpdateActionability {
    pub fn label(&self) -> &'static str {
        match self {
            Self::PerComponent { .. } => "per component",
            Self::SystemWide { .. } => "whole system",
            Self::Informational => "not applied here",
        }
    }
}

/// One component with a newer version waiting in its source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvailableUpdate {
    /// The installed component this update belongs to. A source that reports a
    /// package another adapter owns still names it exactly, so the two views never
    /// disagree about identity.
    pub component: ComponentId,
    pub name: String,
    pub installed_version: Option<String>,
    pub available_version: Option<String>,
    pub actionability: UpdateActionability,
    /// The exact command whose output produced this fact, for auditing.
    pub detected_by: String,
}

/// What one integration could see about pending updates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateReport {
    pub adapter: String,
    pub updates: Vec<AvailableUpdate>,
    /// Everything this source could not determine, with its reason. Never empty in
    /// place of a reason: an empty `updates` next to a non-empty `undetermined`
    /// means "not checked", not "up to date".
    pub undetermined: Vec<String>,
    pub notes: Vec<String>,
}

impl UpdateReport {
    pub fn new(adapter: impl Into<String>) -> Self {
        Self {
            adapter: adapter.into(),
            updates: Vec::new(),
            undetermined: Vec::new(),
            notes: Vec::new(),
        }
    }

    /// A source that cannot answer, saying why instead of reporting an empty list
    /// the interface could mistake for "nothing pending".
    pub fn not_checked(adapter: &str, reason: impl Into<String>) -> Self {
        let mut report = Self::new(adapter);
        report.undetermined.push(reason.into());
        report
    }

    /// `true` when this source answered without leaving anything undetermined.
    pub fn is_conclusive(&self) -> bool {
        self.undetermined.is_empty()
    }

    pub fn cannot_determine(&mut self, reason: impl Into<String>) {
        self.undetermined.push(reason.into());
    }
}

/// One `<name> <old> -> <new>` line: the shape `checkupdates`, `pacman -Qu`,
/// `yay -Qua` and `paru -Qua` all print.
///
/// The trailing `[2d18h]` age the AUR helpers append and any ANSI colour are
/// dropped, because neither is part of the version fact. A line that does not hold
/// a transition is skipped rather than guessed at: a warning printed on stdout must
/// never become a phantom update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionTransition {
    pub name: String,
    pub from: String,
    pub to: String,
}

pub fn parse_version_transitions(text: &str) -> Vec<VersionTransition> {
    let mut transitions = Vec::new();
    for line in text.lines() {
        let line = strip_ansi(line);
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((left, right)) = line.split_once("->") else {
            continue;
        };
        let mut left_fields = left.split_whitespace();
        let Some(name) = left_fields.next() else {
            continue;
        };
        let Some(from) = left_fields.next() else {
            continue;
        };
        let Some(to) = right.split_whitespace().next() else {
            continue;
        };
        transitions.push(VersionTransition {
            name: name.to_string(),
            from: from.to_string(),
            to: to.to_string(),
        });
    }
    transitions
}

/// Reads a `name old -> new` listing whose "nothing matched" case is a non-zero
/// exit rather than an error: `pacman -Qu` exits 1 when nothing is pending, and
/// the AUR helpers exit 0 or 1. Anything else, or a message on stderr, is returned
/// as the reason the question could not be answered, so the caller never publishes
/// an empty list it did not actually obtain.
pub fn transitions_or_reason(
    stdout: &str,
    stderr: &str,
    exit_code: Option<i32>,
    command: &str,
) -> Result<Vec<VersionTransition>, String> {
    let transitions = parse_version_transitions(stdout);
    if !transitions.is_empty() {
        return Ok(transitions);
    }
    // A message on stderr comes before the quiet exit codes: a tool that complained
    // and matched nothing did not prove that nothing is pending, and reporting that
    // as an empty answer is exactly the lie this module exists to prevent.
    let stderr = stderr.trim();
    if !stderr.is_empty() {
        return Err(format!("{command} reported: {stderr}"));
    }
    if matches!(exit_code, Some(0) | Some(1)) {
        return Ok(Vec::new());
    }
    Err(format!(
        "{command} exited with {exit_code:?} and printed nothing"
    ))
}

/// Removes ANSI SGR sequences so a colourised listing parses the same way as a
/// plain one. Only escape sequences are dropped: no other text is reinterpreted.
fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(character) = chars.next() {
        if character != '\u{1b}' {
            out.push(character);
            continue;
        }
        // An escape starts a sequence; consume CSI parameters until its final byte.
        for next in chars.by_ref() {
            if next.is_ascii_alphabetic() {
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_that_cannot_check_reports_a_reason_instead_of_an_empty_list() {
        let report = UpdateReport::not_checked("cargo", NOT_CHECKED_REASON);
        assert!(report.updates.is_empty());
        assert!(
            !report.is_conclusive(),
            "an unasked source is not up to date"
        );
        assert_eq!(report.undetermined, vec![NOT_CHECKED_REASON.to_string()]);
    }

    #[test]
    fn a_source_that_answered_yes_is_conclusive_and_may_be_empty() {
        let report = UpdateReport::new("flatpak");
        assert!(report.is_conclusive());
        assert!(report.updates.is_empty(), "asked and nothing pending");
    }

    #[test]
    fn parses_the_shape_checkupdates_and_the_aur_helpers_share() {
        let text = "\
btop 1.4.0-1 -> 1.5.0-1
cleecode-bin 0.30.2-1 -> 0.30.3-1 [2d18h]
";
        let transitions = parse_version_transitions(text);
        assert_eq!(transitions.len(), 2);
        assert_eq!(
            transitions[0],
            VersionTransition {
                name: "btop".to_string(),
                from: "1.4.0-1".to_string(),
                to: "1.5.0-1".to_string(),
            }
        );
        assert_eq!(transitions[1].name, "cleecode-bin");
        assert_eq!(
            transitions[1].to, "0.30.3-1",
            "the helper's age suffix is not part of the version"
        );
    }

    #[test]
    fn a_query_line_that_matched_nothing_is_not_a_failure() {
        // `pacman -Qu` exits 1 with no output when there is nothing to upgrade.
        let nothing = transitions_or_reason("", "", Some(1), "pacman -Qu");
        assert_eq!(nothing, Ok(Vec::new()));

        let answered = transitions_or_reason("btop 1.4.0-1 -> 1.5.0-1\n", "", Some(0), "yay -Qua");
        assert_eq!(answered.expect("parsed").len(), 1);
    }

    #[test]
    fn a_query_that_broke_becomes_a_reason_instead_of_an_empty_list() {
        let reason = transitions_or_reason(
            "",
            "error: failed to init transaction",
            Some(1),
            "paru -Qua",
        )
        .expect_err("a broken helper cannot answer");
        assert!(reason.contains("paru -Qua"), "{reason}");
        assert!(
            reason.contains("failed to init"),
            "the tool's own words survive: {reason}"
        );

        let silent = transitions_or_reason("", "", Some(4), "pacman -Qu")
            .expect_err("a non-conventional exit with no output is not nothing pending");
        assert!(silent.contains("printed nothing"), "{silent}");
    }

    #[test]
    fn colour_is_dropped_and_a_warning_is_never_read_as_an_update() {
        let text = "\u{1b}[0;32mbtop\u{1b}[m 1.4.0-1 -> 1.5.0-1\n\
                    warning: database file for 'core' does not exist\n\
                    error: nothing here\n";
        let transitions = parse_version_transitions(text);
        assert_eq!(transitions.len(), 1);
        assert_eq!(transitions[0].name, "btop");
        assert_eq!(transitions[0].to, "1.5.0-1");
        assert_eq!(
            transitions[0].from, "1.4.0-1",
            "the escape sequences leave nothing behind inside the version"
        );
    }
}
