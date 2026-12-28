use super::*;

fn response(visits: u64, score: f64, moves: Vec<MoveInfo>) -> AnalysisResponse {
    AnalysisResponse {
        id: "q".into(),
        move_infos: moves,
        root_info: Some(crate::analysis::RootInfo {
            visits,
            score_lead: score,
            winrate: 0.5,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn mi(gtp: &str, score: f64, order: i32) -> MoveInfo {
    MoveInfo {
        move_gtp: gtp.into(),
        score_lead: score,
        order,
        visits: 10,
        pv: vec![gtp.to_string(), "C3".to_string()],
        ..Default::default()
    }
}

#[test]
fn set_analysis_normal_update_and_parent_consistency() {
    let mut tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
    let n1 = tree.play_child(tree.root, Move::play(Color::Black, 3, 3));
    let n2 = tree.play_child(n1, Move::play(Color::White, 15, 15));
    // analyze n1 (parent of n2's move node analysis flows into n1)
    tree.set_analysis(
        n1,
        &response(100, 1.0, vec![mi("Q16", 0.9, 0), mi("D4", -1.0, 1)]),
        None,
        false,
        None,
        false,
    );
    let node = tree.node(n1);
    assert!(node.analysis.is_complete());
    assert_eq!(node.analysis.root.as_ref().unwrap().visits, 100);
    assert_eq!(node.analysis.moves.len(), 2);
    let cands = tree.candidate_moves(n1);
    assert_eq!(cands[0].info.move_gtp, "Q16");
    // parent (root) gets the pv-prefixed move info for n1's move D4
    let root = tree.node(tree.root);
    let d4 = root.analysis.moves.get("D4").expect("parent consistency");
    assert_eq!(d4.pv.first().unwrap(), "D4");
    assert_eq!(d4.pv.get(1).unwrap(), "Q16");
    // points lost for n1's move
    tree.set_analysis(
        n2,
        &response(100, -0.5, vec![mi("Q4", -0.6, 0)]),
        None,
        false,
        None,
        false,
    );
    let pl = tree.points_lost(n2).unwrap();
    assert!((pl - (-1.5)).abs() < 1e-9); // white move: -(1.0 - (-0.5))
}

#[test]
fn set_analysis_refine_move_updates_single_move() {
    let mut tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
    let n1 = tree.play_child(tree.root, Move::play(Color::Black, 3, 3));
    let refine = Move::play(Color::White, 15, 15);
    tree.set_analysis(
        n1,
        &response(200, 2.0, vec![mi("Q16", 1.9, 0)]),
        Some(refine),
        false,
        None,
        false,
    );
    let node = tree.node(n1);
    assert!(!node.analysis.completed, "refine queries do not complete");
    let q16 = node.analysis.moves.get("Q16").unwrap();
    assert_eq!(q16.pv.first().unwrap(), "Q16");
    assert_eq!(q16.pv.get(1).unwrap(), "Q16");
    assert_eq!(q16.visits, 200);
}

#[test]
fn set_analysis_additional_moves_preserve_order() {
    let mut tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
    let n1 = tree.play_child(tree.root, Move::play(Color::Black, 3, 3));
    tree.set_analysis(
        n1,
        &response(100, 1.0, vec![mi("Q16", 0.9, 0), mi("D4", -1.0, 1)]),
        None,
        false,
        None,
        false,
    );
    // additional moves: existing orders must survive, new move gets 999
    tree.set_analysis(
        n1,
        &response(50, 1.0, vec![mi("R16", 0.5, 0)]),
        None,
        true,
        None,
        false,
    );
    let node = tree.node(n1);
    assert_eq!(node.analysis.moves.get("Q16").unwrap().order, 0);
    assert_eq!(node.analysis.moves.get("D4").unwrap().order, 1);
    assert_eq!(
        node.analysis.moves.get("R16").unwrap().order,
        ADDITIONAL_MOVE_ORDER
    );
    // additional moves must not complete or replace the root
    assert!(node.analysis.completed);
}

#[test]
fn set_analysis_roi_does_not_update_root() {
    let mut tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
    let n1 = tree.play_child(tree.root, Move::play(Color::Black, 3, 3));
    tree.set_analysis(
        n1,
        &response(100, 1.0, vec![mi("Q16", 0.9, 0)]),
        None,
        false,
        None,
        false,
    );
    tree.set_analysis(
        n1,
        &response(500, 9.9, vec![mi("D4", 9.0, 0)]),
        None,
        false,
        Some(RegionOfInterest {
            x_min: 0,
            x_max: 5,
            y_min: 0,
            y_max: 5,
        }),
        false,
    );
    let node = tree.node(n1);
    assert_eq!(
        node.analysis.root.as_ref().unwrap().visits,
        100,
        "roi keeps old root"
    );
    assert!(node.analysis.moves.contains_key("D4"));
}

#[test]
fn policy_ranking_orders_by_policy() {
    let mut tree = GameTree::new(BoardSize::square(3), 6.5, Ruleset::Japanese);
    let mut policy = vec![0.1f32; 10];
    policy[0] = 0.05; // top-left in flat array = grid y=2
    policy[4] = 0.8; // center
    policy[9] = 0.3; // pass
    tree.node_mut(tree.root).analysis.policy = Some(policy);
    let ranking = tree.policy_ranking(tree.root).unwrap();
    assert_eq!(ranking.len(), 10);
    assert_eq!(ranking[0].1.coords.unwrap(), Coord::new(1, 1)); // center best
    assert!(ranking[0].1.coords.is_some());
    assert!((ranking[0].0 - 0.8).abs() < 1e-6);
    // last element of policy array is the pass move
    let pass = ranking.iter().find(|(_, m)| m.is_pass()).unwrap();
    assert!((pass.0 - 0.3).abs() < 1e-6);
    // wrong length policy -> None
    tree.node_mut(tree.root).analysis.policy = Some(vec![0.1; 5]);
    assert!(tree.policy_ranking(tree.root).is_none());
}

#[test]
fn handicap_stones_standard_sizes() {
    let mut t19 = GameTree::new(BoardSize::square(19), 0.5, Ruleset::Japanese);
    t19.place_handicap_stones(4);
    let coords: Vec<(u8, u8)> = t19
        .node(t19.root)
        .placements
        .iter()
        .map(|m| (m.coords.unwrap().x, m.coords.unwrap().y))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    assert_eq!(coords, vec![(3, 3), (3, 15), (15, 3), (15, 15)]);
    assert_eq!(t19.node(t19.root).get_property("HA"), Some("4"));

    let mut t9 = GameTree::new(BoardSize::square(9), 0.5, Ruleset::Japanese);
    t9.place_handicap_stones(5);
    let coords: std::collections::BTreeSet<(u8, u8)> = t9
        .node(t9.root)
        .placements
        .iter()
        .map(|m| (m.coords.unwrap().x, m.coords.unwrap().y))
        .collect();
    // 9x9: near=2, far=6, middle=4
    assert_eq!(
        coords,
        [(2, 2), (2, 6), (4, 4), (6, 2), (6, 6)]
            .into_iter()
            .collect()
    );

    let mut t13 = GameTree::new(BoardSize::square(13), 0.5, Ruleset::Japanese);
    t13.place_handicap_stones(3);
    let coords: std::collections::BTreeSet<(u8, u8)> = t13
        .node(t13.root)
        .placements
        .iter()
        .map(|m| (m.coords.unwrap().x, m.coords.unwrap().y))
        .collect();
    // 13x13: near=3, far=9 — pysgf order {BL, TR, BR} (H2 diagonal matches
    // tests/data/panda1.sgf HA[2]AB[pd][dp] = (3,3)+(15,15) on 19x19)
    assert_eq!(coords, [(3, 3), (9, 3), (9, 9)].into_iter().collect());

    // large handicap on 19x19: square grid layout, 13 stones
    let mut t19b = GameTree::new(BoardSize::square(19), 0.5, Ruleset::Japanese);
    t19b.place_handicap_stones(13);
    assert_eq!(t19b.node(t19b.root).placements.len(), 13);

    // next player after handicap placements is white
    assert_eq!(t19.next_player(t19.root), Color::White);
}

#[test]
fn shortcut_add_remove_and_delete_cleanup() {
    let mut tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
    let n1 = tree.play_child(tree.root, Move::play(Color::Black, 3, 3));
    let n2 = tree.play_child(n1, Move::play(Color::White, 15, 15));
    let n3 = tree.play_child(n2, Move::play(Color::Black, 9, 9));
    tree.add_shortcut(n1, n3);
    assert_eq!(tree.node(n3).shortcut_from, Some(n1));
    assert_eq!(tree.node(n1).shortcuts_to, vec![(n3, n2)]);
    // direct child is not a shortcut
    tree.add_shortcut(n1, n2);
    assert!(tree.node(n2).shortcut_from.is_none());
    // remove
    tree.remove_shortcut(n3);
    assert!(tree.node(n3).shortcut_from.is_none());
    assert!(tree.node(n1).shortcuts_to.is_empty());
    // deleting a shortcut target unlinks the whole collapsed path from the
    // shortcut source (movetree.py:73-86): n1 loses its via child n2, and
    // the caller is pointed at n1
    tree.add_shortcut(n1, n3);
    assert_eq!(tree.delete_branch(n3), Some(n1));
    assert!(tree.node(n1).shortcuts_to.is_empty());
    assert!(tree.node(n3).shortcut_from.is_none());
    assert!(tree.node(n1).children.is_empty(), "via node removed");
}

#[test]
fn delete_branch_plain_node_still_cuts_real_parent() {
    let mut tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
    let n1 = tree.play_child(tree.root, Move::play(Color::Black, 3, 3));
    let n2 = tree.play_child(n1, Move::play(Color::White, 15, 15));
    let n3 = tree.play_child(n2, Move::play(Color::Black, 9, 9));
    assert_eq!(tree.delete_branch(n3), Some(n2));
    assert!(tree.node(n2).children.is_empty());
    assert_eq!(tree.nodes.len(), 4, "nodes stay for undo history");
    assert_eq!(tree.delete_branch(tree.root), None, "root undeletable");
}

#[test]
fn prune_branch_keeps_only_path_and_cleans_shortcuts() {
    let mut tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
    let a1 = tree.play_child(tree.root, Move::play(Color::Black, 3, 3));
    let a2 = tree.play_child(a1, Move::play(Color::White, 15, 15));
    let a3 = tree.play_child(a2, Move::play(Color::Black, 9, 9));
    let side1 = tree.play_child(tree.root, Move::play(Color::Black, 2, 2));
    let side1b = tree.play_child(side1, Move::play(Color::White, 5, 5));
    let side2 = tree.play_child(a1, Move::play(Color::White, 16, 16));

    // shortcut whose target sits INSIDE a soon-to-be-pruned subtree
    let deep = tree.play_child(side1b, Move::play(Color::Black, 8, 8));
    tree.add_shortcut(tree.root, deep);

    assert!(tree.prune_branch(a3));
    // every ancestor keeps only the path child
    assert_eq!(tree.node(tree.root).children, vec![a1]);
    assert_eq!(tree.node(a1).children, vec![a2]);
    assert_eq!(tree.node(a2).children, vec![a3]);
    // target's own children are untouched (upstream only walks parents)
    let a4 = tree.play_child(a3, Move::play(Color::White, 10, 10));
    assert_eq!(tree.node(a3).children, vec![a4]);
    // the shortcut into the pruned subtree is gone and cannot resurrect it
    assert!(tree.node(tree.root).shortcuts_to.is_empty());
    assert!(tree.node(deep).shortcut_from.is_none());
    assert!(!tree.nodes_in_tree().contains(&side1));
    assert!(!tree.nodes_in_tree().contains(&side2));
    assert!(tree.nodes_in_tree().contains(&a4));
    // root and unknown nodes are rejected
    assert!(!tree.prune_branch(tree.root));
    assert!(!tree.prune_branch(NodeId(9999)));
}

#[test]
fn prune_branch_keeps_shortcuts_along_the_kept_path() {
    let mut tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
    let n1 = tree.play_child(tree.root, Move::play(Color::Black, 3, 3));
    let n2 = tree.play_child(n1, Move::play(Color::White, 15, 15));
    let n3 = tree.play_child(n2, Move::play(Color::Black, 9, 9));
    let n4 = tree.play_child(n3, Move::play(Color::White, 9, 10));
    let side = tree.play_child(n1, Move::play(Color::White, 16, 16));
    tree.add_shortcut(n1, n4);
    assert!(tree.prune_branch(n4));
    // via node n2 survived, so the shortcut stays valid for redo jumps
    assert_eq!(tree.node(n1).shortcuts_to, vec![(n4, n2)]);
    assert_eq!(tree.node(n4).shortcut_from, Some(n1));
    assert!(!tree.nodes_in_tree().contains(&side));
}

#[test]
fn new_game_tree_stamps_dt_date() {
    let tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
    let dt = tree.node(tree.root).get_property("DT").unwrap().to_string();
    assert!(
        chrono::NaiveDate::parse_from_str(&dt, "%Y-%m-%d").is_ok(),
        "DT must be an ISO date, got {dt}"
    );
    // parsed trees keep whatever the file said instead
    let parsed = crate::sgf::parse_sgf("(;GM[1]FF[4]SZ[19]DT[2024-01-15];B[aa])").unwrap();
    assert_eq!(
        parsed.node(parsed.root).get_property("DT"),
        Some("2024-01-15")
    );
}

#[test]
fn make_mainline_reorders_children() {
    let mut tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
    let a = tree.play_child(tree.root, Move::play(Color::Black, 3, 3));
    let b = tree.play_child(tree.root, Move::play(Color::Black, 15, 15));
    let c = tree.play_child(b, Move::play(Color::White, 2, 2));
    assert_eq!(tree.node(tree.root).children, vec![a, b]);
    tree.make_mainline(c);
    assert_eq!(tree.node(tree.root).children[0], b);
    assert_eq!(tree.ordered_children(tree.root)[0], b);
}

#[test]
fn load_sgf_analysis_via_kt_payload() {
    let mut tree = GameTree::new(BoardSize::square(5), 6.5, Ruleset::Japanese);
    let n1 = tree.play_child(tree.root, Move::play(Color::Black, 2, 2));
    let mut analysis = AnalysisData {
        root: Some(crate::analysis::RootInfo {
            score_lead: 2.5,
            visits: 40,
            ..Default::default()
        }),
        ownership: Some(vec![0.25; 25]),
        policy: Some(vec![0.02; 26]),
        completed: true,
        ..Default::default()
    };
    analysis.moves.insert(
        "B3".into(),
        MoveInfo {
            move_gtp: "B3".into(),
            score_lead: 2.0,
            order: 0,
            visits: 20,
            ..Default::default()
        },
    );
    let kt = crate::analysis::encode_kt_analysis(&analysis).unwrap();
    tree.node_mut(n1).analysis_from_sgf = Some(kt.clone());
    tree.node_mut(tree.root).set_property("KTV", "1.0");
    assert!(tree.load_sgf_analysis(n1));
    let node = tree.node(n1);
    assert_eq!(node.analysis.root.as_ref().unwrap().score_lead, 2.5);
    assert_eq!(node.analysis.ownership.as_ref().unwrap().len(), 25);
    assert_eq!(node.analysis.policy.as_ref().unwrap().len(), 26);
    // newer KTV refused
    tree.node_mut(tree.root).set_property("KTV", "2.0");
    tree.node_mut(n1).analysis.clear();
    tree.node_mut(n1).analysis_from_sgf = Some(kt);
    assert!(!tree.load_sgf_analysis(n1));
}

#[test]
fn next_player_and_depth() {
    let mut tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
    assert_eq!(tree.next_player(tree.root), Color::Black);
    let n1 = tree.play_child(tree.root, Move::play(Color::Black, 4, 4));
    assert_eq!(tree.next_player(n1), Color::White);
    assert_eq!(tree.node(n1).depth, 1);
    // move property recorded for serialization
    assert_eq!(tree.node(n1).get_property("B"), Some("eo")); // y flipped for sgf
    let n2 = tree.play_child(n1, Move::pass(Color::White));
    assert_eq!(tree.node(n2).get_property("W"), Some(""));
    assert!(tree.node(n2).is_pass());
}

use crate::sgf::{SgfSaveOptions, parse_sgf};

#[test]
fn set_analysis_kt_roundtrip_parent_child_no_duplicate_pv() {
    // set_analysis syncs the child's move into the PARENT's move map; the
    // KT payload must never carry a duplicate "pv" JSON key after that.
    let mut tree = GameTree::new(BoardSize::square(9), 6.5, Ruleset::Japanese);
    let n1 = tree.play_child(tree.root, Move::play(Color::Black, 4, 4));
    let response = crate::analysis::AnalysisResponse {
        id: "q1".into(),
        move_infos: vec![crate::analysis::MoveInfo {
            move_gtp: "C3".into(),
            order: 0,
            visits: 10,
            score_lead: 1.0,
            pv: vec!["C3".into(), "E5".into()],
            ..Default::default()
        }],
        root_info: Some(RootInfo {
            score_lead: 1.0,
            winrate: 0.55,
            visits: 10,
            ..Default::default()
        }),
        ..Default::default()
    };
    tree.set_analysis(n1, &response, None, false, None, false);
    // give the ROOT its own complete analysis so its KT is saved too
    let root_response = crate::analysis::AnalysisResponse {
        id: "q0".into(),
        move_infos: vec![crate::analysis::MoveInfo {
            move_gtp: "E5".into(),
            order: 0,
            visits: 12,
            score_lead: 1.2,
            pv: vec!["E5".into(), "C3".into()],
            ..Default::default()
        }],
        root_info: Some(RootInfo {
            score_lead: 1.2,
            winrate: 0.56,
            visits: 12,
            ..Default::default()
        }),
        ..Default::default()
    };
    tree.set_analysis(tree.root, &root_response, None, false, None, false);
    // child's root extra carries pv; parent's move entry must NOT carry it twice
    let parent_move = tree
        .node(tree.root)
        .analysis
        .moves
        .get("E5")
        .expect("parent move entry synced")
        .clone();
    assert!(!parent_move.extra.contains_key("pv"));
    let serialized = serde_json::to_string(&parent_move).unwrap();
    assert_eq!(
        serialized.matches("\"pv\"").count(),
        1,
        "duplicate pv key: {serialized}"
    );
    // full KT SGF round-trip through both nodes
    let opts = SgfSaveOptions {
        save_analysis: true,
        ..SgfSaveOptions::default()
    };
    let sgf = crate::sgf::serialize_sgf(&tree, &opts);
    assert!(sgf.contains("KT["), "{sgf}");
    let re = crate::sgf::parse_sgf(&sgf).unwrap();
    let mut re = re;
    let root_child = re.node(re.root).children[0];
    assert!(re.load_sgf_analysis(re.root));
    assert!(re.load_sgf_analysis(root_child));
    assert!(re.node(re.root).analysis.is_complete());
    assert!(re.node(root_child).analysis.is_complete());
}

#[test]
fn handicap_game_sets_initial_player_white() {
    let mut tree = GameTree::new(BoardSize::square(19), 0.5, Ruleset::Japanese);
    tree.place_handicap_stones(4);
    assert_eq!(
        tree.initial_player,
        Color::White,
        "4-stone handicap: W first"
    );
    assert_eq!(tree.next_player(tree.root), Color::White);
    let n1 = tree.play_child(tree.root, Move::play(Color::White, 3, 3));
    assert_eq!(tree.node(n1).player(), Some(Color::White));
    assert_eq!(tree.next_player(n1), Color::Black);
}

#[test]
fn tsumego_pl_and_ab_first_move_black() {
    // AB[dd][pd];B[qf] — explicit black continuation wins over the AB heuristic
    let tree = parse_sgf("(;GM[1]FF[4]SZ[19]AB[dd][pd];B[qf])").unwrap();
    assert_eq!(tree.initial_player, Color::Black);
    assert_eq!(tree.next_player(tree.root), Color::Black);
    // explicit PL on root
    let tree = parse_sgf("(;GM[1]FF[4]SZ[19]PL[W];B[aa])").unwrap();
    assert_eq!(tree.initial_player, Color::White);
}

#[test]
fn delete_branch_guards_and_shortcut_backreference_cleanup() {
    let mut tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
    let n1 = tree.play_child(tree.root, Move::play(Color::Black, 3, 3));
    let n2 = tree.play_child(n1, Move::play(Color::White, 15, 15));
    let n3 = tree.play_child(n2, Move::play(Color::Black, 9, 9));
    // out-of-range ids are rejected instead of panicking on the slice index
    assert_eq!(tree.delete_branch(NodeId(9999)), None);
    // shortcuts whose TARGET or VIA node sit inside the soon-deleted subtree
    // are dropped from the surviving side, and the deleted nodes lose their
    // back-references
    let n4 = tree.play_child(n3, Move::play(Color::White, 9, 10));
    tree.add_shortcut(tree.root, n3); // via n1, target n3
    tree.add_shortcut(n2, n4); // via n3, target n4
    assert_eq!(tree.delete_branch(n2), Some(n1));
    // n2's subtree (n2, n3, n4) is gone from the tree proper
    assert!(!tree.nodes_in_tree().contains(&n2));
    assert!(!tree.nodes_in_tree().contains(&n3));
    assert!(!tree.nodes_in_tree().contains(&n4));
    // root's shortcut targeted n3 (deleted) -> dropped
    assert!(tree.node(tree.root).shortcuts_to.is_empty());
    // deleted nodes no longer point back anywhere
    assert!(tree.node(n3).shortcut_from.is_none());
    assert!(tree.node(n4).shortcut_from.is_none());
    assert!(tree.node(n1).shortcut_from.is_none());
}

#[test]
fn prune_branch_rejects_dangling_parent_path() {
    let mut tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
    let n1 = tree.play_child(tree.root, Move::play(Color::Black, 3, 3));
    let n2 = tree.play_child(n1, Move::play(Color::White, 15, 15));
    let side = tree.play_child(tree.root, Move::play(Color::Black, 2, 2));
    // simulate earlier surgery: side keeps a parent pointer but is no longer
    // listed in root.children
    tree.node_mut(tree.root).children.retain(|&c| c != side);
    // pruning to the dangling node must be refused, not empty root.children
    assert!(!tree.prune_branch(side));
    assert_eq!(
        tree.node(tree.root).children,
        vec![n1],
        "root children intact"
    );
    // and a healthy prune keeps the path intact (root -> n1 -> n2)
    assert!(tree.prune_branch(n2));
    assert_eq!(tree.node(tree.root).children, vec![n1]);
    assert_eq!(tree.node(n1).children, vec![n2]);
}

#[test]
fn mainline_sig_is_stable_and_move_sensitive() {
    let mut tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
    let n1 = tree.play_child(tree.root, Move::play(Color::Black, 3, 3));
    let n2 = tree.play_child(n1, Move::play(Color::White, 15, 15));
    tree.play_child(n2, Move::pass(Color::Black));

    let sig = mainline_sig(&tree);
    assert_eq!(sig.len(), 16);
    assert!(
        sig.chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );
    // 同树稳定
    assert_eq!(mainline_sig(&tree), sig);
    // 序列化-再解析的等价树同签名（序列化沿主线首选子）
    let text = crate::sgf::serialize_sgf(&tree, &crate::sgf::SgfSaveOptions::default());
    let reparsed = crate::sgf::parse_sgf(&text).unwrap();
    assert_eq!(mainline_sig(&reparsed), sig);

    // 变一手即变：同一棵树上换掉主线第二手
    let mut other = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
    let m1 = other.play_child(other.root, Move::play(Color::Black, 3, 3));
    other.play_child(m1, Move::play(Color::White, 3, 15));
    assert_ne!(mainline_sig(&other), sig);

    // 盘子大小参与签名
    let mut small = GameTree::new(BoardSize::square(9), 6.5, Ruleset::Japanese);
    let s1 = small.play_child(small.root, Move::play(Color::Black, 3, 3));
    small.play_child(s1, Move::play(Color::White, 15 % 9, 15 % 9));
    assert_ne!(mainline_sig(&small), sig);
}

#[test]
fn mainline_sig_covers_passes_and_first_children() {
    let mut tree = GameTree::new(BoardSize::square(9), 0.0, Ruleset::Chinese);
    let n1 = tree.play_child(tree.root, Move::play(Color::Black, 2, 2));
    tree.play_child(n1, Move::pass(Color::White));
    // 支线不参与签名：主线同前则签名同
    let sig_with_branch = {
        let mut t2 = tree.clone();
        let b1 = t2.play_child(t2.root, Move::play(Color::Black, 6, 6));
        t2.play_child(b1, Move::play(Color::White, 2, 6));
        mainline_sig(&t2)
    };
    assert_eq!(mainline_sig(&tree), sig_with_branch);
    // 主线换 pass 为实着 → 签名变
    let mut t3 = GameTree::new(BoardSize::square(9), 0.0, Ruleset::Chinese);
    let m1 = t3.play_child(t3.root, Move::play(Color::Black, 2, 2));
    t3.play_child(m1, Move::play(Color::White, 6, 6));
    assert_ne!(mainline_sig(&t3), sig_with_branch);
}

#[test]
fn is_prefix_of_mainline_and_divergence() {
    let mut tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
    let n1 = tree.play_child(tree.root, Move::play(Color::Black, 3, 3)); // 主线
    let n2 = tree.play_child(n1, Move::play(Color::White, 15, 15)); // 主线
    let v1 = tree.play_child(n1, Move::play(Color::White, 3, 15)); // 支线
    let v2 = tree.play_child(v1, Move::play(Color::Black, 5, 5)); // 支线深处
    tree.play_child(n2, Move::pass(Color::Black)); // 主线延伸

    assert!(tree.is_prefix_of_mainline(tree.root));
    assert!(tree.is_prefix_of_mainline(n1));
    assert!(tree.is_prefix_of_mainline(n2));
    assert!(!tree.is_prefix_of_mainline(v1));
    assert!(!tree.is_prefix_of_mainline(v2));
    assert!(!tree.is_prefix_of_mainline(NodeId(999)));

    // 主线节点：全程在线 → None；支线：第一个离线节点即 v1（depth 2）
    assert_eq!(tree.mainline_divergence_at(n2), None);
    assert_eq!(tree.mainline_divergence_at(tree.root), None);
    assert_eq!(tree.mainline_divergence_at(v1), Some(2));
    assert_eq!(
        tree.mainline_divergence_at(v2),
        Some(2),
        "首个离线节点才是分叉点"
    );
    assert_eq!(tree.mainline_divergence_at(NodeId(999)), None);

    // 不可达（父指针悬空）：返回 false / None
    let mut orphan = GameNode::new(NodeId(tree.nodes.len()), Some(NodeId(999)), 1);
    orphan.moves.push(Move::play(Color::Black, 1, 1));
    tree.nodes.push(orphan);
    let orphan_id = NodeId(tree.nodes.len() - 1);
    assert!(!tree.is_prefix_of_mainline(orphan_id));
    assert_eq!(tree.mainline_divergence_at(orphan_id), None);
}
