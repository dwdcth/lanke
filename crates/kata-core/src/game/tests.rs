use super::*;
use crate::analysis::{MoveInfo, RootInfo};
use crate::tree::NodeId;

fn game19() -> Game {
    Game::new(BoardSize::square(19), 6.5, Ruleset::Japanese, 0)
}

fn b(x: u8, y: u8) -> Move {
    Move::play(Color::Black, x, y)
}

fn w(x: u8, y: u8) -> Move {
    Move::play(Color::White, x, y)
}

fn set_score(tree: &mut GameTree, id: NodeId, score: f64, visits: u64) {
    let response = crate::analysis::AnalysisResponse {
        id: format!("q{id:?}"),
        move_infos: vec![MoveInfo {
            move_gtp: "Q16".into(),
            score_lead: score,
            order: 0,
            visits,
            pv: vec!["Q16".to_string(), "D4".to_string()],
            ..Default::default()
        }],
        root_info: Some(RootInfo {
            score_lead: score,
            winrate: 0.5,
            visits,
            ..Default::default()
        }),
        ..Default::default()
    };
    tree.set_analysis(id, &response, None, false, None, false);
}

#[test]
fn play_undo_redo_lifecycle() {
    let mut game = game19();
    game.play(b(4, 4), false).unwrap();
    let n2 = game.play(w(16, 16), false).unwrap();
    let n3 = game.play(b(3, 3), false).unwrap();
    assert_eq!(game.current, n3);
    assert_eq!(
        game.board.at(crate::types::Coord::new(3, 3)),
        Some(Color::Black)
    );
    game.undo(1);
    assert_eq!(game.current, n2); // single parent step (upstream game.py:248)
    assert_eq!(
        game.board.at(crate::types::Coord::new(3, 3)),
        None,
        "undone stone removed from the board"
    );
    game.redo(1);
    assert_eq!(game.current, n3);
    game.undo(5); // clamps at root
    assert_eq!(game.current, game.tree.root);
    assert_eq!(game.board.stones().len(), 0);
    game.redo(2);
    assert_eq!(game.current, n2);
    // replaying an existing move reuses the node
    let n3b = game.play(b(3, 3), false).unwrap();
    assert_eq!(n3b, n3);
    // illegal move rolls back cleanly
    assert!(game.play(b(3, 3), false).is_err());
    assert_eq!(game.current, n3);
}

#[test]
fn branching_and_navigation() {
    let mut game = game19();
    let n1 = game.play(b(4, 4), false).unwrap();
    let main = game.play(w(16, 16), false).unwrap();
    game.undo(1);
    let variation = game.play(w(3, 15), false).unwrap();
    assert_ne!(main, variation);
    assert_eq!(game.tree.node(n1).children.len(), 2);
    game.set_current_node(n1).unwrap(); // redo advances from the fork
    game.redo(1);
    assert_eq!(game.current, main, "redo follows first child");
    // undo to branch: go back to the node where the line split
    game.play(b(10, 10), false).unwrap();
    game.undo_to_branch();
    assert_eq!(game.current, n1);
    // undo to main branch from deep in the variation
    game.set_current_node(variation).unwrap();
    let v2 = game.play(b(10, 10), false).unwrap();
    let _ = v2;
    game.undo_to_main_branch();
    assert_eq!(game.current, n1, "main branch split point");
    // make mainline
    game.set_current_node(variation).unwrap();
    game.tree.make_mainline(variation);
    game.set_current_node(game.tree.root).unwrap();
    game.redo(2);
    assert_eq!(game.current, variation);
}

#[test]
fn insert_mode_copies_tail() {
    let mut game = game19();
    let n1 = game.play(b(4, 4), false).unwrap();
    let n2 = game.play(w(16, 16), false).unwrap();
    let n3 = game.play(b(3, 3), false).unwrap();
    game.play(w(16, 4), false).unwrap();
    // navigate back to n1 and insert a move
    game.set_current_node(n1).unwrap();
    let res = game.toggle_insert_mode().unwrap();
    assert_eq!(res, None);
    assert!(game.insert_mode);
    assert_eq!(game.insert_after, Some(n2));
    // navigation blocked during insert
    assert!(game.set_current_node(n3).is_err());
    // play the inserted move
    let inserted = game.play(b(10, 10), false).unwrap();
    // in insert mode, undo deletes the inserted node from the tree (the
    // arena slot stays but the node is detached from its parent)
    game.undo(1);
    assert!(!game.tree.node(n1).children.contains(&inserted));
    assert_eq!(game.current, n1);
    game.play(b(10, 10), false).unwrap();
    // finish insert mode: the remaining tail (n2, n3, n4 moves) is copied
    let copied = game.toggle_insert_mode().unwrap();
    assert_eq!(copied, Some(3));
    assert!(!game.insert_mode);
    // upstream: current stays at the inserted node; the copied tail hangs
    // below it (n1 -> B(10,10) -> W(16,16) -> B(3,3) -> W(16,4))
    let path = game.tree.nodes_from_root(game.current);
    assert_eq!(path.len(), 3);
    assert_eq!(
        game.board.at(crate::types::Coord::new(10, 10)),
        Some(Color::Black)
    );
    // navigate to the end of the copied tail
    game.redo(3);
    let path = game.tree.nodes_from_root(game.current);
    assert_eq!(path.len(), 6);
    assert_eq!(
        game.board.at(crate::types::Coord::new(3, 3)),
        Some(Color::Black)
    );
    assert_eq!(
        game.board.at(crate::types::Coord::new(16, 4)),
        Some(Color::White)
    );
}

#[test]
fn insert_mode_no_children_stays_off() {
    let mut game = game19();
    let res = game.toggle_insert_mode().unwrap();
    assert_eq!(res, None);
    assert!(!game.insert_mode, "no children -> insert mode stays off");
}

#[test]
fn shortcuts_navigate() {
    let mut game = game19();
    let n1 = game.play(b(4, 4), false).unwrap();
    game.play(w(16, 16), false).unwrap();
    game.play(b(3, 3), false).unwrap();
    let n4 = game.play(w(16, 4), false).unwrap();
    game.tree.add_shortcut(n1, n4);
    game.set_current_node(n1).unwrap();
    game.redo(1);
    assert_eq!(game.current, n4, "redo jumps the shortcut to n4");
    game.undo(1);
    assert_eq!(game.current, n1, "undo jumps back over the shortcut");
}

#[test]
fn manual_score_japanese() {
    // finished corner position with clear ownership
    let mut game = Game::new(BoardSize::square(5), 6.5, Ruleset::Japanese, 0);
    // black surrounds the bottom left, white the top right
    for mv in [b(0, 1), w(4, 3), b(1, 0), w(3, 4), b(0, 4), w(4, 4)] {
        game.play(mv, false).unwrap();
    }
    let current = game.current;
    let squares = 25;
    // ownership: black positive bottom-left triangle, white negative top right
    let mut ownership = vec![0.0f32; squares];
    for y in 0..5u8 {
        for x in 0..5u8 {
            let ix = (4 - y) as usize * 5 + x as usize; // katago top-first
            if x + y <= 3 {
                ownership[ix] = 0.95;
            } else if x + y >= 6 {
                ownership[ix] = -0.95;
            }
        }
    }
    let parent = game.tree.node(current).parent.unwrap();
    game.tree.node_mut(parent).analysis.ownership = Some(ownership.clone());
    game.tree.node_mut(current).analysis.ownership = Some(ownership);
    game.tree.node_mut(current).analysis.root = Some(RootInfo {
        score_lead: 0.0,
        ..Default::default()
    });
    let score = game.manual_score_with_lang(Lang::En);
    // 8 empty black-owned points - 3 empty white-owned points - 6.5 komi
    assert_eq!(score.as_deref(), Some("W+1.5"), "got {score:?}");
}

#[test]
fn manual_score_no_ownership_falls_back_to_score() {
    let mut game = game19();
    game.play(b(4, 4), false).unwrap();
    let current = game.current;
    game.tree.node_mut(current).analysis.root = Some(RootInfo {
        score_lead: 3.3,
        ..Default::default()
    });
    // round(2*3.3)/2 = round(6.6)/2 = 7/2 = 3.5
    assert_eq!(
        game.manual_score_with_lang(Lang::En).as_deref(),
        Some("B+3.5?")
    );
}

