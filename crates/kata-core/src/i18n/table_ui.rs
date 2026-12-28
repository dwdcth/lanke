//! UI message table part 2 (dialogs, settings, errors, downloads).

pub(super) static MESSAGES_UI: &[(&str, &str, &str)] = &[
    // -- AI parameter labels
    ("ai/param/automatic", "Automatic", "自动计算让子优势"),
    ("ai/param/pda", "Playout doubling (PDA)", "让子优势 (PDA)"),
    ("ai/param/target_score", "Target score", "目标胜目"),
    ("ai/param/strength", "Strength", "棋力强度"),
    ("ai/param/opening_moves", "Opening moves", "布局随机手数"),
    ("ai/param/max_points_lost", "Max points lost", "最大允许损目"),
    ("ai/param/min_visits", "Min visits", "最小计算量"),
    ("ai/param/settled_weight", "Settled weight", "己方定型权重"),
    ("ai/param/opponent_fac", "Opponent factor", "对方定型系数"),
    ("ai/param/attach_penalty", "Attach penalty", "避免碰棋惩罚"),
    ("ai/param/tenuki_penalty", "Tenuki penalty", "避免脱先惩罚"),
    ("ai/param/weaken_fac", "Weaken factor", "降力系数"),
    ("ai/param/pick_override", "Pick override", "高直觉保底阈值"),
    (
        "ai/param/pick_override_two",
        "Pick override 2",
        "次高直觉保底阈值",
    ),
    ("ai/param/lower_bound", "Lower bound", "直觉概率下限"),
    ("ai/param/pick_n", "Pick N", "随机抽样数"),
    ("ai/param/pick_frac", "Pick fraction", "随机抽样比例"),
    ("ai/param/endgame", "Endgame", "官子停用比例"),
    ("ai/param/stddev", "Stddev", "局部范围标准差"),
    ("ai/param/threshold", "Line threshold", "路数分界线"),
    ("ai/param/line_weight", "Line weight", "边路惩罚权重"),
    ("ai/param/kyu_rank", "Rank", "目标段级位"),
    ("ai/param/human_kyu_rank", "Human rank", "模仿段级位"),
    ("ai/param/modern_style", "Modern style", "现代 AI 布局风格"),
    ("ai/param/pro_year", "Pro year", "职业棋谱年份"),
    // -- AI settings dialog
    ("ai settings", "Advanced AI Settings", "高级AI设置"),
    ("Select AI", "Select AI strategy to configure", "选择AI设置"),
    ("update ai settings", "Update AI Settings", "保存AI设置"),
    // -- misc messages
    (
        "sgf written",
        "SGF with analysis written to {file_name}",
        "带分析的SGF文件保存到 {file_name}",
    ),
    (
        "Copied SGF to clipboard.",
        "Copied SGF to clipboard.",
        "复制SGF到剪贴板",
    ),
    (
        "Failed to import from clipboard",
        "Failed to import game from clipboard: {error}\nClipboard contents: {contents}...",
        "从剪贴板导入对局失败: {error}\n剪贴板内容: {contents}...",
    ),
    (
        "Failed to load SGF",
        "Failed to load SGF: {error}",
        "加载SGF失败. 错误类型: {error}",
    ),
    (
        "Kata exe not found",
        "KataGo binary {exe} does not exist, please check general settings.",
        "KataGo 程序 {exe} 不存在，请检查通用设置。",
    ),
    (
        "Kata exe not found in path",
        "KataGo binary '{exe}' not found in your PATH, check your environment variables or use the full path in general settings instead. If on MacOS, see the manual on how to use brew to install katago first",
        "在 PATH 中找不到 KataGo 程序 '{exe}'，请检查环境变量，或在通用设置中改用完整路径。如果使用 MacOS，请先参考帮助手册用 brew 安装 katago",
    ),
    (
        "Kata model not found",
        "KataGo model {model} does not exist, please check general settings.",
        "KataGo 模型 {model} 不存在，请检查通用设置。",
    ),
    (
        "Kata config not found",
        "KataGo config file {config} does not exist, please check general settings.",
        "KataGo 设置文件 {config} 不存在，请检查通用设置。",
    ),
    (
        "Starting Kata failed",
        "Starting KataGo with command '{command}' failed with error {error}.",
        "用'{command}'命令启动katago出错 {error}. 请确认引擎设置里'katago'的值指向了 正确的KataGo运行文件.",
    ),
    (
        "Engine died unexpectedly",
        "Engine died unexpectedly without sending output: {error}",
        "引擎意外退出且没有任何输出: {error}",
    ),
    (
        "Engine missing DLL",
        "Failed to start KataGo due to missing DLL. Check the requirements in the KataGo documentation, or try running the binary by itself for details. ",
        "启动katago失败因缺失dll文件. 请检查运行要求, 或尝试让exe文件自行运行并检查细节. ",
    ),
    (
        "engine recovery",
        "Help with KataGo setup",
        "KataGo设定指南",
    ),
    (
        "engine died popup opening message",
        "The KataGo Engine failed to start, or crashed.\n\nThe error was: [color=#CC2222]{error_message}[/color]\n\nThe error code was: [color=#CC2222]{code}[/color].",
        "KataGo引擎启动失败或崩溃。\n\n错误：[color=#CC2222]{error_message}[/color]\n\n错误代码：[color=#CC2222]{code}[/color]。",
    ),
    (
        "remote engine disconnected popup opening message",
        "The connection to the remote KataGo engine was lost and could not be re-established automatically.\n\nThe error was: [color=#CC2222]{error_message}[/color]\n\nThe error code was: [color=#CC2222]{code}[/color].",
        "与远程 KataGo 引擎的连接已断开，且无法自动重新建立。\n\n错误为：[color=#CC2222]{error_message}[/color]\n\n错误代码为：[color=#CC2222]{code}[/color]。",
    ),
    ("engine recovery: retry", "Retry", "重试"),
    (
        "Remote KataGo URL is empty",
        "Remote KataGo URL is empty",
        "远程 KataGo 地址为空",
    ),
    (
        "Remote KataGo URL must start with ws:// or wss://",
        "Remote KataGo URL must start with ws:// or wss://",
        "远程 KataGo 地址必须以 ws:// 或 wss:// 开头",
    ),
    (
        "Connecting to remote KataGo failed",
        "Connecting to remote KataGo at {url} failed: {error}",
        "连接远程 KataGo {url} 失败：{error}",
    ),
    (
        "Remote KataGo engine disconnected",
        "Remote KataGo engine disconnected: {error}",
        "远程 KataGo 引擎已断开连接：{error}",
    ),
    ("link_here", "click here", "点击此处"),
    // -- move tree editing
    ("Delete Node", "Delete Node", "删除节点"),
    ("Toggle Collapse Branch", "Expand/Collapse", "展开/折叠"),
    ("Make Main Branch", "Make Main Branch", "设为实战变化"),
    ("Prune Branch", "Prune Branch", "删除其他分支"),
    // -- themes & top move stats
    ("theme", "Colour Theme", "颜色主题"),
    ("theme:normal", "Default Theme", "默认主题"),
    (
        "theme:red-green-colourblind",
        "Red-Green Colourblind",
        "红绿色盲友好",
    ),
    ("stats on top move", "Stats on top moves", "最佳选点统计"),
    ("top_move_delta_score", "Change in score", "目差变化"),
    ("top_move_score", "Score", "目差"),
    ("top_move_delta_winrate", "Change in win rate", "胜率波动"),
    ("top_move_winrate", "Win rate", "胜率"),
    ("top_move_visits", "Visits", "计算深度"),
    ("top_move_nothing", "(nothing)", "(无)"),
    (
        "show stats if",
        "Show stats if more than ... visits",
        "计算深度...以上时显示",
    ),
    // -- tsumego
    ("tsumego:walldistance", "Distance of wall", "边界距离"),
    ("tsumego:ko", "Ko allowed?", "允许打劫？"),
    // -- sgf io
    ("load sgf title", "Load SGF File to Analyze", "加载SGF文件"),
    ("Load File", "Load File", "载入"),
    ("Save File", "Save File", "保存"),
    ("save sgf title", "Save SGF File", "保存SGF"),
    ("load sgf fast analysis", "Use fast analysis", "快速分析"),
    ("load sgf rewind", "Rewind to start", "回到第一步"),
    // -- models / downloads
    ("download models button", "Download Models", "下载模型"),
    (
        "download katago button",
        "Download KataGo versions",
        "下载KataGo 版本",
    ),
    (
        "models available",
        "{num} available model(s) found",
        "找到{num} 个可用模型",
    ),
    (
        "katago binaries available",
        "{num} available katago versions found",
        "{num} 个exe文件可用",
    ),
    (
        "default katago option",
        "Detect platform and use provided OpenCL KataGo binary",
        "检测平台并使用所提供的exe文件",
    ),
    (
        "All models downloaded",
        "All available models already downloaded",
        "所有可用模型均已下载",
    ),
    (
        "All binaries downloaded",
        "All available binaries already downloaded",
        "所有可用的exe文件已下载",
    ),
    // -- reanalysis
    (
        "reanalyze max visits",
        "Number of visits per move",
        "每步棋计算深度",
    ),
    (
        "reanalyze mistakes only",
        "Limit analysis to mistakes only",
        "仅分析失误",
    ),
    // -- human model messages
    (
        "human model required",
        "Human-like and Professional play need the Human SL model. Set it up or choose another AI.",
        "人类风格和职业棋手模式需要 Human SL 模型。请设置模型或选择其他 AI。",
    ),
    (
        "human model no policy",
        "KataGo did not return a human policy. Check the Human SL model on the selected engine or choose another AI.",
        "KataGo 未返回人类策略。请检查所选引擎的 Human SL 模型，或选择其他 AI。",
    ),
    (
        "human model prompt",
        "Human-like play needs the Human SL model. Open engine settings to download it, then save the settings?",
        "人类风格对弈需要 Human SL 模型。要打开引擎设置下载模型并保存设置吗？",
    ),
    ("human model cancel", "Cancel", "取消"),
    ("human model open settings", "Open settings", "打开设置"),
    // -- misc
    (
        "ai-ponder",
        "This simply indicates the Engine status, going from green (idle) to orange (processing queries). It turns red when the engine has crashed or fails to start.",
        "AI引擎状态指示，从空闲（绿色）变为处理中（橙色）。红色表明引擎崩溃或无法启动。",
    ),
    (
        "gui-locked",
        "Action {action} not allowed in distributed self-play training mode. Restart KaTrain to exit this mode.",
        "在分布式自我对弈训练模式中，不允许{action}操作。重新启动KaTrain以退出此模式。",
    ),
];
