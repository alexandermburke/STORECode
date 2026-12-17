//! Domain types for STORE Code. No UI, no IO.
//!
//! Everything the app shows (tasks, agents, review state) is modeled here so
//! the UI layer stays a thin shell and can be swapped if needed.

pub mod document;
pub mod review;
pub mod tree;

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Which CLI agent runs a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AgentKind {
    ClaudeCode,
    Codex,
    /// Any other ACP-compatible agent, launched by command.
    Other,
}

impl AgentKind {
    /// The command used to start the agent in a terminal.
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

/// How much an agent may do before it asks. Chosen by the user and applied
/// when a session starts.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentAccess {
    /// Each CLI keeps its own configured permissions.
    #[default]
    Ask,
    /// The provider's automatic reviewer answers permission prompts.
    ApproveForMe,
    /// No permission prompts and no sandbox.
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

/// Where a task sits on the Mission Control board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TaskStatus {
    Queued,
    Running,
    /// The agent needs a permission decision from the user.
    Blocked,
    /// Agent finished; waiting on the user's review.
    WaitingOnMe,
    Approved,
    Merged,
    Discarded,
}

impl TaskStatus {
    /// True when the task should appear in the "waiting on me" inbox.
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

/// One unit of agent work, isolated in its own git worktree.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub id: u32,
    pub title: String,
    pub goal: String,
    pub agent: AgentKind,
    pub status: TaskStatus,
    pub base_branch: String,
    /// Branch created for the task, e.g. `agent/14`.
    pub branch: String,
    pub worktree: PathBuf,
    pub risk: Risk,
}

impl Task {
    pub fn branch_name(id: u32) -> String {
        format!("agent/{id}")
    }
}

/// Review decision on a single hunk.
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
