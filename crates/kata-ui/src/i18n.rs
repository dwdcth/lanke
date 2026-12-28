//! 10-language UI translation helpers backed by `kata_core`'s embedded upstream
//! `.po` locales plus a compact table for KaTrain RS-only chrome labels.

use kata_core::Lang;

/// Look up an upstream KaTrain `.po` (or `kata_core` extra) key directly.
pub fn tr_key(lang: Lang, key: &str) -> String {
    kata_core::tr(lang, key)
}

/// Look up an upstream key and collapse newlines for single-line controls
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

/// Owned pair helper for tables of labels.
pub fn tr_pair(lang: Lang, pair: (&str, &str)) -> String {
    tr(lang, pair.0, pair.1)
}

/// Look up a KaTrain RS-only UI chrome string across all 10 supported locales.
pub fn tr_ui(lang: Lang, id: &str) -> String {
    UI_EXTRA
        .iter()
        .find(|e| e.key == id)
        .map(|e| e.get(lang).to_string())
        .unwrap_or_else(|| id.to_string())
}

struct UiEntry {
    key: &'static str,
    en: &'static str,
    de: &'static str,
    fr: &'static str,
    ua: &'static str,
    ru: &'static str,
    cn: &'static str,
    tw: &'static str,
    ko: &'static str,
    jp: &'static str,
    tr: &'static str,
}