#[test]
fn end_result_double_pass_and_resign() {
    let mut game = game19();
    assert_eq!(game.end_result(), None);
    game.play(Move::pass(Color::Black), false).unwrap();
    game.play(Move::pass(Color::White), false).unwrap();
    let result = game.end_result_with_lang(Lang::En);
    // no analysis -> board-game-end string
    assert_eq!(result.as_deref(), Some("game\nend"));
    game.resign(Color::Black);
    assert_eq!(game.end_result().as_deref(), Some("W+R"));
}

#[test]
fn analyze_undo_teaching() {
    let mut game = game19();
    let trainer = TrainerConfig::default(); // thresholds [12,6,3,1.5,0.5,0], prompts [1,1,1,0.5,0,0]
    let n1 = game.play(b(4, 4), false).unwrap();
    let root_id = game.tree.root;
    set_score(&mut game.tree, root_id, 5.0, 100);
    set_score(&mut game.tree, n1, 4.9, 100);
    // white move losing 7 points (black-perspective score rises 4.9 -> 11.9)
    let n2 = game.play(w(16, 16), false).unwrap();
    set_score(&mut game.tree, n2, 11.9, 100);
    let result = game.analyze_undo(n2, &trainer);
    assert_eq!(result, Some(true));
    assert_eq!(game.tree.node(n2).auto_undo, Some(true));
    assert_eq!(game.current, n1, "game undid the mistake");
    // small loss -> no undo
    let n3 = game.play(w(3, 3), false).unwrap();
    set_score(&mut game.tree, n3, 5.3, 100); // white lost 0.4 points
    let result = game.analyze_undo(n3, &trainer);
    assert_eq!(result, Some(false));
    assert_eq!(game.tree.node(n3).auto_undo, Some(false));
    assert_eq!(game.current, n3);
    // second application is a no-op
    assert_eq!(game.analyze_undo(n3, &trainer), None);
}

#[test]
fn analyze_undo_fractional_probability() {
    let trainer = TrainerConfig {
        num_undo_prompts: vec![1.0, 1.0, 1.0, 0.5, 0.5, 0.0],
        ..TrainerConfig::default()
    };
    // undo_threshold 0.7 >= 0.5 -> no undo
    let mut game = game19();
    let n1 = game.play(b(4, 4), false).unwrap();
    let root_id = game.tree.root;
    set_score(&mut game.tree, root_id, 5.0, 100);
    set_score(&mut game.tree, n1, 4.9, 100);
    let n2 = game.play(w(16, 16), false).unwrap();
    set_score(&mut game.tree, n2, 7.0, 100); // lost 2.1 -> class 3 -> 0.5 prompts
    game.tree.node_mut(n2).undo_threshold = 0.7;
    assert_eq!(game.analyze_undo(n2, &trainer), Some(false));
    assert_eq!(game.current, n2);
    // undo_threshold 0.3 < 0.5 -> undo
    let mut game2 = game19();
    let n1b = game2.play(b(4, 4), false).unwrap();
    let root_id = game2.tree.root;
    set_score(&mut game2.tree, root_id, 5.0, 100);
    set_score(&mut game2.tree, n1b, 4.9, 100);
    let n2b = game2.play(w(16, 16), false).unwrap();
    set_score(&mut game2.tree, n2b, 7.0, 100);
    game2.tree.node_mut(n2b).undo_threshold = 0.3;
    assert_eq!(game2.analyze_undo(n2b, &trainer), Some(true));
    assert_eq!(game2.current, game2.tree.node(n2b).parent.unwrap());
}

#[test]
fn find_mistake_navigation() {
    let mut game = game19();
    let trainer_setup = |game: &mut Game| -> Vec<NodeId> {
        let mut ids = vec![];
        let root_id = game.tree.root;
        set_score(&mut game.tree, root_id, 5.0, 100);
        ids.push(game.play(b(4, 4), false).unwrap());
        set_score(&mut game.tree, ids[0], 4.9, 100); // black small loss
        ids.push(game.play(w(16, 16), false).unwrap());
        set_score(&mut game.tree, ids[1], 12.8, 100); // white lost 7.9 points
        ids.push(game.play(b(3, 3), false).unwrap());
        set_score(&mut game.tree, ids[2], 12.7, 100); // black small loss
        ids.push(game.play(w(2, 2), false).unwrap());
        set_score(&mut game.tree, ids[3], 12.6, 100); // white small loss
        ids
    };
    let ids = trainer_setup(&mut game);
    // next mistake from root: white's move at ids[1] (first checked advance is ids[1]?
    // move 0 -> ids[0] unchecked, move 1 -> ids[1] checked)
    game.set_current_node(game.tree.root).unwrap();
    assert!(game.find_mistake(MistakeNavigation::Next, 5.0));
    assert_eq!(game.current, ids[0], "positioned before the mistake");
    // previous mistake from the end
    game.set_current_node(ids[3]).unwrap();
    assert!(game.find_mistake(MistakeNavigation::Previous, 5.0));
    assert_eq!(game.current, ids[0]);
    // nothing left before root
    game.set_current_node(game.tree.root).unwrap();
    assert!(!game.find_mistake(MistakeNavigation::Previous, 5.0));
}

#[test]
fn format_comment_contents() {
    let mut game = game19();
    let root_id = game.tree.root;
    set_score(&mut game.tree, root_id, 5.0, 100);
    let n1 = game.play(b(4, 4), false).unwrap();
    set_score(&mut game.tree, n1, 2.0, 100); // lost 3 points
    let comment = game.format_comment_lang(
        n1,
        GameCommentOptions {
            sgf: true,
            details: true,
            ..Default::default()
        },
        Lang::En,
    );
    assert!(comment.contains("Move 1: B E5"), "{comment}");
    assert!(comment.contains("Score: B+2.0"), "{comment}");
    assert!(comment.contains("Win rate: W 50.0%"), "{comment}"); // 0.5 tie -> W (upstream)
    assert!(comment.contains("point loss"), "{comment}");
    assert!(comment.contains("Predicted top move"), "{comment}");
    assert!(comment.contains("PV:"), "{comment}");
    // root comment
    let root_comment =
        game.format_comment_lang(game.tree.root, GameCommentOptions::default(), Lang::En);
    assert!(root_comment.contains("Komi: 6.5"), "{root_comment}");
    assert!(root_comment.contains("Japanese"), "{root_comment}");
    // no analysis message
    let n2 = game.play(w(16, 16), false).unwrap();
    let no_analysis = game.format_comment_lang(
        n2,
        GameCommentOptions {
            sgf: true,
            ..Default::default()
        },
        Lang::En,
    );
    assert_eq!(no_analysis, "No analysis available");
    let analyzing = game.format_comment_lang(n2, GameCommentOptions::default(), Lang::En);
    assert_eq!(analyzing, "Analyzing move...");
}

#[test]
fn format_comment_policy_ranking() {
    let mut game = Game::new(BoardSize::square(5), 6.5, Ruleset::Japanese, 0);
    // root policy: best move at (2,2)
    let mut policy = vec![0.0f32; 26];
    policy[12] = 0.9; // flat top-first index of center (2,2)
    policy[25] = 0.1;
    game.tree.node_mut(game.tree.root).analysis.policy = Some(policy);
    game.tree.node_mut(game.tree.root).analysis.root = Some(RootInfo {
        score_lead: 0.0,
        ..Default::default()
    });
    let n1 = game.play(b(2, 2), false).unwrap();
    set_score(&mut game.tree, n1, 0.0, 10);
    let comment = game.format_comment_lang(
        n1,
        GameCommentOptions {
            details: true,
            ..Default::default()
        },
        Lang::En,
    );
    assert!(comment.contains("#1"), "policy rank in: {comment}");
    // different move -> policy best line shows up
    let mut game2 = Game::new(BoardSize::square(5), 6.5, Ruleset::Japanese, 0);
    let mut policy2 = vec![0.0f32; 26];
    policy2[12] = 0.9;
    game2.tree.node_mut(game2.tree.root).analysis.policy = Some(policy2);
    game2.tree.node_mut(game2.tree.root).analysis.root = Some(RootInfo {
        score_lead: 0.0,
        ..Default::default()
    });
    let n1b = game2.play(b(0, 0), false).unwrap();
    set_score(&mut game2.tree, n1b, 0.0, 10);
    let comment2 = game2.format_comment_lang(
        n1b,
        GameCommentOptions {
            details: true,
            ..Default::default()
        },
        Lang::En,
    );
    assert!(comment2.contains("Top policy move"), "{comment2}");
}

