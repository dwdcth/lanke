use super::*;
use crate::analysis::{MoveInfo, RootInfo};
use crate::i18n::tr;
use crate::tree::GameTree;
use crate::types::{
    BoardSize, Color, Coord, Move, Ruleset, SGF_INTERNAL_COMMENTS_MARKER, SGF_SEPARATOR_MARKER,
};

#[test]
fn parse_simple_game() {
    let sgf = "(;GM[1]FF[4]SZ[19]KM[6.5]RU[japanese];B[pd];W[dp];B[pp])";
    let tree = parse_sgf(sgf).unwrap();
    assert_eq!(tree.board_size, BoardSize::square(19));
    assert_eq!(tree.komi, 6.5);
    assert!(matches!(tree.ruleset, Ruleset::Japanese));
    let path = tree.nodes_from_root(
        tree.node(tree.node(tree.node(tree.root).children[0]).children[0]).children[0],
    );
    assert_eq!(path.len(), 4);
    let n1 = tree.node(tree.node(tree.root).children[0]);
    assert_eq!(
        n1.primary_move().unwrap().coords.unwrap(),
        Coord::new(15, 15)
    );
    assert_eq!(n1.primary_move().unwrap().player, Color::Black);
    assert_eq!(tree.next_player(n1.id), Color::White);
}

#[test]
fn parse_rectangular_and_default_size() {
    let tree = parse_sgf("(;GM[1]FF[4]SZ[9:13];B[aa])").unwrap();
    assert_eq!(tree.board_size, BoardSize::new(9, 13));
    let tree = parse_sgf("(;GM[1]FF[4];B[aa])").unwrap();
    assert_eq!(tree.board_size, BoardSize::square(19)); // default
}

#[test]
fn parse_tt_is_pass() {
    let tree = parse_sgf("(;GM[1]FF[4]SZ[19];B[tt];W[qq])").unwrap();
    let n1 = tree.node(tree.node(tree.root).children[0]);
    assert!(n1.is_pass());
    // on boards > 19x19 tt is a real point
    let tree = parse_sgf("(;GM[1]FF[4]SZ[25];B[tt])").unwrap();
    let n1 = tree.node(tree.node(tree.root).children[0]);
    assert!(!n1.is_pass());
    assert_eq!(
        n1.primary_move().unwrap().coords.unwrap(),
        Coord::new(19, 5)
    );
}

#[test]
fn parse_nested_variations() {
    let sgf = "(;GM[1]FF[4]SZ[19];B[pd](;W[dp])(;W[dd];B[dp];W[pp])(;W[pq];B[dd]))";
    let tree = parse_sgf(sgf).unwrap();
    let root = tree.root;
    assert_eq!(tree.node(root).children.len(), 1);
    let b1 = tree.node(root).children[0];
    assert_eq!(tree.node(b1).children.len(), 3);
    // depth follows the main line (first child)
    let main = tree.node(b1).children[0];
    assert_eq!(tree.node(main).depth, 2);
    let var2 = tree.node(b1).children[1];
    assert_eq!(tree.node(var2).children.len(), 1);
    assert_eq!(tree.node(tree.node(var2).children[0]).children.len(), 1);
}

#[test]
fn multiple_roots_take_first() {
    let sgf = "(;GM[1]FF[4]SZ[19];B[aa])(;GM[1]FF[4]SZ[9];B[bb])";
    let tree = parse_sgf(sgf).unwrap();
    assert_eq!(tree.board_size, BoardSize::square(19));
    assert_eq!(tree.nodes.len(), 2);
}

#[test]
fn trailing_semicolon_and_empty_nodes() {
    let tree = parse_sgf("(;GM[1]FF[4];B[aa];)").unwrap();
    assert_eq!(tree.nodes.len(), 2, "trailing ; must not create a node");
    let tree = parse_sgf("(;;B[aa])").unwrap();
    assert_eq!(tree.nodes.len(), 2, "empty root reused");
}

