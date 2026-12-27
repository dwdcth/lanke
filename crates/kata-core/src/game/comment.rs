//! Auto-generated move/node comments (port of `GameNode.comment`).

use crate::analysis::{format_score, format_winrate};
use crate::i18n::{FmtArg, Lang, tr, tr_format};
use crate::tree::{GameTree, NodeId};
use crate::types::{Move, Ruleset};

use super::GameCommentOptions;

/// Port of `GameNode.comment` (`game_node.py:328-388`), non-interactive.
pub(crate) fn node_comment(
    tree: &GameTree,
    node_id: NodeId,
    opts: GameCommentOptions,
    lang: Lang,
) -> String {
    let node = tree.node(node_id);
    if node.parent.is_none() {
        // root: komi + ruleset summary
        let rules_prop = node.get_property("RU").unwrap_or("Japanese").to_string();
        let ruleset = Ruleset::parse(&rules_prop);
        let rules_display = match &ruleset {
            Ruleset::Custom(_) => rules_prop.clone(),
            r => tr(lang, &r.as_canonical_str()),
        };
        return format!(
            "{}: {:.1}\n{}: {}\n",
            tr(lang, "komi"),
            tree.komi,
            tr(lang, "ruleset"),
            rules_display
        );
    }
    let Some(mv) = node.primary_move() else {
        return String::new();
    };
    let mut text = format!(
        "{}: {} {}\n",
        tr_format(lang, "move", &[("number", FmtArg::Int(node.depth as i64))]),
        mv.player.as_str(),
        mv.to_gtp()
    );
    if node.analysis.exists() {
        if opts.sgf
            && let (Some(score), Some(winrate)) = (node.analysis.score(), node.analysis.winrate())
        {
            text += &(tr_format(
                lang,
                "Info:score",
                &[("score", FmtArg::Text(format_score(score, lang)))],
            ) + "\n");
            text += &(tr_format(
                lang,
                "Info:winrate",
                &[("winrate", FmtArg::Text(format_winrate(winrate, lang)))],
            ) + "\n");
        }
        let parent = node.parent.unwrap();
        if tree.node(parent).analysis.exists() {
            let candidates = tree.candidate_moves(parent);
            if let Some(previous_top) = candidates.first() {
                if opts.sgf || opts.details {
                    if previous_top.info.move_gtp != mv.to_gtp() {
                        let points_lost = tree.points_lost(node_id);
                        if opts.sgf
                            && let Some(pl) = points_lost
                            && pl > 0.5
                        {
                            text += &(tr_format(
                                lang,
                                "Info:point loss",
                                &[("points_lost", FmtArg::Num(pl))],
                            ) + "\n");
                        }
                        text += &(tr_format(
                            lang,
                            "Info:top move",
                            &[
                                ("top_move", FmtArg::Text(previous_top.info.move_gtp.clone())),
                                (
                                    "score",
                                    FmtArg::Text(format_score(previous_top.info.score_lead, lang)),
                                ),
                            ],
                        ) + "\n");
                    } else {
                        text += &(tr(lang, "Info:best move") + "\n");
                    }
                    if !previous_top.info.pv.is_empty() {
                        let pv_text =
                            format!("{}{}", mv.player.as_str(), previous_top.info.pv.join(" "));
                        text +=
                            &(tr_format(lang, "Info:PV", &[("pv", FmtArg::Text(pv_text))]) + "\n");
                    }
                }
                if opts.sgf || opts.details || opts.teach {
                    let (rank, prob, ranking) = move_policy_stats(tree, node_id);
                    if let Some(rank) = rank {
                        text += &(tr_format(
                            lang,
                            "Info:policy rank",
                            &[
                                ("rank", FmtArg::Int(rank as i64)),
                                ("probability", FmtArg::Num(prob as f64)),
                            ],
                        ) + "\n");
                    }
                    if rank != Some(1) && !ranking.is_empty() && (opts.sgf || opts.details) {
                        let (pol_prob, pol_move) = &ranking[0];
                        text += &(tr_format(
                            lang,
                            "Info:policy best",
                            &[
                                ("move", FmtArg::Text(pol_move.to_gtp())),
                                ("probability", FmtArg::Num(*pol_prob as f64)),
                            ],
                        ) + "\n");
                    }
                }
            }
        }
        if node.auto_undo == Some(true) && opts.sgf {
            text += &(tr(lang, "Info:teaching undo") + "\n");
            let top_pv = tree
                .candidate_moves(node_id)
                .first()
                .filter(|c| !c.info.pv.is_empty())
                .map(|c| c.info.pv.clone());
            if let Some(top_pv) = top_pv {
                let next = tree.next_player(node_id);
                text += &(tr_format(
                    lang,
                    "Info:undo predicted PV",
                    &[(
                        "pv",
                        FmtArg::Text(format!("{}{}", next.as_str(), top_pv.join(" "))),
                    )],
                ) + "\n");
            }
        }
    } else {
        // upstream replaces the whole text when there is no analysis
        text = tr(
            lang,
            if opts.sgf {
                "No analysis available"
            } else {
                "Analyzing move..."
            },
        );
    }
    if !node.ai_thoughts.is_empty() && (opts.sgf || opts.details) {
        text += &(format!(
            "\n{}",
            tr_format(
                lang,
                "Info:AI thoughts",
                &[("thoughts", FmtArg::Text(node.ai_thoughts.clone()))]
            ),
        ));
    }
    if let Some(cvalues) = node.properties.get("C") {
        text += &format!("\n[u]SGF Comments:[/u]\n{}", cvalues.join("\n"));
    }
    text
}

fn move_policy_stats(tree: &GameTree, node_id: NodeId) -> (Option<usize>, f32, Vec<(f32, Move)>) {
    let Some(mv) = tree.node(node_id).primary_move() else {
        return (None, 0.0, Vec::new());
    };
    let Some(parent) = tree.node(node_id).parent else {
        return (None, 0.0, Vec::new());
    };
    let Some(ranking) = tree.policy_ranking(parent) else {
        return (None, 0.0, Vec::new());
    };
    for (ix, (p, m)) in ranking.iter().enumerate() {
        if *m == mv {
            return (Some(ix + 1), *p, ranking);
        }
    }
    (None, 0.0, Vec::new())
}
