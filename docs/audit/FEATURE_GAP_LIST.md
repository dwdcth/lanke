# 功能缺失与差异清单（FEATURE_GAP_LIST）

> **Wave 1–3 收口更新（2026-12-28，待本次提交）**：
> - **原版 47 项 🔴 缺失中，除极少数 CPUI `0.4.3` 框架限制或刻意设计差异外，其余已全部落地并通过独立验收与 3 路只读深审**：
>   - **Wave 1（Core / AI / Engine / Contribute / Controller）**：`Contribute` 分布式训练全链路（子进程、`0o600` 凭证文件与脱敏、`cacert.pem`、`savesgf`、状态串与锁定）、`setup_position` 自弈摆局、非 UTF-8 SGF 编码检测（`chardetng`/`encoding_rs` + BOM + `CA[]`）、`.ngf`/`.gib` 解析、`prune_branch`、`sync_branch`、shortcut 感知 `Game::delete_branch`、插入模式 `AB`/`AW`/`AE` 保留、`DT` 与缺 `RU` 继承配置、`Game::generate_filename`、Top5/主线报告公式修正、`json_truncate_arrays` 与 `engine.log` 原子写入、`AE` 静默跳过、`visits_requested`、`bs50`、`fetch_katagotraining_models`、本地候选发现、WS `Close` 帧与远程 warning、热更新 vs `RestartEngine`、`tsumego_frame` 子节点挂载（默认 `margin=4`）、`reanalyze_game`（`-1_000_000` / `depth-1` / 默认 `2500`）、`TogglePonder→hints`、`minimal_use` + `Boing` + 计时暂停、`teaching_loss_grid`、`PlayPvSequence`。
>   - **Wave 2（UI / 叠加层 / 弹窗 / 快捷键 / 音效 / 主题）**：四风格领地显示（含 CPU 双线性 blended + gamma 1.33）、死子 `0.5`/alpha、教学红染热图、6 档 policy 热图 + pass 环、ghost 子节点悬停 PV、中键整段 PV、`stone_click` 填充 Info 面板、色盲调色板 + `~/.katrain/theme_override.json`、抽屉黑白交换与 F9 贡献入口、棋手姓名展示/编辑、损得目累计、Details 开关、三面板折叠持久化、MoveTree `Prune Branch`、走势图动态量程 + 第三条点损曲线、新对局三模式与联动 chips、人类模型缺失引导弹窗、`modals/contribute.rs`（原位密码掩码 + 固定底栏按钮）、恢复弹窗区分 Local/Remote + 外链 + 去重、Zen 模式（`` ` ``/`~`/`F12`）、`Ctrl+P` 暂停、F5–F9 弹窗互切、随机落子音、CLI `--config` + `.sgf/.ngf/.gib`、版本标题与尺寸恢复、10 语 `i18n.rs`。
>   - **Wave 3（3 路只读深审 8 P0 + 24 P1 修复 + 中国规则默认第 1 位与传统术语统一）**：修复 `ContributeConfig` `Debug` 脱敏与 `"foo,bar"` 逗号绕过、Windows `CommandExt` 与 `#[cfg(unix)]` 编译断点（已通过 `x86_64-pc-windows-gnu` 检查）、`ensure_cacert` 路径、`stderr` 排空防死锁与子进程回收、`tree::delete_branch`/`prune_branch` 越界与清树、多子 `AB`/`AW` 追加、`edit_game_rules` 同步 `tree.komi`/清让子/重分析、`Shift+Z/X/B/N` 与 `~` 死键、`--config` 坏文件防覆盖、走势图 2× 裁切与 `RIGHT_GUTTER` 偏移、`12_modal_contribute.png` 裸 `{action}` 徽章与单行状态栏；并将**中国规则（`chinese`）排在下拉第 1 位并设为默认（分先贴目 `7.5`、让子 `0.5`，完整保留全部国际规则）**，中/繁界面通过 `lookup_override` 与 `i18n.rs` 统一为传统中国围棋术语（`布局/中盘/官子/变化图/拟人棋风模型/古谱数子规则`）。
> - **保留的少量框架/刻意差异项（均已明示）**：
>   1. **M9-49 `Alt` 开关抽屉**：CPUI `0.4.3` `Input` 无裸 `Alt` 修饰键事件（保留点击菜单与快捷键）；
>   2. **M9-48 `Pause` 实体键**：CPUI `Key` 枚举无 `Pause` 变体，已用 `Ctrl+P` 替代；
>   3. **M5-38 远程模型列表下载**：已接通 `fetch_katagotraining_models` 动态拉取参考展示，`MODEL_CATALOG` 支持国内镜像一键下载；
>   4. **M10-03 5.2s 读秒连续节拍**：已落地分级读秒音量提示，未完全照搬原版连续 WAV 节拍；
>   5. **M1-06/M1-07/M4-03 默认规则与语言**：产品默认中国规则 `7.5` 目（第 1 位）与简体中文（完整保留 10 语及全部国际规则）；
>   6. **M10-13/M10-14 装饰字体与纹理 / M10-29 DPI**：保持纯 CPU 现代设计语言，DPI 由 CPUI 原生接管；
>   7. **真机待冒烟 / 轻微代码整洁项**：KataGo 多 `-config` 按序合并建议真机冒烟 `contribute`；`app.rs` `"下载已取消"` 字面量耦合与无调用 `local_candidates` 词条留待后续 Phase A 顺手清理。
>
> *以下保留 `211e6ba` 初审基线明细表供溯源核对。*

---

- **初审时间**：2026-12-28
- **对比基线**：上游 `.ref/katrain` @ `c1dbd286`（KaTrain v1.21.0 系）↔ Rust 复刻初审 HEAD `211e6ba`
- **功能 ID 与原版定义**：见 `UPSTREAM_FEATURE_INVENTORY.md`（M1~M10 共 304 项）
- **初审性质**：只读审计（Wave 1–3 收口前基线快照）

## 初审基线统计（`211e6ba`，Wave 1–3 前）

