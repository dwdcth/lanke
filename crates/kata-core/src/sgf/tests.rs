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
        tree.node(tree.node(tree.node(tree.root).children[0]).children[0])
            .children[0],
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
    assert!(out.contains(&format!("AP[LanKe:{}]", env!("CARGO_PKG_VERSION"))));
    assert!(out.contains("KTV[1.0]"));
    assert!(out.contains("B[eo]"));
    assert!(out.contains("W[]")); // pass
    assert!(
        out.contains(&format!("SGF generated by LanKe {}", env!("CARGO_PKG_VERSION"))),
        "{out}"
    );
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
    // fox even game without RU: the (now chinese) default rules apply -> 7.5
    let sgf = "(;GM[1]FF[4]AP[foxwq:5]SZ[19]KM[999];B[dd])";
    assert_eq!(parse_sgf(sgf).unwrap().komi, 7.5);
    // tencent weiqi scaled komi: 650 -> 6.5 for japanese rules
    let sgf = "(;GM[1]FF[4]AP[txwq:1]SZ[19]RU[japanese]KM[650];B[dd])";
    assert_eq!(parse_sgf(sgf).unwrap().komi, 6.5);
    // chinese rules: 750 -> 15.0 (x50)
    let sgf = "(;GM[1]FF[4]AP[txwq:1]SZ[19]RU[cn]KM[750];B[dd])";
    assert_eq!(parse_sgf(sgf).unwrap().komi, 15.0);
    // tencent without RU: judged by the default chinese rules -> x50
    let sgf = "(;GM[1]FF[4]AP[txwq:1]SZ[19]KM[650];B[dd])";
    assert_eq!(parse_sgf(sgf).unwrap().komi, 13.0);
    // tencent with a garbage KM falls back by rules: chinese 7.5, japanese 6.5
    let sgf = "(;GM[1]FF[4]AP[txwq:1]SZ[19]KM[seven];B[dd])";
    assert_eq!(parse_sgf(sgf).unwrap().komi, 7.5);
    let sgf = "(;GM[1]FF[4]AP[txwq:1]SZ[19]RU[japanese]KM[seven];B[dd])";
    assert_eq!(parse_sgf(sgf).unwrap().komi, 6.5);
}

#[test]
fn missing_komi_defaults_by_ruleset() {
    // no KM at all: chinese (product default) 7.5
    let tree = parse_sgf("(;GM[1]FF[4]SZ[19];B[aa])").unwrap();
    assert_eq!(tree.komi, 7.5);
    assert!(matches!(tree.ruleset, Ruleset::Chinese));
    // explicit japanese without KM: 6.5
    let tree = parse_sgf("(;GM[1]FF[4]SZ[19]RU[japanese];B[aa])").unwrap();
    assert_eq!(tree.komi, 6.5);
    // explicit korean without KM: 6.5
    let tree = parse_sgf("(;GM[1]FF[4]SZ[19]RU[korean];B[aa])").unwrap();
    assert_eq!(tree.komi, 6.5);
    // handicap >= 2 without KM: 0.5
    let tree = parse_sgf("(;GM[1]FF[4]SZ[19]HA[4]AB[aa][ss][sa][gg];B[dd])").unwrap();
    assert_eq!(tree.komi, 0.5);
    // a caller-passed default ruleset with no KM follows that ruleset
    let tree =
        parse_sgf_with_default_ruleset("(;GM[1]FF[4]SZ[19];B[aa])", Ruleset::Japanese).unwrap();
    assert_eq!(tree.komi, 6.5);
    let tree =
        parse_sgf_with_default_ruleset("(;GM[1]FF[4]SZ[19];B[aa])", Ruleset::Chinese).unwrap();
    assert_eq!(tree.komi, 7.5);
}

