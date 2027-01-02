//! Local record-library tools (`records_list` / `records_open` / `records_save`)
//! backed by `kata_core::RecordLibrary` — bounded by the library root, with
//! safe-name validation rejecting path traversal before any IO happens.

use kata_core::{
    Game, RecordEntry, SgfSaveOptions, parse_game_file_with_default_ruleset, serialize_sgf,
};
use serde_json::{Value, json};

use crate::error::McpError;
use crate::protocol::{ToolDefinition, tool_result_json};
use crate::session::{McpGameSession, render_board_text};
use crate::tools::opt_str;

/// `RecordEntry` → JSON（`records_list` 工具与 `kata://records/index` 资源共用）。
pub(crate) fn record_entry_json(e: &RecordEntry) -> Value {
    json!({
        "name": e.name,
        "path": e.path.to_string_lossy(),
        "size_bytes": e.size_bytes,
        "modified_ms": e.modified_ms,
        "has_review": e.has_review,
        "has_coach": e.has_coach,
        "coach_version": e.coach_version,
        "note": e.note,
        "black": e.black,
        "white": e.white,
    })
}

pub(crate) fn tool_definitions() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            name: "records_list",
            description: "List the records in the local library (sgf/ngf/gib/zgf, newest first) with sidecar flags, coach sidecar version, and root-property sniffing (game name, black & white players).",
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
        },
        ToolDefinition {
            name: "records_open",
            description: "Open a record from the local library into a new game slot (default slot id `record:<name>`), advancing to the end of the mainline. Names are validated against traversal (`../`, separators, hidden files are rejected).",
            input_schema: json!({
                "type": "object",
                "required": ["name"],
                "properties": {
                    "name": { "type": "string", "description": "Record file name inside the library root (e.g. 'game.sgf')." },
                    "game_id": { "type": "string", "description": "Optional game slot identifier (default: 'record:<name>', set active)." }
                }
            }),
        },
        ToolDefinition {
            name: "records_save",
            description: "Serialize a game to SGF and save it into the local library under the given name (overwriting creates a one-time .bak backup). Names are validated against traversal just like records_open.",
            input_schema: json!({
                "type": "object",
                "required": ["name"],
                "properties": {
                    "name": { "type": "string", "description": "Target file name inside the library root (e.g. 'game.sgf')." },
                    "game_id": { "type": "string", "description": "Optional game slot identifier (default: active game)." }
                }
            }),
        },
    ]
}

pub(crate) fn records_list(session: &mut McpGameSession, _args: &Value) -> Result<Value, McpError> {
    let entries = session.records.list()?;
    let records: Vec<Value> = entries.iter().map(record_entry_json).collect();
    let summary = format!("棋谱库共 {} 份记录（按修改时间降序）。", records.len());
    Ok(tool_result_json(&summary, &json!({ "records": records })))
}

pub(crate) fn records_open(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let name = opt_str(args, "name")
        .ok_or_else(|| McpError::InvalidParams("missing required field `name`".into()))?;
    let safe = session.records.safe_record_name(name)?;
    let path = session.records.root.join(&safe);
    let canon_root = std::fs::canonicalize(&session.records.root)?;
    let canon_path = std::fs::canonicalize(&path)?;
    if !canon_path.starts_with(&canon_root) {
        return Err(McpError::InvalidParams(format!(
            "record path escapes records root: {safe}"
        )));
    }
    let ruleset = session.config.game.ruleset();
    let mut tree = parse_game_file_with_default_ruleset(&canon_path, ruleset)?;
    for nid in tree.nodes_in_tree() {
        let _ = tree.load_sgf_analysis(nid);
    }
    let mut game = Game::from_tree(tree, Some(path.clone()))?;
    // 跳到主线末尾（与 load_sgf_into 的 rewind=false 同口径）
    let mut cur = game.tree.root;
    while let Some(&next) = game.tree.ordered_children(cur).first() {
        cur = next;
    }
    game.set_current_node(cur)?;

    let gid = opt_str(args, "game_id")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("record:{safe}"));
    session.notify_engine_new_game();
    session.games.insert(gid.clone(), game);
    session.active_game_id = gid.clone();
    session.sync_active_sgf()?;

    let entry = session
        .records
        .list()?
        .into_iter()
        .find(|e| e.name == safe)
        .as_ref()
        .map(record_entry_json);
    let node_count = session.game(Some(&gid))?.tree.nodes.len();
    let board_text = render_board_text(session.game(Some(&gid))?);
    let payload = json!({
        "game_id": gid,
        "name": safe,
        "path": path.to_string_lossy(),
        "node_count": node_count,
        "entry": entry,
    });
    let summary = format!("已打开棋谱 {safe}（共 {node_count} 个节点），当前位于主线末尾。");
    Ok(tool_result_json(
        &format!("{summary}\n{board_text}"),
        &payload,
    ))
}

pub(crate) fn records_save(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let name = opt_str(args, "name")
        .ok_or_else(|| McpError::InvalidParams("missing required field `name`".into()))?;
    let gid = session
        .resolve_game_id(opt_str(args, "game_id"))
        .to_string();
    let safe = session.records.safe_record_name(name)?;
    let opts = SgfSaveOptions {
        eval_thresholds: session.config.trainer.eval_thresholds.clone(),
        ..SgfSaveOptions::default()
    };
    let sgf = serialize_sgf(&session.game(Some(&gid))?.tree, &opts);
    let target = session.records.root.join(&safe);
    // 覆盖已有文件时 save 会先做一次性 .bak 备份
    let bak_created = target.is_file();
    session.records.save(name, &sgf, encoding_rs::UTF_8)?;
    let payload = json!({
        "game_id": gid,
        "name": safe,
        "path": target.to_string_lossy(),
        "bak_created": bak_created,
        "sgf_length": sgf.len(),
    });
    let summary = if bak_created {
        format!("已保存到 {safe}（覆盖旧文件，已生成一次性 .bak 备份）。")
    } else {
        format!("已保存到 {safe}。")
    };
    Ok(tool_result_json(&summary, &payload))
}
