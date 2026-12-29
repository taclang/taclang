// SPDX-License-Identifier: MIT OR Apache-2.0
//! The spatial grid's order and rebuild, and the marks' and claims' version counters a versioned think cache is keyed
//! by.

use taclang::compile::Val;

use crate::binding::Facts;
use crate::owners::{Kind, Owner, Owners};
use crate::world::{within_milli, EnemyMem, World};

fn enemy(id: i64, x: i64, z: i64, seen: i64) -> EnemyMem {
    EnemyMem {
        id,
        ty: None,
        x,
        z,
        seen,
        vel: (0.0, 0.0),
        moved: 0,
        hp: None,
        svel: (0.0, 0.0),
        smoved: 0,
        typed_frame: 0,
        bp: None,
        son_frame: 0,
    }
}

/// `enemies_near_ids` answers in the scan's order (ascending ids) through the grid, with the tier filter as the scan's,
/// and rebuilds when the world grows.
#[test]
fn the_grid_answers_the_scan_in_the_scan_order_and_rebuilds_when_the_world_grows() {
    let mut w = World::default();
    w.now = 10;
    for i in 1..=40_i64 {
        let (x, z) = ((i * 37) % 5000 - 400, (i * 91) % 4000 - 300);
        w.enemies.insert(i, enemy(i, x, z, 10));
    }
    w.enemies.insert(100, enemy(100, 9000, 9000, 10));
    let brute = |w: &World, seen_only: bool| -> Vec<i64> {
        w.enemies_at(seen_only)
            .filter(|m| within_milli((1200, 900), (m.x, m.z), 1_500_000))
            .map(|m| m.id)
            .collect()
    };
    let near = |w: &World, seen_only: bool| w.enemies_near_ids((1200, 900), 1_500_000, seen_only);
    assert_eq!(near(&w, false), brute(&w, false));
    assert_eq!(near(&w, true), brute(&w, true));
    for id in (1..=40_i64).step_by(4) {
        if let Some(m) = w.enemies.get_mut(&id) {
            m.seen = 3;
        }
    }
    assert_eq!(
        near(&w, true),
        brute(&w, true),
        "the tier filter as the scan's"
    );
    assert_eq!(near(&w, false), brute(&w, false));
    w.enemies.insert(101, enemy(101, 1300, 1000, 10));
    assert_eq!(
        near(&w, false),
        brute(&w, false),
        "the grid rebuilds when the world grows"
    );
    assert!(near(&w, false).contains(&101));
}

/// The marks' version rises when a mark starts, is extended or runs out, and not when the same mark is set again or
/// nothing runs out; the claims' version likewise.
#[test]
fn the_marks_and_claims_versions_rise_only_where_the_state_changes() {
    let mut f = Facts::default();
    assert_eq!(f.version, 0);
    f.mark(0, vec![], 5, 1);
    assert_eq!(f.version, 1);
    f.mark(0, vec![], 5, 1);
    assert_eq!(f.version, 1, "the same mark again changes nothing");
    f.mark(0, vec![], 9, 1);
    assert_eq!(f.version, 2, "extended");
    f.expire(3);
    assert_eq!(f.version, 2, "nothing ran out");
    f.expire(10);
    assert_eq!(f.version, 3, "it ran out");

    let claim = |since: i64, until: i64| Owner {
        kind: Kind::Claim,
        tag: Val::None,
        tag_name: "t".into(),
        form: "f".into(),
        priority: 2,
        since,
        until,
        think: 1,
        holder: None,
        granted: false,
        granted_by: String::new(),
        soft: false,
        rescue: false,
    };
    let mut o = Owners::default();
    o.grant(7, claim(1, 5), None, 30);
    assert_eq!(o.version, 1);
    o.expire(2, 2, 60, |_| true);
    assert_eq!(o.version, 1, "held through the next think: no lapse");
    o.expire(9, 9, 270, |_| true);
    assert_eq!(o.version, 2, "lapsed");
}
