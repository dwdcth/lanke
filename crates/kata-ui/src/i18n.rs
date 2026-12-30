//! 10-language UI translation helpers backed by `kata_core`'s unified JSON
//! locale store (with optional `~/.katrain/locales/<lang>.json` overrides).

use kata_core::Lang;

/// Look up a locale key directly from `kata_core`.
pub fn tr_key(lang: Lang, key: &str) -> String {
    kata_core::tr(lang, key)
}

/// Look up a locale key and collapse newlines for single-line controls
/// (`""` for CJK scripts, `" "` for spaced scripts).
pub fn tr_inline(lang: Lang, key: &str) -> String {
    let raw = kata_core::tr(lang, key);
    if lang.is_cjk() {
        raw.replace('\n', "")
    } else {
        raw.replace('\n', " ")
    }
}

/// Legacy two-language helper kept for secondary downloader status strings.
pub fn tr(lang: Lang, zh: &str, en: &str) -> String {
    match lang {
        Lang::ZhCn | Lang::ZhTw => zh.to_string(),
        _ => en.to_string(),
    }
}

/// Bilingual helper for controller status & error messages (ZH for Chinese locales, EN otherwise).
pub fn tr_bi(lang: Lang, zh: &str, en: &str) -> String {
    tr(lang, zh, en)
}

/// Owned pair helper for tables of labels.
pub fn tr_pair(lang: Lang, pair: (&str, &str)) -> String {
    tr(lang, pair.0, pair.1)
}

/// Look up a LanKe UI string across all 10 supported locales.
pub fn tr_ui(lang: Lang, id: &str) -> String {
    kata_core::tr(lang, id)
}

/// Localized label for a board corner quadrant across all 10 locales.
pub fn joseki_quadrant_label(lang: Lang, q: kata_core::CornerQuadrant) -> String {
    let key = match q {
        kata_core::CornerQuadrant::Sw => "joseki:corner_sw",
        kata_core::CornerQuadrant::Nw => "joseki:corner_nw",
        kata_core::CornerQuadrant::Se => "joseki:corner_se",
        kata_core::CornerQuadrant::Ne => "joseki:corner_ne",
    };
    tr_ui(lang, key)
}

/// Localized label for a joseki continuation category across all 10 locales.
pub fn joseki_category_label(lang: Lang, c: kata_core::JosekiCategory) -> String {
    let key = match c {
        kata_core::JosekiCategory::Standard => "joseki:cat_standard",
        kata_core::JosekiCategory::Variation => "joseki:cat_variation",
        kata_core::JosekiCategory::Trick => "joseki:cat_trick",
        kata_core::JosekiCategory::AiModern => "joseki:cat_ai_modern",
    };
    tr_ui(lang, key)
}

