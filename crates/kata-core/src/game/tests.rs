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
    for mv in [b(0, 1), w(4, 3), b(1, 0), w(3, 4), b(0, 4), w(4, 4), b(2, 2), w(2, 3)] {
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
