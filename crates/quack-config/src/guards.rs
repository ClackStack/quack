//! Declarative, dose-capped runtime guard settings.
//!
//! Guards inject zero tokens into the opening prompt and fire only when a watched runtime
//! state occurs (repeated identical calls, read/failure cycles, direct shell file patching,
//! or unverified edits). Profiles can override any field under `[guards]`, and
//! `config.toml` overrides the profile under `[agent.guards]`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Resolved runtime guard limits for a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Guards {
    /// Master switch. `false` disables all advisory runtime nudges.
    pub enabled: bool,
    /// Consecutive identical calls (or consecutive failures on the same target) before
    /// injecting a short change-of-approach note. `0` disables repeat nudges.
    pub repeat_limit: u32,
    /// Maximum cycle-detector notes injected in one turn. `0` disables cycle notes.
    pub cycle_max_doses: u32,
    /// Maximum nudges per turn when a shell command modifies workspace code files while a
    /// dedicated edit tool is available. `0` disables shell-patch nudges.
    pub shell_patch_max_doses: u32,
    /// Maximum completion-time verification reminders per editing turn. `0` disables them.
    pub verification_max_doses: u32,
    /// When existing checks pass after non-trivial production code edits with no new or
    /// updated test recognised, nudge once (within `verification_max_doses`) for a
    /// falsifying test input covering edge cases.
    pub require_new_test: bool,
}

impl Default for Guards {
    fn default() -> Self {
        Self {
            enabled: true,
            repeat_limit: 3,
            cycle_max_doses: 2,
            shell_patch_max_doses: 1,
            verification_max_doses: 1,
            require_new_test: true,
        }
    }
}

impl Guards {
    pub fn effective_repeat_limit(self) -> usize {
        if self.enabled {
            self.repeat_limit as usize
        } else {
            0
        }
    }

    pub fn effective_cycle_doses(self) -> u32 {
        if self.enabled {
            self.cycle_max_doses
        } else {
            0
        }
    }

    pub fn effective_shell_patch_doses(self) -> u32 {
        if self.enabled {
            self.shell_patch_max_doses
        } else {
            0
        }
    }

    pub fn effective_verification_doses(self) -> u32 {
        if self.enabled {
            self.verification_max_doses
        } else {
            0
        }
    }

    pub fn effective_require_new_test(self) -> bool {
        self.enabled && self.require_new_test
    }
}

/// Optional per-profile (`[guards]`) or per-config (`[agent.guards]`) overrides.
/// Unset fields inherit the layer below (`config.toml` → `profile.toml` → compiled defaults).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct GuardOverrides {
    /// Disable or enable all advisory runtime nudges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Consecutive identical calls or target failures before nudging (`0` disables).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat_limit: Option<u32>,
    /// Maximum cycle-detector nudges per turn (`0` disables).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cycle_max_doses: Option<u32>,
    /// Maximum shell file-patching nudges per turn (`0` disables).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell_patch_max_doses: Option<u32>,
    /// Maximum post-edit verification reminders per turn (`0` disables).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_max_doses: Option<u32>,
    /// Nudge once when non-trivial production edits pass existing checks without any new
    /// or updated test.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub require_new_test: Option<bool>,
}

impl GuardOverrides {
    /// Apply set fields onto `base`.
    pub fn apply(&self, mut base: Guards) -> Guards {
        if let Some(v) = self.enabled {
            base.enabled = v;
        }
        if let Some(v) = self.repeat_limit {
            base.repeat_limit = v;
        }
        if let Some(v) = self.cycle_max_doses {
            base.cycle_max_doses = v;
        }
        if let Some(v) = self.shell_patch_max_doses {
            base.shell_patch_max_doses = v;
        }
        if let Some(v) = self.verification_max_doses {
            base.verification_max_doses = v;
        }
        if let Some(v) = self.require_new_test {
            base.require_new_test = v;
        }
        base
    }

    /// Resolve `compiled defaults → profile overrides → config overrides`.
    pub fn resolve(profile: &Self, config: &Self) -> Guards {
        let after_profile = profile.apply(Guards::default());
        config.apply(after_profile)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_overrides_profile_which_overrides_defaults() {
        let profile = GuardOverrides {
            enabled: Some(true),
            repeat_limit: Some(5),
            shell_patch_max_doses: Some(0),
            ..Default::default()
        };
        let config = GuardOverrides {
            repeat_limit: Some(2),
            require_new_test: Some(false),
            ..Default::default()
        };
        let resolved = GuardOverrides::resolve(&profile, &config);
        assert!(resolved.enabled);
        assert_eq!(resolved.repeat_limit, 2);
        assert_eq!(resolved.shell_patch_max_doses, 0);
        assert_eq!(resolved.cycle_max_doses, 2);
        assert_eq!(resolved.verification_max_doses, 1);
        assert!(!resolved.require_new_test);
    }

    #[test]
    fn master_switch_disables_all_effective_guards() {
        let g = Guards {
            enabled: false,
            ..Guards::default()
        };
        assert_eq!(g.effective_repeat_limit(), 0);
        assert_eq!(g.effective_cycle_doses(), 0);
        assert_eq!(g.effective_shell_patch_doses(), 0);
        assert_eq!(g.effective_verification_doses(), 0);
        assert!(!g.effective_require_new_test());
    }
}
