//! Match activity words to a picture. Keep the lotus if nothing matches.
use crate::orchestrate::{Group, Row};
use crate::relay::StepState;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Scene {
    #[default]
    Lotus,
    Read,
    Search,
    Plan,
    Code,
    Debug,
    Test,
    Build,
    Paint,
    Write,
    Data,
    Team,
    /// Waiting for the reviewer's answer.
    Ask,
    Blocked,
    Done,
}

impl Scene {
    pub const ALL: [Scene; 15] = [
        Scene::Lotus,
        Scene::Read,
        Scene::Search,
        Scene::Plan,
        Scene::Code,
        Scene::Debug,
        Scene::Test,
        Scene::Build,
        Scene::Paint,
        Scene::Write,
        Scene::Data,
        Scene::Team,
        Scene::Ask,
        Scene::Blocked,
        Scene::Done,
    ];

    /// Caption for this picture.
    pub fn label(self) -> &'static str {
        match self {
            Scene::Lotus => "working",
            Scene::Read => "reading",
            Scene::Search => "searching",
            Scene::Plan => "planning",
            Scene::Code => "coding",
            Scene::Debug => "fixing",
            Scene::Test => "testing",
            Scene::Build => "building",
            Scene::Paint => "artwork",
            Scene::Write => "writing",
            Scene::Data => "data",
            Scene::Team => "coordinating",
            Scene::Ask => "question for you",
            Scene::Blocked => "blocked",
            Scene::Done => "done",
        }
    }
}

/// Agent picture and plan progress from 0 to 1. No plan means unknown progress.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shot {
    pub agent: String,
    pub scene: Scene,
    pub steps: Option<(usize, usize)>,
}

impl Shot {
    pub fn progress(&self) -> Option<f32> {
        self.steps
            .map(|(done, total)| done as f32 / total.max(1) as f32)
    }
}

/// Drop the trailing "e" from activity stems.
const SPECIFIC: [(Scene, &[&str]); 11] = [
    (
        Scene::Debug,
        &["debug", "debugg", "fix", "bug", "diagnos", "crash"],
    ),
    (
        Scene::Test,
        &["test", "verify", "verifi", "validat", "check", "assert"],
    ),
    (
        Scene::Build,
        &["build", "compil", "packag", "deploy", "releas", "bundl"],
    ),
    (
        Scene::Paint,
        &[
            "textur", "imag", "icon", "art", "sprit", "styl", "draw", "paint", "design", "animat",
        ],
    ),
    (
        Scene::Write,
        &["writ", "document", "doc", "readm", "changelog", "draft"],
    ),
    (
        Scene::Data,
        &["databas", "schema", "migrat", "migration", "sql", "query"],
    ),
    (
        Scene::Search,
        &["search", "investigat", "find", "trac", "grep", "explor"],
    ),
    (
        Scene::Read,
        &["read", "review", "research", "study", "inspect", "audit"],
    ),
    (Scene::Plan, &["plan", "plann", "scop", "outlin"]),
    (
        Scene::Team,
        &["coordinat", "assign", "delegat", "wait", "merg", "integrat"],
    ),
    (
        Scene::Code,
        &["wir", "implement", "refactor", "cod", "port", "renam"],
    ),
];

/// Use generic verbs for code only if nothing else matches.
const GENERAL: [&str; 9] = [
    "add", "updat", "edit", "chang", "creat", "mak", "remov", "mov", "replac",
];

fn is(word: &str, stem: &str) -> bool {
    word.strip_prefix(stem)
        .is_some_and(|end| matches!(end, "" | "e" | "s" | "es" | "ed" | "er" | "ing"))
}

/// Use the first specific match.
pub fn classify(text: &str) -> Scene {
    let text = text.to_lowercase();
    let words = || {
        text.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
    };
    words()
        .find_map(|word| {
            SPECIFIC
                .iter()
                .find(|(_, stems)| stems.iter().any(|stem| is(word, stem)))
                .map(|(scene, _)| *scene)
        })
        .or_else(|| {
            words()
                .any(|word| GENERAL.iter().any(|stem| is(word, stem)))
                .then_some(Scene::Code)
        })
        .unwrap_or_default()
}