#[test]
fn blank_ru_is_treated_as_missing() {
    // RU[] and RU[   ] behave like no RU at all: the default applies and is
    // written back for the *_with_default_ruleset entry point
    let tree =
        parse_sgf_with_default_ruleset("(;GM[1]FF[4]SZ[19]RU[];B[aa])", Ruleset::Aga).unwrap();
    assert!(matches!(tree.ruleset, Ruleset::Aga));
    assert_eq!(tree.node(tree.root).get_property("RU"), Some("aga"));
    let tree =
        parse_sgf_with_default_ruleset("(;GM[1]FF[4]SZ[19]RU[ ];B[aa])", Ruleset::Aga).unwrap();
    assert!(matches!(tree.ruleset, Ruleset::Aga));
    // plain parse: the chinese product default
    let tree = parse_sgf("(;GM[1]FF[4]SZ[19]RU[];B[aa])").unwrap();
    assert!(matches!(tree.ruleset, Ruleset::Chinese));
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

    // AR / LN / DD parsing + RotateCw90 transform.
    let ext = "(;GM[1]FF[4]SZ[19]AR[dd:pp]LN[dp:pd]DD[aa:bb])";
    let mut tree2 = parse_sgf(ext).unwrap();
    let marks2 = node_marks(&tree2, tree2.root);
    assert!(marks2.contains(&SgfMark::Arrow(Coord::new(3, 15), Coord::new(15, 3))));
    assert!(marks2.contains(&SgfMark::Line(Coord::new(3, 3), Coord::new(15, 15))));
    assert!(marks2.contains(&SgfMark::Dim(Coord::new(0, 18))));
    assert!(marks2.contains(&SgfMark::Dim(Coord::new(1, 17))));
    let mut game = crate::game::Game::from_tree(tree2.clone(), None).unwrap();
    game.edit_transform(crate::BoardTransform::RotateCw90)
        .unwrap();
    let rot_marks = node_marks(&game.tree, game.tree.root);
    assert!(rot_marks.contains(&SgfMark::Arrow(Coord::new(15, 15), Coord::new(3, 3))));
    assert!(rot_marks.contains(&SgfMark::Dim(Coord::new(18, 18))));
    // Silence unused-mut warning cleanly via explicit use.
    tree2.nodes[0].note.clear();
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

#[test]
fn decode_sgf_bytes_utf8_fast_path() {
    let text = "(;GM[1]FF[4]SZ[19]PB[黑]PW[White];B[pd])";
    assert_eq!(decode_sgf_bytes(text.as_bytes()), text);
    // invalid UTF-8 never reaches the fast path; even ascii with one bad
    // byte goes through detection
    let mut bytes = text.as_bytes().to_vec();
    bytes[10] = 0xFF;
    assert_eq!(decode_sgf_bytes(&bytes).as_bytes()[..9], b"(;GM[1]FF"[..]);
}

#[test]
fn decode_sgf_bytes_shift_jis() {
    // "(;GM[1]FF[4]SZ[19]PB[黒番]PW[白番]RE[B+3];B[aa])" in Shift_JIS
    const SJIS: &[u8] = &[
        0x28, 0x3B, 0x47, 0x4D, 0x5B, 0x31, 0x5D, 0x46, 0x46, 0x5B, 0x34, 0x5D, 0x53, 0x5A, 0x5B,
        0x31, 0x39, 0x5D, 0x50, 0x42, 0x5B, 0x8D, 0x95, 0x94, 0xD4, 0x5D, 0x50, 0x57, 0x5B, 0x94,
        0x92, 0x94, 0xD4, 0x5D, 0x52, 0x45, 0x5B, 0x42, 0x2B, 0x33, 0x5D, 0x3B, 0x42, 0x5B, 0x61,
        0x61, 0x5D, 0x29,
    ];
    let text = decode_sgf_bytes(SJIS);
    let tree = parse_sgf(&text).unwrap();
    assert_eq!(
        tree.node(tree.root).get_property("PB"),
        Some("黒番"),
        "decoded: {text:?}"
    );
    assert_eq!(tree.node(tree.root).get_property("RE"), Some("B+3"));
}

#[test]
fn decode_sgf_bytes_latin1() {
    // "(;GM[1]FF[4]SZ[19]PB[café]C[énorme];B[bb])" in Latin-1 / windows-1252
    const LATIN1: &[u8] = &[
        0x28, 0x3B, 0x47, 0x4D, 0x5B, 0x31, 0x5D, 0x46, 0x46, 0x5B, 0x34, 0x5D, 0x53, 0x5A, 0x5B,
        0x31, 0x39, 0x5D, 0x50, 0x42, 0x5B, 0x63, 0x61, 0x66, 0xE9, 0x5D, 0x43, 0x5B, 0xE9, 0x6E,
        0x6F, 0x72, 0x6D, 0x65, 0x5D, 0x3B, 0x42, 0x5B, 0x62, 0x62, 0x5D, 0x29,
    ];
    let text = decode_sgf_bytes(LATIN1);
    let tree = parse_sgf(&text).unwrap();
    assert_eq!(tree.node(tree.root).get_property("PB"), Some("café"));
    assert_eq!(tree.node(tree.root).note, "énorme");
}

#[test]
fn parse_sgf_with_default_ruleset_fills_missing_ru() {
    let tree = parse_sgf_with_default_ruleset("(;GM[1]FF[4]SZ[19]KM[6.5];B[aa])", Ruleset::Chinese)
        .unwrap();
    assert!(matches!(tree.ruleset, Ruleset::Chinese));
    // inherited rules are written back to the root like upstream (game.py:106)
    assert_eq!(tree.node(tree.root).get_property("RU"), Some("chinese"));
    // explicit RU wins over the default
    let tree =
        parse_sgf_with_default_ruleset("(;GM[1]FF[4]SZ[19]RU[japanese];B[aa])", Ruleset::Chinese)
            .unwrap();
    assert!(matches!(tree.ruleset, Ruleset::Japanese));
    // plain parse_sgf defaults to the product default (chinese) and writes
    // no RU property
    let tree = parse_sgf("(;GM[1]FF[4]SZ[19];B[aa])").unwrap();
    assert!(matches!(tree.ruleset, Ruleset::Chinese));
    assert!(tree.node(tree.root).get_property("RU").is_none());
}

#[test]
fn decode_sgf_bytes_gbk() {
    // "(;GM[1]FF[4]SZ[19]PB[黑棋高手]PW[白方新手]KM[6.5]RE[B+3]C[这是一盘测试对局，黑棋中盘胜。];B[pd];W[dp];B[pp])"
    // in GBK (chardetng needs a few hanzi to commit to GBK over EUC-KR/Big5)
    const GBK: &[u8] = &[
        0x28, 0x3B, 0x47, 0x4D, 0x5B, 0x31, 0x5D, 0x46, 0x46, 0x5B, 0x34, 0x5D, 0x53, 0x5A, 0x5B,
        0x31, 0x39, 0x5D, 0x50, 0x42, 0x5B, 0xBA, 0xDA, 0xC6, 0xE5, 0xB8, 0xDF, 0xCA, 0xD6, 0x5D,
        0x50, 0x57, 0x5B, 0xB0, 0xD7, 0xB7, 0xBD, 0xD0, 0xC2, 0xCA, 0xD6, 0x5D, 0x4B, 0x4D, 0x5B,
        0x36, 0x2E, 0x35, 0x5D, 0x52, 0x45, 0x5B, 0x42, 0x2B, 0x33, 0x5D, 0x43, 0x5B, 0xD5, 0xE2,
        0xCA, 0xC7, 0xD2, 0xBB, 0xC5, 0xCC, 0xB2, 0xE2, 0xCA, 0xD4, 0xB6, 0xD4, 0xBE, 0xD6, 0xA3,
        0xAC, 0xBA, 0xDA, 0xC6, 0xE5, 0xD6, 0xD0, 0xC5, 0xCC, 0xCA, 0xA4, 0xA1, 0xA3, 0x5D, 0x3B,
        0x42, 0x5B, 0x70, 0x64, 0x5D, 0x3B, 0x57, 0x5B, 0x64, 0x70, 0x5D, 0x3B, 0x42, 0x5B, 0x70,
        0x70, 0x5D, 0x29,
    ];
    let text = decode_sgf_bytes(GBK);
    let tree = parse_sgf(&text).unwrap();
    assert_eq!(
        tree.node(tree.root).get_property("PB"),
        Some("黑棋高手"),
        "decoded: {text:?}"
    );
    assert_eq!(tree.node(tree.root).get_property("PW"), Some("白方新手"));
    assert_eq!(tree.node(tree.root).get_property("RE"), Some("B+3"));
    assert_eq!(
        tree.nodes_from_root(
            tree.node(tree.node(tree.node(tree.root).children[0]).children[0])
                .children[0]
        )
        .len(),
        4
    );
}

#[test]
fn parse_ngf_basic() {
    let ngf = "\
AP[uGO]
RE[B+R]
PB[Black Player]
PW[White Player]
KM[6.5]
SZ[19]
HI[0]
FG[257:]
CM[cyberoro comment]
GN[some game]
PC[1]
US[uploader]
V[[]]
N[0]
;B[pd]
;W[dp]
;B[pp]
";
    let tree = crate::sgf::formats::parse_ngf(ngf).unwrap();
    assert_eq!(tree.board_size, BoardSize::square(19));
    assert_eq!(tree.komi, 6.5);
    assert_eq!(
        tree.node(tree.root).get_property("PB"),
        Some("Black Player")
    );
    assert_eq!(tree.node(tree.root).get_property("RE"), Some("B+R"));
    // NGF-only keys never leak into the tree
    for key in ["HI", "FG", "CM", "GN", "PC", "US", "V"] {
        assert!(
            !tree.node(tree.root).properties.contains_key(key),
            "NGF key {key} should be stripped"
        );
    }
    // SGF coordinate semantics: pd -> (15,15), dp -> (3,3), pp -> (15,3)
    let n1 = tree.node(tree.root).children[0];
    let n2 = tree.node(n1).children[0];
    let n3 = tree.node(n2).children[0];
    assert_eq!(tree.nodes.len(), 4, "root + three moves");
    assert_eq!(
        tree.node(n1).primary_move().unwrap().coords.unwrap(),
        Coord::new(15, 15)
    );
    assert_eq!(
        tree.node(n2).primary_move().unwrap().coords.unwrap(),
        Coord::new(3, 3)
    );
    assert_eq!(
        tree.node(n3).primary_move().unwrap().coords.unwrap(),
        Coord::new(15, 3)
    );
}

#[test]
fn parse_ngf_strips_lines_without_values_and_errors_on_garbage() {
    // non-property junk lines are skipped instead of breaking the parse
    let ngf = "\
junk line without brackets
SZ[9]
KM[0.5]
;B[cc];W[gg]
";
    let tree = crate::sgf::formats::parse_ngf(ngf).unwrap();
    assert_eq!(tree.board_size, BoardSize::square(9));
    assert_eq!(tree.nodes.len(), 3, "root + two moves on one line");
    // malformed property value is a parse error
    assert!(crate::sgf::formats::parse_ngf("PB[name\n").is_err());
}

#[test]
fn parse_gib_stones_and_pass() {
    let gib = "\
[GAME INFORMATION]
[FILE SIZE 1234 DATE 2024-01-01]
STO 0 1 2 3 3 1
STO 1 2 2 15 15 2
STO 2 1 2 3 15 3
STO 3 2 2 399 399 4
STO 4 1 2 15 3 5
";
    let tree = crate::sgf::formats::parse_gib(gib).unwrap();
    assert_eq!(tree.board_size, BoardSize::square(19));
    assert!(matches!(tree.ruleset, Ruleset::Chinese));
    assert_eq!(tree.komi, 7.5);
    // top-left origin flipped to A1: (3,3)->(3,15), (15,15)->(15,3), ...
    let n1 = tree.node(tree.root).children[0];
    assert_eq!(
        tree.node(n1).primary_move().unwrap(),
        Move::play(Color::Black, 3, 15)
    );
    let n2 = tree.node(n1).children[0];
    assert_eq!(
        tree.node(n2).primary_move().unwrap(),
        Move::play(Color::White, 15, 3)
    );
    let n3 = tree.node(n2).children[0];
    assert_eq!(
        tree.node(n3).primary_move().unwrap(),
        Move::play(Color::Black, 3, 3)
    );
    // x >= 399 encodes a pass
    let n4 = tree.node(n3).children[0];
    assert!(tree.node(n4).primary_move().unwrap().is_pass());
    let n5 = tree.node(n4).children[0];
    assert_eq!(
        tree.node(n5).primary_move().unwrap(),
        Move::play(Color::Black, 15, 15)
    );
}

#[test]
fn parse_gib_rejects_input_without_sto() {
    assert!(crate::sgf::formats::parse_gib("[only header]\n[nonsense]\n").is_err());
}

#[test]
fn parse_game_file_routes_by_extension() {
    let dir = std::env::temp_dir().join(format!("kata-core-formats-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sgf_path = dir.join("game.SGF");
    std::fs::write(&sgf_path, "(;GM[1]FF[4]SZ[19]KM[6.5];B[pd])").unwrap();
    let ngf_path = dir.join("game.ngf");
    std::fs::write(&ngf_path, "SZ[19]\nKM[6.5]\n;B[pd];W[dp]\n").unwrap();
    let gib_path = dir.join("game.gib");
    std::fs::write(&gib_path, "[FILE HEADER LINE]\nSTO 0 1 2 3 3 1\n").unwrap();
    let unknown_path = dir.join("game.xyz");
    std::fs::write(&unknown_path, "(;GM[1]FF[4]SZ[9];B[cc])").unwrap();
    let missing_path = dir.join("nope.sgf");

    // extension matching is case-insensitive
    let tree = crate::sgf::formats::parse_game_file(&sgf_path).unwrap();
    assert_eq!(
        tree.node(tree.root).children.len(),
        1,
        "uppercase extension still routes as SGF"
    );
    let tree = crate::sgf::formats::parse_game_file(&ngf_path).unwrap();
    assert_eq!(tree.nodes.len(), 3, "root + two ngf moves");
    let tree = crate::sgf::formats::parse_game_file(&gib_path).unwrap();
    assert_eq!(
        tree.node(tree.root).children[0],
        crate::tree::NodeId(1),
        "gib routes through the GIB reader"
    );
    // unknown extensions fall back to SGF
    let tree = crate::sgf::formats::parse_game_file(&unknown_path).unwrap();
    assert_eq!(tree.board_size, BoardSize::square(9));
    // missing file and unparseable content surface as CoreError
    assert!(crate::sgf::formats::parse_game_file(&missing_path).is_err());
    let bad = dir.join("bad.ngf");
    std::fs::write(&bad, "PB[unterminated\n").unwrap();
    assert!(crate::sgf::formats::parse_game_file(&bad).is_err());

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn parse_ngf_wrapped_values_and_ident_spacing() {
    // Cyberoro writers wrap long values across lines and may pad between the
    // identifier and its bracket
    let ngf = "\
AP [uGO]
RE [B+3]
PB [Black
Player]
PW[White Player]
SZ [19]
;B[pd]
;W[dp]
";
    let tree = crate::sgf::formats::parse_ngf(ngf).unwrap();
    assert_eq!(tree.board_size, BoardSize::square(19));
    // the wrapped PB value joined without the newline
    assert_eq!(tree.node(tree.root).get_property("PB"), Some("BlackPlayer"));
    assert_eq!(tree.node(tree.root).get_property("RE"), Some("B+3"));
    assert_eq!(tree.nodes.len(), 3, "root + two moves");
}

#[test]
fn decode_sgf_bytes_encoding_upgrades_and_edge_cases() {
    // 1. UTF-8 falsely declaring CA[gb2312] must stay UTF-8 (guishou-moshou real bug)
    let fake_gb = "(;GM[1]FF[4]CA[gb2312]SZ[19]PB[陈耀烨]PW[时越]C[黑棋二路潜入];B[pd];W[dp])";
    let (decoded, enc) = crate::sgf::decode_sgf_bytes_with_encoding(fake_gb.as_bytes());
    assert_eq!(enc, encoding_rs::UTF_8);
    assert!(decoded.contains("陈耀烨") && decoded.contains("二路潜入"));

    // 2. CA[gb2312] placed after non-ASCII GN[...] must still be found
    let late_ca = "(;GM[1]FF[4]SZ[19]GN[第一局]CA[gb2312]PB[聂卫平]PW[藤泽秀行]C[腾挪成功];B[pd])";
    let (late_bytes, _, _) = encoding_rs::GB18030.encode(late_ca);
    let (decoded, enc) = crate::sgf::decode_sgf_bytes_with_encoding(&late_bytes);
    assert_eq!(enc, encoding_rs::GBK);
    assert!(decoded.contains("聂卫平") && decoded.contains("腾挪成功"));

    // 3. GBK falsely declaring CA[ISO-8859-1] must NOT decode as Windows-1252
    let gbk_fake_latin = "(;GM[1]FF[4]CA[ISO-8859-1]SZ[19]PB[党毅飞]PW[杨鼎新]C[双方在左下角展开复杂劫争];B[pd])";
    let (gbk_bytes, _, _) = encoding_rs::GB18030.encode(gbk_fake_latin);
    let (decoded, enc) = crate::sgf::decode_sgf_bytes_with_encoding(&gbk_bytes);
    assert_eq!(enc, encoding_rs::GBK);
    assert!(decoded.contains("党毅飞") && decoded.contains("复杂劫争"));

    // 4. Double-encoded UTF-8 repair (lucidtree_pro_23k real bug)
    let clean = "(;GM[1]FF[4]CA[UTF-8]SZ[19]GN[2025韩国围棋联赛]PB[朴廷桓]PW[申旻埈];B[pd])";
    let double: String = clean.as_bytes().iter().map(|&b| b as char).collect();
    let (decoded, _) = crate::sgf::decode_sgf_bytes_with_encoding(double.as_bytes());
    assert!(decoded.contains("韩国围棋联赛") && decoded.contains("朴廷桓"), "got: {decoded}");

    // 5. Damaged UTF-8 rescue (foxwq_pro_10k CP1252-corrupted UTF-8)
    let fox = "(;GM[1]FF[4]SZ[19]GN[野狐职业]PB[马逸超]PW[赵治勋]C[中盘战斗非常激烈];B[pd])";
    let damaged: Vec<u8> = fox
        .as_bytes()
        .iter()
        .map(|&b| if matches!(b, 0x81 | 0x8D | 0x8F | 0x90 | 0x9D) { b'?' } else { b })
        .collect();
    let (decoded, enc) = crate::sgf::decode_sgf_bytes_with_encoding(&damaged);
    assert_eq!(enc, encoding_rs::UTF_8);
    assert!(decoded.contains("马逸超") && decoded.contains("赵治勋") && decoded.contains("中盘战斗"));

    // 6. Prose preamble `(see ...)` + multi-tree split + PL[1]/PL[2] + truncated EOF close
    let mt = "Intro (see http://example.com)\n\n(;GM[1]FF[4]SZ[19]PL[1];B[pd];W[dd])\n(;GM[1]FF[4]SZ[19]PL[2];W[qd];B[dp]";
    let trees = crate::sgf::patch::split_root_trees(mt);
    assert_eq!(trees.len(), 2);
    assert_eq!(crate::sgf::patch::count_root_trees(mt), 2);
    let t1 = parse_sgf(trees[0]).unwrap();
    assert_eq!(t1.initial_player, Color::Black);
    let t2 = parse_sgf(trees[1]).unwrap();
    assert_eq!(t2.initial_player, Color::White);
    assert_eq!(t2.nodes.len(), 3);

    // 7. Missing leading '('
    let t3 = parse_sgf(";GM[1]FF[4]SZ[19];B[pd];W[dd])").unwrap();
    assert_eq!(t3.nodes.len(), 3);

    // 8. Positional Cyberoro NGF + Tygem GIB STO 0 <seq> <color> <x> <y>
    let ngf = "Event\n19\nWhiteP\nBlackP\nSeoul\n0\n6.5\n20010512\nB+R\n2\nPM01BQD\nPM02WEE\n";
    let t_ngf = crate::sgf::formats::parse_ngf(ngf).unwrap();
    assert_eq!(t_ngf.nodes.len(), 3);
    assert_eq!(t_ngf.node(t_ngf.root).get_property("PB"), Some("BlackP"));
    let gib = "[GAMEBLACKNAME=BlackG]\n[GAMEWHITENAME=WhiteG]\n[GAMERESULT=W+R]\n[GAMEKOMI=6.5]\nSTO 0 1 1 15 3\nSTO 0 2 2 3 3\nSTO 0 3 1 15 15\n";
    let t_gib = crate::sgf::formats::parse_gib(gib).unwrap();
    assert_eq!(t_gib.nodes.len(), 4);
    assert_eq!(t_gib.komi, 6.5);
    assert_eq!(t_gib.node(t_gib.root).get_property("PB"), Some("BlackG"));
    assert_eq!(t_gib.node(t_gib.root).get_property("RE"), Some("W+R"));

    // 9. P1-5: short Western/Latin-1 SGF without CA[] must decode as Windows-1252, NOT GBK
    let western = "(;GM[1]FF[4]SZ[19]PB[François]PW[Müller]C[très bien];B[pd])";
    let (w_bytes, _, _) = encoding_rs::WINDOWS_1252.encode(western);
    let (decoded, enc) = crate::sgf::decode_sgf_bytes_with_encoding(&w_bytes);
    assert_eq!(enc, encoding_rs::WINDOWS_1252);
    assert!(decoded.contains("François") && decoded.contains("Müller") && decoded.contains("très bien"));
}

#[test]
fn decode_text_bytes_supports_cjk_encodings() {
    use crate::sgf::decode_text_bytes;
    let u = "烂柯棋道 · 柯洁 vs 申真谞";
    assert_eq!(decode_text_bytes(u.as_bytes()), u);
    let (gbk, _, _) = encoding_rs::GBK.encode("围棋名人战决赛第一局黑棋小飞守角");
    assert_eq!(decode_text_bytes(&gbk), "围棋名人战决赛第一局黑棋小飞守角");
    let (sjis, _, _) = encoding_rs::SHIFT_JIS.encode("本因坊戦挑戦手合第一局黒番星小目");
    assert_eq!(decode_text_bytes(&sjis), "本因坊戦挑戦手合第一局黒番星小目");
    let (big5, _, _) = encoding_rs::BIG5.encode("圍棋棋聖戰決賽第一局黑棋點三三");
    assert_eq!(decode_text_bytes(&big5), "圍棋棋聖戰決賽第一局黑棋點三三");
    let (kr, _, _) = encoding_rs::EUC_KR.encode("바둑명인전결승제일국흑선화점");
    assert_eq!(decode_text_bytes(&kr), "바둑명인전결승제일국흑선화점");
}

#[test]
fn parse_ngf_rejects_empty_and_garbage_input() {
    assert!(crate::sgf::formats::parse_ngf("").is_err());
    assert!(crate::sgf::formats::parse_ngf("   \n\n  \n").is_err());
    assert!(crate::sgf::formats::parse_ngf("junk line\nanother junk\n").is_err());
    // only dropped keys is still no content
    assert!(crate::sgf::formats::parse_ngf("HI[0]\nFG[257:]\n").is_err());
    // a single valid property is enough to parse
    let tree = crate::sgf::formats::parse_ngf("SZ[9]\n").unwrap();
    assert_eq!(tree.board_size, BoardSize::square(9));
}

#[test]
fn parse_ngf_with_default_ruleset_inherits_ru() {
    let ngf = "SZ[19]\n;B[pd]\n";
    let tree = crate::sgf::formats::parse_ngf_with_default_ruleset(ngf, Ruleset::Korean).unwrap();
    assert!(matches!(tree.ruleset, Ruleset::Korean));
    assert_eq!(tree.node(tree.root).get_property("RU"), Some("korean"));
    // an explicit RU in the NGF still wins
    let ngf = "SZ[19]\nRU[japanese]\n;B[pd]\n";
    let tree = crate::sgf::formats::parse_ngf_with_default_ruleset(ngf, Ruleset::Korean).unwrap();
    assert!(matches!(tree.ruleset, Ruleset::Japanese));
    // the plain entry point keeps the product default (chinese)
    let tree = crate::sgf::formats::parse_ngf("SZ[19]\n;B[pd]\n").unwrap();
    assert!(matches!(tree.ruleset, Ruleset::Chinese));
}

#[test]
fn parse_game_file_with_default_ruleset_routes_all_formats() {
    let dir = std::env::temp_dir().join(format!("kata-core-formats-def-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sgf_path = dir.join("game.sgf");
    std::fs::write(&sgf_path, "(;GM[1]FF[4]SZ[19];B[pd])").unwrap();
    let ngf_path = dir.join("game.ngf");
    std::fs::write(&ngf_path, "SZ[19]\n;B[pd]\n").unwrap();
    let gib_path = dir.join("game.gib");
    std::fs::write(&gib_path, "[FILE HEADER LINE]\nSTO 0 1 2 3 3 1\n").unwrap();

    let tree =
        crate::sgf::formats::parse_game_file_with_default_ruleset(&sgf_path, Ruleset::Aga).unwrap();
    assert!(matches!(tree.ruleset, Ruleset::Aga));
    assert_eq!(tree.node(tree.root).get_property("RU"), Some("aga"));
    let tree =
        crate::sgf::formats::parse_game_file_with_default_ruleset(&ngf_path, Ruleset::Aga).unwrap();
    assert!(matches!(tree.ruleset, Ruleset::Aga));
    // gib is chinese-rules by construction, the default does not apply
    let tree =
        crate::sgf::formats::parse_game_file_with_default_ruleset(&gib_path, Ruleset::Aga).unwrap();
    assert!(matches!(tree.ruleset, Ruleset::Chinese));
    // the plain entry point keeps the product default (chinese)
    let tree = crate::sgf::formats::parse_game_file(&sgf_path).unwrap();
    assert!(matches!(tree.ruleset, Ruleset::Chinese));

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn decode_sgf_bytes_strips_boms() {
    // UTF-8 BOM
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(b"(;GM[1]FF[4]SZ[19]PB[A];B[pd])");
    let text = decode_sgf_bytes(&bytes);
    assert!(text.starts_with("(;GM"), "decoded: {text:?}");
    assert!(parse_sgf(&text).is_ok());
    // UTF-16 LE BOM
    let utf16: Vec<u8> = "(;GM[1]SZ[19]PB[A];B[pd])"
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend_from_slice(&utf16);
    let text = decode_sgf_bytes(&bytes);
    assert!(text.starts_with("(;GM"), "decoded: {text:?}");
    assert!(parse_sgf(&text).is_ok());
    // UTF-16 BE BOM
    let utf16: Vec<u8> = "(;GM[1]SZ[19]PB[A];B[pd])"
        .encode_utf16()
        .flat_map(|u| u.to_be_bytes())
        .collect();
    let mut bytes = vec![0xFE, 0xFF];
    bytes.extend_from_slice(&utf16);
    let text = decode_sgf_bytes(&bytes);
    assert!(text.starts_with("(;GM"), "decoded: {text:?}");
    // a bare leading ZWNBSP (BOM re-encoded as text) is stripped
    let text = decode_sgf_bytes("\u{feff}(;GM[1]SZ[19];B[pd])".as_bytes());
    assert!(text.starts_with("(;GM"), "decoded: {text:?}");
}

#[test]
fn decode_sgf_bytes_prefers_ca_label_over_detection() {
    // GBK bytes carrying an explicit CA[GB2312] header: the label wins over
    // the statistical detector
    // "(;GM[1]FF[4]CA[GB2312]PB[黑棋];B[pd])" in GBK
    const GBK: &[u8] = &[
        0x28, 0x3B, 0x47, 0x4D, 0x5B, 0x31, 0x5D, 0x46, 0x46, 0x5B, 0x34, 0x5D, 0x43, 0x41, 0x5B,
        0x47, 0x42, 0x32, 0x33, 0x31, 0x32, 0x5D, 0x50, 0x42, 0x5B, 0xBA, 0xDA, 0xC6, 0xE5, 0x5D,
        0x3B, 0x42, 0x5B, 0x70, 0x64, 0x5D, 0x29,
    ];
    let text = decode_sgf_bytes(GBK);
    let tree = parse_sgf(&text).unwrap();
    assert_eq!(tree.node(tree.root).get_property("PB"), Some("黑棋"));
}

#[test]
fn parse_zgf_accepts_sgf_text_with_defaults() {
    use crate::sgf::formats::parse_zgf;
    use crate::sgf::formats::parse_zgf_with_default_ruleset;

    let zgf = "(;GM[1]FF[4]SZ[19]KM[0.0];B[pd];W[dp])";
    let tree = parse_zgf(zgf).unwrap();
    assert_eq!(tree.board_size, BoardSize::square(19));
    // no RU in the record: the product default (Chinese) is written back
    assert!(matches!(tree.ruleset, Ruleset::Chinese));
    assert_eq!(
        tree.node(tree.root).children.len(),
        1,
        "main line starts at the root"
    );
    // caller-supplied default ruleset inherits instead
    let tree = parse_zgf_with_default_ruleset(zgf, Ruleset::Japanese).unwrap();
    assert!(matches!(tree.ruleset, Ruleset::Japanese));
    // leading whitespace is tolerated (trimmed before the '(' check)
    let tree = parse_zgf("   \n(;GM[1];B[dd])").unwrap();
    assert!(tree.node(tree.root).children.len() == 1);
}

#[test]
fn parse_zgf_rejects_garbage() {
    use crate::sgf::formats::parse_zgf;

    for garbage in ["hello world", "", "GM[1];B[dd]", " (;", ";B[dd])"] {
        assert!(parse_zgf(garbage).is_err(), "{garbage:?} must be rejected");
    }
}

#[test]
fn parse_game_file_routes_zgf_extension() {
    use crate::sgf::formats::parse_game_file;

    let dir = std::env::temp_dir().join(format!("kata-core-zgf-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("zen.zgf");
    std::fs::write(
        &path,
        b"(;GM[1]FF[4]SZ[19]RU[ancient-area]KM[0];B[pd];W[dp])",
    )
    .unwrap();
    let tree = parse_game_file(&path).unwrap();
    assert!(matches!(tree.ruleset, Ruleset::AncientArea));
    assert_eq!(tree.komi, 0.0);
    // 垃圾内容走 .zgf 路由同样报错
    std::fs::write(&path, b"not a zgf at all").unwrap();
    assert!(parse_game_file(&path).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