#[test]
fn parse_errors() {
    assert!(parse_sgf("").is_err());
    assert!(parse_sgf("GM[1]").is_err());
    assert!(parse_sgf("(;GM[1]FF[4").is_err()); // unterminated
    assert!(parse_sgf("(;GM)").is_err()); // property without value
    assert!(parse_sgf("(;GM[1]FF[4];B[zz])").is_err()); // off board for size 19? zz=(25,25) -> error
}

#[test]
fn compressed_point_ranges() {
    let tree = parse_sgf("(;GM[1]FF[4]SZ[19]AB[aa:cc][pd])").unwrap();
    let placements = &tree.node(tree.root).placements;
    assert_eq!(placements.len(), 9 + 1);
    let coords: std::collections::BTreeSet<(u8, u8)> = placements
        .iter()
        .map(|m| (m.coords.unwrap().x, m.coords.unwrap().y))
        .collect();
    assert!(coords.contains(&(0, 18))); // aa
    assert!(coords.contains(&(2, 16))); // cc
    assert!(coords.contains(&(15, 15))); // pd: y = 18-3
    assert!(placements.iter().all(|m| m.player == Color::Black));
    // reversed range expands to nothing (pysgf semantics)
    let tree = parse_sgf("(;GM[1]FF[4]SZ[19]AB[cc:aa])").unwrap();
    assert_eq!(tree.node(tree.root).placements.len(), 0);
}

#[test]
fn multi_value_properties() {
    let tree = parse_sgf("(;GM[1]FF[4]SZ[19]AB[dd][pd][pp])").unwrap();
    assert_eq!(tree.node(tree.root).placements.len(), 3);
    let tree = parse_sgf("(;GM[1]FF[4]SZ[19]AB[dd]AB[pd])").unwrap();
    assert_eq!(tree.node(tree.root).placements.len(), 2);
}

#[test]
fn escaped_values() {
    let sgf = r"(;GM[1]FF[4]SZ[19]C[escaped \] bracket and \\ backslash];B[aa]C[multi
line comment])";
    let tree = parse_sgf(sgf).unwrap();
    let root_note = &tree.node(tree.root).note;
    assert!(
        root_note.contains("escaped ] bracket and \\ backslash"),
        "{root_note}"
    );
    let n1 = tree.node(tree.node(tree.root).children[0]);
    assert!(n1.note.contains("multi\nline comment"));
    // unknown property with escapes survives round trip
    let sgf2 = r"(;GM[1]FF[4]SZ[19]XX[a\]b])";
    let tree2 = parse_sgf(sgf2).unwrap();
    assert_eq!(
        tree2.node(tree2.root).properties.get("XX").unwrap()[0],
        "a]b"
    );
    let out = serialize_sgf(&tree2, &SgfSaveOptions::default());
    assert!(out.contains("XX[a\\]b]"), "{out}");
}

#[test]
fn unknown_properties_preserved_roundtrip() {
    let sgf = "(;GM[1]FF[4]SZ[19]PB[Alice]PW[Bob]BR[5k]WR[3d]DT[2024-01-15]RE[B+R]EV[Some Event]SO[Source]US[utf8 ✓];B[aa];W[bb])";
    let tree = parse_sgf(sgf).unwrap();
    for key in ["PB", "PW", "BR", "WR", "DT", "RE", "EV", "SO", "US"] {
        assert!(
            tree.node(tree.root).properties.contains_key(key),
            "lost {key}"
        );
    }
    let out = serialize_sgf(&tree, &SgfSaveOptions::default());
    assert!(out.contains("PB[Alice]"));
    assert!(out.contains("RE[B+R]"));
    assert!(out.contains("US[utf8 ✓]"));
    let re = parse_sgf(&out).unwrap();
    assert_eq!(re.nodes.len(), tree.nodes.len());
    // serializer adds CA/AP/KTV headers on save; every ORIGINAL property must
    // survive the round trip unchanged
    let reloaded = &re.node(re.root).properties;
    for (key, values) in &tree.node(tree.root).properties {
        assert_eq!(reloaded.get(key), Some(values), "property {key} changed");
    }
}