fn shot(row: &Row) -> Shot {
    let scene = match (row.group, &row.status) {
        (Group::NeedsYou, _) => Scene::Ask,
        (Group::Blocked, _) => Scene::Blocked,
        (Group::ReadyForReview, _) => Scene::Done,
        (_, Some(status)) => match classify(&status.activity) {
            Scene::Lotus => status
                .plan
                .iter()
                .find(|step| step.state == StepState::Active)
                .map(|step| classify(&step.text))
                .unwrap_or_default(),
            scene => scene,
        },
        _ => Scene::Lotus,
    };
    Shot {
        agent: row.name.clone(),
        scene,
        steps: row.progress(),
    }
}

/// Show the selected agent or rotate through active agents.
/// Show finished agents once nobody is working or waiting.
pub fn shots(rows: &[Row], selected: Option<&str>) -> Vec<Shot> {
    if let Some(row) = rows.iter().find(|r| Some(r.name.as_str()) == selected) {
        return if row.group == Group::Exited {
            Vec::new()
        } else {
            vec![shot(row)]
        };
    }
    let of = |groups: &[Group]| -> Vec<Shot> {
        rows.iter()
            .filter(|r| groups.contains(&r.group))
            .map(shot)
            .collect()
    };
    let busy = of(&[Group::NeedsYou, Group::Blocked, Group::Working]);
    if busy.is_empty() {
        of(&[Group::ReadyForReview])
    } else {
        busy
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relay::{AgentState, PlanItem, Status};

    #[test]
    fn the_first_specific_word_picks_the_scene() {
        for (text, scene) in [
            (
                "Wiring the gate into all base classes; claude-2 is building textures",
                Scene::Code,
            ),
            ("Adding pizzeria block textures", Scene::Paint),
            ("Running the parser tests", Scene::Test),
            ("Reading AGENTS.md", Scene::Read),
            ("Fixing a failing test", Scene::Debug),
            ("Updating the config", Scene::Code),
            ("Waiting for claude-2", Scene::Team),
            ("Ready soon", Scene::Lotus),
            ("", Scene::Lotus),
        ] {
            assert_eq!(classify(text), scene, "{text}");
        }
    }

    fn row(name: &str, group: Group, activity: &str) -> Row {
        let step = |text: &str, state| PlanItem {
            text: text.into(),
            state,
        };
        Row {
            name: name.into(),
            provider: "claude".into(),
            lead: false,
            running: true,
            group,
            activity: None,
            unread_preview: None,
            unread: 0,
            status: Some(Status {
                state: AgentState::Working,
                activity: activity.into(),
                question: None,
                suggested_reply: None,
                summary: None,
                plan: vec![
                    step("Read the code", StepState::Done),
                    step("Compile it", StepState::Active),
                ],
                files: Vec::new(),
                checks: Vec::new(),
                revision: 0,
            }),
        }
    }

    #[test]
    fn busy_agents_take_turns_before_finished_ones() {
        let rows = [
            row("a", Group::NeedsYou, "Testing"),
            row("b", Group::ReadyForReview, "Testing"),
            row("c", Group::Working, "On step two"),
        ];
        let all = shots(&rows, None);
        let seen: Vec<_> = all.iter().map(|s| (s.agent.as_str(), s.scene)).collect();
        // Use the active step if the activity is vague.
        assert_eq!(seen, [("a", Scene::Ask), ("c", Scene::Build)]);
        assert_eq!(all[1].progress(), Some(0.5));
        assert_eq!(shots(&rows[1..2], None)[0].scene, Scene::Done);
        assert_eq!(shots(&rows, Some("b"))[0].agent, "b");
        let mut quiet = row("d", Group::Working, "Testing");
        quiet.status = None;
        assert_eq!(shots(&[quiet], None)[0].scene, Scene::Lotus);
        assert!(shots(&[], None).is_empty());
    }
}
