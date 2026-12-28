//! Curated overrides and KaTrain RS-only keys not present in upstream `.po` files.

use super::Lang;

/// Order matches `Lang::ALL`: `[En, De, Fr, Ua, Ru, ZhCn, ZhTw, Ko, Jp, Tr]`.
pub(super) struct ExtraEntry {
    pub key: &'static str,
    pub en: &'static str,
    pub de: &'static str,
    pub fr: &'static str,
    pub ua: &'static str,
    pub ru: &'static str,
    pub cn: &'static str,
    pub tw: &'static str,
    pub ko: &'static str,
    pub jp: &'static str,
    pub tr: &'static str,
}

impl ExtraEntry {
    fn get(&self, lang: Lang) -> &'static str {
        let s = match lang {
            Lang::En => self.en,
            Lang::De => self.de,
            Lang::Fr => self.fr,
            Lang::Ua => self.ua,
            Lang::Ru => self.ru,
            Lang::ZhCn => self.cn,
            Lang::ZhTw => self.tw,
            Lang::Ko => self.ko,
            Lang::Jp => self.jp,
            Lang::Tr => self.tr,
        };
        if s.is_empty() { self.en } else { s }
    }
}

/// Curated overrides layered on top of upstream `.po` values.
///
/// The zh entries enforce traditional Chinese Go terminology (布局/官子/变化图/
/// 拟人棋风…) on top of the upstream translations; `gui-locked` also rewrites
/// the English hint to match the RS behaviour (contributing can be stopped
/// from the UI instead of requiring a restart).
pub(super) fn lookup_override(lang: Lang, key: &str) -> Option<&'static str> {
    match (lang, key) {
        (Lang::ZhCn | Lang::ZhTw, "ai:antimirror") => Some("破模仿棋"),
        (Lang::ZhCn, "engine:wide_root_noise:hint") => Some("使用 0.02-0.1"),
        // -- traditional Go terminology (zh) --
        (Lang::ZhCn, "Opening") => Some("布局"),
        (Lang::ZhTw, "Opening") => Some("佈局"),
        (Lang::ZhCn | Lang::ZhTw, "Endgame") => Some("官子"),
        (Lang::ZhCn, "Info:PV") => Some("变化图: {pv}"),
        (Lang::ZhTw, "Info:PV") => Some("變化圖: {pv}"),
        (Lang::ZhCn, "Info:undo predicted PV") => Some("推荐变化图: {pv}"),
        (Lang::ZhTw, "Info:undo predicted PV") => Some("推薦變化圖: {pv}"),
        (Lang::ZhCn, "ai:human") => Some("拟人棋风"),
        (Lang::ZhTw, "ai:human") => Some("擬人棋風"),
        (Lang::ZhCn, "engine:humanlike_model") => Some("拟人棋风模型路径"),
        (Lang::ZhTw, "engine:humanlike_model") => Some("擬人棋風模型路徑"),
        (Lang::ZhCn, "human model required") => {
            Some("拟人棋风和职业棋手模式需要拟人棋风模型。请设置模型或选择其他 AI。")
        }
        (Lang::ZhTw, "human model required") => {
            Some("擬人棋風和職業棋手模式需要擬人棋風模型。請設定模型或選擇其他 AI。")
        }
        (Lang::ZhCn, "human model no policy") => {
            Some("KataGo 未返回人类策略。请检查所选引擎的拟人棋风模型，或选择其他 AI。")
        }
        (Lang::ZhTw, "human model no policy") => {
            Some("KataGo 未傳回人類策略。請檢查所選引擎的擬人棋風模型，或選擇其他 AI。")
        }
        (Lang::ZhCn, "human model prompt") => {
            Some("拟人棋风对弈需要拟人棋风模型。要打开引擎设置下载模型并保存设置吗？")
        }
        (Lang::ZhTw, "human model prompt") => {
            Some("擬人棋風對弈需要擬人棋風模型。要開啟引擎設定下載模型並儲存設定嗎？")
        }
        (Lang::ZhCn, "setup position explanation") => Some(
            "这会生成一局棋的前半部分让你接着下。例如：你可以用它从各种具有优势的中盘或官子局面开始，与更强的AI对弈。",
        ),
        (Lang::ZhTw, "setup position explanation") => Some(
            "這會產生部分的對局讓你接著下。例如：你可以使用它從各種不同優勢的中盤或官子階段開始，與更強的AI對弈。",
        ),
        (Lang::ZhCn, "stone_scoring") => Some("古谱数子规则"),
        (Lang::ZhTw, "stone_scoring") => Some("古譜數子規則"),
        (Lang::ZhCn, "gui-locked") => {
            Some("在分布式自我对弈训练模式中，不允许{action}操作。请先停止贡献以退出此模式。")
        }
        (Lang::ZhTw, "gui-locked") => {
            Some("在分散式自我對弈訓練模式中，{action} 動作是不允許的。請先停止貢獻以退出此模式。")
        }
        (Lang::En, "gui-locked") => Some(
            "Action {action} not allowed in distributed self-play training mode. Stop contributing to leave this mode.",
        ),
        _ => None,
    }
}

