//! SGF FF[4] serializer.
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//! SGF serializer mirroring `GameNode.sgf_properties` + pysgf `sgf()`:
//! escaping, `KT` analysis embedding, top-move `MA`/`SQ` marks, auto comments,
//! shortcut restoration ids, root `CA`/`AP`/`KTV`.

use std::collections::BTreeMap;

use crate::analysis::{ANALYSIS_FORMAT_VERSION, encode_kt_analysis};
use crate::game::{GameCommentOptions, node_comment};
use crate::i18n::{Lang, tr};
use crate::sgf::SgfSaveOptions;
use crate::tree::{GameTree, NodeId};
use crate::types::{
    Color, Move, SGF_INTERNAL_COMMENTS_MARKER, SGF_SEPARATOR_MARKER, evaluation_class,
};

const PROGRAM_NAME: &str = "LanKe";
const VERSION: &str = env!("CARGO_PKG_VERSION");

pub(super) fn serialize(tree: &GameTree, opts: &SgfSaveOptions, lang: Lang) -> String {
    let mut out = String::from("(");
    emit_node(tree, tree.root, opts, lang, &mut out);
    out.push(')');
    out
}

fn emit_node(tree: &GameTree, root: NodeId, opts: &SgfSaveOptions, lang: Lang, out: &mut String) {
    enum Step {
        Visit(NodeId),
        OpenParen,
        CloseParen,
    }
    let mut stack = vec![Step::Visit(root)];
    while let Some(step) = stack.pop() {
        match step {
            Step::OpenParen => out.push('('),
            Step::CloseParen => out.push(')'),
            Step::Visit(id) => {
                out.push(';');
                let properties = node_properties(tree, id, opts, lang);
                for (key, values) in &properties {
                    if values.is_empty() {
                        continue;
                    }
                    out.push_str(key);
                    for value in values {
                        out.push('[');
                        out.push_str(&escape_value(value));
                        out.push(']');
                    }
                }
                let children = tree.ordered_children(id);
                match children.len() {
                    0 => {}
                    1 => stack.push(Step::Visit(children[0])),
                    _ => {
                        for child in children.into_iter().rev() {
                            stack.push(Step::CloseParen);
                            stack.push(Step::Visit(child));
                            stack.push(Step::OpenParen);
                        }
                    }
                }
            }
        }
    }
}

fn escape_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if c == ']' || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn gtp_to_sgf(gtp: &str, size: crate::types::BoardSize) -> String {
    Move::from_gtp(gtp, Color::Black)
        .map(|mv| mv.to_sgf(size))
        .unwrap_or_default()
}

fn node_properties(
    tree: &GameTree,
    id: NodeId,
    opts: &SgfSaveOptions,
    lang: Lang,
) -> BTreeMap<String, Vec<String>> {
    let node = tree.node(id);
    let mut properties = node.properties.clone();
    let note = node.note.trim().to_string();

    if opts.save_analysis && node.analysis.is_complete() {
        match encode_kt_analysis(&node.analysis) {
            Ok(kt) => {
                properties.insert("KT".to_string(), kt);
            }
            Err(_) => { /* upstream prints and skips */ }
        }
    }

    let points_lost = tree.points_lost(id);
    let show_class = match (
        points_lost,
        opts.save_comments_class.as_slice(),
        opts.eval_thresholds.as_slice(),
    ) {
        (Some(pl), classes, thresholds)
            if pl != 0.0 && !classes.is_empty() && !thresholds.is_empty() =>
        {
            classes[evaluation_class(pl, thresholds).min(classes.len() - 1)]
        }
        _ => false,
    };

    let mut comments: Vec<String> = Vec::new();
    if let Some(parent) = node.parent
        && tree.node(parent).analysis.exists()
        && node.analysis.exists()
    {
        let player_flag = node
            .player()
            .map(|p| opts.save_comments_player[p.index()])
            .unwrap_or(false);
        if !note.is_empty() || (player_flag && show_class) {
            if opts.save_marks {
                let candidate_moves = tree.candidate_moves(parent);
                if !candidate_moves.is_empty() {
                    let top_x = gtp_to_sgf(&candidate_moves[0].info.move_gtp, tree.board_size);
                    let best_sq: Vec<String> = candidate_moves
                        .iter()
                        .filter(|d| {
                            d.points_lost <= 0.5 && d.info.move_gtp != "pass" && d.info.order != 0
                        })
                        .map(|d| gtp_to_sgf(&d.info.move_gtp, tree.board_size))
                        .collect();
                    if !best_sq.is_empty() && !properties.contains_key("SQ") {
                        properties.insert("SQ".to_string(), best_sq);
                    }
                    if !top_x.is_empty() && !properties.contains_key("MA") {
                        properties.insert("MA".to_string(), vec![top_x]);
                    }
                }
            }
            let comment_opts = GameCommentOptions {
                sgf: true,
                ..GameCommentOptions::default()
            };
            comments.push(format!(
                "\n{}{SGF_INTERNAL_COMMENTS_MARKER}",
                node_comment(tree, id, comment_opts, lang)
            ));
        }
    }

    if node.is_root() {
        // faithful port of the upstream root comment construction (including
        // its quirk of duplicating the start message when save_marks is on)
        let generated =
            format!("\nSGF generated by {PROGRAM_NAME} {VERSION}{SGF_INTERNAL_COMMENTS_MARKER}\n");
        let mut base = if opts.save_marks {
            vec![format!(
                "{}{SGF_INTERNAL_COMMENTS_MARKER}\n",
                tr(lang, "SGF start message")
            )]
        } else {
            Vec::new()
        };
        base.extend(base.clone());
        base.push(generated);
        comments = base;
        properties.insert("CA".to_string(), vec!["UTF-8".to_string()]);
        properties.insert("AP".to_string(), vec![format!("{PROGRAM_NAME}:{VERSION}")]);
        properties.insert("KTV".to_string(), vec![ANALYSIS_FORMAT_VERSION.to_string()]);
    }

    if let Some(from) = node.shortcut_from {
        properties.insert("KTSF".to_string(), vec![from.0.to_string()]);
    } else {
        properties.remove("KTSF");
    }
    if !node.shortcuts_to.is_empty() {
        properties.insert("KTSID".to_string(), vec![id.0.to_string()]);
    } else {
        properties.remove("KTSID");
    }

    if !note.is_empty() {
        comments.insert(0, format!("{note}\n")); // user notes at top!
    }
    if !comments.is_empty() {
        let joined = comments.join(SGF_SEPARATOR_MARKER);
        properties.insert("C".to_string(), vec![joined.trim_matches('\n').to_string()]);
    } else {
        properties.remove("C");
    }
    properties
}
