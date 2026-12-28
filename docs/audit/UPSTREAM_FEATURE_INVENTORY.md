# 原版 KaTrain 全量功能清单（UPSTREAM_FEATURE_INVENTORY）

> **Wave 1–3 收口说明（2026-12-28）**：本清单定义上游 KaTrain 304 项原版功能 ID（`M1~M10`）。Wave 1–3 已闭合原初审中绝大部分 🔴 缺失与 🟡 差异项（含 Contribute 分布式训练、摆局/编辑对局、编码与多格式棋谱、剪枝与 shortcut 删除、主题/叠加层/曲线图/快捷键与 3 路深审 8 P0 + 24 P1 修复），并将默认规则调整为**中国规则（第 1 位，`7.5` 目，保留全部国际规则）**、中/繁界面统一传统中国围棋术语。详细收口汇总与极少数保留差异见 [FEATURE_GAP_LIST.md](file:///mnt/s790/project/kata_rs/docs/audit/FEATURE_GAP_LIST.md) 顶部。下方总览表保留 `211e6ba` 初审基线统计供溯源对比。

- **初审时间**：2026-12-28
- **上游基线**：`.ref/katrain` @ `c1dbd286c68737621d3b325fb07dd3bb5dc8d372`（2026-12-17 "Make Apple Silicon KataGo portable"，KaTrain v1.21.0 系）
- **初审对比对象**：本仓库 Rust 复刻 HEAD `211e6ba`（Wave 1–3 收口前）
- **方法**：4 个并行只读子代理逐行阅读上游 Python/Kivy 源码与本仓库 Rust 源码；每项功能附上游精确 `文件:行号`（均实读取证）。
- **说明**：上游 SGF 解析/序列化基座为外部依赖 **pysgf 1.1.0**（uv.lock 声明，本机无源码副本），涉及其内部行为的条目已标注"待核实"。
- **状态口径**：✅=行为语义与默认参数均对齐且实际接通；🟡=部分实现或行为差异；🔴=缺失。差异明细见 `FEATURE_GAP_LIST.md`。

## 初审基线总览统计（`211e6ba`，Wave 1–3 前）

| 模块 | 名称 | 原版功能点数 | ✅ 对齐 | 🟡 部分/差异 | 🔴 缺失 |
|---|---|---:|---:|---:|---:|
| M1 | 核心棋规与对局（含死活题外框） | 23 | 19 | 4 | 0 |
| M2 | 棋谱树与编辑 | 20 | 15 | 2 | 3 |
| M3 | SGF 解析与序列化 | 16 | 11 | 3 | 2 |
| M4 | 配置与国际化 | 22 | 13 | 7 | 2 |
| M5 | 引擎与下载/远程/分布式 | 57 | 32 | 17 | 8 |
| M6 | AI 策略与棋力估算 | 22 | 19 | 3 | 0 |
| M7 | 分析动作与教学/报告 | 20 | 12 | 7 | 1 |
| M8 | 棋盘渲染与交互 | 43 | 30 | 7 | 6 |
| M9 | 菜单/面板/弹窗/快捷键 | 52 | 24 | 11 | 17 |
| M10 | 音效/主题/组件/系统集成 | 29 | 13 | 8 | 8 |
| **合计** | | **304** | **188** | **69** | **47** |

（自洽校验：188 + 69 + 47 = 304 ✓；占比 ✅61.8% / 🟡22.7% / 🔴15.5%）

---

## M1 核心棋规与对局（含死活题外框）

| ID | 功能名称 | 简述 | 上游位置 |
|---|---|---|---|
| M1-01 | 落子合法性 | 占位/越界检查，异常回滚 | game.py:162-163,210-219 |
| M1-02 | 棋块合并与提子 | 链合并、气尽提子、俘虏计数 | game.py:165-189 |
| M1-03 | 劫判定 | 简单劫（上一步单子被提处再提单子），snapback 例外 | game.py:156-157,187-188 |
| M1-04 | pass 语义 | pass 清劫标记；双 pass 判终局 | game.py:159-160,311-312 |
| M1-05 | 自杀手 | 单子自杀一律禁；多子自杀 tromp-taylor/new zealand/自定义 suicide=true 时合法并自移 | game.py:191-205 |
| M1-06 | 规则集映射 | jp/cn/ko/aga/tt/nz/stone_scoring + JSON 自定义，缺省 japanese | engine.py:48-75 |
| M1-07 | 贴目 komi | root KM 读取、默认 6.5、随查询发给 KataGo | game.py:294-296；engine.py:515 |
| M1-08 | 让子 | 标准星位（含 >9 手方阵）、白先推断、HA 属性 | game.py:102-104（摆点在 pysgf，待核实行号） |
| M1-09 | Fox SGF 兼容 | HA≥2 无 AB 时补摆星位；foxwq/txwq komi 修正 | game.py:79-85；komi 修正位于 pysgf（待核实） |
| M1-10 | AE 清子 | 清点后存活子从空盘重放 | game.py:136-141 |
| M1-11 | 日式点目 manual_score | 双 ownership 均值、死子双计、俘虏、komi、unknown/dame 上限 | game.py:326-375 |
| M1-12 | 终局结果 | end_state 优先，双 pass 走 manual_score 或 i18n 文案 | game.py:307-312 |
| M1-13 | 认输 | end_state="X+R"（胜者=上一手方） | __main__.py:429-430 |
| M1-14 | 落子音效 | 提子/普通落子区分播放；mistake 音上游默认空集 | __main__.py:456-463,580-584；theme.py:81 |
| M1-15 | 教学自动撤销 | 阈值分级 num_undo_prompts、概率 undo（undo_threshold 随机数） | game.py:790-815；game_node.py:50 |
| M1-16 | ROI 感兴趣区域 | 归一化，全盘/单点视为无 ROI | game.py:567-576 |
| M1-17 | 新对局根属性 | GM/FF/DT/SZ/KM/RU | game.py:47,87-95 |
| M1-18 | 缺 RU 继承配置 | 载入 SGF 无 RU 时继承用户配置规则 | game.py:106-107 |
| M1-19 | 玩家信息模型 | human/ai、teach、strategy、periods_used | base_katrain.py:24-54 |
| M1-20 | tsumego_frame 纯算法 | 边框/外盘填充/标准位翻转，整体移植 | tsumego_frame.py:33-96,143-291 |
| M1-21 | 攻防与起手推断 | guess_black_to_attack、snap 贴边、flip/swap 标准化 | tsumego_frame.py:69-85,122-136 |
| M1-22 | 劫威胁模式 | offense/defense 两 pattern，xor 决定，重叠即放弃 | tsumego_frame.py:184-221 |
| M1-23 | tsumego 游戏集成 | AB/AW 插入当前树、analysis region 转换、margin/ko 参数（默认 margin=4） | tsumego_frame.py:15-30；popups.kv:1064-1095 |

## M2 棋谱树与编辑

| ID | 功能名称 | 简述 | 上游位置 |
|---|---|---|---|
| M2-01 | 树结构与导航 API | nodes_in_tree/nodes_from_root/depth/parent-children | game.py:119-177（基座 pysgf） |
| M2-02 | next_player 推断 | root PL > 首子颜色 > 仅 AB→白 > 黑 | pysgf（Rust 侧注释引证），engine.py:526 消费 |
| M2-03 | ordered_children | auto_undo 三态排序（未撤销主线优先） | game_node.py:179-183 |
| M2-04 | play 复用分支 | 同着法子节点复用，否则新建 | game.py:208-222 |
| M2-05 | undo/redo | 沿 shortcut 跳折叠段 | game.py:237-292 |
| M2-06 | undo 到分支点/主线 | "branch"/"main-branch" 两种模式 | game.py:242-247,264-269 |
| M2-07 | 错误导航 stop_on_mistake | 按 points_lost 阈值跳错误点（跳过 AI 着） | game.py:248-256,282-290；__main__.py:425-427 |
| M2-08 | 插入模式 | 进入锚定首子；退出把主线尾段复制到当前线 | game.py:499-546 |
| M2-09 | 插入模式 undo=删除 | 教学插入下 undo 删除新插节点 | game.py:476-485 |
| M2-10 | 折叠 shortcut | add/remove、KTSF/KTSID 序列化与载入恢复 | game_node.py:57-70；game.py:112-117,163-170 |
| M2-11 | 设为主线 | 逐级把选中路径换到 children[0] | movetree.py:98-107 |
| M2-12 | 删除节点/分支 | 普通删子树；shortcut 目标则删 via 分支 | movetree.py:73-86 |
| M2-13 | prune_branch 剪枝 | 只保留通向选中节点的路径 | movetree.py:88-96 |
| M2-14 | switch_branch | 同列（同深度）兄弟分支切换 | movetree.py:121-132 |
| M2-15 | toggle collapse | 有 shortcut 则展开，否则折到分支点 | movetree.py:109-119 |
| M2-16 | note 注释存取 | C 属性剥离自动注释后存为可编辑 note | game_node.py:94-105 |
| M2-17 | sync_branch | 从根按着法列表快速建线（contribute 用） | game.py:225-230（调用方 contribute_engine.py:285） |
| M2-18 | selfplay 到终局 | 依次取候选首着直至 pass | game.py:694-788（基础路径 763-767） |
| M2-19 | selfplay 摆谱 setup game | 目标黑优势 target_b_advantage 加权选点、status 提示 | game.py:723-779；popups.py:399 |
| M2-20 | 插入模式导航阻止 | 插入中禁止 set_current_node/redo，状态提示 | game.py:470-474,494-497 |

## M3 SGF 解析与序列化

| ID | 功能名称 | 简述 | 上游位置 |
|---|---|---|---|
| M3-01 | FF4 解析器 | 转义（`\]`/`\\`）、嵌套变体、多值属性、ident 小写归一、尾分号容错 | pysgf SGFPROP_PAT（KaTrainSGF.parse_sgf/parse_file，__main__.py:589,675） |
| M3-02 | 压缩坐标 | `aa:cc` 展开并去重 | pysgf _expanded_placements（待核实行号） |
| M3-03 | 旧式坐标 | tt=pass（≤19 路）、a-z/A-Z、矩形 SZ | pysgf Move.from_sgf |
| M3-04 | KT[] 分析数据 | gzip+base64+f16 打包 ownership/policy/主 JSON、KTV 版本检查、剥离 per-move ownership | game_node.py:25-36,72-92,122-126 |
| M3-05 | C 注释拦截 | 分隔符拆分、内部标记剥离、存为 note | game_node.py:94-105 |
| M3-06 | 序列化 | 变体括号、值转义、C 重组、note 置顶 | game_node.py:112-177 |
| M3-07 | 保存标记与根注释 | save_marks 写 MA/SQ；根注释含 start message 重复 quirk | game_node.py:138-162 |
| M3-08 | 根属性 | CA/AP/KTV 写出；KM/RU/SZ/GM/FF/HA 保持 | game_node.py:160-162；game.py:47 |
| M3-09 | 文件编码检测 | parse_file 按检测编码解码（pysgf 依赖 chardet） | pysgf（uv.lock: chardet 依赖） |
| M3-10 | 剪贴板导入导出 | Ctrl-C 全谱、Ctrl-V 导入（含 URL 抓取） | __main__.py:657-683,816-819 |
| M3-11 | 根玩家属性回写 | PB/PW（AI 带类型标记）、BR/WR=rank_label(calculated_rank)、RE（含"+"校验） | game.py:383-400 |
| M3-12 | 文件名生成 | "KaTrain_B vs W \<日期\>.sgf" | game.py:402-408 |
| M3-13 | tsumego/让子 SGF 属性 | PL/AB/AW/AE 解析与初始玩家 | pysgf + tsumego_frame.py:23 |
| M3-14 | 多根 SGF | 取第一棵树 | pysgf |
| M3-15 | KT 懒加载+补分析 | 载入后逐节点 load_analysis，失败/缺失则重新分析 | game.py:463-468；__main__.py:594-596 |
| M3-16 | 玩家名/段位恢复 | 载入后 PB/PW/BR/WR → players_info.sgf_rank | __main__.py:399-405 |

## M4 配置与国际化（含 base_katrain/constants/utils）

| ID | 功能名称 | 简述 | 上游位置 |
|---|---|---|---|
| M4-01 | config 解析框架 | 分 section 读写、未知键路径 | base_katrain.py:148-166 |
| M4-02 | engine section 12 键 | backend/katago/altcommand/remote_url/model/humanlike_model/config/max_visits/fast_visits/max_time/wide_root_noise/_enable_ownership | config.json:2-15 |
| M4-03 | general section 9 键 | sgf_load/sgf_save/anim_pv_time/anim_pv_moves/debug_level/lang/version/load_fast_analysis/load_sgf_rewind | config.json:27-37 |
| M4-04 | timer section 5 键 | byo_length/byo_periods/minimal_use/main_time/sound | config.json:38-44 |
| M4-05 | game section 7 键 | size/komi/handicap/rules/clear_cache/setup_move/setup_advantage | config.json:45-53 |
| M4-06 | trainer section 17 键 | theme/num_undo_prompts/eval_thresholds/save_feedback/show_dots/extra_precision/save_analysis/save_marks/low_visits/eval_on_show_last/show_move_numbers/top_moves_show(_secondary)/eval_show_ai/lock_ai | config.json:54-98 |
| M4-07 | ai section 默认值 | 16 策略默认参数 | config.json:99-173 |
| M4-08 | ui_state | restoresize/size/play+analyze 的 analysis_controls 与 panels | config.json:174-245 |
| M4-09 | 配置版本门槛 | CONFIG_MIN_VERSION=1.20.0，过期备份+重置 | constants.py:4；base_katrain.py:57-61,118-134 |
| M4-10 | 命令行指定 config | argv[1] 以 config.json 结尾则用之 | base_katrain.py:94-96 |
| M4-11 | 用户配置文件 | ~/.katrain/config.json 创建/逐 section 保存 | base_katrain.py:65,104-156 |
| M4-12 | 语言机制 | switch_lang、gettext 查找、en 回退 | lang.py:48-72,75 |
| M4-13 | 占位符/复数格式化 | python format specs（.1f/.2%…）、gettext 复数 | lang.py:21-22 + .po（无 msgid_plural） |
| M4-14 | 10 语言 .po | en/de/fr/ua/ru/cn/tw/ko/jp/tr（es 存在但菜单禁用） | gui.kv:1059-1088（es 于 1069-1071 被注释） |
| M4-15 | rank_label | ≥0.5 段、否则级；None→"??k" | lang.py:79-87 |
| M4-16 | 语言切换实时生效 | observers/callbacks 重绑 widget | lang.py:27-46,60-72 |
| M4-17 | 每语言字体 | jp→NotoSansJP 等 | lang.py:14,53 |
| M4-18 | 常量表 | PRIORITY/STATUS/玩家类型/AI 常量/标记常量/REPORT_DT | constants.py:17-30,22-139,254-280 |
| M4-19 | 分级日志 | OUTPUT_ERROR..EXTRA_DEBUG | constants.py:9-13；base_katrain.py:87-91 |
| M4-20 | utils 工具函数 | var_to_grid/evaluation_class/pack/unpack floats/format_visits/weighted_selection | utils.py:13-27,57-95 |
| M4-21 | 事件/消息机制 | message_queue+game_id 守卫+Clock 调度 | __main__.py:367-377 |
| M4-22 | json_truncate_arrays | 调试日志数组截断 | utils.py:79-89 |

## M5 引擎与下载/远程/分布式

| ID | 功能名称 | 简述 | 上游位置 |
|---|---|---|---|
| M5-01 | 引擎后端解析 | `backend` 显式 local/remote/custom，空则回退 remote_url→altcommand→local | engine.py:27-44 |
| M5-02 | engine 配置键与默认值 | katago/altcommand/remote_url/model/humanlike_model/config/max_visits=500/fast_visits=25/max_time=8.0/wide_root_noise=0.04/_enable_ownership；allow_recovery 默认 True | config.json:2-15；engine.py:122,474-479,509-512 |
| M5-03 | KataGo 可执行探测 | 显式路径校验；裸名搜 PATH+/opt/homebrew/bin；win/linux/osx 各有捆绑默认名；`katrain/` 前缀包资源解析 | engine.py:83-107 |
| M5-04 | 本地命令行构造 | argv 直传：`exe analysis -model M [-human-model H] -config C -override-config homeDataDir=~/.katrain`；human 模型存在才加且置 human_model_configured，缺失记 ERROR；默认 model/config 为包内捆绑路径 | engine.py:137-165 |
| M5-05 | custom 后端 altcommand | shell=True 执行用户自定义命令 | engine.py:137-139,187 |
| M5-06 | Windows 隐藏控制台窗口 | STARTUPINFO+STARTF_USESHOWWINDOW | engine.py:177-181 |
| M5-07 | writer 线程/写队列 | 独立线程 flush stdin；世代不符丢弃；自动分配 `QUERY:n` id；阻塞写在锁外 | engine.py:391-438,440-443 |
| M5-08 | 分析读取线程 | 逐行 JSON；id 匹配；error/warning/terminateId/isDuringSearch/noResults 分支；callback+update_state | engine.py:321-389 |
| M5-09 | stderr 线程 | 转发 OUTPUT_KATAGO_STDERR；`Uncaught exception`/`what()` → KATAGO-INTERNAL-ERROR 报错退出 | engine.py:299-318,335-338 |
| M5-10 | 崩溃检测 check_alive | 0xC0000135=缺 DLL 专用文案；exit 1=故意退出不弹窗；其余 died unexpectedly | engine.py:246-263 |
| M5-11 | shutdown/进程清理 | terminate 进程+join 三线程；窗口关闭 shutdown(finish=None) | engine.py:275-289；__main__.py:974-984 |
| M5-12 | restart | 世代+1→drain→清 queries→shutdown(finish=False)→start | engine.py:238-244 |
| M5-13 | stderr 状态提示 | "starting"→启动中、`Tuning` 前缀→GPU 调优提示、"ready"→就绪，写状态栏 | __main__.py:153-171 |
| M5-14 | 分析查询字段全集 | rules/priority/analyzeTurns/maxVisits/komi/boardX/YSize/includeOwnership/includeMovesOwnership/includePolicy/initialStones/initialPlayer/moves/overrideSettings(+reportDuringSearchEvery/avoidMoves) | engine.py:445-536 |
| M5-15 | 规则映射 | JSON dict 直传；abbr 全名映射 7 种；未知回退 japanese | engine.py:48-75 |
| M5-16 | visits 选择 | 显式 > max_visits > (analyze_fast 且有 fast_visits 时) fast_visits | engine.py:476-479 |
| M5-17 | ownership 门控 | `_enable_ownership` 且无 next_move 才请求 ownership/movesOwnership | engine.py:473-474,522-523 |
| M5-18 | find_alternatives avoidMoves | 避开已分析候选着法 untilDepth=1 | engine.py:483-490 |
| M5-19 | ROI avoidMoves | 界外所有点、双玩家各一条 untilDepth=1 | engine.py:491-505 |
| M5-20 | overrideSettings 合并 | 强制 reportAnalysisWinratesAs=BLACK + wideRootNoise + (time_limit 时) maxTime，再叠 extra_settings（antiMirror/humanSLProfile/PDA 等由 ai.py 注入） | engine.py:129,509-512,528；ai.py:457,1591-1595 |
| M5-21 | AE(clear_placements) 路径跳过 | 路径含 AE 则静默跳过分析（debug 日志） | engine.py:466-469 |
| M5-22 | reportDuringSearchEvery | 常规分析默认 REPORT_DT=1s；game 重析 None；ponder 0.25s | constants.py:276-277；game_node.py:197；game.py:632 |
| M5-23 | ponder 语义 | `_kt_continuous` 键；差异比较忽略 id/maxVisits/reportDuringSearchEvery；maxVisits=10M；stop_pondering 保留后续结果 | engine.py:116,222-227,409-424 |
| M5-24 | terminate 协议 | `{action:terminate,terminateId}`（自动补 id）；terminate 应答仅 debug；未知 id 丢弃 | engine.py:229-236,365-366,350-354 |
| M5-25 | 优先级体系 | base_priority 随 on_new_game 递增；PRIORITY 常量组；game 重析用字面量 -1_000_000 | engine.py:127,207-214；constants.py:24-30；game.py:632 |
| M5-26 | 查询 id 计数 | `QUERY:{n}` 全局计数器（含 terminate 消息） | engine.py:123,406-407 |
| M5-27 | analysis_visits_requested 记录 | 按实际请求 visits 取 max 记入节点（Extra 追加基线） | engine.py:536 |
| M5-28 | on_new_game | base_priority+generation 递增、drain 写队列、terminate 全部、清 ponder/queries | engine.py:207-214 |
| M5-29 | is_idle/queries_remaining | 含未写出的写队列 | engine.py:291-297 |
| M5-30 | 远程 URL 校验 | 空 URL / 非 ws(s):// 报错（不弹恢复窗） | remote_engine.py:75-91 |
| M5-31 | WebSocket 连接 | create_connection；wss 用 certifi CA；READ_TIMEOUT 120s | remote_engine.py:37,95-104 |
| M5-32 | 断线后重发未决查询 | sent_payloads 保存；重连成功后重发仍在册查询 | remote_engine.py:49-50,221-241 |
| M5-33 | 重连循环 | 6 次、线性退避 1s..10s、状态提示 attempt n/6、放弃后报 REMOTE-DISCONNECTED | remote_engine.py:40-42,174-219 |
| M5-34 | 远程响应分发 | 帧内多行拆分；warning 转状态栏 STATUS_INFO | remote_engine.py:421-469 |
| M5-35 | close 帧原因解析 | RFC6455 状态码+reason 作为断线错误 | remote_engine.py:404-411 |
| M5-36 | 远程生命周期 | on_new_game 清 payloads；reconnecting 期间 check_alive 返回 True | remote_engine.py:249-252,292-299 |
| M5-37 | KataGo 二进制下载目录 | win/linux 各 OpenCL/EigenAVX2/Eigen v1.19.0 + OpenCL bs50（大棋盘） | popups.py:574-588 |
| M5-38 | 模型下载目录+动态端点 | katagotraining.org newest/strongest API + 固定目录（transformer 3 档/18b 推荐/旧 g170 15/20/30/40b/Human SL），结果存 dist_models | popups.py:554-572,738-754 |
| M5-39 | 下载执行 | .part 临时文件→改名；ProgressLoader 进度+取消；redirected/error 回调；5s 防抖 | popups.py:714-789 |
| M5-40 | zip 解压 | 取唯一 katago* 文件写出+chmod +x；伴随 DLL 一并落盘；删除 zip | popups.py:791-825 |
| M5-41 | 模型/引擎扫描列表 | check_models/check_katas：多目录 glob、描述匹配、Recommended 优先排序、human 过滤、下拉选择 | popups.py:590-712 |
| M5-42 | 下载完成/平台不支持提示 | "All models/binaries downloaded"、"No binaries available for platform" | popups.py:756-757,858-866 |
| M5-43 | human 模型下载后自动选用 | 未配置时自动填 humanlike_model_path | popups.py:724-725 |
| M5-44 | 引擎恢复弹窗 | allow_recovery 门控；engine_type 区分 local/remote 文案；设置链接+ENGINE.md 帮助链接；已开不重复弹 | engine.py:167-170；__main__.py:543-554；popups.py:518-542 |
| M5-45 | 恢复 Retry=restart_engine | 按当前配置重建引擎（remote 重连/local 重生）+ analyze_all_nodes(fast) 重做失败分析 | popups.py:544-550；__main__.py:224-236 |
| M5-46 | 设置变更重启检测 | engine 键变化才重启，数值键（visits/fast_visits/max_time/ownership/wide_root_noise）不重启 | popups.py:885-902 |
| M5-47 | 启动期引擎生命周期 | app start 即 make_engine；命令行 sgf/ngf/gib 文件自动加载 | __main__.py:200-217 |
| M5-48 | contribute 子进程 | `katago contribute -config -base-dir ~/.katrain/katago_contribute -override-config username,password,maxSimultaneousGames,includeOwnership,logGamesAsJson,homeDataDir` | contribute_engine.py:19-88 |
| M5-49 | cacert.pem 配置 | 不在 exe 旁则从包内复制 | contribute_engine.py:57-65 |
| M5-50 | 对局流 JSON 解析 | gameId/棋盘尺寸/initialStones/rules/komi/黑白玩家名/moves/rootInfo.visits/turnNumber；sync_branch+set_analysis+set_current_node | contribute_engine.py:250-304 |
| M5-51 | uploaded sgf 计数 | stdout "uploaded sgf" 计数 | contribute_engine.py:305-306 |
| M5-52 | 观战推进 advance_showing_game | movespeed 节奏、SHOW_RESULT_TIME=5s、GIVE_UP_AFTER=120s、终局 pass、save_sgf、选剩余手数最多的局 | contribute_engine.py:24,90-137 |
| M5-53 | 贡献状态串 | uploaded/in buffer/shown 局数、moves/min、visits/s | contribute_engine.py:142-143 |
| M5-54 | 贡献设置弹窗 | username/password/maxgames/ownership/savesgf 等；空凭证报错不放行 | config.json:16-26；popups.py:905-920 |
| M5-55 | 贡献模式集成 | GUI 锁定白名单消息、玩家设 AI、引擎替换、esc 优雅停止(quit)、P 暂停/恢复(pause/resume)、服务器错误识别 | __main__.py:335-365,405-417,770-776；contribute_engine.py:178-248 |
| M5-56 | 引擎日志落盘 | katrain.log 记录查询/结果/json_truncate_arrays 调试输出 | engine.py:374-378,432；base_katrain.log |
| M5-57 | 扫描非法着错误抑制 | 无 error_callback 且 next_move 且 "Illegal move" 时不记 ERROR | engine.py:361 |

## M6 AI 策略与棋力估算

| ID | 功能名称 | 简述 | 上游位置 |
|---|---|---|---|
| M6-01 | ai:default 默认策略 | 取引擎分析 top1 候选，无候选则 pass | ai.py:362-386 |
| M6-02 | ai:handicap 让子策略 | PDA 附加查询；automatic 时 `min(3,max(-3,-b_adv*3/8))`、MOVE_VALUE=14、仅数黑 AB 子 | ai.py:389-445（公式 400-404） |
| M6-03 | ai:antimirror 反模仿 | `{"antiMirror": true}` 附加查询取 top1，失败回退 default | ai.py:448-496 |
| M6-04 | ai:jigo 争劫/平点 | 取 `\|sign*scoreLead-target_score\|` 最小候选，target_score 默认 0.5 | ai.py:499-549；config.json:106-108 |
| M6-05 | ai:scoreloss 按损目加权 | 权重 `exp(min(200,-c*max(0,pointsLost)))` 加权随机，strength 默认 0.2；top 为 pass 直接 pass | ai.py:552-610；config.json:109-111 |
| M6-06 | ai:simple 占有度策略 | settledness=Σ\|ownership\|(本方为正格子)，score=ptlost+attach_pen+tenuki_pen-settled_w*(own+opp_fac*opp) 升序取第一；过滤 max_points_lost=1.75/min_visits=3/pass>0.75 | ai.py:613-856；config.json:115-122 |
| M6-07 | ai:settle 收官定型 | settledness=本方棋子上 \|ownership\| 之和，其余同 ai:simple | ai.py:859-959（870 行读 `ownership_grid[x][y]`） |
| M6-08 | ai:policy 直觉策略 | 前 opening_moves(22) 手回退 Weighted(0.9/1/0.02)；top5 含 pass 打 top；否则打 policy top1 | ai.py:962-1022；config.json:112-114 |
| M6-09 | ai:p:weighted 策略加权随机 | `pv^(1/weaken_fac)` 加权随机（lower_bound=0.001, weaken_fac=1.25, pick_override=1.0），pass 不采样 | ai.py:1025-1101；config.json:123-127 |
| M6-10 | ai:p:pick 随机子集 | 等权重全格采样 pick_n/pick_frac(5/0.35)，override 双阈值（pick_override 0.95 / pick_override_two 默认 1.0），endgame 关闭，采样后取 policy 最高，pass 概率更高则改打 policy top | ai.py:1104-1339；config.json:128-132 |
| M6-11 | ai:p:rank 段位校准 | 校准公式 n_moves（0.063015/0.7624/…，ai.py:1360-1389）+ 校准 override（0.8*(1-0.5*fill_ratio)、0.85+0.02*(kyu-8)，ai.py:1391-1417）；kyu_rank 默认 4 | ai.py:1342-1420；config.json:163-165 |
| M6-12 | ai:p:local 局部 | 以上一手为中心 stddev² 高斯权重；无上一手回退 Weighted(0.9/1/0.02)；endgame=0.5 | ai.py:1479-1517；config.json:133-139 |
| M6-13 | ai:p:tenuki 脱先 | 1-高斯权重；回退同上；endgame=0.45，stddev=7.5 | ai.py:1520-1558；config.json:140-146 |
| M6-14 | ai:p:influence 取势 | `(1/line_weight)^(距第 threshold 线深度)` 权重，line_weight=10 | ai.py:196-217,1423-1448；config.json:147-154 |
| M6-15 | ai:p:territory 取实地 | `(1/line_weight)^max(0,边距-thr_line)`，line_weight=2 | ai.py:196-217,1451-1476；config.json:155-162 |
| M6-16 | ai:human 人类模型 | humanSLProfile=`{rank\|preaz}_{k}k\|{d}d`，human_kyu_rank=8、modern_style=false；humanPolicy 逐格加权随机；缺模型报 HumanPolicyUnavailable | ai.py:1561-1726；config.json:166-169 |
| M6-17 | ai:pro 棋手年代 | profile=`proyear_{year}`（1914 默认），机制同 ai:human | ai.py:1561-1586；config.json:170-172 |
| M6-18 | 段位估算 ai_rank_estimation | default/handicap/jigo/pro→9；rank/human→1-kyu；weighted/scoreloss 用 1D 表、pick/local/tenuki/territory/influence 用 2D 网格 → elo → interp1d(CALIBRATED_RANK_ELO)→1-kyu；其余查 AI_STRENGTH | ai.py:81-108；constants.py:83-100,142-251 |
| M6-19 | 采样/网格工具 | weighted_selection_without_replacement（key=ln(U)/(w+1e-18)）、policy_ranking、var_to_grid、evaluation_class | utils.py:13-27,92-95；game_node.py:452-459 |
| M6-20 | 参数规范与菜单 | AI_OPTION_VALUES 全部取值表、AI_KEY_PROPERTIES 8 键、AI_STRATEGIES_RECOMMENDED_ORDER（16 项，无 settle）、AI_CONFIG_DEFAULT=ai:p:rank | constants.py:58,102-139,64-81；popups.py:456-515 |
| M6-21 | 人类模型依赖与降级 | 引擎 human_model_configured=False → "human model required"；无 humanPolicy → "human model no policy"，均不落子 | ai.py:242-243,1632-1633,1665-1666 |
| M6-22 | generate_ai_move 包装 | 未知策略回退 ai:default；AnalysisDiscardedException（query_generation 代际）放弃落子；expected_node 竞态保护；ai_thoughts 写入节点 | ai.py:1729-1754,264-269 |

## M7 分析动作与教学/报告

| ID | 功能名称 | 简述 | 上游位置 |
|---|---|---|---|
| M7-01 | analysis:extra 追加分析 | visits=已请求+max_visits，time_limit=False，优先级 100 | game.py:601-611；gui.kv:776-780（A） |
| M7-02 | analysis:equalize 均衡 | 需分析完成；目标 visits=当前 moves 最大 visits；逐 move refine 查询 | game.py:672-692（681-683）；gui.kv:781-785（S） |
| M7-03 | analysis:sweep 扫描 | 有 policy 时 `policy>=0` 全格按 policy 降序，无 policy 时空格；visits=fast_visits(25)，优先级 -10 | game.py:644-671；gui.kv:786-790（D） |
| M7-04 | analysis:alternative 替代着法 | find_alternatives 查询 + 对已知候选以 fast_visits 做 refine（PRIORITY_EQUALIZE） | game.py:676-684；gui.kv:791-795（F） |
| M7-05 | analysis:region 局部分析 | 框选 ROI，退化区域（单点/全盘）拒绝；后续 play 双查询（fast+ROI） | game.py:567-576,560-563；gui.kv:796-800（G） |
| M7-06 | analysis:reset 重置分析 | 终止该点查询→清空→重发 | game.py:487-492；gui.kv:801-805（ctrl-H） |
| M7-07 | analysis:insert 插入模式 | 在分支内插入主线副本，结束时复制+重分析 | game.py:499-546；gui.kv:806-810（I） |
| M7-08 | analysis:playtoend 走到底 | selfplay("end")：每手 fast 分析取 top1（或 policy top），pass 即停，捷径节点 | game.py:694-788（763-767）；gui.kv:811-815（L） |
| M7-09 | analysis:game 整局重分析 | F2 弹窗：visits(默认2500)/仅失误(th=eval_thresholds[-4])/区间(start,end 按深度-1)；priority=-1e6 | game.py:613-642；popups.kv:998-1062 |
| M7-10 | analysis:report 对局报告 | F3：全部/布局(0,0.14)/中盘(0.14,0.4)/收官(0.4,10)；accuracy=100*0.75^wtloss、mean_ptloss、complexity（cap 1，adj_weight 0.05-1）、AI Top1（cands[0]，需 parent 完成）、AI Top5（order==0 或 (order<5 且 ptlost<0.5)，需 parent 完成）、失误分桶 | ai.py:111-173；popups.py:994-1085；popups.kv:1144-1177 |
| M7-11 | analysis:tsumegoframe 死活题框架 | ko/margin(默认4)；以 AB/AW 子节点挂到当前局，切分析模式，设 ROI，分析 | __main__.py:556-578；popups.kv:1064-1095 |
| M7-12 | analysis:continuous 连续分析 + stop | ponder 开/关（space），开启时非 quiet 自动开 hints；stop（escape）终止全部 | __main__.py:185-194,778-779；game.py:582-599；gui.kv:831-840 |
| M7-13 | analysis:aimove 请求 AI 落子 | enter；按 next 玩家策略走子 | __main__.py:424-431,712；gui.kv:836-840 |
| M7-14 | setup position 自弈摆局 | NewGamePopup setupposition 模式：setup_advantage(-150..150,默认20)/setup_move(50..250,默认100)；高斯权重逼近目标分，wideRootNoise=0.03，fast visits≥25 | popups.kv:884-908；popups.py:399；game.py:694-762 |
| M7-15 | 教学自动悔棋 | analyze_undo：按 eval_thresholds 定级→num_undo_prompts（整数=允许兄弟数，小数=概率 undo_threshold，0=不撤）；撤后状态提示 | game.py:790-815；config.json:56-63 |
| M7-16 | 教学/AI 互锁 | teaching_undo 未决（auto_undo is None）时 AI 不落子 | __main__.py:295-312 |
| M7-17 | 失误音效 | 人且 points_lost>thresholds[-4] 播 mistake 音（默认列表为空=静音） | __main__.py:287-294,580-583；theme.py:81 |
| M7-18 | 自动落子 | Play 模式 next 为 AI、无子节点、未终局且分析完成即走子，0.25s 后落子音 | __main__.py:304-312 |
| M7-19 | 分析代际/弃单保护 | 新局/引擎重启 bump query_generation，等待中的策略抛 AnalysisDiscardedException | ai.py:254-269,1741-1743 |
| M7-20 | 每手评价数据语义 | points_lost=sign*(parent_score-score)；parent_realized_points_lost=sign*(score-gp_score)；candidate_moves 附 pointsLost/relativePointsLost/winrateLost 按 (order,pointsLost) 排序；move_policy_stats 政策排名 | game_node.py:390-410,412-450,312-320 |

## M8 棋盘渲染与交互

| ID | 功能名称 | 简述 | 上游位置 |
|---|---|---|---|
| M8-01 | 木纹棋盘背景 | board.png 纹理 + 边框 | badukpan.py:518-532 |
| M8-02 | 网格线 | 黑线纵横 | badukpan.py:534-539 |
| M8-03 | 星位 | 尺寸自适应星位点 | badukpan.py:541-551 |
| M8-04 | 坐标标签+显示切换 | 字母/数字、K 键切换、边距联动 | badukpan.py:553-595, 70-76, 404-411 |
| M8-05 | 棋盘旋转 | 90° 步进、矩形盘换轴 | badukpan.py:1167-1207 |
| M8-06 | 旋转后坐标文本同步 | 各角度字母/数字互换 | badukpan.py:577-595 |
| M8-07 | 无坐标模式收窄边距 | margins 1.5/0.75→0.75/0.75 | badukpan.py:404-411 |
| M8-08 | 棋子贴图渲染 | B/W 石贴图、半透明支持 | badukpan.py:253-258 |
| M8-09 | 最后一手标记 | 对比色 inner 贴图 | badukpan.py:302-309, 668 |
| M8-10 | 手数显示 | 石上 depth 数字（M 切换） | badukpan.py:311-314, 683 |
| M8-11 | 恶手圆点 6 档配色 | EVAL_COLORS 分档染色 | badukpan.py:291-301, 316-320；theme.py:84-101 |
| M8-12 | 圆点实损缩放 | realized/loss 面积比 | badukpan.py:649-657 |
| M8-13 | show_dots 分档开关 | 每档独立显示 | badukpan.py:642-645, 663-667 |
| M8-14 | eval_show_ai / eval_on_show_last | AI 子圆点开关、仅最近 N 手 | badukpan.py:604, 642-663 |
| M8-15 | 领地归属渲染 | 19+2 纹理混合、gamma 1.33 | badukpan.py:793-864 |
| M8-16 | 归属显示模式 | blended/marks/blocks/shaded | theme.py:136-138 |
| M8-17 | 死子标记 | weak/all/none 方块标记 | badukpan.py:259-290；theme.py:139-142 |
| M8-18 | 死子棋子透明化 | STONE_MIN_ALPHA 0.85 | badukpan.py:244-250 |
| M8-19 | 教学 loss grid | 撤销后归属差红染 | badukpan.py:618-631 |
| M8-20 | policy 热图 | 对数分档圆+百分比+最佳环+pass 键指示 | badukpan.py:695-762 |
| M8-21 | 最佳选点气泡 | topmove 贴图+主副指标文字 | badukpan.py:925-1014 |
| M8-22 | 低 visits 小圆点 | <low_visits 且非最佳缩为无字点 | badukpan.py:926-949 |
| M8-23 | 引擎最佳选点高亮环 | TOP_MOVE_BORDER_COLOR 圆环 | badukpan.py:1016-1026 |
| M8-24 | hints 与 policy 互斥 | policy 开时不出候选 | badukpan.py:909-913 |
| M8-25 | 子节点虚线圈预览 | show_children 虚线圆环 | badukpan.py:1028-1062 |
| M8-26 | 子节点 hover→PV 预览 | ghosts 注册 active_pv_moves | badukpan.py:1033-1036, 150-162 |
| M8-27 | PV 悬停动画（时间步进） | anim_pv_time 自动推进 | badukpan.py:1094-1165；__main__.py:64 |
| M8-28 | PV 动画长度上限 | anim_pv_moves 封顶 | badukpan.py:1158-1161 |
| M8-29 | 滚轮步进 PV | scrollup/down 调 index | __main__.py:690-694 |
| M8-30 | 中键整段 PV 落子 | PV 全序列 play 进树 | badukpan.py:124-132 |
| M8-31 | PV pass 手绘于 pass 键旁 | pass 在按钮位置画子 | badukpan.py:1117-1124 |
| M8-32 | hover 幽灵子 | 半透明下一手 | badukpan.py:93-103, 1067-1069 |
| M8-33 | ROI 框选+虚线框 | g 键拖框、RegionBorder | badukpan.py:105-114, 866-880 |
| M8-34 | 插入模式视觉提示 | 棋盘染色 INSERT_TINT | badukpan.py:521-524 |
| M8-35 | 虚着/终局中心徽章 | pass 圆/比分文本、暂停钟 | badukpan.py:1081-1092 |
| M8-36 | 落子+非法提示 | click play、错误状态 | badukpan.py:179-195；__main__.py:475-476 |
| M8-37 | 点击已有子：注释/PV、双击跳转 | 单击载注释+父 PV，双击导航 | badukpan.py:196-219 |
| M8-38 | "move too fast" 教学拦截 | minimal_use 检查 | badukpan.py:186-193 |
| M8-39 | 滚轮导航手数 | 棋盘/控制区滚动 redo/undo | __main__.py:684-699 |
| M8-40 | 键盘导航 | ←→zx/Home/End/↑↓/B/N 等 | theme.py:216-231；__main__.py:788-799 |
| M8-41 | 坐标换算/命中 | _find_closest 网格吸附 | badukpan.py:79-91 |
| M8-42 | 窗口 resize 自适应 | gridpos 重算 | badukpan.py:322-389 |
| M8-43 | SGF 标记 MA/SQ/TR/CR/LB | 节点原始属性绘制 | （game 层读入，badukpan 绘制层通吃） |

## M9 菜单/面板/弹窗/快捷键

| ID | 功能名称 | 简述 | 上游位置 |
|---|---|---|---|
| M9-01 | 顶栏（汉堡+开关+分析钮） | AnalysisControls | gui.kv:843-897 |
| M9-02 | 5 个覆盖层开关 | children/eval/hints/policy/ownership | gui.kv:863-880；theme.py:195-199 |
| M9-03 | 分析下拉菜单 | 13 项（extra~aimove） | gui.kv:773-841 |
| M9-04 | Play/Analyze 切换 | 分段按钮 + Tab | gui.kv:1108-1133；__main__.py:866 |
| M9-05 | 抽屉棋手设置 | 类型/子类型下拉 | gui.kv:922-999；panels.py:32-66 |
| M9-06 | 黑白交换按钮 | 点圆换边 | gui.kv:931-936；panels.py:91-94 |
| M9-07 | 抽屉动作列表+快捷键 | new/save/load/F5-F9 | gui.kv:1008-1053 |
| M9-08 | 10 国语言旗帜 | flag-*.png | gui.kv:1056-1092 |
| M9-09 | 手册/支持链接 | MenuLink webbrowser | gui.kv:1097-1102；__main__.py:960-968 |
| M9-10 | F9 分布式训练菜单+弹窗 | ContributePopup | gui.kv:1048-1052；popups.kv:422-582；popups.py:905-920 |
| M9-11 | 新对局弹窗（规则/贴目/让子/尺寸/棋手） | NewGamePopup | popups.kv:739-918 |
| M9-12 | 新对局三模式 | newgame/setupposition/editgame | popups.py:270-401；popups.kv:745-762 |
| M9-13 | 新对局棋手姓名 | PB/PW 输入 | popups.kv:772-787 |
| M9-14 | 贴目/让子/尺寸快捷钮 | 0.5/6.5/7.5、0/2/9 联动贴目 | popups.kv:804-872 |
| M9-15 | 新对局 clear cache 重启 | restart 复选 | popups.kv:873-883；popups.py:376-379 |
| M9-16 | 计时弹窗 | 主时/读秒长/次数 | popups.kv:687-723 |
| M9-17 | 计时 minimal_use 字段 | 最短用时 | popups.kv:711-716 |
| M9-18 | 教学设置弹窗 | 阈值/撤销数/圆点/反馈逐档 | popups.py:409-449；popups.kv:586-684 |
| M9-19 | 教学 eval 主题选择 | normal/色盲 | popups.py:425；popups.kv:613-618 |
| M9-20 | low_visits/show_move_numbers/extra_precision | 教学杂项 | popups.kv:638-671 |
| M9-21 | AI 设置弹窗 | 动态参数+段位估计+帮助文本 | popups.py:456-515；popups.kv:934-974 |
| M9-22 | 引擎设置 | local/remote/custom+路径+4 参数 | popups.py:869-902；popups.kv:81-418 |
| M9-23 | 模型/KataGo 下载 | MODEL_ENDPOINTS/KATAGOS+进度 | popups.py:553-866 |
| M9-24 | 通用设置其余项 | anim_pv_time/moves、restoresize、debug_level | popups.kv:320-361 |
| M9-25 | 分布式训练弹窗全字段 | 账号/密码/maxgames 等 | popups.kv:422-582 |
| M9-26 | 加载 SGF 弹窗 | fast/rewind+内置浏览器 | popups.kv:1097-1130；popups.py:923-936 |
| M9-27 | 保存 SGF 弹窗 | 建议文件名 | popups.py:938-957；__main__.py:634 |
| M9-28 | 重新分析弹窗 | visits/范围/仅恶手 | popups.kv:998-1062 |
| M9-29 | 死活题框架弹窗 | ko+margin(默认4) | popups.kv:1064-1095 |
| M9-30 | 报告弹窗 | 分段筛选+统计表+分布 | popups.py:994-1085；popups.kv:1144-1189 |
| M9-31 | 引擎恢复弹窗 | 消息+设置/帮助链接+重试 | popups.py:518-550；popups.kv:976-993 |
| M9-32 | 人类模型缺失引导 | 新对局中弹提示可下载 | popups.py:306-359 |
| M9-33 | 弹窗 Enter 提交/F 键互切 | KEY_SUBMIT_POPUP 等 | __main__.py:747-768；theme.py:193 |
| M9-34 | 右侧棋手卡 | 姓名/段位/提子数 | gui.kv:312-354；controlspanel.py:88-97 |
| M9-35 | 棋谱树 | 点击导航+右键菜单+折叠 | movetree.py:22-218, 298-330 |
| M9-36 | 棋谱树 Prune Branch | 剪枝 | movetree.py:88-96；movetree.py(kv):324-330 |
| M9-37 | 双曲线图 | 动态量程+拖动导航+标签 | graph.py:62-193 |
| M9-38 | 点损曲线 | pointloss 第三条线 | graph.py:124-128, 227-231 |
| M9-39 | 统计条 | 胜率/目差/损得三行 | gui.kv:484-502 |
| M9-40 | Info/Info-details/Notes 标签 | 三开页面板 | gui.kv:637-686 |
| M9-41 | 播放/导航条 | pass/失误/首末/±10/±1/AI/旋转 | gui.kv:216-302 |
| M9-42 | 中圈黑白提子数 | CircleWithText | gui.kv:249-260；__main__.py:241-254 |
| M9-43 | 计时器显示+暂停钮 | digital-7 字体+PauseButton | gui.kv:391-446 |
| M9-44 | 引擎状态灯 | 三色+ponder 动画+队列数 | gui.kv:277-302；__main__.py:173-179, 256-263 |
| M9-45 | 状态栏 | 引擎状态/visits/速度 | controlspanel.py:99-179；gui.kv:655-661 |
| M9-46 | 每模式 UI 状态保存 | save/load_ui_state | controlspanel.py:31-63 |
| M9-47 | zen 模式 | `/~/F12 三级隐藏 | theme.py:230；__main__.py:786-787；gui.kv:1156-1168 |
| M9-48 | 计时暂停键 | pause/break/f15 | theme.py:228；__main__.py:784-785 |
| M9-49 | Alt 开关抽屉 | alt 键 | __main__.py:863-864 |
| M9-50 | F2-F10 弹窗快捷键 | 全套 | theme.py:180-187；__main__.py:822-827 |
| M9-51 | Ctrl+N/S/D/L/C/V | 文件与剪贴板 | __main__.py:807-819 |
| M9-52 | Tab 模式切换 | tab 键 | __main__.py:865-866 |

## M10 音效/主题/组件/系统集成

| ID | 功能名称 | 简述 | 上游位置 |
|---|---|---|---|
| M10-01 | 落子音（5 种随机） | stone1-5.wav 随机 | sound.py:58-73；__main__.py:462-463 |
| M10-02 | 提子音 | capturing.wav | __main__.py:470-471 |
| M10-03 | 读秒蜂鸣 | 5.2s 起 beep、音量分级、stop | controlspanel.py:216-247 |
| M10-04 | minimal_use boing | 0.1 音量提示 | controlspanel.py:224-232；theme.py:80 |
| M10-05 | 恶手音效 | MISTAKE_SOUNDS（默认空） | __main__.py:580-583；theme.py:81 |
| M10-06 | 声音总开关 | timer/sound 统一门控 | sound.py:68 |
| M10-07 | 自定义声音覆盖 | DATA_FOLDER/sounds 优先 | __main__.py:900-903（resource_add_path） |
| M10-08 | 主题调色板常量 | Theme.* 全套 | theme.py:19-174 |
| M10-09 | 色盲评估主题 | red-green-colourblind | theme.py:93-100 |
| M10-10 | theme*.json 用户覆盖 | DATA_FOLDER 下覆盖 Theme | __main__.py:905-914 |
| M10-11 | 亮暗主题 | （上游仅暗色一套） | theme.py:27-58 |
| M10-12 | CJK 字体加载 | NotoSansCJKsc | theme.py:21；__main__.py:916 |
| M10-13 | 计时数字字体 | digital-7 mono | gui.kv:391-396 |
| M10-14 | 图表背景纹理 | graph_bg.png | theme.py:75；graph.py:15 |
| M10-15 | 自定义滑动条 | SelectionSlider 拖动提示+滚轮 | selection_slider.py:8-117 |
| M10-16 | 键值下拉框 | KeyValueSpinner/I18NSpinner | inputs.py:11-93 |
| M10-17 | 棋谱树组件 | MoveTree 画布 | movetree.py:22-270 |
| M10-18 | 双曲线图组件 | ScoreGraph | graph.py:13-301 |
| M10-19 | 内置文件浏览器 | I18NFileBrowser+favorites | filebrowser.py:318-471 |
| M10-20 | 下载进度组件 | ProgressLoader | progress_loader.py:39-133 |
| M10-21 | 可折叠面板 | CollapsablePanel | panels.py:210-347 |
| M10-22 | 窗口标题+版本 | "KaTrain v{VERSION}" | __main__.py:896 |
| M10-23 | 窗口尺寸/位置恢复 | ui_state size/left/top+显示器校验 | __main__.py:924-947, 976-982 |
| M10-24 | 窗口图标 | icon.ico/icns | __main__.py:31-35, 894 |
| M10-25 | 拖拽打开 SGF | on_dropfile | __main__.py:920 |
| M10-26 | CLI 打开棋谱 | sgf/ngf/gib 参数 | __main__.py:206-212 |
| M10-27 | debug 级别/信号处理 | config debug_level + SIGINT 栈 | __main__.py:986-995；popups.kv:354-361 |
| M10-28 | 关闭时保存状态 | save_config(ui_state)+引擎 shutdown | __main__.py:974-984 |
| M10-29 | 多显示器/DPI | screeninfo 缩放/Win DPI 感知 | __main__.py:16-20, 930-938 |

---

## 审计方法与 caveats

1. 上游各 `.py`/`.kv`/`config.json` 均为逐行实读；`文件:行号` 为子代理实际读到的位置，可在 `.ref/katrain/katrain/` 下直接核对。
2. 上游 SGF 基座 pysgf 1.1.0 无本地源码，相关条目（M2-01/02、M3-01/02/03/09/13/14）行号标注"待核实"，但功能存在性由 KaTrain 调用点与 uv.lock 依赖证实。
3. 上游本就不存在、无需移植的行为（审计时排除的误判项）：`KATAGO_BOT` 环境变量（全树 0 命中）、`kata-analyze` GTP 命令（KaTrain 走 Analysis JSON 协议）、下载 sha256 校验。
4. 本清单的功能粒度为"可独立缺失的行为/选项/协议特性"；同一功能族的 UI 入口与核心逻辑可能分属不同模块（如 setup position 同时出现在 M2-19/M7-14/M9-12，contribute 同时出现在 M5-48~55/M9-10/M9-25），对账时以 ID 交叉引用。
