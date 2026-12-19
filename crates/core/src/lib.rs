//! Task, agent and review types. Keep UI and IO separate.

pub mod document;
pub mod review;
pub mod tree;

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// CLI for this task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AgentKind {
    ClaudeCode,
    Codex,
    /// Launch another ACP agent by command.
    Other,
}

impl AgentKind {
    /// Terminal command to start the agent.
    pub fn default_command(self) -> &'static str {
        match self {
            AgentKind::ClaudeCode => "claude",
            AgentKind::Codex => "codex",
            AgentKind::Other => "",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AgentKind::ClaudeCode => "Claude",
            AgentKind::Codex => "Codex",
            AgentKind::Other => "Agent",
        }
    }
}

/// Apply the user's permission choice at launch.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentAccess {
    /// Use the CLI's own permissions.
    #[default]
    Ask,
    /// Let the provider review permission prompts.
    ApproveForMe,
    /// Skip permission prompts and the sandbox.
    Full,
}

impl AgentAccess {
    pub const ALL: [Self; 3] = [Self::Ask, Self::ApproveForMe, Self::Full];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask first",
            Self::ApproveForMe => "Approve for me",
            Self::Full => "Full access",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Ask => "Use your Codex and Claude settings",
            Self::ApproveForMe => "Automatic review, asks only when needed",
            Self::Full => "Never asks, no sandbox",
        }
    }
}

/// Empty fields inherit the user's CLI configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelSettings {
    pub model: String,
    pub effort: String,
    pub speed: String,
}

/// Snapshot these together before starting any members of a team.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentSettings {
    pub access: AgentAccess,
    pub codex: ModelSettings,
    pub claude: ModelSettings,
}

/// Task status on the Mission Control board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TaskStatus {
    Queued,
    Running,
    /// Waiting for permission.
    Blocked,
    /// Ready for review.
    WaitingOnMe,
    Approved,
    Merged,
    Discarded,
}

impl TaskStatus {
    /// Show this task in the "waiting on me" inbox.
    pub fn needs_me(self) -> bool {
        matches!(self, TaskStatus::Blocked | TaskStatus::WaitingOnMe)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Risk {
    Low,
    Medium,
    High,
}

/// An agent task in its own Git worktree.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub id: u32,
    pub title: String,
    pub goal: String,
    pub agent: AgentKind,
    pub status: TaskStatus,
    pub base_branch: String,
    /// Task branch, like `agent/14`.
    pub branch: String,
    pub worktree: PathBuf,
    pub risk: Risk,
}

impl Task {
    pub fn branch_name(id: u32) -> String {
        format!("agent/{id}")
    }
}

/// Review decision for one hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HunkDecision {
    Pending,
    Accepted,
    Rejected,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inbox_filter() {
        assert!(TaskStatus::WaitingOnMe.needs_me());
        assert!(TaskStatus::Blocked.needs_me());
        assert!(!TaskStatus::Running.needs_me());
    }

    #[test]
    fn branch_naming() {
        assert_eq!(Task::branch_name(14), "agent/14");
    }
}