pub(super) static EXTRA_MESSAGES: &[ExtraEntry] = &[
    ExtraEntry {
        key: "ai:settle",
        en: "Settling Style",
        de: "Sicherheitsstil",
        fr: "Style stabilisant",
        ua: "Стиль закріплення",
        ru: "Стиль укрепления",
        cn: "定型风格",
        tw: "定型風格",
        ko: "정형 스타일",
        jp: "定型スタイル",
        tr: "Sakin Stil",
    },
    ExtraEntry {
        key: "aihelp:settle",
        en: "Plays moves that settle stones and territory, similar to the Simple Style AI but focused on settling groups.",
        de: "",
        fr: "",
        ua: "",
        ru: "",
        cn: "定型风格。与简明风格AI类似，但专注于定型棋块与地盘。",
        tw: "定型風格。與簡明風格AI類似，但專注於定型棋塊與地盤。",
        ko: "돌과 집을 안정시키는 정형 스타일 AI입니다.",
        jp: "石と地を落ち着かせる定型スタイルAIです。",
        tr: "",
    },
    ExtraEntry {
        key: "ai/param/automatic",
        en: "Automatic",
        de: "Automatisch",
        fr: "Automatique",
        ua: "Автоматично",
        ru: "Автоматически",
        cn: "自动计算让子优势",
        tw: "自動計算讓子優勢",
        ko: "자동 계산",
        jp: "自動計算",
        tr: "Otomatik",
    },
    ExtraEntry {
        key: "ai/param/pda",
        en: "Playout doubling (PDA)",
        de: "Playout-Verdopplung (PDA)",
        fr: "Avantage PDA",
        ua: "Подвоєння розіграшів (PDA)",
        ru: "Удвоение розыгрышей (PDA)",
        cn: "让子优势 (PDA)",
        tw: "讓子優勢 (PDA)",
        ko: "접바둑 보정 (PDA)",
        jp: "コミ補正 (PDA)",
        tr: "El avantajı (PDA)",
    },
    ExtraEntry {
        key: "ai/param/target_score",
        en: "Target score",
        de: "Zielvorsprung",
        fr: "Score cible",
        ua: "Цільовий рахунок",
        ru: "Целевой счёт",
        cn: "目标胜目",
        tw: "目標勝目",
        ko: "목표 집 차이",
        jp: "目標目数",
        tr: "Hedef skor",
    },
    ExtraEntry {
        key: "ai/param/strength",
        en: "Strength",
        de: "Spielstärke",
        fr: "Force",
        ua: "Сила гри",
        ru: "Сила игры",
        cn: "棋力强度",
        tw: "棋力強度",
        ko: "기력 강도",
        jp: "強さ",
        tr: "Güç",
    },
    ExtraEntry {
        key: "ai/param/opening_moves",
        en: "Opening moves",
        de: "",
        fr: "",
        ua: "",
        ru: "",
        cn: "布局随机手数",
        tw: "佈局隨機手數",
        ko: "포석 무작위 수순",
        jp: "序盤ランダム手数",
        tr: "",
    },
    ExtraEntry {
        key: "ai/param/max_points_lost",
        en: "Max points lost",
        de: "Max. Punktverlust",
        fr: "Perte max.",
        ua: "Макс. втрата очок",
        ru: "Макс. потеря очков",
        cn: "最大允许损目",
        tw: "最大允許損目",
        ko: "최대 손실 집",
        jp: "最大許容損失",
        tr: "Maks. puan kaybı",
    },
    ExtraEntry {
        key: "ai/param/min_visits",
        en: "Min visits",
        de: "Min. Visits",
        fr: "Visites min.",
        ua: "Мін. візитів",
        ru: "Мин. посещений",
        cn: "最小计算量",
        tw: "最小計算量",
        ko: "최소 탐색 수",
        jp: "最小探索数",
        tr: "Min. ziyaret",
    },
    ExtraEntry {
        key: "ai/param/settled_weight",
        en: "Settled weight",
        de: "",
        fr: "",
        ua: "",
        ru: "",
        cn: "己方定型权重",
        tw: "己方定型權重",
        ko: "자신 정형 가중치",
        jp: "自分定型重み",
        tr: "",
    },
    ExtraEntry {
        key: "ai/param/opponent_fac",
        en: "Opponent factor",
        de: "",
        fr: "",
        ua: "",
        ru: "",
        cn: "对方定型系数",
        tw: "對方定型係數",
        ko: "상대 정형 계수",
        jp: "相手定型係数",
        tr: "",
    },
    ExtraEntry {
        key: "ai/param/attach_penalty",
        en: "Attach penalty",
        de: "",
        fr: "",
        ua: "",
        ru: "",
        cn: "避免碰棋惩罚",
        tw: "避免碰棋懲罰",
        ko: "붙임 패널티",
        jp: "ツケ回避",
        tr: "",
    },
    ExtraEntry {
        key: "ai/param/tenuki_penalty",
        en: "Tenuki penalty",
        de: "",
        fr: "",
        ua: "",
        ru: "",
        cn: "避免脱先惩罚",
        tw: "避免脫先懲罰",
        ko: "손빼기 패널티",
        jp: "手抜き回避",
        tr: "",
    },
    ExtraEntry {
        key: "ai/param/weaken_fac",
        en: "Weaken factor",
        de: "",
        fr: "",
        ua: "",
        ru: "",
        cn: "降力系数",
        tw: "降力係數",
        ko: "약화 계수",
        jp: "弱化係数",
        tr: "",
    },
    ExtraEntry {
        key: "ai/param/pick_override",
        en: "Pick override",
        de: "",
        fr: "",
        ua: "",
        ru: "",
        cn: "高直觉保底阈值",
        tw: "高直覺保底閾值",
        ko: "상위 정책 고정",
        jp: "上位ポリシー優先",
        tr: "",
    },
    ExtraEntry {
        key: "ai/param/pick_override_two",
        en: "Pick override 2",
        de: "",
        fr: "",
        ua: "",
        ru: "",
        cn: "次高直觉保底阈值",
        tw: "次高直覺保底閾值",
        ko: "차상위 정책 고정",
        jp: "次点ポリシー優先",
        tr: "",
    },
    ExtraEntry {
        key: "ai/param/lower_bound",
        en: "Lower bound",
        de: "",
        fr: "",
        ua: "",
        ru: "",
        cn: "直觉概率下限",
        tw: "直覺機率下限",
        ko: "정책 확률 하한",
        jp: "ポリシー下限",
        tr: "",
    },
    ExtraEntry {
        key: "ai/param/pick_n",
        en: "Pick N",
        de: "",
        fr: "",
        ua: "",
        ru: "",
        cn: "随机抽样数",
        tw: "隨機抽樣數",
        ko: "샘플 수",
        jp: "サンプル数",
        tr: "",
    },
    ExtraEntry {
        key: "ai/param/pick_frac",
        en: "Pick fraction",
        de: "",
        fr: "",
        ua: "",
        ru: "",
        cn: "随机抽样比例",
        tw: "隨機抽樣比例",
        ko: "샘플 비율",
        jp: "サンプル比率",
        tr: "",
    },
    ExtraEntry {
        key: "ai/param/endgame",
        en: "Endgame",
        de: "",
        fr: "",
        ua: "",
        ru: "",
        cn: "官子停用比例",
        tw: "官子停用比例",
        ko: "끝내기 비율",
        jp: "ヨセ切替比率",
        tr: "",
    },
    ExtraEntry {
        key: "ai/param/stddev",
        en: "Stddev",
        de: "",
        fr: "",
        ua: "",
        ru: "",
        cn: "局部范围标准差",
        tw: "局部範圍標準差",
        ko: "범위 표준편차",
        jp: "範囲標準偏差",
        tr: "",
    },
    ExtraEntry {
        key: "ai/param/threshold",
        en: "Line threshold",
        de: "",
        fr: "",
        ua: "",
        ru: "",
        cn: "路数分界线",
        tw: "路數分界線",
        ko: "선 기준",
        jp: "線しきい値",
        tr: "",
    },
    ExtraEntry {
        key: "ai/param/line_weight",
        en: "Line weight",
        de: "",
        fr: "",
        ua: "",
        ru: "",
        cn: "边路惩罚权重",
        tw: "邊路懲罰權重",
        ko: "변 가중치",
        jp: "辺重み",
        tr: "",
    },
    ExtraEntry {
        key: "ai/param/kyu_rank",
        en: "Rank",
        de: "Rang",
        fr: "Niveau",
        ua: "Ранг",
        ru: "Ранг",
        cn: "目标段级位",
        tw: "目標段級位",
        ko: "목표 단급",
        jp: "目標段級位",
        tr: "Seviye",
    },
    ExtraEntry {
        key: "ai/param/human_kyu_rank",
        en: "Human rank",
        de: "Menschl. Rang",
        fr: "Niveau humain",
        ua: "Людський ранг",
        ru: "Человеческий ранг",
        cn: "模仿段级位",
        tw: "模仿段級位",
        ko: "모방 단급",
        jp: "模倣段級位",
        tr: "İnsan seviyesi",
    },
    ExtraEntry {
        key: "ai/param/modern_style",
        en: "Modern style",
        de: "Moderner Stil",
        fr: "Style moderne",
        ua: "Сучасний стиль",
        ru: "Современный стиль",
        cn: "现代 AI 布局风格",
        tw: "現代 AI 佈局風格",
        ko: "현대 AI 포석 스타일",
        jp: "現代AI布石スタイル",
        tr: "Modern stil",
    },
    ExtraEntry {
        key: "ai/param/pro_year",
        en: "Pro year",
        de: "Profi-Jahr",
        fr: "Année pro",
        ua: "Рік про",
        ru: "Год про",
        cn: "职业棋谱年份",
        tw: "職業棋譜年份",
        ko: "프로 기보 연도",
        jp: "プロ棋譜年",
        tr: "Pro yılı",
    },
];

pub(super) fn lookup(lang: Lang, key: &str) -> Option<&'static str> {
    EXTRA_MESSAGES
        .iter()
        .find(|e| e.key == key)
        .map(|e| e.get(lang))
}
