//! What actually has to hold: prose survives, loose input canonicalises,
//! and nothing outside a known section is ever touched.

use uplink_md::{Actor, Config, Doc, Mark};

const UNIT: &str = r#"---
state: open
working: true
session: d8eed3fc
---

# Candle gap on resume

The aggregator keys on packet arrival, not exchange time. #feed #group/market-data

## Tasks

- [x] `@agent` write the candle aggregation [feed#134](https://github.com/acme/feed/pull/134)
- [ ] `@agent` backfill the gap bucket on resume [feed#141](https://github.com/acme/feed/pull/141)
- [ ] `@alex` review [feed#141](https://github.com/acme/feed/pull/141)
- [ ] `@you` set the retention config in AWS

## PRs

- [feed#141](https://github.com/acme/feed/pull/141) after [feed#134](https://github.com/acme/feed/pull/134)

## Notes

- [candle-gap § Root cause](../../notes/market-data/candle-gap.md#root-cause)
"#;

#[test]
fn reads_the_whole_unit() {
    let d = Doc::parse(UNIT);

    assert_eq!(d.front().get("session"), Some("d8eed3fc"));
    assert!(d.front().flag("working"));
    assert_eq!(d.title(), Some("Candle gap on resume"));
    let (above, below) = d.prose();
    assert!(above.starts_with("The aggregator keys"));
    assert!(below.starts_with("## PRs") && below.contains("## Notes"));
    assert_eq!(d.tags(), ["feed", "group/market-data"]);

    assert_eq!(d.progress(), (1, 4));
    assert_eq!(d.tasks()[2].actor, Actor::Person("alex".into()));
    assert_eq!(d.tasks()[3].actor, Actor::You);
    assert_eq!(
        d.tasks()[1].text,
        "backfill the gap bucket on resume [feed#141](https://github.com/acme/feed/pull/141)"
    );

    let (i, next) = d.next_task().unwrap();
    assert_eq!(i, 1);
    assert_eq!(next.refs[0].label(), "feed#141");

    assert_eq!(d.prs().len(), 1);
    assert_eq!(d.prs()[0].after[0].label(), "feed#134");
    assert_eq!(
        d.notes()[0].target,
        "../../notes/market-data/candle-gap.md#root-cause"
    );
}

#[test]
fn ticking_touches_one_byte_and_nothing_else() {
    let mut d = Doc::parse(UNIT);
    assert!(d.tick(1));

    let before = UNIT.replace("- [ ] `@agent` backfill", "- [x] `@agent` backfill");
    assert_eq!(d.source(), before, "only the marker may change");
    assert_eq!(d.progress(), (2, 4));
}

#[test]
fn loose_input_normalises() {
    let loose = "# Thing\n\n## Tasks\n\n* [x] agent: do the first bit\n- [ ] @alex review feed#141\n- [ ] **you** deploy it\n- [ ] fix: the parser crashes\n";
    let mut d = Doc::parse(loose);

    assert_eq!(d.tasks()[0].actor, Actor::Agent);
    assert_eq!(d.tasks()[1].actor, Actor::Person("alex".into()));
    assert_eq!(d.tasks()[2].actor, Actor::You);
    // An unknown lowercase word before a colon is not a person.
    assert_eq!(d.tasks()[3].actor, Actor::You);
    assert_eq!(d.tasks()[3].text, "fix: the parser crashes");

    d.normalise();
    assert_eq!(
        d.source(),
        "# Thing\n\n## Tasks\n\n- [x] `@agent` do the first bit\n- [ ] `@alex` review feed#141\n- [ ] `@you` deploy it\n- [ ] `@you` fix: the parser crashes\n"
    );
}

#[test]
fn normalise_is_idempotent() {
    let mut once = Doc::parse(UNIT);
    once.normalise();
    let mut twice = Doc::parse(once.source());
    twice.normalise();
    assert_eq!(once.source(), twice.source());
}

#[test]
fn checkboxes_outside_tasks_are_prose() {
    let src = "# Thing\n\nSome prose.\n\n## Notes\n\n- [ ] not a task\n\n## Tasks\n\n- [ ] `@you` a real one\n";
    let mut d = Doc::parse(src);
    assert_eq!(d.tasks().len(), 1);

    d.normalise();
    assert!(d.source().contains("- [ ] not a task"), "prose untouched");
}

#[test]
fn fenced_blocks_are_never_touched() {
    let src = "# Thing\n\n## Tasks\n\n```md\n- [ ] agent: an example in a fence\n```\n\n- [ ] `@you` the only task\n";
    let mut d = Doc::parse(src);
    assert_eq!(d.tasks().len(), 1);
    assert_eq!(d.tags().len(), 0);

    d.normalise();
    assert!(d.source().contains("- [ ] agent: an example in a fence"));
}

#[test]
fn adds_a_task_and_creates_the_section_when_missing() {
    let mut d = Doc::parse("# Thing\n\nJust prose.\n");
    d.add_task(Actor::Agent, "do the thing");
    assert_eq!(d.tasks().len(), 1);
    assert!(
        d.source()
            .ends_with("## Tasks\n\n- [ ] `@agent` do the thing\n")
    );

    d.add_task(Actor::Person("alex".into()), "review it");
    assert_eq!(d.tasks().len(), 2);
    assert!(d.source().ends_with("- [ ] `@alex` review it\n"));
}

#[test]
fn a_mark_is_a_chip_after_the_actor() {
    let src =
        "# Thing\n\n## Tasks\n\n- [ ] `@you` `!deploy` roll it out\n- [ ] you: `!soon` is prose\n";
    let mut d = Doc::parse(src);
    assert_eq!(d.tasks()[0].mark, Some(Mark::Deploy));
    assert_eq!(d.tasks()[0].text, "roll it out");
    assert_eq!(d.tasks()[1].mark, None);
    assert_eq!(d.tasks()[1].text, "`!soon` is prose");

    assert!(d.set_mark(1, Some(Mark::Urgent)));
    assert!(d.set_mark(0, None));
    assert_eq!(
        d.source(),
        "# Thing\n\n## Tasks\n\n- [ ] `@you` roll it out\n- [ ] `@you` `!urgent` `!soon` is prose\n"
    );
    assert_eq!(d.tasks()[1].text, "`!soon` is prose");
}

#[test]
fn frontmatter_round_trips_and_appears_when_missing() {
    let mut d = Doc::parse("# Thing\n\nprose\n");
    assert!(d.front().is_empty());

    d.set_front("state", "deferred");
    d.set_front("because", "waiting on the vendor: fix");
    assert!(d.source().starts_with("---\nstate: deferred\n"));
    assert_eq!(
        Doc::parse(d.source()).front().get("because"),
        Some("waiting on the vendor: fix"),
        "a colon in a value survives quoting"
    );

    d.remove_front("because");
    d.remove_front("state");
    assert!(
        d.source().starts_with("# Thing"),
        "empty frontmatter is dropped"
    );
}

#[test]
fn bare_refs_expand_to_links() {
    let mut d = Doc::parse("# Thing\n\n## Tasks\n\n- [ ] `@you` merge feed#141\n");
    assert_eq!(d.tasks()[0].refs[0].url, None);

    d.expand_refs(|repo, n| Some(format!("https://github.com/acme/{repo}/pull/{n}")));
    assert!(
        d.source()
            .contains("[feed#141](https://github.com/acme/feed/pull/141)")
    );
}

#[test]
fn headings_are_the_workspaces_vocabulary() {
    let src = "# Thing\n\n## Checklist\n\n- [ ] `@you` a real one\n\n## Tasks\n\n- [ ] `@you` not one here\n";

    // Default vocabulary: "Tasks" counts, "Checklist" is prose.
    let d = Doc::parse(src);
    assert_eq!(d.tasks().len(), 1);
    assert_eq!(d.tasks()[0].text, "not one here");

    let cfg = Config::default().with_tasks(["Checklist"]);
    let mut d = Doc::parse_with(src, cfg);
    assert_eq!(d.tasks().len(), 1);
    assert_eq!(d.tasks()[0].text, "a real one");

    // The config survives a write, so a splice can't reclassify a section.
    d.tick(0);
    assert_eq!(d.tasks().len(), 1);
    assert!(d.source().contains("- [x] `@you` a real one"));

    // First name is canonical: it is what a created section is called.
    let mut fresh = Doc::parse_with(
        "# Thing\n",
        Config::default().with_tasks(["Checklist", "Tasks"]),
    );
    fresh.add_task(Actor::Agent, "do it");
    assert!(fresh.source().contains("## Checklist"));
    assert_eq!(fresh.tasks().len(), 1);

    // An empty list turns the section off.
    let off = Doc::parse_with(src, Config::default().with_tasks(Vec::<String>::new()));
    assert!(off.tasks().is_empty());
}