| 指标 | 数量 | 占比 |
|---|---:|---:|
| 原版功能总数 | **304** | 100% |
| ✅ 完全对齐 | **188** | 61.8% |
| 🟡 部分实现或行为差异 | **69** | 22.7% |
| 🔴 缺失 | **47** | 15.5% |
| ➕ Rust 版独有增强 | **46** | — |

自洽校验：✅188 + 🟡69 + 🔴47 = 304 ✓。
优先级分布：🔴 = P0×0 / P1×12 / P2×35；🟡 = P0×0 / P1×10 / P2×59。
**没有任何 P0 级缺口**——核心对局/分析/主流程全部可用；最大缺口是 Contribute 分布式训练整模块（8 项 🔴）与新对局摆局模式族。

---

## 第一部分：🔴 缺失功能清单

### P0（核心可用性/高频主流程）

无。

### P1（重要体验/常用功能）

| ID | 原版功能 | 缺失详情 | 上游位置 | 建议落点 |
|---|---|---|---|---|
| M2-19 | selfplay 摆谱（Setup Game） | 按目标黑优势生成开局：目标分线性插值、3σ+损目高斯加权选点、wideRootNoise=0.03、fast≥25 visits、进度提示；config 键 setup_move/setup_advantage 已定义无消费者（config.rs:243-276） | game.py:723-779；popups.py:399 | kata-core `game::selfplay_setup` + kata-ui 新对局弹窗（与 M7-14/M9-12 同一功能族，建议一并实现） |
| M3-09 | 非 UTF-8 SGF 编码检测 | 上游经 pysgf+chardet 自动解码；Rust `read_to_string` 直接读取失败，Latin-1/GBK 老谱无法打开（actions.rs:468） | pysgf（uv.lock: chardet 依赖） | kata-core sgf 读文件处加编码探测（chardetng）+ lossy 回退 |
| M5-48 | contribute 子进程 | KataGoContributeEngine 及 `katago contribute` 子进程协议完全未实现（rg "contribute\|katago_contribute" 仅命中外链与模型 URL） | contribute_engine.py:19-88 | 新模块 kata-engine/src/contribute.rs |
| M5-50 | 贡献对局流 JSON 解析 | gameId/initialStones/moves/rootInfo 等解析 + sync_branch 建树 + set_analysis 全部缺失 | contribute_engine.py:250-304 | kata-core 补 sync_branch（M2-17）+ contribute.rs |
| M5-52 | 观战推进 advance_showing_game | movespeed 节奏播放、SHOW_RESULT_TIME/GIVE_UP_AFTER、终局存谱、自动换局缺失 | contribute_engine.py:24,90-137 | kata-ui controller + contribute.rs |
| M5-54 | 贡献设置弹窗 | username/password/maxgames/ownership/savesgf 表单与凭证校验缺失（config 的 contribute 节仅 extra 透传） | config.json:16-26；popups.py:905-920 | kata-ui modals 新增 ContributePopup |
| M5-55 | 贡献模式集成 | GUI 锁定白名单消息、玩家设 AI、引擎替换、esc 优雅停止、P 暂停/恢复、服务器错误识别缺失 | __main__.py:335-365,405-417,770-776 | kata-ui app/controller + contribute.rs |
| M8-19 | 教学 loss grid | 教学自动撤销后的归属差红染热图缺失（rg "loss_grid\|STATUS_TEACHING" 无结果） | badukpan.py:618-631 | kata-ui overlays/view_model |
| M9-10 | F9 分布式训练菜单入口 | 抽屉/顶栏无 Contribute 菜单项（仅保留上游帮助外链） | gui.kv:1048-1052 | kata-ui controls/menu.rs |
| M9-12 | 新对局摆局/编辑两模式 | newgame 之外缺 setupposition（=M2-19/M7-14）与 editgame（改规则/贴目后重分析）模式（rg "setupposition\|editgame" 无结果） | popups.py:270-401 | kata-ui modals/mod.rs + controller |
| M9-25 | 分布式训练弹窗全字段 | 账号/密码/maxgames/观战设置等整弹窗缺失（与 M9-10 同证据） | popups.kv:422-582 | kata-ui modals |
| M9-48 | 计时暂停键/钮 | 计时无任何暂停手段（rg "Key::Pause\|paused" 无结果；M9-43 的暂停钮同族缺失） | theme.py:228；__main__.py:784-785 | kata-ui shortcuts.rs + studio.rs |

### P2（边缘/低频/原版遗留）