#[test]
fn lowercase_identifiers_normalized() {
    // pysgf strips lowercase letters from property idents
    let tree = parse_sgf("(;GM[1]FF[4]SZ[19]CoPyright[x])").unwrap();
    assert!(tree.node(tree.root).properties.contains_key("CP"));
}

#[test]
fn comment_marker_stripping_to_note() {
    // C value contains separator + internal marker sections; only user text kept
    let note = "my own note";
    let marked = format!(
        "auto comment 1{SGF_INTERNAL_COMMENTS_MARKER}\n{SGF_SEPARATOR_MARKER}auto comment 2{SGF_INTERNAL_COMMENTS_MARKER}{SGF_SEPARATOR_MARKER}{note}\n"
    );
    let sgf = format!("(;GM[1]FF[4]SZ[19]C[{marked}])");
    let tree = parse_sgf(&sgf).unwrap();
    assert_eq!(tree.node(tree.root).note, note);
    assert!(!tree.node(tree.root).properties.contains_key("C"));
}

#[test]
fn serialize_root_properties_and_comments() {
    let mut tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
    tree.play_child(tree.root, Move::play(Color::Black, 4, 4));
    tree.play_child(tree.node(tree.root).children[0], Move::pass(Color::White));
    let opts = SgfSaveOptions::default();
    let out = serialize_sgf(&tree, &opts);
    assert!(out.starts_with('('));
    assert!(out.ends_with(')'));
    assert!(out.contains("CA[UTF-8]"));
    assert!(out.contains("AP[KaTrainRS:0.1.0]"));
    assert!(out.contains("KTV[1.0]"));
    assert!(out.contains("B[eo]"));
    assert!(out.contains("W[]")); // pass
    assert!(out.contains("SGF generated by KaTrainRS 0.1.0"), "{out}");
    // default (no save_marks): start message absent
    assert!(!out.contains("top move according to KataGo"));
    // reload
    let re = parse_sgf(&out).unwrap();
    assert_eq!(re.nodes.len(), 3);
    assert!(re.node(re.node(re.root).children[0]).children.len() == 1);
}

#[test]
fn serialize_save_marks_start_message_quirk() {
    let tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
    let opts = SgfSaveOptions {
        save_marks: true,
        ..SgfSaveOptions::default()
    };
    let out = serialize_sgf(&tree, &opts);
    // upstream quirk: the start message appears twice when save_marks is on
    let msg = tr(crate::i18n::Lang::default(), "SGF start message");
    assert_eq!(out.matches(&msg).count(), 2, "{out}");
}

#[test]
fn serialize_escapes_and_user_note() {
    let mut tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
    tree.node_mut(tree.root).note = "note with ] and \\".to_string();
    let out = serialize_sgf(&tree, &SgfSaveOptions::default());
    assert!(out.contains("note with \\] and \\\\"), "{out}");
}

#[test]
fn kt_analysis_roundtrip_through_sgf() {
    let mut tree = GameTree::new(BoardSize::square(9), 0.5, Ruleset::Japanese);
    let n1 = tree.play_child(tree.root, Move::play(Color::Black, 4, 4));
    let mut analysis = crate::analysis::AnalysisData {
        root: Some(RootInfo {
            score_lead: 1.25,
            winrate: 0.55,
            visits: 1234,
            ..Default::default()
        }),
        ownership: Some(vec![0.3; 81]),
        policy: Some(vec![0.01; 82]),
        completed: true,
        ..Default::default()
    };
    analysis.moves.insert(
        "C7".into(),
        MoveInfo {
            move_gtp: "C7".into(),
            score_lead: 1.0,
            order: 0,
            visits: 500,
            pv: vec!["C7".to_string()],
            ..Default::default()
        },
    );
    tree.node_mut(n1).analysis = analysis;
    let opts = SgfSaveOptions {
        save_analysis: true,
        ..SgfSaveOptions::default()
    };
    let out = serialize_sgf(&tree, &opts);
    assert!(out.contains("KT["), "{out}");
    // reload and lazily decode
    let mut re = parse_sgf(&out).unwrap();
    let n1r = re.node(re.root).children[0];
    assert!(re.node(n1r).analysis_from_sgf.is_some());
    assert!(!re.node(n1r).analysis.exists());
    assert!(re.load_sgf_analysis(n1r));
    let node = re.node(n1r);
    assert!(node.analysis.is_complete());
    assert_eq!(node.analysis.ownership.as_ref().unwrap().len(), 81);
    assert_eq!(node.analysis.policy.as_ref().unwrap().len(), 82);
    assert_eq!(node.analysis.root.as_ref().unwrap().visits, 1234);
    let c7 = node.analysis.moves.get("C7").unwrap();
    assert_eq!(c7.visits, 500);
}

