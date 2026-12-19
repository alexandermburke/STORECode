use anyhow::Result;
use std::{collections::BTreeSet, fs};
use store_code_core::review::ReviewStatus;
use store_code_git::{
    changeset::Changeset,
    plan::{shortlist, topic_picks},
    topics::Topic,
    Repo,
};

#[test]
fn topics_follow_the_edits_and_keep_test_data_separate() -> Result<()> {
    use Topic::*;
    let dir = tempfile::tempdir()?;
    let repo = Repo::init_empty(dir.path())?;
    let cases = [
        ("card.tsx", "return <Card />;", Ui),
        ("style.css", "body { color: red; }", Ui),
        ("dialog.rs", "div().text_color(rgb(123))", Ui),
        ("card.swift", "VStack { Spacer() }", Ui),
        ("hud.luau", "frame.Size = UDim2.fromScale(1, 0)", Ui),
        ("bindings.rs", "pub trait Renderer {}", Architecture),
        ("routes.java", "@GetMapping(\"/orders\")", Network),
        ("calc.py", "return area/height", Math),
        ("rules.js", "if (enabled) return update();", Logic),
        ("server.rs", "#[authorize(role)]", Security),
        (
            "setup.sql",
            "ALTER TABLE users ADD COLUMN status TEXT;",
            Data,
        ),
        (
            "memo.ts",
            "const sum = useMemo(compute, [price]);",
            Performance,
        ),
        ("work.go", "worker := pool.Mutex{}", Concurrency),
        ("Dockerfile", "FROM base", Infrastructure),
        ("auth.test.ts", "await fetch('/api');", Tests),
        (
            "internal.rs",
            "#[cfg(test)]\nmod tests {\n fn sample() { fetch(); }\n}",
            Tests,
        ),
    ];
    for (path, text, _) in cases {
        fs::write(dir.path().join(path), text)?;
    }
    for path in [
        "notes.md",
        "request.generated.ts",
        "fixture.ts",
        "comments.ts",
        "string.ts",
    ] {
        let body = match path {
            "comments.ts" => "// fetch('/api')",
            "string.ts" => "const example = \"fetch(endpoint)\";",
            _ => "fetch(endpoint)",
        };
        fs::write(dir.path().join(path), body)?;
    }
    let mut review = Changeset::default();
    review.refresh(repo.root(), "HEAD")?;
    for (path, _, topic) in cases {
        let topics = &review.diff(path, true).blocks[0].topics;
        assert!(topics.contains(&topic), "{path} {topics:?}");
    }
    let network = topic_picks(&review, true, &BTreeSet::from([Network]));
    let ui = &review.diff("style.css", true).blocks[0];
    assert!(ui.topics.contains(&Ui));
    assert!(ui.agent_note().is_none());
    let policy = &review.diff("server.rs", true).blocks[0];
    assert!(policy.decision && policy.topics.contains(&Security));
    assert!(policy.agent_note().is_none());
    assert_eq!(network.len(), 1);
    assert_eq!(network[0].path, "routes.java");
    Ok(())
}

#[test]
fn copy_edits_and_markdown_stay_out_of_every_topic() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = Repo::init_empty(dir.path())?;
    let write = |path: &str, text: &str| fs::write(dir.path().join(path), text);
    write(
        "view.rs",
        "fn view() {\n    button(\"Save changes\", false);\n}\n",
    )?;
    write("keys.rs", "fn key() {\n    get(\"user_id\");\n}\n")?;
    write("README.md", "Use fetch(url) to load data.\n")?;
    repo.git(&["add", "-A"])?;
    repo.git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.com",
        "commit",
        "-qm",
        "base",
    ])?;
    write(
        "view.rs",
        "fn view() {\n    button(\"Save your work\", false); // reworded\n}\n",
    )?;
    write("keys.rs", "fn key() {\n    get(\"account_id\");\n}\n")?;
    write("README.md", "Use fetch(url) and await it to load data.\n")?;
    let mut review = Changeset::default();
    review.refresh(repo.root(), "HEAD")?;
    let all = BTreeSet::from(Topic::ALL);
    let picks = topic_picks(&review, true, &all);
    assert_eq!(picks.len(), 1, "{picks:?}");
    assert_eq!(picks[0].path, "keys.rs");
    for path in ["view.rs", "README.md"] {
        assert!(
            review
                .diff(path, true)
                .blocks
                .iter()
                .all(|b| !b.worth_focus()),
            "{path}"
        );
    }
    assert!(review.diff("keys.rs", true).blocks[0].worth_focus());
    Ok(())
}