| ID | 原版功能 | 缺失详情 | 上游位置 | 建议落点 |
|---|---|---|---|---|
| M2-13 | prune_branch 剪枝 | 只保留通向选中节点路径的剪枝 API 与菜单缺失（rg "prune" 仅无关命中） | movetree.py:88-96 | kata-core tree + movetree 右键菜单 |
| M2-17 | sync_branch | 按着法列表快速建线（仅 contribute 使用，随 M5-50 联动） | game.py:225-230 | kata-core game |
| M3-12 | 保存建议文件名 | 无 "KaTrain_B vs W \<日期\>.sgf" 生成（rg "generate_filename" 无结果） | game.py:402-408 | kata-ui app.rs 保存流程 |
| M4-10 | 命令行指定 config | `--config xxx/config.json` 能力缺失（main.rs 仅 .sgf 参数） | base_katrain.py:94-96 | kata-ui main.rs |
| M4-22 | json_truncate_arrays | 调试日志数组截断工具缺失（纯调试辅助） | utils.py:79-89 | 随 M4-19 日志体系一并考虑 |
| M5-49 | cacert.pem 配置 | contribute 的 CA 证书复制逻辑缺失（随 M5-48） | contribute_engine.py:57-65 | contribute.rs |
| M5-51 | uploaded sgf 计数 | stdout 计数逻辑缺失（随 M5-48） | contribute_engine.py:305-306 | contribute.rs |
| M5-53 | 贡献状态串 | uploaded/in buffer/shown/moves/min/visits/s 状态显示缺失（随 M5-48） | contribute_engine.py:142-143 | kata-ui 状态栏 |
| M7-14 | setup position 自弈摆局（动作侧） | 与 M2-19 同一功能（分析动作视角）；config 键无消费者 | popups.kv:884-908；game.py:694-762 | 同 M2-19 |
| M8-16 | 归属显示模式 | 仅单一 blended 风格，marks/blocks/shaded 模式缺失（rg "TERRITORY_DISPLAY" 无结果） | theme.py:136-138 | kata-ui theme/overlays |
| M8-26 | 子节点 hover→PV 预览 | ghost 子节点不注册 hover PV 预览（仅 vm.candidates 触发） | badukpan.py:1033-1036, 150-162 | kata-ui board.rs |
| M8-28 | PV 动画长度上限 | anim_pv_moves 在 config.rs:134-135 定义但 UI 未接，PV 动画不封顶 | badukpan.py:1158-1161 | kata-ui controller.rs |
| M8-31 | PV pass 手绘制 | PV 中 pass 着不绘制（pass 坐标被 filter_map 丢弃，overlays.rs:330-355） | badukpan.py:1117-1124 | kata-ui overlays.rs |
| M8-38 | "move too fast" 教学拦截 | minimal_use 最短用时拦截缺失（config 的 timer.minimal_use 未消费；M9-17/M10-04 同族） | badukpan.py:186-193 | kata-ui controller |
| M9-06 | 黑白交换按钮 | 点圆换边快捷操作缺失（rg "swap" views 无结果） | gui.kv:931-936；panels.py:91-94 | kata-ui controls/menu.rs |
| M9-13 | 新对局棋手姓名 | 新对局不写 PB/PW（仅 SGF 载入时还原；与 M9-34 显示缺失联动） | popups.kv:772-787 | kata-ui modals/mod.rs |
| M9-14 | 贴目/让子/尺寸快捷钮 | 让子 2/9 自动改贴目 0.5 等联动缺失（现为纯数字输入） | popups.kv:804-872 | kata-ui modals/mod.rs |
| M9-15 | 新对局 clear cache 重启 | 新对局可选重启引擎清缓存缺失（上游亦为半死键） | popups.kv:873-883 | kata-ui modals + engine restart |
| M9-17 | 计时 minimal_use 字段 | 计时弹窗缺最短用时输入（随 M8-38） | popups.kv:711-716 | kata-ui modals/mod.rs:428-480 |
| M9-19 | 教学 eval 色盲主题 | trainer.theme 被复用为棋盘视觉主题，色盲评估色缺失（rg "colourblind" 无结果；M10-09 同源） | popups.py:425；popups.kv:613-618 | kata-ui theme.rs |
| M9-20 | 教学杂项三字段 | low_visits/extra_precision 无 UI 入口（仅 config 默认生效）、show_move_numbers 无入口 | popups.kv:638-671 | kata-ui modals/settings.rs 教学区 |
| M9-24 | 通用设置其余项 | anim_pv_time/moves、restoresize、debug_level 不可编辑（现仅 max_visits/fast_visits/max_time/wide_root_noise） | popups.kv:320-361 | kata-ui settings.rs:666-691 |
| M9-33 | 弹窗 Enter 提交/F 键互切 | 各弹窗仅按钮操作，Enter 提交与 F 键在弹窗间切换缺失（modal 打开时快捷键整体跳过） | __main__.py:747-768 | kata-ui shortcuts.rs + modals |
| M9-36 | 棋谱树 Prune Branch | 右键菜单仅 3 项（=M2-13 的 UI 侧） | movetree.py(kv):324-330 | kata-ui movetree.rs |
| M9-38 | 点损曲线 | 图表第三条 pointloss 曲线缺失（rg "pointloss" graph.rs 无结果） | graph.py:124-128, 227-231 | kata-ui graph.rs |
| M9-47 | zen 模式 | `/~/F12 三级界面隐藏缺失（rg "zen" 无结果） | theme.py:230；gui.kv:1156-1168 | kata-ui app/shortcuts |
| M9-49 | Alt 开关抽屉 | 抽屉只能点按钮开（shortcuts.rs 无 Alt 处理） | __main__.py:863-864 | kata-ui shortcuts.rs |
| M10-04 | minimal_use boing | 最短用时提示音缺失（随 M8-38） | controlspanel.py:224-232 | kata-ui sound.rs |
| M10-09 | 色盲评估主题 | red-green-colourblind 调色板缺失（=M9-19 的主题常量侧） | theme.py:93-100 | kata-ui theme.rs |
| M10-10 | theme*.json 用户覆盖 | 用户主题覆盖文件机制缺失（rg "theme\*\.json\|override" 无结果） | __main__.py:905-914 | kata-ui theme 加载 |
| M10-13 | 计时数字字体 | digital-7 mono 字体缺失（rg "digital" 无结果） | gui.kv:391-396 | kata-ui（可选内嵌字体） |
| M10-14 | 图表背景纹理 | graph_bg.png 纹理缺失（纯色底） | theme.py:75；graph.py:15 | kata-ui graph.rs |
| M10-23 | 窗口尺寸/位置恢复 | 固定 1360x860，不记忆尺寸/位置（ui_state.restoresize/size 未消费，联动 M4-08） | __main__.py:924-947 | kata-ui app.rs |
| M10-24 | 窗口图标 | Options 未设窗口图标 | __main__.py:31-35, 894 | kata-ui main.rs |
| M10-27 | debug 级别/信号处理 | 无 debug_level 入口与 SIGINT 栈打印（联动 M4-19/M4-22） | __main__.py:986-995 | kata-ui（可选 tracing 体系） |

---

## 第二部分：🟡 部分实现或行为差异清单

### P0（核心可用性/高频主流程）

无。

### P1（重要体验/常用功能）

| ID | 原版功能 | 差异详情（实锤） | 上游位置 | Rust 位置 | 建议修法 |
|---|---|---|---|---|---|
| M4-05 | game section 配置 | size/komi/handicap/rules 已消费；setup_move/setup_advantage 未消费（随 M2-19 缺失）；clear_cache 上游亦为死键=对齐 | config.json:45-53 | config.rs:231-290；actions.rs:423-433 | 随 M2-19 落地时接通两键 |
| M5-04 | 本地命令行构造 | ①上游默认 model/config 为包内捆绑路径（开箱即用），Rust 默认空串，首启无下载/env 时 `-model ""` 启动失败（恢复弹窗兜底）；②human 模型缺失时上游记 ERROR 状态，Rust 静默降级、由 AI 策略层报错 | engine.py:137-165 | kata-engine/src/local.rs:52-116,429-436 | 首启引导走一键下载卡；human 缺失时启动即状态栏提示 |
| M5-38 | 模型下载目录+动态端点 | 缺 katagotraining.org 动态端点（newest/strongest）与 dist_models 持久化；缺旧 g170 15/20/30/40b 与 Fat40 选项（Rust 固定 4 档+human） | popups.py:554-572,738-754 | download.rs:58-91,41-43 | 可选补动态端点；至少在档位卡标注覆盖范围 |
| M5-41 | 模型/引擎扫描列表 | 上游为完整"可用清单下拉+描述+Recommended 排序"，Rust 简化为单选自动探测+状态徽章；不扫 katago_contribute/kata1/models 目录 | popups.py:590-712 | settings.rs:142-206,208-282,380-401 | 探测结果改为多候选下拉 |
| M5-45 | 恢复 Retry 语义 | 上游 Retry=按当前配置重建引擎（可切后端）+ analyze_all_nodes(fast) 补全量分析；Rust 仅同传输层 restart+只重析当前节点 | popups.py:544-550；__main__.py:224-236 | actions.rs:229-240 | Retry 改走 make_engine 等价路径+失败分析补发 |
| M7-10 | 对局报告 | **AI Top5 口径**：上游=order==0 或 (order<5 且 pointsLost<0.5) 且需 parent 分析完成；Rust=前 5 顺序候选、无 0.5 过滤、无 parent 门禁→Top5 率偏高。另：主线延伸用 ordered_children 而上游用 children[0]；弹窗缺玩家名/类型/段位表头 | ai.py:111-173；popups.py:994-1085 | report.rs:183-265；views/modals/report.rs:20-166 | 对齐 Top5 过滤与 parent 门禁；表头补玩家信息 |
| M8-15 | 领地归属渲染 | 逐格半透明方格近似，无 19+2 纹理线性混合/gamma 1.33，视觉非平滑渐变 | badukpan.py:793-864 | overlays.rs:20-45 | 可选：按邻域混合或纹理化 |
| M9-32 | 人类模型缺失引导 | 上游在新对局选 human/pro AI 时弹主动引导+一键下载跳转；Rust 仅 AI 弹窗内静态徽章 | popups.py:306-359 | settings.rs:859-866 | 新对局确认时触发引导弹窗 |
| M9-34 | 右侧棋手卡 | 段位/提子/类型/策略有；**棋手姓名不显示**（info.name 已存未用；与 M9-13 PB/PW 联动） | gui.kv:312-354 | studio.rs:40-170 | 棋手卡加姓名行 |
| M9-43 | 计时器显示+暂停钮 | 有时钟文本（分析模式显示 -），无暂停按钮、无超时变色（=M9-48 UI 侧） | gui.kv:391-446 | studio.rs:149-168 | 加暂停钮+超时状态色 |

### P2（边缘/低频/原版遗留）

| ID | 原版功能 | 差异详情 | 上游位置 | Rust 位置 | 建议修法 |
|---|---|---|---|---|---|
| M1-03 | 劫判定 | Rust 额外校验 `last_capture_color == mv.player`（上游只比对坐标）；交替落子下等价，摆子/同色连走局面有差异（Rust 注释明示为有意修正） | game.py:156-157,187-188 | board.rs:166-172,238-240 | 保持现状即可（更严格） |
| M1-17 | 新对局根属性 | 新对局写 GM/FF/SZ/KM/RU，缺 DT（对局时间串） | game.py:47,87-95 | tree/mod.rs:114-118 | 序列化补 DT |
| M1-18 | 缺 RU 继承配置 | SGF 缺 RU 时固定默认 japanese，不继承 config.game.rules（仅自定义规则用户受影响） | game.py:106-107 | sgf/parser.rs:348 | 解析处回读用户配置 |
| M1-23 | tsumego 游戏集成 | ①上游 AB/AW 框架子节点挂进当前树（保留原谱），Rust 新开独立棋局丢原谱；②默认 margin 上游 4、Rust 0 | tsumego_frame.py:15-30 | actions.rs:547-577；modals/mod.rs:539-572 | 改为子节点挂载；margin 默认 4 |
| M2-08 | 插入模式退出复制 | 上游 deepcopy 全部属性（AB/AW 随复制保留），Rust 显式丢弃 AB/AW | game.py:499-546 | game/mod.rs:414-497（453-455） | 复制时保留 setup 属性 |
| M2-12 | 删除 shortcut 目标节点 | 上游删 shortcut 源的 via 子分支（整条折叠路径消失），Rust 从目标真实 parent 剪除（中间链残留） | movetree.py:73-86 | tree/mod.rs:488-512；actions.rs:136-156 | 删除时回溯 shortcut_from |
| M3-08 | 根属性序列化 | AP="KaTrainRS:0.1.0"（有意改名，external_game 判定兼容）；属性按字母序输出（上游插入序）；缺 DT 已记 M1-17 | game_node.py:160-162 | serializer.rs:146-165 | 可保持 |
| M3-10 | 剪贴板导入导出 | 缺 URL 识别+HTTP 抓取（Ctrl-V 仅识别 SGF 文本） | __main__.py:657-683 | menu.rs:214-233；actions.rs:217-221 | 可选补 URL 抓取 |
| M3-11 | 根玩家属性回写 | Rust 只回写非空 PB/PW 与 BR/WR；上游对 AI 玩家写 "player:ai (subtype)" 标记名、RE 有 "+" 校验 | game.py:383-400 | game/mod.rs:677-710 | 可对齐 AI 标记名 |
| M4-03 | general section | 默认 lang="zh-CN" vs 上游 "en"（产品决策）；load_fast_analysis 解析但未消费（硬编码 fast=true，上游经加载弹窗勾选） | config.json:27-37 | config.rs:127-193；actions.rs:521 | 加载弹窗加 fast/rewind 勾选（联动 M9-26） |
| M4-06 | trainer section | eval_on_show_last、lock_ai、show_move_numbers 三键未消费（UI 开关用 controller 自有字段不经 config） | config.json:54-98 | config.rs:292-374；view_model.rs:141-253 | UI 开关读写 config 键 |
| M4-08 | ui_state | restoresize/size 与 panels（图表面板开合）保留在 extra 未消费（联动 M10-23） | config.json:174-245 | config.rs:391-458 | 随窗口恢复一并接通 |
| M4-09 | 配置版本门槛 | 上游过期配置备份+重置；Rust serde 默认值+migrate() 合并（更不易丢设置，策略不同） | constants.py:4；base_katrain.py:118-134 | config.rs:141,481-503 | 可保持 |
| M4-17 | 每语言字体 | 无 per-language 字体指定（jp→NotoSansJP 等），CJK 依赖系统字体栈 | lang.py:14,53 | —（CPUI 字体栈） | 如出现豆腐块再内嵌 Noto |
| M4-19 | 分级日志 | 无 OUTPUT_ERROR..EXTRA_DEBUG 体系；STATUS_* 浮点优先级简化为字符串状态栏 | constants.py:9-13 | — | 可选 tracing 实现 |
| M5-02 | engine 配置默认值 | 全部键与数值默认一致；差异：上游默认 model/config 指向包内捆绑（开箱即用），Rust 默认空串走 env/探测/下载 | config.json:2-15 | config.rs:37-105 | 见 M5-04 |
| M5-21 | AE 路径静默跳过 | Rust 返回 Err→弹"分析请求失败"状态；上游静默 debug 跳过 | engine.py:466-469 | protocol.rs:140-147 | 含 AE 节点整局分析时静默 |
| M5-25 | 优先级体系 | 7 个常量数值全同；差异：game 重析上游字面量 -1_000_000，Rust 用 -100（并发让先程度不同） | game.py:632；constants.py:24-30 | analysis.rs:264；types.rs:8-14 | reanalyze_game 改 -1_000_000 |
| M5-27 | visits_requested 记账 | Rust `unwrap_or(max_visits)`：fast 分析（visits=None）记 500，上游记实际 25→Extra 追加基线虚高 | engine.py:476-479,536 | analysis.rs:50-54 | None 时记 fast_visits |
| M5-33 | 重连参数 | 上游 6 次/线性 1→10s/每次断线重置；Rust 10 次/指数 1→30s/成功后重置（代码注释自述唯一偏离） | remote_engine.py:40-42,174-219 | remote.rs:56-60,264-325 | 可选对齐参数 |
| M5-34 | 远程 warning 分发 | warning 已转 StderrLine 事件但 controller 丢弃，不上状态栏（上游转 STATUS_INFO） | remote_engine.py:421-469 | client.rs:681-685；analysis.rs:542 | StderrLine 分级转状态提示 |
| M5-35 | close 帧解析 | 不解析 close 帧状态码/reason，重连用通用 "connection lost" | remote_engine.py:404-411 | remote.rs:236 | 解析 Close 帧 payload |
| M5-37 | 二进制下载目录 | linux/win 三档 v1.19.0 一致；缺 bs50 大棋盘变体（Rust 允许 37 路，标准构建 >29 路会失败）；macOS 改用 Metal 二进制（上游走 Homebrew） | popups.py:574-588 | download.rs:167-231 | 大棋盘下载时提示选 bs50 |
| M5-44 | 恢复弹窗 | 缺 engine_type 区分文案（local/remote）、ENGINE.md 帮助外链、"已开不重复弹"去重 | popups.py:518-542 | modals/mod.rs:574-602；controller.rs:17-24 | 补两套文案+外链+去重标志 |
| M5-46 | 设置变更重启检测 | 上游数值键（visits 等）变更不重启；Rust 一律 shutdown→重建（调 visits 也断引擎） | popups.py:885-902 | actions.rs:579-593 | 数值键走热更新路径 |
| M5-47 | 启动期生命周期 | 上游 app start 即建引擎+命令行收 sgf/ngf/gib；Rust 懒启动（首次分析才建）且 CLI 仅 .sgf | __main__.py:200-217 | main.rs:6-23；controller.rs:189-213 | 可保持懒启动；CLI 补 ngf/gib（联动 M10-26） |
| M5-56 | 引擎日志落盘 | 无任何引擎日志落盘（上游 katrain.log 记录查询/结果），排障靠恢复弹窗 | engine.py:374-378,432 | — | 可选 ~/.katrain/engine.log |
| M5-57 | 扫描非法着错误抑制 | sweep 的 "Illegal move" 错误上游静默，Rust 闪"分析错误"提示 | engine.py:361 | client.rs:687-705；analysis.rs:503-518 | error_callback 场景抑制 |
| M6-07 | ai:settle | 算法完整且修复上游转置 bug；差异：上游不在推荐菜单且无 config 节（选中即报错不落子），Rust 提升为第 17 个一等策略 | ai.py:859-959；constants.py:64-81 | ownership.rs:41-62,348-395 | 保持（有意增强） |
| M6-20 | 参数规范与菜单 | 默认值/取值表/key 属性/排序全一致（有断言测试）；差异仅推荐序含 settle 共 17 项（上游 16） | constants.py:102-139 | registry.rs:20-91 | 保持 |
| M6-22 | generate_ai_move 包装 | ①未知策略：上游回退 ai:default，Rust 报错停止；②竞态：上游 expected_node 不符即丢弃，Rust 在 current!=node 时仍挂分支 | ai.py:1729-1754 | analysis.rs:296-437（420-421） | 未知策略回退 default；节点不符丢弃 |
| M7-03 | analysis:sweep | Rust 恒排除已占点；上游有 policy 时 `policy>=0` 会把已占点也纳入（Rust 查询更少更安全） | game.py:644-671 | analysis.rs:152-198 | 可保持或对齐 |
| M7-04 | analysis:alternative | 缺后续对已知候选的 fast_visits refine 轮 | game.py:676-684 | analysis.rs:201-209 | 补 refine 循环 |
| M7-08 | playtoend | 上游自弈固定取引擎 top1，Rust 按双方配置策略走子并有 4×手数上限 | game.py:763-767 | analysis.rs:291-293,440-458 | 可保持（有意增强） |
| M7-09 | 整局重分析 | ①弹窗默认 visits=engine.max_visits(500)，上游 2500；②区间判定用 depth，上游 depth-1（off-by-one）；③优先级 -100 vs -1e6（联动 M5-25） | game.py:613-642；popups.kv:998-1062 | modals/mod.rs:482-537；analysis.rs:234-273 | 默认 2500、区间 -1、优先级 -1e6 |
| M7-11 | tsumegoframe | 同 M1-23（新开局替换原树、margin 默认值差异） | __main__.py:556-578 | actions.rs:547-577 | 同 M1-23 |
| M7-12 | continuous 分析 | ponder 参数与 stop 一致；差异：上游开启时自动激活 hints 显示，Rust 不联动 | __main__.py:185-194 | actions.rs:161-170 | ponder 开启时联动 hints |
| M8-17 | 死子标记 | 方块标记有，但阈值硬编码 0.6（上游 \|v\|>0.5 即 >50%）且大小不随归属强度缩放 | badukpan.py:259-290 | overlays.rs:123-165 | 阈值 0.5+强度缩放 |
| M8-18 | 死子棋子透明化 | 用叠加色淡化替代石子 alpha（STONE_MIN_ALPHA 0.85），死石仍实心 | badukpan.py:244-250 | overlays.rs:36-38 | 死石降低不透明度 |
| M8-20 | policy 热图 | 半径=sqrt(p)、仅顶部格标百分比；上游 6 档对数色阶+全部 >1% 文本+pass 按钮指示环（pass 指示缺失） | badukpan.py:695-762 | overlays.rs:49-90；view_model.rs:290-307 | 补色阶与 pass 指示 |
| M8-30 | 中键整段 PV 落子 | 仅落当前步一手；上游把 PV 全序列（至滚动步）真正下进树并快速分析 | badukpan.py:124-132 | board.rs:143-150 | 中键下整段 PV |
| M8-34 | 插入模式视觉提示 | 用外侧高亮边框替代棋盘整体染色（INSERT_TINT） | badukpan.py:521-524 | board.rs:426-439 | 可保持 |
| M8-37 | 点击已有子 | 单击仅出状态栏文本；上游载入 info 面板注释并自动播放父节点最佳 PV（双击跳父一致） | badukpan.py:196-219 | board.rs:183-199；controller.rs:392-408 | 单击填充 Info/Notes |
| M9-26 | 加载 SGF 弹窗 | rewind/fast 按 config 默认执行无逐次勾选；内置浏览器换原生对话框 | popups.kv:1097-1130 | app.rs:127-141；actions.rs:515-519 | 加载前加两勾选（联动 M4-03） |
| M9-27 | 保存 SGF 弹窗 | 无建议文件名（仅有原文件名时预填；=M3-12 UI 侧） | popups.py:938-957 | app.rs:179-192 | 同 M3-12 |
| M9-29 | 死活题框架弹窗 | margin 默认 0（上游 4）且为滑条 -2..5；功能可用 | popups.kv:1064-1095 | modals/mod.rs:539-572 | 默认 4 |
| M9-31 | 引擎恢复弹窗 | 有重试/打开设置/忽略，缺"帮助页"网页外链 | popups.py:518-550 | modals/mod.rs:574-602 | 补外链（联动 M5-44） |
| M9-37 | 双曲线图 | 拖动导航✓、双曲线✓；量程固定 ±15 分/0-100%（上游按数据动态取整到 5/10 步长） | graph.py:62-193 | graph.rs:39-199 | 动态量程 |
| M9-39 | 统计条 | 胜率/目差✓；"损目得目"行被 visits/queue 取代 | gui.kv:484-502 | studio.rs:192-248 | 可选加损得行 |
| M9-40 | Info 标签页 | Info/Candidates/Notes✓（Candidates 为增强）；缺 info-details 明细开关（有则常显） | gui.kv:637-686 | studio.rs:251-270 | 加明细开关 |
| M9-46 | 每模式 UI 状态保存 | 仅覆盖层开关按模式持久化；图表面板/折叠状态不保存（联动 M4-08） | controlspanel.py:31-63 | actions.rs:403-421 | 扩展持久化范围 |
| M10-01 | 落子音 | 5 个上游 WAV 内嵌✓；顺序轮播非 random.choice（另有 50ms 限频+并发上限增强） | sound.py:58-73 | sound.rs:20-26,50-57 | 改随机选取 |
| M10-03 | 读秒蜂鸣 | 最后 10s 每秒 beep（上游 5.2s 起连续+按剩余次数分音量），合成音替代 wav | controlspanel.py:216-247 | controller.rs:285-330；sound.rs:71-75 | 可对齐起始点与分级 |
| M10-06 | 声音总开关 | 拆成落子/倒计时两开关（上游单一 timer/sound） | sound.py:68 | app.rs:206-234 | 可保持（超集） |
| M10-19 | 内置文件浏览器 | 换原生 FileDialog，无收藏夹/目录树（跨平台原生体验更好） | filebrowser.py:318-471 | app.rs:127-204 | 可保持 |
| M10-21 | 可折叠面板 | 图表有开关 pill，面板不可整体折叠收起 | panels.py:210-347 | studio.rs:17-38 | 可选折叠 |
| M10-22 | 窗口标题 | "KaTrain RS" 无版本号后缀 | __main__.py:896 | app.rs:124 | 拼版本常量 |
| M10-26 | CLI 打开棋谱 | 仅识别 .sgf（上游 sgf/ngf/gib；联动 M5-47） | __main__.py:206-212 | main.rs:8-14 | 补 ngf/gib（需 core 解析器支持） |
| M10-29 | 多显示器/DPI | 未做上游式 screeninfo 缩放启发式，DPI 感知依赖 CPUI（待真机核实） | __main__.py:16-20,930-938 | — | 真机验证后决定 |

---

## 第三部分：➕ Rust 版独有增强清单（上游没有）

| # | 域 | 名称 | Rust 位置 | 说明 |
|---|---|---|---|---|
| 1 | MCP | **kata-mcp MCP 服务器（14 tools）** | crates/kata-mcp/src/tools.rs:15-204 | new_game（尺寸/贴目/让子/规则/双方 AI）、get_board（ASCII+JSON）、play_move（GTP+规则+可选 AI 自动应答）、ai_move（17 策略可选参）、analyze_position（visits/ownership/policy/ROI/替代着法）、undo/redo/resign/navigate（root/end/手数/node/兄弟分支）、load_sgf/export_sgf（KT 分析块编解码）、game_report（分段）、list_ai_strategies（参数 schema）、tsumego_frame（可应用+ROI） |
| 2 | MCP | 4 个 resources | kata-mcp/src/resources.rs:10-37 | `kata://game/board`、`kata://game/status`、`kata://game/sgf`、`kata://ai/strategies` |
| 3 | MCP | stdio JSON-RPC 2.0 协议实现 | kata-mcp/src/server.rs:28-155；protocol.rs | NDJSON、initialize/ping/tools/resources、错误码规范、stdout 纯 JSON |
| 4 | MCP | 多局会话槽 | kata-mcp/src/session.rs:76-247 | BTreeMap 多 game_id + active 切换 |
| 5 | MCP | 离线 mock 引擎 + CLI 选项 | kata-mcp/src/session.rs:716-903；main.rs:10-127 | 板感知启发式引擎（`--mock`/`--no-engine`）；`--config/--katago/--model/--human-model/--remote-url/--sync-sgf/--timeout-secs` |
| 6 | 下载 | 国内 IP 检测 + GitHub 镜像回退 | kata-engine/src/download.rs:26-30,285-314,330-362,391-409；settings.rs:597-602 | api.ip.sb/geoip + Cloudflare trace 双探针；CN 优先 gh-proxy.com/ghproxy.net；`KATAGO_GITHUB_MIRROR` 可覆盖 |
| 7 | 下载 | 一键捆绑安装 | download.rs:726-939；settings.rs:562-662；app.rs:253-309 | 引擎+主模型+可选 human+内嵌配置，单按钮 3-4 步安装并自动回填引擎配置 |
| 8 | 下载 | 4 档模型选择目录 | download.rs:58-91,94-105 | b10c384/b10c512/b11c768/kata1-b18c384nbt，带体积标注下拉 |
| 9 | 下载 | 内置 analysis_config.cfg | download.rs:124-145,429-445 | 零网络默认配置直接写盘 |
| 10 | 下载 | macOS Metal+CoreML 二进制 | download.rs:169-181 | 直下 sanderland/katrain v1.21.0 Metal 构建（上游 KATAGOS 无 macOS 项） |
| 11 | 下载 | zip 安全防护 | download.rs:578-709 | Zip Slip/符号链接/512MiB 上限/组件白名单（测试 1094-1112） |
| 12 | 下载 | 下载全程可取消 | app.rs:255-259,469-471；download.rs:449-506 | AtomicBool 贯穿 UI→流循环 |
| 13 | 引擎 | KATAGO_* 环境变量探测 | local.rs:64-90,439,458-474；settings.rs:142-206 | KATAGO_PATH/BIN/KATAGO/MODEL/CONFIG/HUMAN_MODEL（上游无引擎 env） |
| 14 | 引擎 | 扩展搜索路径 | local.rs:478-495,607-628 | MacPorts、~/.local/bin、~/.katrain、Program Files、LOCALAPPDATA、.app Resources（上游仅 PATH+/opt/homebrew） |
| 15 | 引擎 | terminate_all 批量取消 | protocol.rs:241-243；client.rs:358-375；analysis.rs:211-221 | KataGo 原生 action，替代逐条 terminate |
| 16 | 引擎 | MockEngine 确定性测试引擎 | kata-engine/src/mock.rs:1-80 | 离线/测试用（上游测试靠 monkeypatch） |
| 17 | 引擎 | WebSocket keepalive+超时+rustls | remote.rs:28-60,244-250,344-411 | 20s ping、TCP 5s/握手 30s、webpki 根证书 |
| 18 | 引擎 | 引擎死亡时 pending AI 快速失败 | client.rs:597-611 | ai_request_id 定向 QueryError，防 AI 回合永久等待 |
| 19 | 核心 | board_cache O(1) 导航缓存 | kata-core/src/game/mod.rs:40-43,205-227 | 节点→棋盘快照；树变更整体失效（上游每步全量重放） |
| 20 | 核心 | SGF 标记读取与棋盘渲染 | kata-core/src/sgf/mod.rs:60-91；view_model.rs:459-477 | MA/SQ/TR/CR/LB（含压缩点）解析显示；上游仅保存时写、从不读取显示 |
| 21 | 核心 | 新增配置键 | config.rs:63-64,147,407-411 | stone_sound/dark_mode/accent_seed/ai_strategy/allow_recovery，均接通 |
| 22 | 核心 | KT 载载荷外保留 humanPolicy | analysis.rs:116,372-386 | 序列化带 humanPolicy=null，对上游解析透明兼容 |
| 23 | 核心 | Lang 区域别名 | i18n/mod.rs:36-50 | 接受 en-US/ja-JP/zh-Hans/uk-UA 等变体 |
| 24 | 核心 | 按语言序列化注释 | sgf/mod.rs:53-56 | serialize_sgf_lang 任意语言输出自动注释 |
| 25 | 核心 | 配置迁移 migrate() | config.rs:481-503,529-562 | 旧 ui_state 自动迁移+防回灌+策略缺省补全（替代上游整体重置） |
| 26 | 核心 | tsumego 结构化结果 | tsumego.rs:14-22,32-88 | placements+next_player+komi+ROI，UI 与 MCP 复用 |
| 27 | AI | ai:settle 一等策略 + 上游 bug 修复 | registry.rs:37,62-91；ownership.rs:37-62,348-395；config.rs:588；i18n/extra.rs:48-73 | 上游注册但不可选（选中即错）；Rust 完整实现+默认参数+10 语翻译，并修复 `ownership_grid[x][y]` 转置 bug |
| 28 | AI | 报告内每玩家估算段位 | report.rs:126-177 | expected_loss 反演 scoreloss 强度→ELO→段位（按阶段） |
| 29 | AI | 报告 max_point_loss/complexity 展示 | report.rs:114；views/modals/report.rs:160-164 | 上游算 complexity 但不展示 |
| 30 | AI | 事件驱动异步 AI 落子管线 | strategy.rs:47-64；analysis.rs:344-367,569-587 | NeedQuery+request_id+独立分析视图；上游消息线程阻塞 sleep 轮询 |
| 31 | AI | 人类模型预检+徽章 | analysis.rs:302-319；settings.rs:859-866 | 发查询前 capabilities 预检 |
| 32 | AI | human 附加查询 maxVisits=1 | human.rs:8-9,162 | 省算力，选点不变（humanPolicy 驱动） |
| 33 | AI | 自弈按策略驱动+安全上限 | analysis.rs:291-293,440-458 | 按双方配置策略走子，4×棋盘手数上限 |
| 34 | AI | 分析菜单"停止分析"项 | controls/mod.rs:252-259 | 上游仅 Esc 快捷键 |
| 35 | AI | Smart undo 循环 | actions.rs:265-280 | 最多撤 2 步落回人类手（上游固定 2 步条件式） |
| 36 | UI | 10 国纯 CPU 矢量国旗 | controls/menu.rs:394-479 | 无贴图依赖，含太极/米字等细节 |
| 37 | UI | 亮/暗主题+3 档棋盘视觉主题 | theme.rs:24-35,186-218；controls/mod.rs:293-313 | ClassicWood/DarkWalnut/MinimalSlate 循环切换并持久化（上游仅暗色一套） |
| 38 | UI | 候选着法表格（双击落子） | studio.rs:341-390 | 着法/胜率/目差/visits/PV 五列 |
| 39 | UI | Info 卡 PV 步进器 | studio.rs:322-337 | ‹ › 按钮 + `PV n/m` 计数 |
| 40 | UI | 状态栏增强 | controls/mod.rs:382-451 | visits/s 吞吐、规则+贴目、队列数常显 |
| 41 | UI | 抽屉 Copy/Paste SGF 按钮 | menu.rs:212-237 | 上游仅 Ctrl+C/V |
| 42 | UI | 独立落子音开关 | actions.rs:256-259；menu.rs:273-277 | 落子音与倒计时音分离 |
| 43 | UI | 播放条认输按钮 + 顶栏语言下拉 | playback.rs:93-101；controls/mod.rs:314-334 | 便捷入口 |
| 44 | UI | 双击棋子回父节点 | board.rs:186-194 | 450ms 双击判定 |
| 45 | UI | 'O' 旋转快捷键 / 可拖拽侧栏 | shortcuts.rs:140-143；app.rs:438-442 | 340-480px 分栏拖拽 |
| 46 | UI | ai_thoughts 思路展示 + 棋子信息点击提示 | view_model.rs:733；studio.rs:317-320；controller.rs:392-408 | AI 决策理由文本入 Info 卡；单击棋子状态栏显示"黑 第 n 手 X/Y" |