impl UiEntry {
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

static UI_EXTRA: &[UiEntry] = &[
    UiEntry { key: "menu", en: "Menu", de: "Menü", fr: "Menu", ua: "Меню", ru: "Меню", cn: "菜单", tw: "選單", ko: "메뉴", jp: "メニュー", tr: "Menü" },
    UiEntry { key: "game_sgf", en: "Game & SGF", de: "Partie & SGF", fr: "Partie & SGF", ua: "Партія та SGF", ru: "Партия и SGF", cn: "对局与棋谱", tw: "對局與棋譜", ko: "대국 및 기보", jp: "対局と棋譜", tr: "Oyun ve SGF" },
    UiEntry { key: "settings", en: "Settings", de: "Einstellungen", fr: "Paramètres", ua: "Налаштування", ru: "Настройки", cn: "设置", tw: "設定", ko: "설정", jp: "設定", tr: "Ayarlar" },
    UiEntry { key: "preferences", en: "Preferences", de: "Präferenzen", fr: "Préférences", ua: "Вподобання", ru: "Параметры", cn: "偏好", tw: "偏好設定", ko: "환경설정", jp: "環境設定", tr: "Tercihler" },
    UiEntry { key: "copy_sgf", en: "Copy SGF", de: "SGF kopieren", fr: "Copier SGF", ua: "Копіювати SGF", ru: "Копировать SGF", cn: "复制 SGF", tw: "複製 SGF", ko: "SGF 복사", jp: "SGF コピー", tr: "SGF kopyala" },
    UiEntry { key: "paste_sgf", en: "Paste SGF", de: "SGF einfügen", fr: "Coller SGF", ua: "Вставити SGF", ru: "Вставить SGF", cn: "粘贴 SGF", tw: "貼上 SGF", ko: "SGF 붙여넣기", jp: "SGF 貼付", tr: "SGF yapıştır" },
    UiEntry { key: "stop_analysis", en: "Stop analysis", de: "Analyse stoppen", fr: "Arrêter l'analyse", ua: "Зупинити аналіз", ru: "Остановить анализ", cn: "停止分析", tw: "停止分析", ko: "분석 중지", jp: "分析停止", tr: "Analizi durdur" },
    UiEntry { key: "stone_sound", en: "Stone sound", de: "Steingeräusch", fr: "Son des pierres", ua: "Звук каменів", ru: "Звук камней", cn: "下棋落子音效", tw: "落子音效", ko: "착수 효과음", jp: "着手音", tr: "Taş sesi" },
    UiEntry { key: "countdown_sound", en: "Countdown sound", de: "Countdown-Ton", fr: "Son du décompte", ua: "Звук відліку", ru: "Звук отсчёта", cn: "读秒提示音", tw: "讀秒提示音", ko: "초읽기 알림음", jp: "秒読み音", tr: "Geri sayım sesi" },
    UiEntry { key: "dark_mode", en: "Dark mode", de: "Dunkelmodus", fr: "Mode sombre", ua: "Темна тема", ru: "Тёмная тема", cn: "深色模式", tw: "深色模式", ko: "다크 모드", jp: "ダークモード", tr: "Koyu mod" },
    UiEntry { key: "cancel", en: "Cancel", de: "Abbrechen", fr: "Annuler", ua: "Скасувати", ru: "Отмена", cn: "取消", tw: "取消", ko: "취소", jp: "キャンセル", tr: "İptal" },
    UiEntry { key: "save", en: "Save", de: "Speichern", fr: "Enregistrer", ua: "Зберегти", ru: "Сохранить", cn: "保存", tw: "儲存", ko: "저장", jp: "保存", tr: "Kaydet" },
    UiEntry { key: "close", en: "Close", de: "Schließen", fr: "Fermer", ua: "Закрити", ru: "Закрыть", cn: "关闭", tw: "關閉", ko: "닫기", jp: "閉じる", tr: "Kapat" },
    UiEntry { key: "apply", en: "Apply", de: "Übernehmen", fr: "Appliquer", ua: "Застосувати", ru: "Применить", cn: "应用", tw: "套用", ko: "적용", jp: "適用", tr: "Uygula" },
    UiEntry { key: "start_game", en: "Start game", de: "Partie starten", fr: "Démarrer", ua: "Почати гру", ru: "Начать игру", cn: "开始对局", tw: "開始對局", ko: "대국 시작", jp: "対局開始", tr: "Oyunu başlat" },
    UiEntry { key: "start_analysis", en: "Start analysis", de: "Analyse starten", fr: "Lancer l'analyse", ua: "Почати аналіз", ru: "Начать анализ", cn: "开始分析", tw: "開始分析", ko: "분석 시작", jp: "分析開始", tr: "Analizi başlat" },
    UiEntry { key: "generate", en: "Generate", de: "Erzeugen", fr: "Générer", ua: "Згенерувати", ru: "Создать", cn: "生成", tw: "產生", ko: "생성", jp: "生成", tr: "Oluştur" },
    UiEntry { key: "ignore", en: "Ignore", de: "Ignorieren", fr: "Ignorer", ua: "Ігнорувати", ru: "Игнорировать", cn: "忽略", tw: "忽略", ko: "무시", jp: "無視", tr: "Yoksay" },
    UiEntry { key: "engine", en: "Engine", de: "Engine", fr: "Moteur", ua: "Рушій", ru: "Движок", cn: "引擎", tw: "引擎", ko: "엔진", jp: "エンジン", tr: "Motor" },
    UiEntry { key: "engine_ready", en: "Ready", de: "Bereit", fr: "Prêt", ua: "Готово", ru: "Готов", cn: "引擎就绪", tw: "引擎就緒", ko: "준비됨", jp: "準備完了", tr: "Hazır" },
    UiEntry { key: "engine_analyzing", en: "Analyzing", de: "Analysiert", fr: "Analyse…", ua: "Аналіз", ru: "Анализ", cn: "分析中", tw: "分析中", ko: "분석 중", jp: "分析中", tr: "Analiz ediliyor" },
    UiEntry { key: "engine_stopped", en: "Stopped", de: "Gestoppt", fr: "Arrêté", ua: "Зупинено", ru: "Остановлен", cn: "引擎停止", tw: "引擎停止", ko: "중지됨", jp: "停止中", tr: "Durduruldu" },
    UiEntry { key: "engine_starting", en: "Starting", de: "Startet", fr: "Démarrage", ua: "Запуск", ru: "Запуск", cn: "启动中", tw: "啟動中", ko: "시작 중", jp: "起動中", tr: "Başlatılıyor" },
    UiEntry { key: "engine_connecting", en: "Connecting", de: "Verbindet", fr: "Connexion", ua: "Підключення", ru: "Подключение", cn: "连接中", tw: "連線中", ko: "연결 중", jp: "接続中", tr: "Bağlanıyor" },
    UiEntry { key: "engine_reconnecting", en: "Reconnecting", de: "Neuverbindung", fr: "Reconnexion", ua: "Перепідключення", ru: "Переподключение", cn: "重连中", tw: "重連中", ko: "재연결 중", jp: "再接続中", tr: "Yeniden bağlanıyor" },
    UiEntry { key: "engine_error", en: "Error", de: "Fehler", fr: "Erreur", ua: "Помилка", ru: "Ошибка", cn: "引擎错误", tw: "引擎錯誤", ko: "오류", jp: "エラー", tr: "Hata" },
    UiEntry { key: "candidates", en: "Candidates", de: "Kandidaten", fr: "Candidats", ua: "Кандидати", ru: "Кандидаты", cn: "候选", tw: "候選", ko: "후보", jp: "候補", tr: "Adaylar" },
    UiEntry { key: "captures", en: "Captures", de: "Gefangene", fr: "Captures", ua: "Полонені", ru: "Пленные", cn: "提子", tw: "提子", ko: "따낸 돌", jp: "アゲハマ", tr: "Esirler" },
    UiEntry { key: "visits", en: "Visits", de: "Visits", fr: "Visites", ua: "Візити", ru: "Посещения", cn: "计算量", tw: "計算量", ko: "탐색 수", jp: "探索数", tr: "Ziyaret" },
    UiEntry { key: "queue", en: "Queue", de: "Warteschlange", fr: "File", ua: "Черга", ru: "Очередь", cn: "队列", tw: "佇列", ko: "대기열", jp: "待機", tr: "Kuyruk" },
    UiEntry { key: "move_col", en: "Move", de: "Zug", fr: "Coup", ua: "Хід", ru: "Ход", cn: "选点", tw: "選點", ko: "수", jp: "手", tr: "Hamle" },
    UiEntry { key: "pv_col", en: "PV", de: "PV", fr: "PV", ua: "PV", ru: "PV", cn: "变化", tw: "變化", ko: "수순", jp: "手順", tr: "PV" },
    UiEntry { key: "rotate", en: "Rotate", de: "Drehen", fr: "Pivoter", ua: "Повернути", ru: "Повернуть", cn: "旋转", tw: "旋轉", ko: "회전", jp: "回転", tr: "Döndür" },
    UiEntry { key: "prev_mistake", en: "<<Mistake", de: "<<Fehler", fr: "<<Erreur", ua: "<<Помилка", ru: "<<Ошибка", cn: "<<失误", tw: "<<失誤", ko: "<<실수", jp: "<<悪手", tr: "<<Hata" },
    UiEntry { key: "next_mistake", en: "Mistake>>", de: "Fehler>>", fr: "Erreur>>", ua: "Помилка>>", ru: "Ошибка>>", cn: "失误>>", tw: "失誤>>", ko: "실수>>", jp: "悪手>>", tr: "Hata>>" },
    UiEntry { key: "selfplay", en: "selfplay", de: "Selbstspiel", fr: "auto-jeu", ua: "самогра", ru: "самоигра", cn: "自弈中", tw: "自弈中", ko: "자가대국", jp: "自己対局", tr: "kendi kendine" },
    UiEntry { key: "engine_busy", en: "engine busy", de: "Engine aktiv", fr: "moteur actif", ua: "рушій зайнятий", ru: "движок занят", cn: "引擎运行", tw: "引擎運作中", ko: "엔진 실행 중", jp: "解析中", tr: "motor meşgul" },
    UiEntry { key: "custom", en: "Custom", de: "Benutzerdef.", fr: "Perso", ua: "Свій", ru: "Другой", cn: "自定义", tw: "自訂", ko: "사용자 지정", jp: "カスタム", tr: "Özel" },
    UiEntry { key: "width", en: "Width", de: "Breite", fr: "Largeur", ua: "Ширина", ru: "Ширина", cn: "宽", tw: "寬", ko: "가로", jp: "幅", tr: "Genişlik" },
    UiEntry { key: "height", en: "Height", de: "Höhe", fr: "Hauteur", ua: "Висота", ru: "Высота", cn: "高", tw: "高", ko: "세로", jp: "高さ", tr: "Yükseklik" },
    UiEntry { key: "handicap", en: "Handicap", de: "Vorgabe", fr: "Handicap", ua: "Фора", ru: "Фора", cn: "让子", tw: "讓子", ko: "치석", jp: "置石", tr: "Handikap" },
    UiEntry { key: "apply_to_ai", en: "Apply to active AI", de: "Auf aktive KI anwenden", fr: "Appliquer à l'IA active", ua: "Застосувати до AI", ru: "Применить к AI", cn: "应用到当前 AI 棋手", tw: "套用至目前 AI 棋手", ko: "현재 AI에 적용", jp: "現在のAIに適用", tr: "Etkin AI'ya uygula" },
    UiEntry { key: "strength_params", en: "Strength & parameters", de: "Stärke & Parameter", fr: "Force & paramètres", ua: "Сила та параметри", ru: "Сила и параметры", cn: "棋力与参数调节", tw: "棋力與參數調整", ko: "기력 및 매개변수", jp: "棋力とパラメータ", tr: "Güç ve parametreler" },
    UiEntry { key: "no_tunable_params", en: "No tunable params", de: "Keine Parameter", fr: "Aucun paramètre", ua: "Немає параметрів", ru: "Нет параметров", cn: "无可调参数", tw: "無可調參數", ko: "조정 가능 항목 없음", jp: "調整項目なし", tr: "Ayar yok" },
    UiEntry { key: "needs_human_model", en: "Needs human model", de: "Menschl. Modell nötig", fr: "Modèle humain requis", ua: "Потрібна людська модель", ru: "Нужна модель человека", cn: "需配置人类模型", tw: "需設定人類模型", ko: "인간 모델 필요", jp: "人間モデルが必要", tr: "İnsan modeli gerekli" },
    UiEntry { key: "auto_detect", en: "Auto-detect", de: "Auto-Erkennung", fr: "Auto-détecter", ua: "Автовизначення", ru: "Автоопределение", cn: "自动识别", tw: "自動偵測", ko: "자동 감지", jp: "自動検出", tr: "Otomatik algıla" },
    UiEntry { key: "save_and_restart", en: "Save & restart", de: "Speichern & neu starten", fr: "Enregistrer & relancer", ua: "Зберегти й перезапустити", ru: "Сохранить и перезапустить", cn: "保存并重启", tw: "儲存並重啟", ko: "저장 후 재시작", jp: "保存して再起動", tr: "Kaydet ve yeniden başlat" },
    UiEntry { key: "browse", en: "Browse…", de: "Durchsuchen…", fr: "Parcourir…", ua: "Огляд…", ru: "Обзор…", cn: "浏览…", tw: "瀏覽…", ko: "찾아보기…", jp: "参照…", tr: "Gözat…" },
    UiEntry { key: "select_file", en: "Select file", de: "Datei wählen", fr: "Choisir un fichier", ua: "Вибрати файл", ru: "Выбрать файл", cn: "选择文件", tw: "選擇檔案", ko: "파일 선택", jp: "ファイル選択", tr: "Dosya seç" },
    UiEntry { key: "found", en: "Found", de: "Gefunden", fr: "Trouvé", ua: "Знайдено", ru: "Найден", cn: "已识别", tw: "已偵測", ko: "감지됨", jp: "検出済", tr: "Bulundu" },
    UiEntry { key: "missing", en: "Missing", de: "Fehlt", fr: "Manquant", ua: "Відсутній", ru: "Отсутствует", cn: "未找到", tw: "未找到", ko: "없음", jp: "未検出", tr: "Eksik" },
    UiEntry { key: "auto", en: "Auto", de: "Auto", fr: "Auto", ua: "Авто", ru: "Авто", cn: "自动识别", tw: "自動偵測", ko: "자동", jp: "自動", tr: "Oto" },
    UiEntry { key: "main_time_min", en: "Main time (min)", de: "Bedenkzeit (Min)", fr: "Temps principal (min)", ua: "Основний час (хв)", ru: "Основное время (мин)", cn: "主用时(分)", tw: "主用時(分)", ko: "기본 시간(분)", jp: "持ち時間(分)", tr: "Ana süre (dk)" },
    UiEntry { key: "byo_sec", en: "Byo-yomi (s)", de: "Byo-yomi (s)", fr: "Byo-yomi (s)", ua: "Бьойомі (с)", ru: "Бёёми (с)", cn: "读秒(秒)", tw: "讀秒(秒)", ko: "초읽기(초)", jp: "秒読み(秒)", tr: "Byo-yomi (sn)" },
    UiEntry { key: "byo_periods", en: "Periods", de: "Perioden", fr: "Périodes", ua: "Періоди", ru: "Периоды", cn: "读秒次数", tw: "讀秒次數", ko: "초읽기 횟수", jp: "秒読み回数", tr: "Dönem" },
    UiEntry { key: "restart_engine", en: "Restart engine", de: "Engine neu starten", fr: "Relancer le moteur", ua: "Перезапустити рушій", ru: "Перезапустить движок", cn: "重启引擎", tw: "重啟引擎", ko: "엔진 재시작", jp: "エンジン再起動", tr: "Motoru yeniden başlat" },
    UiEntry { key: "open_engine_settings", en: "Engine settings", de: "Engine-Einstellungen", fr: "Paramètres moteur", ua: "Налаштування рушія", ru: "Настройки движка", cn: "打开引擎设置", tw: "開啟引擎設定", ko: "엔진 설정 열기", jp: "エンジン設定", tr: "Motor ayarları" },
    UiEntry { key: "board_theme", en: "Board theme", de: "Brett-Design", fr: "Thème du plateau", ua: "Тема дошки", ru: "Тема доски", cn: "切换棋盘主题", tw: "切換棋盤主題", ko: "바둑판 테마", jp: "盤面テーマ", tr: "Tahta teması" },
    UiEntry { key: "switch_lang", en: "Switch language", de: "Sprache wechseln", fr: "Changer la langue", ua: "Змінити мову", ru: "Сменить язык", cn: "切换语言", tw: "切換語言", ko: "언어 변경", jp: "言語切替", tr: "Dil değiştir" },
    UiEntry { key: "toggle_theme", en: "Toggle light/dark", de: "Hell/Dunkel", fr: "Clair/Sombre", ua: "Світла/темна", ru: "Светлая/тёмная", cn: "切换浅色/深色主题", tw: "切換淺色/深色主題", ko: "라이트/다크 전환", jp: "明暗テーマ切替", tr: "Açık/koyu tema" },
    UiEntry { key: "toggle_sound", en: "Toggle stone sound", de: "Ton umschalten", fr: "Son des pierres", ua: "Звук каменів", ru: "Звук камней", cn: "开关下棋落子音效", tw: "開關落子音效", ko: "착수음 켜기/끄기", jp: "着手音切替", tr: "Taş sesini aç/kapa" },
    UiEntry { key: "no_analysis_yet", en: "(no analysis yet)", de: "(noch keine Analyse)", fr: "(pas encore d'analyse)", ua: "(ще немає аналізу)", ru: "(пока нет анализа)", cn: "（暂无候选分析）", tw: "（尚無候選分析）", ko: "(분석 결과 없음)", jp: "(分析データなし)", tr: "(henüz analiz yok)" },
    UiEntry { key: "black_to_play", en: "Black to play", de: "Schwarz am Zug", fr: "Noir à jouer", ua: "Хід чорних", ru: "Ход чёрных", cn: "黑方行棋", tw: "黑方行棋", ko: "흑 차례", jp: "黒番", tr: "Siyah oynar" },
    UiEntry { key: "white_to_play", en: "White to play", de: "Weiß am Zug", fr: "Blanc à jouer", ua: "Хід білих", ru: "Ход белых", cn: "白方行棋", tw: "白方行棋", ko: "백 차례", jp: "白番", tr: "Beyaz oynar" },
    UiEntry { key: "black_player", en: "Black", de: "Schwarz", fr: "Noir", ua: "Чорні", ru: "Чёрные", cn: "黑方", tw: "黑方", ko: "흑", jp: "黒", tr: "Siyah" },
    UiEntry { key: "white_player", en: "White", de: "Weiß", fr: "Blanc", ua: "Білі", ru: "Белые", cn: "白方", tw: "白方", ko: "백", jp: "白", tr: "Beyaz" },
    UiEntry { key: "all_label", en: "All", de: "Alle", fr: "Tout", ua: "Усі", ru: "Все", cn: "全部", tw: "全部", ko: "전체", jp: "すべて", tr: "Tümü" },
    UiEntry { key: "byo_short", en: "byo", de: "Byo", fr: "byo", ua: "бьо", ru: "бё", cn: "读秒", tw: "讀秒", ko: "초", jp: "秒読", tr: "byo" },
    UiEntry { key: "move_prefix", en: "Move", de: "Zug", fr: "Coup", ua: "Хід", ru: "Ход", cn: "第", tw: "第", ko: "수", jp: "手", tr: "Hamle" },
    UiEntry { key: "score_lead", en: "Score lead", de: "Vorsprung", fr: "Écart", ua: "Перевага", ru: "Перевес", cn: "目数领先", tw: "目數領先", ko: "집 차이", jp: "リード", tr: "Fark" },
    UiEntry { key: "black_winrate", en: "Black win rate", de: "Gewinnrate Schwarz", fr: "Victoire Noir", ua: "Шанси чорних", ru: "Шансы чёрных", cn: "黑方胜率", tw: "黑方勝率", ko: "흑 승률", jp: "黒勝率", tr: "Siyah kazanma %" },
    UiEntry { key: "ai_thoughts", en: "AI thoughts", de: "KI-Gedanken", fr: "Analyse IA", ua: "Думки AI", ru: "Мысли AI", cn: "AI 思路", tw: "AI 思路", ko: "AI 사고", jp: "AI思考", tr: "AI düşüncesi" },
    UiEntry { key: "complexity", en: "Complexity", de: "Komplexität", fr: "Complexité", ua: "Складність", ru: "Сложность", cn: "复杂度", tw: "複雜度", ko: "복잡도", jp: "複雑さ", tr: "Karmaşıklık" },
    UiEntry { key: "pts_unit", en: "pts", de: "Pkt", fr: "pts", ua: "оч.", ru: "оч.", cn: "目", tw: "目", ko: "집", jp: "目", tr: "puan" },
    UiEntry { key: "mistakes_by_loss", en: "Mistakes by point loss", de: "Fehler nach Verlust", fr: "Erreurs par perte", ua: "Помилки за втратою", ru: "Ошибки по потерям", cn: "失误分布（按损失点数分级）", tw: "失誤分佈（依損失目數分級）", ko: "손실 집별 실수 분포", jp: "損失目数別の悪手分布", tr: "Puan kaybına göre hatalar" },
    UiEntry { key: "empty_params_note", en: "This strategy has no tunable parameters; strength follows the engine model and analysis visits.", de: "Diese Strategie hat keine Parameter; die Stärke hängt vom Modell und den Visits ab.", fr: "Cette stratégie n'a pas de paramètres ; la force dépend du modèle et des visites.", ua: "Ця стратегія не має параметрів; сила залежить від моделі та візитів.", ru: "У этой стратегии нет параметров; сила зависит от модели и посещений.", cn: "该策略无需额外参数，棋力由引擎设置中的模型与分析计算量决定。", tw: "此策略無需額外參數，棋力由引擎設定中的模型與分析計算量決定。", ko: "이 전략은 추가 매개변수가 없으며, 기력은 엔진 모델과 탐색 수에 따라 결정됩니다.", jp: "この戦略に追加パラメータはなく、棋力はエンジンモデルと探索数に依存します。", tr: "Bu stratejide ek parametre yoktur; güç motor modeline ve ziyaret sayısına bağlıdır." },
    UiEntry { key: "remote_url", en: "URL", de: "URL", fr: "URL", ua: "URL", ru: "URL", cn: "地址", tw: "位址", ko: "URL", jp: "URL", tr: "URL" },
    UiEntry { key: "custom_cmd", en: "Command", de: "Befehl", fr: "Commande", ua: "Команда", ru: "Команда", cn: "命令", tw: "指令", ko: "명령어", jp: "コマンド", tr: "Komut" },
    UiEntry { key: "katago_bin", en: "KataGo", de: "KataGo", fr: "KataGo", ua: "KataGo", ru: "KataGo", cn: "引擎程序", tw: "引擎程式", ko: "KataGo", jp: "KataGo", tr: "KataGo" },
    UiEntry { key: "model", en: "Model", de: "Modell", fr: "Modèle", ua: "Модель", ru: "Модель", cn: "模型", tw: "模型", ko: "모델", jp: "モデル", tr: "Model" },
    UiEntry { key: "human_model", en: "Human model", de: "Menschl. Modell", fr: "Modèle humain", ua: "Людська модель", ru: "Модель человека", cn: "人类模型", tw: "人類模型", ko: "인간 모델", jp: "人間モデル", tr: "İnsan modeli" },
    UiEntry { key: "config_file", en: "Config", de: "Konfig.", fr: "Config.", ua: "Конфіг", ru: "Конфиг", cn: "配置文件", tw: "設定檔", ko: "설정 파일", jp: "設定ファイル", tr: "Yapılandırma" },
    UiEntry { key: "max_visits", en: "Max visits", de: "Max. Visits", fr: "Visites max.", ua: "Макс. візитів", ru: "Макс. посещений", cn: "分析计算量", tw: "分析計算量", ko: "최대 탐색 수", jp: "最大探索数", tr: "Maks. ziyaret" },
    UiEntry { key: "fast_visits", en: "Fast visits", de: "Schnell-Visits", fr: "Visites rapides", ua: "Швидкі візити", ru: "Быстрые посещ.", cn: "快速计算量", tw: "快速計算量", ko: "빠른 탐색 수", jp: "高速探索数", tr: "Hızlı ziyaret" },
    UiEntry { key: "max_time_s", en: "Max time (s)", de: "Max. Zeit (s)", fr: "Temps max. (s)", ua: "Макс. час (с)", ru: "Макс. время (с)", cn: "最大用时(秒)", tw: "最大用時(秒)", ko: "최대 시간(초)", jp: "最大時間(秒)", tr: "Maks. süre (sn)" },
    UiEntry { key: "wide_root_noise", en: "Wide root noise", de: "Root-Rauschen", fr: "Bruit racine", ua: "Шум кореня", ru: "Шум корня", cn: "宽根噪声", tw: "寬根雜訊", ko: "루트 노이즈", jp: "ルートノイズ", tr: "Kök gürültüsü" },
    UiEntry { key: "engine_download", en: "Engine & model download", de: "Engine & Modell laden", fr: "Télécharger moteur/modèle", ua: "Завантажити рушій/модель", ru: "Скачать движок/модель", cn: "模型与引擎下载", tw: "模型與引擎下載", ko: "엔진 및 모델 다운로드", jp: "エンジン・モデル取得", tr: "Motor ve model indir" },
    UiEntry { key: "main_model", en: "Main model", de: "Hauptmodell", fr: "Modèle principal", ua: "Основна модель", ru: "Основная модель", cn: "主模型", tw: "主模型", ko: "기본 모델", jp: "メインモデル", tr: "Ana model" },
    UiEntry { key: "include_human_model", en: "Include human model (b18)", de: "Mit menschl. Modell (b18)", fr: "Inclure modèle humain (b18)", ua: "З людською моделлю (b18)", ru: "С моделью человека (b18)", cn: "含人类模型 (b18)", tw: "含人類模型 (b18)", ko: "인간 모델 포함 (b18)", jp: "人間モデル含む (b18)", tr: "İnsan modeli dahil (b18)" },
    UiEntry { key: "cancel_download", en: "Cancel", de: "Abbrechen", fr: "Annuler", ua: "Скасувати", ru: "Отмена", cn: "取消下载", tw: "取消下載", ko: "다운로드 취소", jp: "中止", tr: "İptal" },
    UiEntry { key: "engine_recovery", en: "Engine error", de: "Engine-Fehler", fr: "Erreur moteur", ua: "Помилка рушія", ru: "Ошибка движка", cn: "引擎异常", tw: "引擎異常", ko: "엔진 오류", jp: "エンジン異常", tr: "Motor hatası" },
    UiEntry { key: "mistakes_only", en: "Limit to mistakes only", de: "Nur Fehler analysieren", fr: "Erreurs uniquement", ua: "Лише помилки", ru: "Только ошибки", cn: "仅分析失误着法", tw: "僅分析失誤著法", ko: "실수만 분석", jp: "悪手のみ分析", tr: "Yalnızca hatalar" },
    UiEntry { key: "limit_range", en: "Limit move range", de: "Zugbereich begrenzen", fr: "Limiter la plage", ua: "Обмежити діапазон", ru: "Ограничить диапазон", cn: "限定手数范围", tw: "限定手數範圍", ko: "수순 범위 제한", jp: "手数範囲を指定", tr: "Hamle aralığını sınırla" },
    UiEntry { key: "range_to", en: "to", de: "bis", fr: "à", ua: "до", ru: "до", cn: "至", tw: "至", ko: "~", jp: "〜", tr: "-" },
    UiEntry { key: "wall_margin", en: "Margin", de: "Abstand", fr: "Marge", ua: "Відступ", ru: "Отступ", cn: "边距", tw: "邊距", ko: "여백", jp: "余白", tr: "Boşluk" },
    UiEntry { key: "show_last_n", en: "Show last N evaluations", de: "Letzte N Bewertungen", fr: "N dernières évaluations", ua: "Останні N оцінок", ru: "Последние N оценок", cn: "显示最近 N 手评价", tw: "顯示最近 N 手評價", ko: "최근 N수 평가 표시", jp: "直近N手の評価表示", tr: "Son N değerlendirme" },
    UiEntry { key: "eval_show_ai", en: "Evaluate AI moves", de: "KI-Züge bewerten", fr: "Évaluer les coups IA", ua: "Оцінювати ходи AI", ru: "Оценивать ходы AI", cn: "评价 AI 着法", tw: "評價 AI 著法", ko: "AI 수 평가", jp: "AIの手を評価", tr: "AI hamlelerini değerlendir" },
    UiEntry { key: "save_analysis", en: "Save analysis data", de: "Analysedaten speichern", fr: "Enregistrer l'analyse", ua: "Зберігати аналіз", ru: "Сохранять анализ", cn: "保存分析数据", tw: "儲存分析資料", ko: "분석 데이터 저장", jp: "分析データを保存", tr: "Analizi kaydet" },
    UiEntry { key: "save_marks", en: "Save marks", de: "Markierungen speichern", fr: "Enregistrer les marques", ua: "Зберігати мітки", ru: "Сохранять метки", cn: "保存标记", tw: "儲存標記", ko: "표시 저장", jp: "マークを保存", tr: "İşaretleri kaydet" },
    UiEntry { key: "top_move_primary", en: "Primary move stat", de: "Primäre Anzeige", fr: "Stat principale", ua: "Основний показник", ru: "Осн. показатель", cn: "着法主显示", tw: "著法主顯示", ko: "기본 표시", jp: "主表示", tr: "Birincil gösterge" },
    UiEntry { key: "top_move_secondary", en: "Secondary move stat", de: "Sekundäre Anzeige", fr: "Stat secondaire", ua: "Другорядний показник", ru: "Втор. показатель", cn: "着法副显示", tw: "著法副顯示", ko: "보조 표시", jp: "副表示", tr: "İkincil gösterge" },
    UiEntry { key: "eval_thresholds_hdr", en: "Thresholds (loss / undo / dot / note)", de: "Schwellen (Verlust / Undo / Punkt / Notiz)", fr: "Seuils (perte / annul. / point / note)", ua: "Пороги (втрата / скас. / крапка / прим.)", ru: "Пороги (потери / отмена / точка / комм.)", cn: "评价阈值（损失目数 / 撤销次数 / 点 / 评语）", tw: "評價閾值（損失目數 / 悔棋次數 / 點 / 評語）", ko: "평가 임계값 (손실 / 무르기 / 점 / 평)", jp: "評価閾値 (損失 / 待った / 点 / 講評)", tr: "Eşikler (kayıp / geri / nokta / not)" },
    UiEntry { key: "dot_short", en: "Dot", de: "Pkt", fr: "Pt", ua: "Т", ru: "Т", cn: "点", tw: "點", ko: "점", jp: "点", tr: "N" },
    UiEntry { key: "feedback_short", en: "Note", de: "Txt", fr: "Txt", ua: "К", ru: "К", cn: "评", tw: "評", ko: "평", jp: "評", tr: "K" },
    UiEntry { key: "tier", en: "T", de: "S", fr: "N", ua: "Р", ru: "У", cn: "档", tw: "檔", ko: "단", jp: "段", tr: "K" },
    UiEntry { key: "teach_short", en: "Teach", de: "Lehre", fr: "Cours", ua: "Навч.", ru: "Учеб.", cn: "教学", tw: "教學", ko: "지도", jp: "指導", tr: "Öğret" },
    UiEntry { key: "starting_hint", en: "Starting engine (first run may tune GPU)", de: "Engine startet (erster Start kann GPU abstimmen)", fr: "Démarrage du moteur (réglage GPU possible)", ua: "Запуск рушія (перше налаштування GPU)", ru: "Запуск движка (первая настройка GPU)", cn: "引擎启动中（首次可能需要 GPU 调优）", tw: "引擎啟動中（首次可能需要 GPU 調校）", ko: "엔진 시작 중 (첫 실행 시 GPU 튜닝)", jp: "エンジン起動中（初回はGPU調整あり）", tr: "Motor başlatılıyor (ilk GPU ayarı)" },
    UiEntry { key: "engine_stopped_long", en: "Engine stopped", de: "Engine gestoppt", fr: "Moteur arrêté", ua: "Рушій зупинено", ru: "Движок остановлен", cn: "引擎未启动", tw: "引擎未啟動", ko: "엔진 중지됨", jp: "エンジン未起動", tr: "Motor durduruldu" },
    UiEntry { key: "visits_per_sec", en: "v/s", de: "v/s", fr: "v/s", ua: "в/с", ru: "п/с", cn: "次/秒", tw: "次/秒", ko: "v/s", jp: "v/s", tr: "z/sn" },
    UiEntry { key: "total_visits", en: "Visits", de: "Visits", fr: "Visites", ua: "Візити", ru: "Посещения", cn: "总计算量", tw: "總計算量", ko: "총 탐색", jp: "総探索数", tr: "Toplam ziyaret" },
    UiEntry { key: "sgf_open_title", en: "Open SGF", de: "SGF öffnen", fr: "Ouvrir SGF", ua: "Відкрити SGF", ru: "Открыть SGF", cn: "打开 SGF 棋谱", tw: "開啟 SGF 棋譜", ko: "SGF 열기", jp: "SGF を開く", tr: "SGF aç" },
    UiEntry { key: "sgf_save_title", en: "Save SGF", de: "SGF speichern", fr: "Enregistrer SGF", ua: "Зберегти SGF", ru: "Сохранить SGF", cn: "保存 SGF 棋谱", tw: "儲存 SGF 棋譜", ko: "SGF 저장", jp: "SGF を保存", tr: "SGF kaydet" },
];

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
    fn ui_extra_resolves_non_empty_in_all_locales() {
        for entry in UI_EXTRA {
            for lang in Lang::ALL {
                let raw = entry.get(lang);
                assert!(
                    !raw.is_empty(),
                    "missing ui_extra {}/{}",
                    lang.code(),
                    entry.key
                );
                assert_eq!(tr_ui(lang, entry.key), raw);
            }
        }
    }
}