#[test]
fn topic_union_includes_every_match_once_and_respects_review_state() -> Result<()> {
    use Topic::*;
    let dir = tempfile::tempdir()?;
    let repo = Repo::init_empty(dir.path())?;
    for i in 0..5 {
        fs::write(dir.path().join(format!("{i}.ts")), "await fetch(url);\n")?;
    }
    let mut review = Changeset::default();
    review.refresh(repo.root(), "HEAD")?;
    let topics = BTreeSet::from([Network, Concurrency]);
    let all = topic_picks(&review, true, &topics);
    assert_eq!(all.len(), 5);
    assert_eq!(all, topic_picks(&review, true, &BTreeSet::from([Network])));
    assert!(topic_picks(&review, true, &BTreeSet::new()).is_empty());
    assert!(shortlist(&review, true).is_empty());
    assert_eq!(review.status("0.ts"), ReviewStatus::Pending);
    review.toggle("0.ts");
    assert_eq!(topic_picks(&review, true, &topics), all[1..]);
    assert_eq!(topic_picks(&review, false, &topics), all);
    fs::write(dir.path().join("0.ts"), "return enabled;\n")?;
    review.refresh(repo.root(), "HEAD")?;
    // The removed request is a network change only since review.
    assert_eq!(topic_picks(&review, true, &topics), all);
    assert_eq!(topic_picks(&review, false, &topics), all[1..]);
    Ok(())
}

#[test]
fn import_edits_never_enter_focus_even_when_every_topic_is_selected() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = Repo::init_empty(dir.path())?;
    let cases = [
        ("showcase.tsx", "import { Play, Smartphone } from 'lucide-react';\nimport Image from 'next/image';\nimport { useRef, useState } from 'react';\n", "import { Pause, Play, Smartphone } from 'lucide-react';\nimport Image from 'next/image';\nimport { useEffect, useRef, useState } from 'react';\n"),
        ("security.test.ts", "import {\n  A,\n  B,\n  C,\n  D,\n  auth,\n  E,\n  F,\n  G,\n  H,\n} from 'client';\n", "import {\n  A,\n  B,\n  C,\n  D,\n  router,\n  E,\n  F,\n  G,\n  H,\n} from 'client';\n"),
        ("policy.rs", "use crate::auth::authorize;\n", "use crate::auth::{\n    authorize,\n    require_permission,\n};\n"),
        ("loader.py", "from api import (\n  fetch,\n  cache,\n)\n", "import requests\n"),
        ("module.go", "import \"os\"\n", "import (\n  \"net/http\"\n  \"sync\"\n)\n"),
        ("client.swift", "import SwiftUI\n", "import Foundation\n"),
        ("main.cpp", "#include <iostream>\n", "#include <thread>\n"),
    ];
    for (path, before, _) in cases {
        fs::write(dir.path().join(path), before)?;
    }
    repo.git(&["add", "-A"])?;
    repo.git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.com",
        "commit",
        "-qm",
        "base",
    ])?;
    for (path, _, after) in cases {
        fs::write(dir.path().join(path), after)?;
    }
    let mut review = Changeset::default();
    review.refresh(dir.path(), "HEAD")?;
    for since in [true, false] {
        assert!(shortlist(&review, since).is_empty());
        let all = topic_picks(&review, since, &BTreeSet::from(Topic::ALL));
        assert!(all.is_empty(), "{all:?}");
        for (path, _, _) in cases {
            let diff = review.diff(path, since);
            assert!(diff.added > 0 && diff.removed > 0);
            assert!(
                diff.blocks.iter().all(|block| !block.worth_focus()),
                "{path}"
            );
        }
    }
    assert!(repo
        .review_note(&review.base, "showcase.tsx", 1, "Import a pause icon")
        .is_err());
    review.toggle("showcase.tsx");
    fs::write(
        dir.path().join("showcase.tsx"),
        "import { Pause, Play } from 'lucide-react';\n",
    )?;
    review.refresh(dir.path(), "HEAD")?;
    assert!(topic_picks(&review, true, &BTreeSet::from(Topic::ALL)).is_empty());
    Ok(())
}

#[test]
fn imports_do_not_mask_behavior_or_supply_topics_to_a_mixed_step() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = Repo::init_empty(dir.path())?;
    fs::write(
        dir.path().join("card.tsx"),
        "import { fetch, authorize } from 'client';\nif (ready) return render();\n",
    )?;
    fs::write(
        dir.path().join("lazy.ts"),
        "const view = await import('./card');\n",
    )?;
    let mut review = Changeset::default();
    review.refresh(repo.root(), "HEAD")?;
    assert_eq!(
        review.diff("card.tsx", true).blocks[0].topics,
        [Topic::Logic]
    );
    assert!(review.diff("lazy.ts", true).blocks[0]
        .topics
        .contains(&Topic::Concurrency));
    Ok(())
}