---

## 第四部分：✅ 已完全对齐清单（188 项）

> 判定标准：行为语义与默认参数均一致且实际接通（多处为逐字段/逐公式对拍 + 单元测试）。ID 定义见 `UPSTREAM_FEATURE_INVENTORY.md`。

| 模块 | 数量 | ✅ ID 列表 |
|---|---:|---|
| M1 | 19 | M1-01, 02, 04, 05, 06, 07, 08, 09, 10, 11, 12, 13, 14, 15, 16, 19, 20, 21, 22 |
| M2 | 15 | M2-01, 02, 03, 04, 05, 06, 07, 09, 10, 11, 14, 15, 16, 18, 20 |
| M3 | 11 | M3-01, 02, 03, 04, 05, 06, 07, 13, 14, 15, 16 |
| M4 | 13 | M4-01, 02, 04, 07, 11, 12, 13, 14, 15, 16, 18, 20, 21 |
| M5 | 32 | M5-01, 03, 05, 06, 07, 08, 09, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 22, 23, 24, 26, 28, 29, 30, 31, 32, 36, 39, 40, 42, 43 |
| M6 | 19 | M6-01, 02, 03, 04, 05, 06, 08, 09, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 21 |
| M7 | 12 | M7-01, 02, 05, 06, 07, 13, 15, 16, 17, 18, 19, 20 |
| M8 | 30 | M8-01, 02, 03, 04, 05, 06, 07, 08, 09, 10, 11, 12, 13, 14, 21, 22, 23, 24, 25, 27, 29, 32, 33, 35, 36, 39, 40, 41, 42, 43 |
| M9 | 24 | M9-01, 02, 03, 04, 05, 07, 08, 09, 11, 16, 18, 21, 22, 23, 28, 30, 35, 41, 42, 44, 45, 50, 51, 52 |
| M10 | 13 | M10-02, 05, 07, 08, 11, 12, 15, 16, 17, 18, 20, 25, 28 |
| **合计** | **188** | （19+15+11+13+32+19+12+30+24+13 = 188 ✓） |

### 对齐质量特别说明（子代理实证）

1. **本地引擎协议层（M5）为全仓库对齐度最高的部分**：查询构造 16 字段、优先级常量、ponder 签名、terminate 协议、崩溃错误码分类逐项对拍，多数带溯源注释与对拍测试（protocol.rs:268-495）。
2. **AI 策略层（M6）公式级对齐**：17+ 策略的加权公式、校准系数（如 0.063015/0.7624）、默认参数、取值表、ELO/段位插值表逐位核对一致，含银行家舍入等细节。
3. **核心规则引擎（M1/M2/M3）**：board.rs 提子/劫/自杀、manual_score 日式点目、KT[] gzip+base64+f16 编解码、10 语言词库（原 `.po` 与上游逐字节一致，现已无损统一迁移为 `crates/kata-core/assets/locales/*.json`）；连上游 save_marks 的 start message 重复 quirk 都有复刻。
4. 上游本就不存在、无需移植：`KATAGO_BOT` 环境变量、`kata-analyze` GTP 命令、下载 sha256 校验。