#[test]
fn from_tree_restores_shortcuts_and_handicap() {
    // fox-style handicap sgf: HA without AB and white moving first
    let sgf = "(;GM[1]FF[4]AP[foxwq:1]SZ[19]HA[4]KM[3];W[pd];B[dd];W[pp])";
    let tree = crate::sgf::parse_sgf(sgf).unwrap();
    let game = Game::from_tree(tree, None).unwrap();
    // handicap fallback places the stones
    assert_eq!(game.tree.node(game.tree.root).placements.len(), 4);
    assert!(game.external_game, "fox sgf is external");
    assert_eq!(
        game.next_player(),
        Color::White,
        "white plays after handicap stones"
    );
    // komi corrected to 0.5 by the fox quirk
    assert_eq!(game.tree.komi, 0.5);

    // shortcut round trip: serialize with shortcuts, reload
    let mut game2 = game19();
    let n1 = game2.play(b(4, 4), false).unwrap();
    let n2 = game2.play(w(16, 16), false).unwrap();
    let n3 = game2.play(b(3, 3), false).unwrap();
    let n4 = game2.play(w(16, 4), false).unwrap();
    let _ = n4;
    game2.tree.add_shortcut(n1, n3);
    let sgf_out = crate::sgf::serialize_sgf(&game2.tree, &SgfSaveOptions::default());
    assert!(sgf_out.contains("KTSID"), "{sgf_out}");
    assert!(sgf_out.contains("KTSF"), "{sgf_out}");
    let reloaded = Game::from_tree(crate::sgf::parse_sgf(&sgf_out).unwrap(), None).unwrap();
    assert_eq!(reloaded.tree.node(n3).shortcut_from, Some(n1));
    assert!(!reloaded.external_game, "our own AP is recognized");
    let _ = n2;
}

#[test]
fn handicap_game_setup() {
    let game = Game::new(BoardSize::square(19), 0.5, Ruleset::Japanese, 4);
    assert_eq!(game.board.stones().len(), 4);
    assert_eq!(game.next_player(), Color::White);
    assert_eq!(game.tree.node(game.tree.root).get_property("HA"), Some("4"));
}

#[test]
fn region_of_interest_normalized() {
    let mut game = game19();
    game.set_region_of_interest(0, 5, 0, 5);
    let roi = game.region_of_interest.unwrap();
    assert_eq!((roi.x_min, roi.x_max, roi.y_min, roi.y_max), (0, 5, 0, 5));
    game.set_region_of_interest(3, 3, 7, 7); // single point -> none
    assert!(game.region_of_interest.is_none());
    game.set_region_of_interest(0, 18, 0, 18); // whole board -> none
    assert!(game.region_of_interest.is_none());
}

#[test]
fn manual_score_counts_dead_stones_double() {
    // 5x5: black owns the left (2 territory points at 1.0), white the right;
    // one DEAD black stone sits in white territory (-1.0) and one dead white
    // stone sits in black territory (+1.0).
    let mut game = Game::new(BoardSize::square(5), 0.5, Ruleset::Japanese, 0);
    for mv in [
        b(0, 1),
        w(4, 3),
        b(1, 0),
        w(3, 4),
        b(0, 4),
        w(4, 4),
        b(2, 2),
        w(2, 3),
    ] {
        game.play(mv, false).unwrap();
    }
    let current = game.current;
    // stones on board: B(0,1) B(1,0) B(0,4) B(2,2) / W(4,3) W(3,4) W(4,4) W(2,3)
    // dead: B(0,4) and B(2,2) under white ownership, W(2,3) under black
    let mut ownership = vec![0.0f32; 25];
    for y in 0..5u8 {
        for x in 0..5u8 {
            let ix = (4 - y) as usize * 5 + x as usize; // katago top-first
            let val = match (x, y) {
                // empty territory: 6 black points, 4 white points
                (0, 0) | (0, 2) | (1, 1) | (1, 2) | (1, 3) | (2, 4) => 0.95,
                (3, 3) | (3, 1) | (4, 1) | (4, 2) => -0.95,
                // dead stones (opposing ownership on real stones)
                (0, 4) | (2, 2) => -0.95, // dead black
                (2, 3) => 0.95,           // dead white
                // living stones' own areas
                (0, 1) | (1, 0) => 0.95,
                (4, 3) | (3, 4) | (4, 4) => -0.95,
                _ => 0.0,
            };
            ownership[ix] = val;
        }
    }
    let parent = game.tree.node(current).parent.unwrap();
    game.tree.node_mut(parent).analysis.ownership = Some(ownership.clone());
    game.tree.node_mut(current).analysis.ownership = Some(ownership);
    game.tree.node_mut(current).analysis.root = Some(RootInfo {
        score_lead: 0.0,
        ..RootInfo::default()
    });
    let score = game.manual_score_with_lang(Lang::En).expect("scorable");
    // territory: 6 black - 4 white = +2; dead stones: 2 dead B (-2x2) + 1 dead
    // W (+2x1) = -2; komi 0.5 for white => 2 - 2 - 0.5 = -0.5 -> W+0.5.
    // (Without the x2 factor the buggy code would produce B+0.5.)
    assert_eq!(score, "W+0.5", "dead stones must count double");
}

#[test]
fn insert_mode_copy_keeps_ab_aw_setup() {
    let mut game = game19();
    let n1 = game.play(b(4, 4), false).unwrap();
    let n2 = game.play(w(16, 16), false).unwrap();
    // tail node carries AB setup stones (like a tsumego frame continuation)
    game.tree
        .node_mut(n2)
        .properties
        .insert("AB".to_string(), vec!["aa".to_string(), "ss".to_string()]);
    game.tree.node_mut(n2).placements = vec![b(0, 0), b(18, 18)];
    game.set_current_node(n1).unwrap();
    game.toggle_insert_mode().unwrap();
    game.play(b(10, 10), false).unwrap();
    let copied = game.toggle_insert_mode().unwrap();
    assert_eq!(copied, Some(1), "only the W(16,16) move is copied");
    // the copied child keeps both the AB property and the parsed placements
    let inserted_child = game.tree.node(game.current).children[0];
    let node = game.tree.node(inserted_child);
    assert_eq!(
        node.properties.get("AB").map(|v| v.as_slice()),
        Some(&["aa".to_string(), "ss".to_string()][..])
    );
    assert_eq!(node.placements, vec![b(0, 0), b(18, 18)]);
    // upstream recalculates from the insertion point, so the setup stones
    // show up once the copied child is entered
    game.redo(1);
    assert_eq!(game.current, inserted_child);
    assert_eq!(
        game.board.at(crate::types::Coord::new(0, 0)),
        Some(Color::Black)
    );
    assert_eq!(
        game.board.at(crate::types::Coord::new(18, 18)),
        Some(Color::Black)
    );
    assert_eq!(
        game.board.at(crate::types::Coord::new(16, 16)),
        Some(Color::White)
    );
}

#[test]
fn prune_branch_wrapper_updates_board_and_current() {
    let mut game = game19();
    let n1 = game.play(b(4, 4), false).unwrap();
    let n2 = game.play(w(16, 16), false).unwrap();
    game.set_current_node(n1).unwrap();
    let side = game.play(b(2, 2), false).unwrap();
    assert_eq!(game.current, side);
    // prune to n2 from anywhere: only the root->n1->n2 line survives
    assert!(game.prune_branch(n2));
    assert_eq!(game.current, n2);
    assert_eq!(game.tree.node(game.tree.root).children, vec![n1]);
    assert_eq!(game.tree.node(n1).children, vec![n2]);
    assert!(!game.tree.nodes_in_tree().contains(&side));
    // board rebuilt to the pruned target
    assert_eq!(game.board.at(crate::types::Coord::new(2, 2)), None);
    assert_eq!(
        game.board.at(crate::types::Coord::new(4, 4)),
        Some(Color::Black)
    );
    assert!(!game.prune_branch(game.tree.root));
}