/// Format an SGF game-end result string (`W+R`, `B+3.5`, `W+T`, `0`, etc.) for
/// display on single-line badges and battle cards. Standard SGF export (`RE[]`)
/// keeps using raw `Game::end_result()`.
pub fn format_end_result(lang: Lang, raw: &str) -> String {
    let flat = if lang.is_cjk() {
        raw.trim().replace('\n', "")
    } else {
        raw.trim().replace('\n', " ")
    };
    let lower = flat.to_ascii_lowercase();
    if matches!(lower.as_str(), "0" | "draw" | "jigo") {
        return match lang {
            Lang::ZhCn | Lang::ZhTw => "和棋".to_string(),
            Lang::Jp => "持碁".to_string(),
            Lang::Ko => "무승부".to_string(),
            _ => flat,
        };
    }
    let Some((side, rest)) = flat.split_once('+') else {
        return flat;
    };
    let side_is_black = match side.trim().to_ascii_uppercase().as_str() {
        "B" => true,
        "W" => false,
        _ => return flat,
    };
    let r = rest.trim();
    let r_low = r.to_ascii_lowercase();
    let is_resign = matches!(r_low.as_str(), "r" | "resign");
    let is_time = matches!(r_low.as_str(), "t" | "time");
    let is_forfeit = matches!(r_low.as_str(), "f" | "forfeit");
    match lang {
        Lang::ZhCn => {
            let who = if side_is_black { "黑" } else { "白" };
            if is_resign {
                format!("{who}中盘胜")
            } else if is_time {
                format!("{who}超时胜")
            } else if is_forfeit {
                format!("{who}不战胜")
            } else {
                format!("{who}胜 {r} 目")
            }
        }
        Lang::ZhTw => {
            let who = if side_is_black { "黑" } else { "白" };
            if is_resign {
                format!("{who}中盤勝")
            } else if is_time {
                format!("{who}超時勝")
            } else if is_forfeit {
                format!("{who}不戰勝")
            } else {
                format!("{who}勝 {r} 目")
            }
        }
        Lang::Jp => {
            let who = if side_is_black { "黒" } else { "白" };
            if is_resign {
                format!("{who}中押し勝ち")
            } else if is_time {
                format!("{who}時間切れ勝ち")
            } else if is_forfeit {
                format!("{who}不戦勝")
            } else {
                format!("{who}+{r}目")
            }
        }
        Lang::Ko => {
            let who = if side_is_black { "흑" } else { "백" };
            if is_resign {
                format!("{who} 불계승")
            } else if is_time {
                format!("{who} 시간승")
            } else if is_forfeit {
                format!("{who} 기권승")
            } else {
                format!("{who} +{r}집")
            }
        }
        _ => flat,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tr_inline_collapses_newlines_by_script() {
        assert_eq!(tr_inline(Lang::ZhCn, "analysis:nextmoves"), "下一手");
        assert_eq!(tr_inline(Lang::Jp, "analysis:nextmoves"), "次の着手");
        assert_eq!(tr_inline(Lang::En, "analysis:nextmoves"), "Next Moves");
        assert!(!tr_inline(Lang::De, "analysis:territory").contains('\n'));
    }

    #[test]
    fn ui_keys_resolve_non_empty_in_all_locales() {
        for key in [
            "handicap",
            "apply_to_ai",
            "edit:exp_roi",
            "edit:ann_interesting",
            "save_dojo:title",
            "onboarding:next",
            "onboarding:finish",
            "shortcuts:title",
            "records:import_title",
            "coach:llama_select_title",
            "sgf_open_title",
        ] {
            for lang in Lang::ALL {
                let val = tr_ui(lang, key);
                assert!(!val.is_empty(), "empty translation {}/{key}", lang.code());
                assert_ne!(val, key, "missing translation {}/{key}", lang.code());
            }
        }
        assert_eq!(tr_ui(Lang::Jp, "handicap"), "置き石");
    }

    #[test]
    fn format_end_result_localizes_cjk_and_keeps_latin() {
        assert_eq!(format_end_result(Lang::ZhCn, "W+R"), "白中盘胜");
        assert_eq!(format_end_result(Lang::ZhCn, "B+Resign"), "黑中盘胜");
        assert_eq!(format_end_result(Lang::ZhCn, "W+T"), "白超时胜");
        assert_eq!(format_end_result(Lang::ZhCn, "B+3.5"), "黑胜 3.5 目");
        assert_eq!(format_end_result(Lang::ZhCn, "0"), "和棋");
        assert_eq!(format_end_result(Lang::ZhCn, "Draw"), "和棋");
        assert_eq!(format_end_result(Lang::ZhTw, "W+R"), "白中盤勝");
        assert_eq!(format_end_result(Lang::ZhTw, "B+F"), "黑不戰勝");
        assert_eq!(format_end_result(Lang::Jp, "W+R"), "白中押し勝ち");
        assert_eq!(format_end_result(Lang::Jp, "B+3.5"), "黒+3.5目");
        assert_eq!(format_end_result(Lang::Jp, "Jigo"), "持碁");
        assert_eq!(format_end_result(Lang::Ko, "W+R"), "백 불계승");
        assert_eq!(format_end_result(Lang::Ko, "B+3.5"), "흑 +3.5집");
        assert_eq!(format_end_result(Lang::En, "W+R"), "W+R");
        assert_eq!(format_end_result(Lang::En, "game\nend"), "game end");
    }
}