#[test]
fn kt_not_saved_when_incomplete() {
    let mut tree = GameTree::new(BoardSize::square(9), 6.5, Ruleset::Japanese);
    let n1 = tree.play_child(tree.root, Move::play(Color::Black, 2, 2));
    let analysis = crate::analysis::AnalysisData {
        root: Some(RootInfo::default()), // exists but not completed
        ..crate::analysis::AnalysisData::default()
    };
    tree.node_mut(n1).analysis = analysis;
    let opts = SgfSaveOptions {
        save_analysis: true,
        ..SgfSaveOptions::default()
    };
    let out = serialize_sgf(&tree, &opts);
    assert!(!out.contains("KT["), "{out}");
}

#[test]
fn fox_sgf_komi_and_handicap_quirk() {
    // fox: AP contains foxwq, HA >= 1 -> KM forced to 0.5
    let sgf = "(;GM[1]FF[4]CA[UTF-8]AP[foxwq:5]SZ[19]KM[375]HA[2];B[dd];W[pp])";
    let tree = parse_sgf(sgf).unwrap();
    assert_eq!(tree.komi, 0.5);
    // fox chinese even game: 7.5
    let sgf = "(;GM[1]FF[4]AP[foxwq:5]SZ[19]RU[chinese]KM[999];B[dd])";
    assert_eq!(parse_sgf(sgf).unwrap().komi, 7.5);
    // tencent weiqi scaled komi: 650 -> 6.5 for japanese rules
    let sgf = "(;GM[1]FF[4]AP[txwq:1]SZ[19]KM[650];B[dd])";
    assert_eq!(parse_sgf(sgf).unwrap().komi, 6.5);
    // chinese rules: 750 -> 15.0 (x50)
    let sgf = "(;GM[1]FF[4]AP[txwq:1]SZ[19]RU[cn]KM[750];B[dd])";
    assert_eq!(parse_sgf(sgf).unwrap().komi, 15.0);
}

#[test]
fn initial_player_rules() {
    // PL on root wins
    let tree = parse_sgf("(;GM[1]FF[4]SZ[19]PL[W];B[aa])").unwrap();
    assert_eq!(tree.initial_player, Color::White);
    // first child colour
    let tree = parse_sgf("(;GM[1]FF[4]SZ[19];W[aa])").unwrap();
    assert_eq!(tree.initial_player, Color::White);
    // AB without AW -> white to play (handicap)
    let tree = parse_sgf("(;GM[1]FF[4]SZ[19]AB[aa][ss])").unwrap();
    assert_eq!(tree.initial_player, Color::White);
    assert_eq!(tree.next_player(tree.root), Color::White);
    // default black
    let tree = parse_sgf("(;GM[1]FF[4]SZ[19])").unwrap();
    assert_eq!(tree.initial_player, Color::Black);
}