#[test]
fn sync_branch_reuses_nodes_and_updates_state() {
    let mut game = game19();
    let n1 = game.play(b(4, 4), false).unwrap();
    let moves = [b(4, 4), w(16, 16), b(3, 3)];
    let tail = game.sync_branch(&moves).unwrap();
    // first move reused the existing node instead of creating a sibling
    assert_eq!(game.tree.node(game.tree.root).children, vec![n1]);
    assert_eq!(game.tree.nodes.len(), 4, "root + n1 + two appended moves");
    assert_eq!(game.tree.nodes_from_root(tail).len(), 4);
    assert_eq!(game.current, tail);
    assert_eq!(
        game.board.at(crate::types::Coord::new(3, 3)),
        Some(Color::Black)
    );
    // replaying the same list is a no-op returning the same node
    assert_eq!(game.sync_branch(&moves).unwrap(), tail);
    // extending the branch appends
    let longer = [b(4, 4), w(16, 16), b(3, 3), w(9, 9)];
    let tail2 = game.sync_branch(&longer).unwrap();
    assert_eq!(game.tree.nodes_from_root(tail2).len(), 5);
    assert_eq!(
        game.board.at(crate::types::Coord::new(9, 9)),
        Some(Color::White)
    );
}

#[test]
fn sync_branch_rejects_illegal_line_without_mutating() {
    let mut game = game19();
    let n1 = game.play(b(4, 4), false).unwrap();
    let n2 = game.play(w(16, 16), false).unwrap();
    // suicide on an otherwise empty board (japanese rules forbid it) and a
    // move onto an occupied point must both fail validation
    let suicide = [b(1, 0), w(9, 9), b(0, 1), w(0, 0)];
    let err = game.sync_branch(&suicide).unwrap_err();
    assert!(matches!(err, crate::error::CoreError::IllegalMove(_)));
    // occupied-point conflict inside the line: the already-played n1 stone
    let occupied = [b(4, 4), w(4, 4)];
    assert!(game.sync_branch(&occupied).is_err());
    // failed syncs never mutated the tree, the current node or the board
    assert_eq!(game.tree.nodes.len(), 3, "root + two real moves");
    assert_eq!(game.current, n2);
    assert_eq!(
        game.board.at(crate::types::Coord::new(16, 16)),
        Some(Color::White)
    );
    // blocked while inserting moves
    game.set_current_node(n1).unwrap();
    game.toggle_insert_mode().unwrap();
    assert!(game.sync_branch(&[b(4, 4)]).is_err());
    game.toggle_insert_mode().unwrap();
    // a legal line still syncs fine afterwards (and reuses the existing node)
    assert_eq!(game.sync_branch(&[b(4, 4)]).unwrap(), n1);
}

#[test]
fn generate_filename_player_names_and_sanitization() {
    let mut game = game19();
    // both human, no names -> generated marker names (the filename cleaner
    // strips ':' from them, exactly like upstream's regex)
    let name = game.generate_filename();
    assert_eq!(
        name,
        format!(
            "LanKe_playerhuman (gamenormal) vs playerhuman (gamenormal) {}.sgf",
            game.game_id
        )
    );
    // named human keeps the name; AI gets the marker name (colon stripped);
    // hostile chars are stripped from names
    game.player_info_mut(Color::Black).name = "Alice <best>".to_string();
    let ai = crate::types::PlayerInfo {
        color: Color::White,
        player_type: crate::types::PlayerType::Ai,
        subtype: "ai:default".to_string(),
        name: String::new(),
        sgf_rank: None,
        calculated_rank: None,
        periods_used: 0,
    };
    game.players[1] = ai;
    let name = game.generate_filename();
    assert_eq!(
        name,
        format!(
            "LanKe_Alice best vs playerai (aidefault) {}.sgf",
            game.game_id
        )
    );
}

#[test]
fn write_sgf_player_markers_and_result_validation() {
    let dir = std::env::temp_dir().join(format!("kata-core-writesgf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("out.sgf");

    // AI player gets the generated marker name in PB/PW
    let mut game = game19();
    game.player_info_mut(Color::White).player_type = crate::types::PlayerType::Ai;
    game.player_info_mut(Color::White).subtype = "ai:default".to_string();
    game.play(b(4, 4), false).unwrap();
    game.tree.node_mut(game.current).end_state = Some("B+R".to_string());
    game.write_sgf(&path, &crate::sgf::SgfSaveOptions::default())
        .unwrap();
    let sgf = std::fs::read_to_string(&path).unwrap();
    assert!(sgf.contains("PB[player:human (game:normal)]"), "{sgf}");
    assert!(sgf.contains("PW[player:ai (ai:default)]"), "{sgf}");
    assert!(sgf.contains("RE[B+R]"), "{sgf}");

    // end state without "+" (e.g. void game) never writes RE
    let mut game = game19();
    game.tree.node_mut(game.current).end_state = Some("void".to_string());
    game.write_sgf(&path, &crate::sgf::SgfSaveOptions::default())
        .unwrap();
    let sgf = std::fs::read_to_string(&path).unwrap();
    assert!(!sgf.contains("RE["), "{sgf}");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn redo_max_at_leaf_terminates_immediately() {
    // regression: `redo` used `continue` on a childless node, so a huge
    // n_times (e.g. usize::MAX from "load without rewind") spun the loop
    // for 2^64 iterations — an effective hang at 100% CPU
    let mut game = game19();
    let leaf = game.play(b(4, 4), false).unwrap();
    game.redo(usize::MAX); // must return promptly at the leaf
    assert_eq!(game.current, leaf);
    // from mid-line, a huge redo lands on the main-line leaf, not past it
    game.undo(2);
    assert_eq!(game.current, game.tree.root);
    game.redo(usize::MAX);
    assert_eq!(game.current, leaf);
}

#[test]
fn game_delete_branch_moves_current_out_of_removed_subtree() {
    let mut game = game19();
    let _n1 = game.play(b(4, 4), false).unwrap();
    let n2 = game.play(w(16, 16), false).unwrap();
    let n3 = game.play(b(3, 3), false).unwrap();
    // current inside the deleted subtree -> moves to the returned parent
    assert_eq!(game.delete_branch(n3), Some(n2));
    assert_eq!(game.current, n2);
    assert!(game.tree.node(n2).children.is_empty());
    assert_eq!(game.board.at(crate::types::Coord::new(3, 3)), None);
    assert_eq!(
        game.board.at(crate::types::Coord::new(16, 16)),
        Some(Color::White)
    );
    // current outside the deleted subtree -> stays put
    let side = game.tree.play_child(game.tree.root, b(2, 2));
    assert_eq!(game.delete_branch(side), Some(game.tree.root));
    assert_eq!(game.current, n2);
    // invalid targets propagate None and change nothing
    assert_eq!(game.delete_branch(game.tree.root), None);
    assert_eq!(game.delete_branch(NodeId(9999)), None);
    assert_eq!(game.current, n2);
}

#[test]
fn game_delete_branch_current_in_shortcut_collapsed_path() {
    let mut game = game19();
    let n1 = game.play(b(4, 4), false).unwrap();
    let _n2 = game.play(w(16, 16), false).unwrap();
    let n3 = game.play(b(3, 3), false).unwrap();
    game.tree.add_shortcut(n1, n3);
    // current sits on the shortcut target: deleting it removes the whole
    // collapsed via-path (n2..n3), and current lands on the shortcut source
    assert_eq!(game.current, n3);
    assert_eq!(game.delete_branch(n3), Some(n1));
    assert_eq!(game.current, n1);
    assert!(game.tree.node(n1).children.is_empty());
    assert_eq!(
        game.board.at(crate::types::Coord::new(4, 4)),
        Some(Color::Black)
    );
    assert_eq!(game.board.at(crate::types::Coord::new(16, 16)), None);
}

#[test]
fn game_prune_and_sync_blocked_in_insert_mode() {
    let mut game = game19();
    let n1 = game.play(b(4, 4), false).unwrap();
    let n2 = game.play(w(16, 16), false).unwrap();
    game.set_current_node(n1).unwrap();
    game.toggle_insert_mode().unwrap();
    assert!(!game.prune_branch(n2));
    assert!(game.sync_branch(&[b(4, 4)]).is_err());
    // nothing moved while blocked
    assert_eq!(game.current, n1);
    game.toggle_insert_mode().unwrap();
    assert!(game.prune_branch(n2));
}

#[test]
fn insert_mode_copy_writes_pure_setup_nodes() {
    let mut game = game19();
    let n1 = game.play(b(4, 4), false).unwrap();
    let n2 = game.play(w(16, 16), false).unwrap();
    // tail: a pure AB-only node (no moves) followed by a normal move node
    let setup_id = NodeId(game.tree.nodes.len());
    let mut setup_node =
        crate::tree::GameNode::new(setup_id, Some(n2), game.tree.node(n2).depth + 1);
    setup_node
        .properties
        .insert("AB".to_string(), vec!["aa".to_string()]);
    setup_node.placements = vec![b(0, 0)];
    game.tree.nodes.push(setup_node);
    game.tree.node_mut(n2).children.push(setup_id);
    game.tree.play_child(setup_id, w(5, 5));

    game.set_current_node(n1).unwrap();
    game.toggle_insert_mode().unwrap();
    game.play(b(10, 10), false).unwrap();
    let copied = game.toggle_insert_mode().unwrap();
    // W(16,16) + the setup node + the move after it = 3 copied nodes (the
    // pure-setup node used to be dropped entirely)
    assert_eq!(copied, Some(3), "pure setup node must survive the copy");
    // walk the inserted chain: W(16,16) -> setup node -> W(5,5)
    let w16_copy = game.tree.node(game.current).children[0];
    assert_eq!(game.tree.node(w16_copy).primary_move().unwrap(), w(16, 16));
    let setup_copy = game.tree.node(w16_copy).children[0];
    let setup_node = game.tree.node(setup_copy);
    assert!(setup_node.moves.is_empty(), "setup-only node has no moves");
    assert_eq!(setup_node.placements, vec![b(0, 0)]);
    assert_eq!(
        setup_node.properties.get("AB").map(|v| v.as_slice()),
        Some(&["aa".to_string()][..])
    );
    let after = game.tree.node(setup_copy).children[0];
    assert_eq!(game.tree.node(after).primary_move().unwrap(), w(5, 5));
    // entering the copied setup node puts the AB stone on the board
    game.redo(2);
    assert_eq!(game.current, setup_copy);
    assert_eq!(
        game.board.at(crate::types::Coord::new(0, 0)),
        Some(Color::Black)
    );
}

#[test]
fn insert_mode_multi_move_node_attaches_setup_to_first_child_only() {
    let mut game = game19();
    let n1 = game.play(b(4, 4), false).unwrap();
    let n2 = game.play(w(16, 16), false).unwrap();
    // tail node with TWO moves plus AB setup (tsumego-style double move)
    let multi_id = NodeId(game.tree.nodes.len());
    let mut multi_node =
        crate::tree::GameNode::new(multi_id, Some(n2), game.tree.node(n2).depth + 1);
    multi_node
        .properties
        .insert("AB".to_string(), vec!["ss".to_string()]);
    multi_node
        .properties
        .insert("B".to_string(), vec!["cc".to_string()]);
    multi_node
        .properties
        .insert("W".to_string(), vec!["gg".to_string()]);
    multi_node.placements = vec![b(18, 18)];
    multi_node.moves = vec![b(2, 2), w(6, 6)];
    game.tree.nodes.push(multi_node);
    game.tree.node_mut(n2).children.push(multi_id);

    game.set_current_node(n1).unwrap();
    game.toggle_insert_mode().unwrap();
    game.play(b(10, 10), false).unwrap();
    let copied = game.toggle_insert_mode().unwrap();
    // W(16,16) + the two split moves = 3 nodes
    assert_eq!(copied, Some(3));
    let w16_copy = game.tree.node(game.current).children[0];
    let first = game.tree.node(w16_copy).children[0];
    let second = game.tree.node(first).children[0];
    // first child: setup attached, own move property only
    let first_node = game.tree.node(first);
    assert_eq!(first_node.primary_move().unwrap(), b(2, 2));
    assert_eq!(first_node.placements, vec![b(18, 18)]);
    assert_eq!(
        first_node.properties.get("AB").map(|v| v.as_slice()),
        Some(&["ss".to_string()][..])
    );
    assert_eq!(
        first_node.properties.get("B").map(|v| v.as_slice()),
        Some(&[b(2, 2).to_sgf(game.tree.board_size)][..])
    );
    // second child: AB/AW/AE and stale B/W stripped, own move written
    let second_node = game.tree.node(second);
    assert_eq!(second_node.primary_move().unwrap(), w(6, 6));
    assert!(second_node.placements.is_empty());
    for key in ["AB", "AW", "AE", "B"] {
        assert!(
            !second_node.properties.contains_key(key),
            "stale {key} on the split child"
        );
    }
    assert_eq!(
        second_node.properties.get("W").map(|v| v.as_slice()),
        Some(&[w(6, 6).to_sgf(game.tree.board_size)][..])
    );
    // the AB stone shows on the board once the first child is entered
    game.redo(2);
    assert_eq!(game.current, first);
    assert_eq!(
        game.board.at(crate::types::Coord::new(18, 18)),
        Some(Color::Black)
    );
}

#[test]
fn generate_filename_control_chars_length_cap_and_fallbacks() {
    let mut game = game19();
    // control characters are stripped from names and the game id
    game.player_info_mut(Color::Black).name = "A\u{7}B\u{1b}C".to_string();
    game.game_id = "2026-01-01 1\u{2}2".to_string();
    let name = game.generate_filename();
    assert!(name.contains("ABC"), "{name}");
    assert!(name.contains("12.sgf"), "{name}");
    assert!(!name.contains('\u{7}') && !name.contains('\u{2}'), "{name}");
    // a 120-byte CJK name is capped at 64 bytes on a char boundary
    game.player_info_mut(Color::Black).name = "黑".repeat(40);
    let name = game.generate_filename();
    let black = name
        .strip_prefix("LanKe_")
        .and_then(|rest| rest.split(" vs ").next())
        .unwrap();
    assert!(black.len() <= 64, "{} bytes", black.len());
    assert_eq!(black.chars().count(), 21, "63 bytes = 21 CJK chars");
    // a name that cleans away entirely falls back to the colour name
    game.player_info_mut(Color::White).name = "???".to_string();
    assert!(game.generate_filename().contains(" vs White "));
}

#[test]
fn delete_branch_undoable_restores_equivalent_tree() {
    let mut game = game19();
    let n1 = game.play(b(4, 4), false).unwrap();
    game.play(w(16, 16), false).unwrap();
    game.play(b(3, 3), false).unwrap();
    // 回到 n1 走出支线
    game.set_current_node(n1).unwrap();
    let n4 = game.play(w(3, 15), false).unwrap();
    let before_sgf = crate::sgf::serialize_sgf(&game.tree, &Default::default());
    // 删除只解除挂接、不回收 Vec 槽位，等价性以可达节点数衡量
    let before_reachable = game.tree.nodes_in_tree().len();
    let gen_before_delete = game.tree_gen;

    let trash = game.delete_branch_undoable(n4).expect("branch trash");
    assert_eq!(trash.branch_root, n4);
    assert_eq!(trash.current_before, n4);
    assert_eq!(trash.parent, n1);
    assert_eq!(trash.tree_gen, gen_before_delete);
    assert_eq!(
        game.tree.nodes_in_tree().len(),
        before_reachable - 1,
        "subtree pruned"
    );
    assert_eq!(game.current, n1, "current moved to the parent");
    assert!(
        !game
            .tree
            .node(n1)
            .children
            .iter()
            .any(|&c| game.tree.node(c).primary_move() == Some(w(3, 15)))
    );

    let restored_root = game.restore_branch(trash).expect("restore");
    assert_eq!(restored_root, n4);
    assert_eq!(game.current, n4);
    assert_eq!(game.tree.nodes_in_tree().len(), before_reachable);
    assert_eq!(
        crate::sgf::serialize_sgf(&game.tree, &Default::default()),
        before_sgf,
        "tree is equivalent after restore"
    );
    assert_eq!(
        game.board.at(crate::types::Coord::new(3, 15)),
        Some(Color::White)
    );
    assert_eq!(game.tree_gen, gen_before_delete + 2);

    // root / 越界与 delete_branch 一致返回 None
    assert!(game.delete_branch_undoable(game.tree.root).is_none());
    assert!(game.delete_branch_undoable(NodeId(9999)).is_none());
}

#[test]
fn restore_branch_rejects_stale_trash() {
    // 删除后又走了一手 → tree_gen 不再是 +1 → Err
    let mut game = game19();
    let n1 = game.play(b(4, 4), false).unwrap();
    let n2 = game.play(w(16, 16), false).unwrap();
    let trash = game.delete_branch_undoable(n2).unwrap();
    let n1b = game.current;
    assert_eq!(n1b, n1);
    game.play(w(3, 15), false).unwrap();
    let err = game.restore_branch(trash).unwrap_err();
    assert!(err.to_string().contains("tree generation mismatch"));
}

#[test]
fn restore_branch_rejects_cross_game_trash() {
    let mut a = game19();
    let n1 = a.play(b(4, 4), false).unwrap();
    let _n2 = a.play(w(16, 16), false).unwrap();
    a.play(b(3, 3), false).unwrap();
    let trash = a
        .delete_branch_undoable(NodeId(a.tree.nodes.len() - 1))
        .unwrap();

    // B 是另一局：tree_gen 对不上（0 != 2+1）→ 拒绝
    let mut b_game = game19();
    assert_ne!(b_game.game_gen, a.game_gen);
    assert!(b_game.restore_branch(trash).is_err());
    let _ = n1;
}

#[test]
fn draft_mode_roundtrip_is_pollution_free() {
    let mut game = game19();
    game.play(b(4, 4), false).unwrap();
    game.play(w(16, 16), false).unwrap();
    let before_sgf = crate::sgf::serialize_sgf(&game.tree, &Default::default());
    let before_nodes = game.tree.nodes.len();
    let before_current = game.current;
    let before_stones = game.board.stones();
    let gen_before = game.game_gen;
    let tree_gen_before = game.tree_gen;

    game.enter_draft().unwrap();
    assert!(game.is_in_draft());
    // 双重 enter / exit
    assert!(game.enter_draft().is_err());

    // 试下期间正常落子导航（改的是草稿树）
    game.play(b(3, 3), false).unwrap();
    game.play(w(3, 15), false).unwrap();
    game.play(b(9, 9), false).unwrap();
    assert_eq!(game.tree.nodes.len(), before_nodes + 3);

    game.exit_draft().unwrap();
    assert!(!game.is_in_draft());
    assert_eq!(game.tree.nodes.len(), before_nodes);
    assert_eq!(game.current, before_current);
    assert_eq!(
        crate::sgf::serialize_sgf(&game.tree, &Default::default()),
        before_sgf
    );
    assert_eq!(game.board.stones(), before_stones);
    assert_ne!(
        game.game_gen, gen_before,
        "game_gen gets a fresh unique value"
    );
    assert_eq!(game.tree_gen, tree_gen_before + 4);
    // 双重 exit
    assert!(game.exit_draft().is_err());
    // 退出后棋局可继续
    game.play(b(3, 3), false).unwrap();
}

#[test]
fn enter_draft_blocked_in_insert_mode() {
    let mut game = game19();
    game.play(b(4, 4), false).unwrap();
    game.undo(1);
    game.toggle_insert_mode().unwrap();
    assert!(game.insert_mode);
    assert!(game.enter_draft().is_err());
    assert!(!game.is_in_draft());
    game.toggle_insert_mode().unwrap();
    game.enter_draft().unwrap();
    assert!(game.is_in_draft());
}

#[test]
fn update_metadata_clears_analysis_only_when_komi_changes() {
    let mut game = game19();
    let n1 = game.play(b(3, 3), false).unwrap();
    set_score(&mut game.tree, n1, 1.5, 100);
    assert!(game.tree.node(n1).analysis.exists());

    let meta_same = GameMetadataUpdate {
        black_name: "Alice".into(),
        black_rank: "5D".into(),
        white_name: "Bob".into(),
        white_rank: "6D".into(),
        game_name: "Match 1".into(),
        event: "Cup".into(),
        date: "2026-12-29".into(),
        place: "Tokyo".into(),
        result: "B+R".into(),
        komi: 6.5,
    };
    let komi_changed = game.update_metadata(&meta_same);
    assert!(!komi_changed);
    assert!(game.tree.node(n1).analysis.exists());
    let root = game.tree.node(game.tree.root);
    assert_eq!(root.get_property("PB"), Some("Alice"));
    assert_eq!(root.get_property("BR"), Some("5D"));
    assert_eq!(root.get_property("PW"), Some("Bob"));
    assert_eq!(root.get_property("WR"), Some("6D"));
    assert_eq!(root.get_property("GN"), Some("Match 1"));
    assert_eq!(root.get_property("EV"), Some("Cup"));
    assert_eq!(root.get_property("DT"), Some("2026-12-29"));
    assert_eq!(root.get_property("PC"), Some("Tokyo"));
    assert_eq!(root.get_property("RE"), Some("B+R"));
    assert_eq!(root.get_property("KM"), Some("6.5"));
    assert_eq!(game.player_info(Color::Black).name, "Alice");
    assert_eq!(game.player_info(Color::White).sgf_rank.as_deref(), Some("6D"));

    let meta_new_komi = GameMetadataUpdate {
        event: "".into(),
        komi: 7.5,
        ..meta_same
    };
    assert!(game.update_metadata(&meta_new_komi));
    assert!(!game.tree.node(n1).analysis.exists());
    assert_eq!(game.tree.komi, 7.5);
    assert_eq!(game.tree.node(game.tree.root).get_property("EV"), None);
}

#[test]
fn edit_mode_placements_marks_pl_and_sgf_roundtrip() {
    let mut game = game19();
    let n1 = game.play(b(3, 3), false).unwrap();
    set_score(&mut game.tree, n1, 2.0, 50);

    // Add black & white setup stones without clobbering multi-value AB/AW.
    let c_b = Coord::new(15, 15);
    let c_w = Coord::new(15, 3);
    game.edit_toggle_placement(c_b, Color::Black).unwrap();
    game.edit_toggle_placement(Coord::new(14, 15), Color::Black)
        .unwrap();
    game.edit_toggle_placement(c_w, Color::White).unwrap();
    assert_eq!(game.board.at(c_b), Some(Color::Black));
    assert_eq!(game.board.at(Coord::new(14, 15)), Some(Color::Black));
    assert_eq!(game.board.at(c_w), Some(Color::White));
    assert!(!game.tree.node(n1).analysis.exists());
    assert_eq!(
        game.tree.node(n1).properties.get("AB").map(|v| v.len()),
        Some(2)
    );

    // Flip white stone at c_b, then remove it.
    game.edit_toggle_placement(c_b, Color::White).unwrap();
    assert_eq!(game.board.at(c_b), Some(Color::White));
    game.edit_toggle_placement(c_b, Color::White).unwrap();
    assert_eq!(game.board.at(c_b), None);

    // P0-1: cannot place/erase directly on the current node's own played move.
    assert!(game.edit_toggle_placement(Coord::new(3, 3), Color::White).is_err());
    assert!(game.edit_clear_coord(Coord::new(3, 3)).is_err());
    assert_eq!(game.board.at(Coord::new(3, 3)), Some(Color::Black));
    assert!(!game.tree.node(n1).properties.contains_key("AW") || game.tree.node(n1).properties.get("AW").unwrap().iter().all(|v| v != "dp"));

    // Erase ancestor played stone at (3,3) from a child node via AE.
    let n2 = game.play(w(16, 16), false).unwrap();
    game.edit_toggle_placement(Coord::new(3, 3), Color::Black)
        .unwrap();
    assert_eq!(game.board.at(Coord::new(3, 3)), None);
    assert!(game.tree.node(n2).clear_placements.contains(&Coord::new(3, 3)));
    assert!(game.tree.node(n2).properties.contains_key("AE"));

    // Toggle all 5 marks + label sanitization + toggle off.
    let m1 = Coord::new(5, 5);
    assert!(game.edit_toggle_mark(m1, "TR", None));
    assert!(game.edit_toggle_mark(Coord::new(6, 5), "CR", None));
    assert!(game.edit_toggle_mark(Coord::new(7, 5), "SQ", None));
    assert!(game.edit_toggle_mark(Coord::new(8, 5), "MA", None));
    assert!(game.edit_toggle_mark(Coord::new(9, 5), "LB", Some("A:1]")));
    assert!(!game.edit_toggle_mark(m1, "TR", None)); // toggles off
    assert!(game.edit_toggle_mark(m1, "TR", None)); // re-adds

    // Eraser clears mark at (8,5).
    game.edit_clear_coord(Coord::new(8, 5)).unwrap();
    assert!(!game.tree.node(n2).properties.contains_key("MA"));

    // PL override.
    game.edit_set_next_player(Color::Black);
    assert_eq!(game.next_player(), Color::Black);

    // Full SGF serialize -> parse roundtrip preserves placements, AE, marks, PL.
    let sgf = crate::sgf::serialize_sgf(&game.tree, &SgfSaveOptions::default());
    let parsed = crate::sgf::parse_sgf(&sgf).expect("reparse edited sgf");
    let mut rebuilt = Game::from_tree(parsed, None).expect("rebuild game");
    let p1 = rebuilt.tree.node(rebuilt.tree.root).children[0];
    let p2 = rebuilt.tree.node(p1).children[0];
    rebuilt.set_current_node(p2).expect("jump to p2");
    assert_eq!(rebuilt.board.at(Coord::new(14, 15)), Some(Color::Black));
    assert_eq!(rebuilt.board.at(c_w), Some(Color::White));
    assert_eq!(rebuilt.board.at(Coord::new(3, 3)), None);
    assert_eq!(rebuilt.next_player(), Color::Black);
    assert!(rebuilt.tree.node(p2).properties.contains_key("TR"));
    assert!(rebuilt.tree.node(p2).properties.contains_key("CR"));
    assert!(rebuilt.tree.node(p2).properties.contains_key("SQ"));
    let lb = rebuilt.tree.node(p2).properties.get("LB").unwrap();
    assert!(lb[0].ends_with(":A1"));

    // Clear all marks leaves stones untouched.
    game.edit_clear_all_marks();
    for k in ["TR", "CR", "SQ", "MA", "LB"] {
        assert!(!game.tree.node(n2).properties.contains_key(k));
    }
    assert_eq!(game.board.at(c_w), Some(Color::White));
}

#[test]
fn setup_problem_detection_and_line_end_depth() {
    let even = crate::sgf::parse_sgf("(;GM[1]FF[4]SZ[9];B[dd];W[ee](;B[cc];W[ff])(;B[gg]))").unwrap();
    assert!(!even.is_setup_problem());
    assert_eq!(even.line_end_depth(even.root), 4);
    let branch_node = even.node(even.node(even.node(even.root).children[0]).children[0]).children[1];
    assert_eq!(even.line_end_depth(branch_node), 3);

    let handicap = crate::sgf::parse_sgf("(;GM[1]FF[4]SZ[9]HA[4]AB[cg][gc][cc][gg];W[ee])").unwrap();
    assert!(!handicap.is_setup_problem());

    let black_only = crate::sgf::parse_sgf("(;GM[1]FF[4]SZ[9]AB[dd][ed];W[cc])").unwrap();
    assert!(!black_only.is_setup_problem());

    let puzzle = crate::sgf::parse_sgf("(;GM[1]FF[4]SZ[9]AB[dd][ed]AW[cc][dc];B[ee];W[ff])").unwrap();
    assert!(puzzle.is_setup_problem());
    assert_eq!(puzzle.line_end_depth(puzzle.root), 2);
}

#[test]
fn edit_pro_primitives_annotations_transforms_truncate_and_dojo() {
    let mut game = game19();
    let n1 = game.play(b(3, 3), false).unwrap();
    game.edit_set_node_name("星位");
    assert_eq!(game.node_name(n1), "星位");
    game.edit_set_node_name("   ");
    assert_eq!(game.node_name(n1), "");
    game.edit_set_node_name("要点");

    // Move & position annotation groups are independent.
    game.edit_toggle_annotation(SgfAnnotation::Good);
    game.edit_toggle_annotation(SgfAnnotation::GoodForBlack);
    assert_eq!(
        game.node_sgf_annotations(n1),
        vec![SgfAnnotation::Good, SgfAnnotation::GoodForBlack]
    );
    game.edit_toggle_annotation(SgfAnnotation::Interesting);
    assert_eq!(
        game.node_sgf_annotations(n1),
        vec![SgfAnnotation::Interesting, SgfAnnotation::GoodForBlack]
    );
    assert_eq!(game.tree.node(n1).get_property("IT"), Some("1"));
    assert_eq!(game.tree.node(n1).get_property("TE"), None);
    game.edit_toggle_annotation(SgfAnnotation::Blunder);
    assert_eq!(
        game.node_sgf_annotations(n1),
        vec![SgfAnnotation::Blunder, SgfAnnotation::GoodForBlack]
    );
    game.edit_toggle_annotation(SgfAnnotation::Blunder);
    assert_eq!(
        game.node_sgf_annotations(n1),
        vec![SgfAnnotation::GoodForBlack]
    );

    // MN[1] reset toggle.
    assert!(game.edit_toggle_move_number_reset());
    assert_eq!(game.tree.node(n1).get_property("MN"), Some("1"));
    assert!(!game.edit_toggle_move_number_reset());
    assert_eq!(game.tree.node(n1).get_property("MN"), None);

    // Add label, AR/LN arrows/lines, ROI, second move, and variation branch.
    let c_lbl = crate::types::Coord::new(2, 4);
    assert!(game.edit_toggle_mark(c_lbl, "LB", Some("A")));
    game.tree.node_mut(n1).set_property("AR", "dd:pp");
    game.tree.node_mut(n1).set_property("LN", "cd:ef");
    game.tree.node_mut(game.tree.root).set_property("HA", "2");
    game.tree.node_mut(game.tree.root).set_property("RE", "B+R");
    game.region_of_interest =
        crate::types::RegionOfInterest::normalized(0, 6, 0, 6, game.tree.board_size);
    let n2 = game.play(w(15, 15), false).unwrap();
    game.tree.node_mut(n2).note = "【失败】 过分".into();
    game.edit_toggle_annotation(SgfAnnotation::Mistake);
    game.set_current_node(n1).unwrap();
    let n2b = game.play(w(4, 15), false).unwrap();
    game.tree.node_mut(n2b).note = "【正解】 拆边".into();
    game.edit_toggle_annotation(SgfAnnotation::Good);
    game.set_current_node(n1).unwrap();

    // Spatial transforms + LB + AR/LN + ROI.
    game.edit_transform(BoardTransform::FlipHorizontal).unwrap();
    assert_eq!(
        game.board.at(crate::types::Coord::new(15, 3)),
        Some(Color::Black)
    );
    assert_eq!(game.tree.node(n1).get_property("AR"), Some("pd:dp"));
    assert_eq!(game.tree.node(n1).get_property("LN"), Some("qd:of"));
    game.edit_transform(BoardTransform::FlipHorizontal).unwrap();
    assert_eq!(
        game.board.at(crate::types::Coord::new(3, 3)),
        Some(Color::Black)
    );
    assert_eq!(game.tree.node(n1).get_property("AR"), Some("dd:pp"));
    assert_eq!(game.tree.node(n1).get_property("LN"), Some("cd:ef"));
    game.edit_transform(BoardTransform::FlipVertical).unwrap();
    assert_eq!(
        game.board.at(crate::types::Coord::new(3, 15)),
        Some(Color::Black)
    );
    game.edit_transform(BoardTransform::FlipVertical).unwrap();

    let orig_stones = game.board.stones();
    let orig_roi = game.region_of_interest;
    let orig_lb = game.tree.node(n1).get_property("LB").unwrap().to_string();
    let orig_ar = game.tree.node(n1).get_property("AR").unwrap().to_string();
    let orig_ln = game.tree.node(n1).get_property("LN").unwrap().to_string();
    for _ in 0..4 {
        game.edit_transform(BoardTransform::RotateCw90).unwrap();
    }
    assert_eq!(game.board.stones(), orig_stones);
    assert_eq!(game.region_of_interest, orig_roi);
    assert_eq!(game.tree.node(n1).get_property("LB"), Some(orig_lb.as_str()));
    assert_eq!(game.tree.node(n1).get_property("AR"), Some(orig_ar.as_str()));
    assert_eq!(game.tree.node(n1).get_property("LN"), Some(orig_ln.as_str()));

    // Swap colors negates komi, clears HA/RE, and double swap restores stones/turn/komi.
    let orig_komi = game.tree.komi;
    game.edit_transform(BoardTransform::SwapColors).unwrap();
    assert_eq!(
        game.board.at(crate::types::Coord::new(3, 3)),
        Some(Color::White)
    );
    assert_eq!(game.next_player(), Color::Black);
    assert_eq!(game.tree.komi, -orig_komi);
    assert_eq!(
        game.tree.node(game.tree.root).get_property("KM"),
        Some(format!("{}", -orig_komi).as_str())
    );
    assert_eq!(game.tree.node(game.tree.root).get_property("RE"), None);
    assert_eq!(game.tree.node(game.tree.root).get_property("HA"), None);
    game.edit_transform(BoardTransform::SwapColors).unwrap();
    assert_eq!(game.board.stones(), orig_stones);
    assert_eq!(game.next_player(), Color::White);
    assert_eq!(game.tree.komi, orig_komi);

    // build_dojo_problem_from_edit keeps setup stones and TE/BM branches.
    let prob = crate::dojo::build_dojo_problem_from_edit(
        &game,
        "测试题".into(),
        crate::dojo::DojoTopic::LifeDeath,
        "3K".into(),
    )
    .expect("build problem");
    assert_eq!(prob.first_player, Color::White);
    assert!(prob.solution_tree_sgf.contains("TE[1]"));
    assert!(prob.solution_tree_sgf.contains("BM[1]"));

    // edit_truncate_to_setup compresses history into AB/AW, keeps both branches, rejects root.
    game.edit_truncate_to_setup().unwrap();
    assert_eq!(game.current, game.tree.root);
    assert_eq!(game.tree.node(game.tree.root).children.len(), 2);
    assert_eq!(
        game.board.at(crate::types::Coord::new(3, 3)),
        Some(Color::Black)
    );
    assert!(game.edit_truncate_to_setup().is_err());
}

#[test]
fn swap_colors_zero_negative_komi_tb_tw_and_it_round_trip() {
    // 0.0 komi must remain "0" (never "-0.0"), and TB/TW swap + spatial transform work.
    let mut g0 = Game::new(BoardSize::square(9), 0.0, Ruleset::Chinese, 0);
    g0.tree.node_mut(g0.tree.root).set_property("TB", "aa");
    g0.tree.node_mut(g0.tree.root).set_property("TW", "ii");
    g0.edit_transform(BoardTransform::SwapColors).unwrap();
    assert_eq!(g0.tree.komi, 0.0);
    assert_eq!(g0.tree.node(g0.tree.root).get_property("KM"), Some("0"));
    assert_eq!(g0.tree.node(g0.tree.root).get_property("TB"), Some("ii"));
    assert_eq!(g0.tree.node(g0.tree.root).get_property("TW"), Some("aa"));
    // Flip horizontal transforms TB/TW coordinates as well.
    g0.edit_transform(BoardTransform::FlipHorizontal).unwrap();
    assert_eq!(g0.tree.node(g0.tree.root).get_property("TB"), Some("ai"));
    assert_eq!(g0.tree.node(g0.tree.root).get_property("TW"), Some("ia"));

    // Negative komi flips to positive.
    let mut g_neg = Game::new(BoardSize::square(9), -6.5, Ruleset::Chinese, 0);
    g_neg.edit_transform(BoardTransform::SwapColors).unwrap();
    assert_eq!(g_neg.tree.komi, 6.5);
    assert_eq!(g_neg.tree.node(g_neg.tree.root).get_property("KM"), Some("6.5"));

    // IT annotation survives write_sgf -> parse_sgf round-trip.
    let mut g_it = game19();
    let n1 = g_it.play(b(3, 3), false).unwrap();
    g_it.edit_toggle_annotation(SgfAnnotation::Interesting);
    let tmp_sgf = std::env::temp_dir().join(format!(
        "kata_rs_it_roundtrip_{}_{}.sgf",
        std::process::id(),
        rand::random::<u64>()
    ));
    g_it.write_sgf(&tmp_sgf, &crate::sgf::SgfSaveOptions::default()).unwrap();
    let sgf = std::fs::read_to_string(&tmp_sgf).unwrap();
    let _ = std::fs::remove_file(&tmp_sgf);
    let tree = crate::sgf::parse_sgf(&sgf).unwrap();
    let parsed = Game::from_tree(tree, None).unwrap();
    let pn1 = parsed.tree.node(parsed.tree.root).children[0];
    assert_eq!(parsed.node_sgf_annotations(pn1), vec![SgfAnnotation::Interesting]);
    assert_eq!(g_it.node_sgf_annotations(n1), vec![SgfAnnotation::Interesting]);
}

#[test]
fn non_square_rotate_cw90_bijective_and_malformed_ar_count() {
    let mut g = Game::new(BoardSize::new(9, 13), 6.5, Ruleset::Chinese, 0);
    let n1 = g.play(b(2, 10), false).unwrap();
    g.tree.node_mut(n1).set_property("LB", "ck:A");
    g.tree.node_mut(n1).set_property("AR", "aa:im");
    g.tree.node_mut(n1).set_property("LN", "ba:cm");
    g.tree.node_mut(n1).set_property("TB", "bc");
    g.tree.node_mut(n1).set_property("TW", "hi");
    g.tree.node_mut(n1).properties.get_mut("AR").unwrap().push("bad_entry".into());
    g.region_of_interest =
        crate::types::RegionOfInterest::normalized(1, 3, 2, 11, g.tree.board_size);

    let orig_stones = g.board.stones();
    let orig_roi = g.region_of_interest;
    let orig_lb = g.tree.node(n1).get_property("LB").unwrap().to_string();
    let orig_ln = g.tree.node(n1).get_property("LN").unwrap().to_string();
    let orig_tb = g.tree.node(n1).get_property("TB").unwrap().to_string();
    let orig_tw = g.tree.node(n1).get_property("TW").unwrap().to_string();

    let skipped = g.edit_transform_with_report(BoardTransform::RotateCw90).unwrap();
    assert_eq!(skipped, 1);
    assert_eq!(g.tree.board_size, BoardSize::new(13, 9));
    assert_eq!(g.tree.node(g.tree.root).get_property("SZ"), Some("13:9"));
    // Direct single-step RotateCw90 assertion on (9, 13): (x, y) -> (y, 8 - x).
    // Note: SGF encodes rows from the top (`sgf_row = board_y - 1 - y`).
    assert_eq!(g.board.at(crate::types::Coord::new(10, 6)), Some(Color::Black));
    assert_eq!(g.tree.node(n1).get_property("LB"), Some("cc:A"));
    assert_eq!(g.tree.node(n1).get_property("TB"), Some("kb"));
    assert_eq!(g.tree.node(n1).get_property("TW"), Some("eh"));

    for _ in 0..3 {
        assert_eq!(
            g.edit_transform_with_report(BoardTransform::RotateCw90).unwrap(),
            1
        );
    }
    assert_eq!(g.tree.board_size, BoardSize::new(9, 13));
    assert_eq!(g.board.stones(), orig_stones);
    assert_eq!(g.region_of_interest, orig_roi);
    assert_eq!(g.tree.node(n1).get_property("LB"), Some(orig_lb.as_str()));
    assert_eq!(g.tree.node(n1).get_property("LN"), Some(orig_ln.as_str()));
    assert_eq!(g.tree.node(n1).get_property("TB"), Some(orig_tb.as_str()));
    assert_eq!(g.tree.node(n1).get_property("TW"), Some(orig_tw.as_str()));
}

#[test]
fn board_cache_evicts_oldest_half_instead_of_clearing_all() {
    let mut g = Game::new(BoardSize::square(19), 7.5, Ruleset::Chinese, 0);
    let mut nodes = Vec::new();
    let mut color = Color::Black;
    let mut idx = 0usize;
    while nodes.len() < 265 {
        let x = (idx % 19) as u8;
        let y = (idx / 19) as u8;
        idx += 1;
        let nid = g.play(Move::play(color, x, y), true).unwrap();
        nodes.push(nid);
        color = color.opponent();
    }
    assert!(
        g.board_cache.len() > 100,
        "LRU eviction must retain recent snapshots instead of flushing to 2, got {}",
        g.board_cache.len()
    );
    assert!(g.board_cache.contains_key(&g.tree.root));
    assert!(g.board_cache.contains_key(&g.current));
    assert!(
        g.board_cache.contains_key(&nodes[nodes.len() - 10]),
        "recent moves should remain cached"
    );
}