#[test]
fn node_marks_parsed() {
    let sgf = "(;GM[1]FF[4]SZ[19]MA[aa]SQ[bb:cc]TR[dd][ee]CR[pp]LB[jj:label A]LB[qc:B17])";
    let tree = parse_sgf(sgf).unwrap();
    let marks = node_marks(&tree, tree.root);
    let has = |m: &SgfMark| marks.contains(m);
    assert!(has(&SgfMark::Cross(Coord::new(0, 18))));
    // bb:cc expands to 2x2
    assert!(has(&SgfMark::Square(Coord::new(1, 17))));
    assert!(has(&SgfMark::Square(Coord::new(2, 16))));
    assert!(has(&SgfMark::Triangle(Coord::new(3, 15))));
    assert!(has(&SgfMark::Circle(Coord::new(15, 3))));
    assert!(has(&SgfMark::Label(
        Coord::new(9, 9),
        "label A".to_string()
    )));
    assert!(has(&SgfMark::Label(Coord::new(16, 16), "B17".to_string())));
}

#[test]
fn serialize_marks_on_analyzed_nodes() {
    let mut tree = GameTree::new(BoardSize::square(9), 6.5, Ruleset::Japanese);
    let n1 = tree.play_child(tree.root, Move::play(Color::Black, 4, 4));
    // analyze root so n1's comment/marks can be generated
    let response = crate::analysis::AnalysisResponse {
        id: "q".into(),
        move_infos: vec![
            MoveInfo {
                move_gtp: "E5".into(),
                score_lead: 2.0,
                order: 0,
                visits: 10,
                ..Default::default()
            },
            MoveInfo {
                move_gtp: "C3".into(),
                score_lead: 1.7,
                order: 1,
                visits: 5,
                ..Default::default()
            },
        ],
        root_info: Some(RootInfo {
            score_lead: 2.0,
            winrate: 0.5,
            visits: 10,
            ..Default::default()
        }),
        ..Default::default()
    };
    tree.set_analysis(tree.root, &response, None, false, None, false);
    let response2 = crate::analysis::AnalysisResponse {
        id: "q2".into(),
        move_infos: vec![MoveInfo {
            move_gtp: "C3".into(),
            score_lead: -1.0,
            order: 0,
            visits: 10,
            ..Default::default()
        }],
        root_info: Some(RootInfo {
            score_lead: -1.0,
            winrate: 0.4,
            visits: 10,
            ..Default::default()
        }),
        ..Default::default()
    };
    tree.set_analysis(n1, &response2, None, false, None, false);
    let opts = SgfSaveOptions {
        save_marks: true,
        ..SgfSaveOptions::default()
    };
    let out = serialize_sgf(&tree, &opts);
    // the played move E5 was the top move -> no MA for it; comment generated
    assert!(out.contains("MA["), "{out}");
    assert!(out.contains("SQ["), "{out}");
    // marks go on the node AFTER the parent analysis (n1 has MA of parent top move)
    let re = parse_sgf(&out).unwrap();
    let n1 = re.node(re.root).children[0];
    let marks = node_marks(&re, n1);
    assert!(!marks.is_empty());
}

#[test]
fn pl_property_next_player() {
    let tree = parse_sgf("(;GM[1]FF[4]SZ[19]PL[B];W[aa])").unwrap();
    assert_eq!(tree.initial_player, Color::Black);
    let n1 = tree.node(tree.root).children[0];
    assert_eq!(tree.next_player(n1), Color::Black);
}

#[test]
fn full_roundtrip_stability() {
    let sgf = "(;GM[1]FF[4]CA[UTF-8]AP[Sabaki:0.52.2]KM[6.5]SZ[19]DT[2024-01-01]PB[黑]PW[White];B[pd];W[dp](;B[pp];W[dd])(;B[dd];W[pp]))";
    let tree1 = parse_sgf(sgf).unwrap();
    let out1 = serialize_sgf(&tree1, &SgfSaveOptions::default());
    let tree2 = parse_sgf(&out1).unwrap();
    let out2 = serialize_sgf(&tree2, &SgfSaveOptions::default());
    assert_eq!(out1, out2, "serialize must be stable");
    assert_eq!(tree1.nodes.len(), tree2.nodes.len());
    // player name with non-ascii preserved
    assert!(out1.contains("PB[黑]"));
}

