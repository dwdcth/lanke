# 《天頂の囲碁（Zen）》深度融合与三合一开源架构蓝图（KaTrain + RapaceGo + Zen）

- **制定时间**：2026-12-28
- **项目定位**：开源、非商业桌面围棋对弈/复盘/教学/研究工作台（`/mnt/s790/project/kata_rs`，5 Crate 纯 Rust + CPUI `0.4.3`）
- **默认标准**：默认**中国围棋规则**（数子法，分先黑贴三又四分之三子 / `7.5` 目）与**传统中国围棋术语**
- **衔接文档**：[RAPACEGO_INTEGRATION.md](file:///mnt/s790/project/kata_rs/docs/research/RAPACEGO_INTEGRATION.md)
- **性质**：纯架构设计文档，未改动 `crates/` 下任何源码；待当前 `wK:p2` 的 KaTrain 1:1 对齐（Wave 2–3）收尾验收后按本蓝图分阶段落地。

---

## 一、开源非商业定位、合规矩阵与默认规则术语规范

### 1.1 开源非商业定位与合规矩阵
用户已明确本项目**开源、不做商业软件**。在此前提下，非商业研究与社区资源可按显式许可声明合规接入，但仍严格守住原创实现与素材版权边界：

| 组件 / 资源 | 许可与来源 | 本项目策略 | 合规要求 |
|---|---|---|---|
| `kata_rs` 核心代码 | 开源（Clean-room Rust 重写） | 全部算法、UI 与数据结构由 Rust/CPUI 原创实现 | 严禁拷贝商业软件源码/二进制资源 |
| KataGo / `llama.cpp` | MIT | 原生子进程对接与按需下载 | 保留上游版权说明 |
| `LoGos-7B`（`YichuanMa/LoGos-7B`） | 模型卡 Apache-2.0，训练数据 **CC BY-NC 4.0** | **允许**在开源非商业版提供一键按需下载入口 | 下载面板与 README 显式标注「CC BY-NC 4.0，仅限非商业学习研究」 |
| **Kogo's Joseki Dictionary (KJD)** | 社区非商业条款（禁止未经授权商用，要求署名回链） | **允许**用户按需下载或手动导入；仓库本体仅内嵌精简自研/CC0 基础定式起步树 + 通用 SGF 定式索引器 | 保留 SGF 文件头原始版权声明与官方回链，UI 显示出处署名 |
| 用户自有 `.sgf` / `.zgf` / 题集 | 用户本地数据 | 通用解析器加载，仅本地只读/sidecar 持久化 | 绝不上传用户棋谱 |
| 商业《天頂の囲碁（Zen）》资产 | 专有商业版权 | **严格排除**：零美术/立绘/台词/音效/题库/定式数据拷贝 | 仅吸收通用围棋软件交互范式与功能理念 |
| `.ref/RapaceGo` 内 `go_stone_*.wav` / `go_capture.wav` | 未声明开源许可（「九宫争鼎开发包」） | **严格排除**：继续使用 `kata_rs` 既有 MIT 音效 | 永不复制进仓库或发布包 |
| OGS 在线定式数据库抓取数据 | 平台受限数据（非开源静态 SGF） | **严格排除**：不做全量爬取或内嵌导出包 | 如需联网仅在用户触发的合规 API 边界内访问 |

### 1.2 默认规则与传统中国围棋术语规范（全项目统一标准）

- **默认规则**：默认采用**中国围棋规则（数子法，`Ruleset::Chinese` / `"chinese"`）**，分先默认贴目 **`7.5`（黑贴三又四分之三子）**，让子对局自动贴目 **`0.5`**；日本规则、韩国规则、AGA 规则、明清古谱（座子还棋头）等仍完整保留为可选切换项。
- **传统中国围棋术语对照表**（覆盖全应用 UI、i18n 覆写、讲棋提示词与文档，彻底避免日文直译词与生硬英文缩写）：

| 类别 | 统一中文标准术语 | 替代的旧词 / 日文直译 / 缩写 |
|---|---|---|
| 阶段与复盘 | `布局` | 开局、布石 |
| 阶段与复盘 | `中盘` | — |
| 阶段与复盘 | `官子` | 终盘 |
| 阶段与复盘 | `复盘研棋` | 検討モード |
| 阶段与复盘 | `棋谱解析` | 棋譜解析 |
| 阶段与复盘 | `试下推演` | Draft / 自由検討 |
| 阶段与复盘 | `变化图` | PV（界面文案与中文解说中统一写作「变化图」） |
| 阶段与复盘 | `着点 / 落点` | — |
| 阶段与复盘 | `失目 / 损目` | — |
| 阶段与复盘 | `和棋` | Jigo |
| 着法评价 | `妙手 (!!)`、`好手 (!)`、`缓手 (?!)`、`疑问手 (?)`、`恶手 / 败着 (??)`、`鬼手 / 官子妙手` | 悪手、疑問手 |
| 定式与学习 | `定式大全` | 定石事典 |
| 定式与学习 | `布局研究` | 布石研究 |
| 定式与学习 | `死活道场` | 詰碁道場 |
| 定式与学习 | `死活题 / 手筋题 / 官子题` | 詰碁 |
| 定式与学习 | `指导棋` | 指導碁 |
| 定式与学习 | `分阶提示` | ヒント |
| 对局与赛制 | `分先 / 让先 / 让子` | — |
| 对局与赛制 | `停一手（虚着）` | — |
| 对局与赛制 | `提子 / 打劫 / 劫材 / 粘劫` | — |
| 对局与赛制 | `段位认定赛` | レーティング戦 / 棋力判定 |
| 对局与赛制 | `十番棋 / 擂台升降赛` | 七番胜负 |
| 对局与赛制 | `拟人棋风模型` | Human SL 模型 |

- **现网代码落地点清单**（当前 `wK:p2` 正在执行 Wave 2，严禁并发改动 `crates/`；待 Wave 2 收尾后立即并入）：
  1. [config.rs](file:///mnt/s790/project/kata_rs/crates/kata-core/src/config.rs)：`default_rules()` 改为 `"chinese"`，`default_komi()` 改为 `7.5`（同步更新默认模板 JSON）。
  2. [types.rs](file:///mnt/s790/project/kata_rs/crates/kata-core/src/types.rs)：`Ruleset` 的 `#[default]` 改为 `Chinese`，`parse()` 未知兜底保持兼容并核查默认值。
  3. [store.rs](file:///mnt/s790/project/kata_rs/crates/kata-core/src/i18n/store.rs) + `crates/kata-core/assets/locales/*.json`（原 `.po` 与 `extra.rs/lookup_override` 已统一合并迁移为 10 语种 JSON 语言包）：保留全部传统中文围棋术语（如 `Opening` → `布局`、`Endgame` → `官子`、`Info:PV` → `变化图: {pv}`、`human model*` → `拟人棋风模型` 等），并支持 `~/.katrain/locales/<lang>.json` 运行时热覆盖。
  4. [modals/mod.rs](file:///mnt/s790/project/kata_rs/crates/kata-ui/src/views/modals/mod.rs)：新对局弹窗默认选中**中国规则**与 `7.5` 目（让子自动联动 `0.5`），切换规则时自动联动默认贴目（中国 `7.5` / 日韩 `6.5`）。
  5. [kata-ui/src/i18n.rs](file:///mnt/s790/project/kata_rs/crates/kata-ui/src/i18n.rs)：逐项审查全部中文 `UI_EXTRA` 词条，统一对齐上表传统中国围棋术语。
  6. [tools.rs](file:///mnt/s790/project/kata_rs/crates/kata-mcp/src/tools.rs)：`new_game` schema 描述与默认参数改为 `ruleset: "chinese"`、`komi: 7.5`。

---

## 二、《天頂の囲碁（Zen）》招牌功能映射与去重矩阵

> 标注约定：**`[已有]`**（`kata_rs` 主干已具备）、**`[重叠·整合]`**（与 `RAPACEGO_INTEGRATION.md` 同向合流）、**`[净新增]`**（Zen 带来的独有高价值能力）。

### 2.1 深度棋谱分析（复盘研棋 / 棋谱解析）
| # | 功能 | 状态与来源 | 融合设计要点 |
|---|---|---|---|
| Z1 | 恶手 / 疑问手 / 缓手 / 好手 / 妙手自动标注与跳转 | **`[净新增]`** | 按失目/胜率波动与候选反差自动标注 `!!` / `!` / `?!` / `?` / `??`；同时呈现在走势图、手数列表与棋盘末手角标，并提供「上一恶手 / 下一恶手」快捷键一键跳转关键转折点 |
| Z2 | 试下推演（多变化探索）+ 实战/AI 变化对比 | **`[重叠·整合]`** | 复用 RapaceGo 的试下快照模式，任意回看手无污染进入变化推演；新增「实战变化 vs AI 推荐变化」并排目差/局部得失对比条 |
| Z3 | 五维棋力诊断雷达与长期成长曲线 | **`[净新增]`** | 基于 [report.rs](file:///mnt/s790/project/kata_rs/crates/kata-ai/src/report.rs) 既有分阶段失目与前五候选命中率，聚合输出**布局 / 战斗 / 大局 / 官子 / 稳定度**五维雷达及跨盘趋势曲线 |
| Z4 | `.zgf` 棋谱导入兼容 | **`[净新增]`** | 在 [formats.rs](file:///mnt/s790/project/kata_rs/crates/kata-core/src/sgf/formats.rs) 既有 `.ngf` / `.gib` 旁补齐 Zen 常用 `.zgf` 解析，方便老玩家迁移历史棋谱 |

### 2.2 围棋定式与布局库（定式大全 / 布局研究）
| # | 功能 | 状态与来源 | 融合设计要点 |
|---|---|---|---|
| Z5 | 8 对称归一化（D4 群）角部定式识别 | **`[净新增]`** | 对棋盘四角执行 4 旋转 × 2 镜像规范化哈希匹配；落子实时识别星位/小目/三三/高目/目外等定式族，侧栏列出后续分支及分类标签（`正着` / `变招` / `骗招` / `AI 新型`） |
| Z6 | AI 现代定式目差体检 | **`[净新增]`** | 在定式树节点上叠加 KataGo 实时/缓存评估值与目差偏移，直观分辨哪些经典定式依然成立、哪些已被现代 AI 判定亏目，点击任意分支即可在棋盘推演 |
| Z7 | 定式闯关记忆训练（Joseki Drill） | **`[净新增]`** | 按定式家族（点三三、雪崩、芈氏飞刀等）出题演练，偏离分支即提示正着，并可联动 `LoGos` 解释扳/挡/退背后的棋理 |
| Z8 | 通用 SGF 定式树索引与 KJD 按需接入 | **`[净新增]`** | 仓库内置精简 CC0/自研基础定式起步树；支持按需一键下载 **Kogo's Joseki Dictionary**（保留署名声明）或导入任意用户自有 `.sgf` 定式/布局库 |

### 2.3 围棋教学与「死活道场」（指导棋 / 分阶提示 / 死活手筋）
| # | 功能 | 状态与来源 | 融合设计要点 |
|---|---|---|---|
| Z9 | 三层「分阶提示」教学 | **`[净新增]`** | ① **方向层**：棋盘框出 5×5 急所热区 + `LoGos` 一句话方向提示（不泄露坐标）；② **选点层**：亮出前 3 候选着点供自选权衡；③ **揭晓层**：公布最佳着 + 变化图 + 完整解说 |
| Z10 | 死活道场（死活题 / 手筋题 / 官子题 SGF 题库） | **`[净新增]`** | 导入任意分级 SGF 题集，支持按难度/主题刷题、记录正确率与错题本 |
| Z11 | **实战恶手一键生成专属错题 + KataGo 动态应手 + SM-2 复习**（核心王牌） | **`[净新增]`** | 复盘遇大恶手/死活漏算时，复用 [tsumego.rs](file:///mnt/s790/project/kata_rs/crates/kata-core/src/tsumego.rs) 自动套上外围封锁框架，提取为独立错题；答题时用「SGF 预设树 + KataGo ROI 动态顽强应手」混合裁判，即便走出题库未收录的偏招也能被精准反击；按 SM-2 间隔重复算法安排复习队列 |
| Z12 | 指导棋撤回联动 `LoGos` 实时点拨 | **`[重叠·整合]`** | 既有指导棋模式触发坏棋撤回时，不再仅弹「损 X 目」，而是自动叠加简短 `LoGos` 棋理点拨与一阶热区引导 |

### 2.4 段位认定赛与「十番棋 / 擂台升降赛」
| # | 功能 | 状态与来源 | 融合设计要点 |
|---|---|---|---|
| Z13 | 本地 Glicko-2 / Elo 段位认定赛 | **`[净新增]`** | 基于 [rank.rs](file:///mnt/s790/project/kata_rs/crates/kata-ai/src/rank.rs) `18K → 9D` 与拟人棋风模型档位，维护本地档案、Glicko-2 评分及不确定度 `RD`，按对局结果自动升降级/段 |
| Z14 | 「十番棋 / 擂台升降赛」与让子关阶梯挑战 | **`[净新增]`** | 打造原创阶梯式挑战模式（如让四子关、让二子关、分先十番棋及多棋风虚拟对手擂台升降，**零抄袭 Zen 角色与立绘**），记录连胜进度与徽章成就 |
| Z15 | 双轨棋力评定与可导出对局战报卡 | **`[净新增]`** | 并列展示「对局战绩段位」与「复盘精准度推算棋力」；对局结束可由纯 CPU 画布渲染并导出 PNG/SVG 战报卡（胜率曲线缩略图、妙手/败着、五维评分、段位变动） |
| Z16 | AI 巅峰 / 跨时代棋风自战参考谱 | **`[已有/增强]`** | 既有 AI vs AI 对局能力基础上，新增一键「高段自战 / 古典棋风 vs 现代 AI」预设（复用拟人棋风模型的 `proyear_*` / `preaz`）自动生成学习参考谱 |

---

## 三、五 Crate 融合架构设计（严守零 `cpui` 边界）

> **架构红线**：`kata-core`、`kata-engine`、`kata-ai`、`kata-mcp` 以及 `kata-ui/src/{actions.rs,controller.rs,controller/*,view_model.rs,board_geometry.rs}` **严禁引入 `cpui`**。

### 3.1 `crates/kata-core`
1. **格式扩展**：[formats.rs](file:///mnt/s790/project/kata_rs/crates/kata-core/src/sgf/formats.rs) 新增 `.zgf`（Zen SGF 变体）解析器与单测，统一落盘为 `Game` 结构，沿用既有编码检测与 `.ngf`/`.gib` 路由；缺省规则一律遵循中国规则（`chinese` / `7.5` 目）。
2. **定式引擎（新建 `src/joseki/`）**：
   - `mod.rs`：定式库元信息（来源、许可声明、署名链接、版本哈希）与统一查询入口；
   - `symmetry.rs`：D4 群 8 对称坐标变换与角部局部盘面（如 9×9 / 11×11 象限窗口）规范化哈希 `CornerCanonicalKey`；
   - `index.rs`：通用 SGF 定式树索引器，将 SGF 节点解析为 `JosekiNode`（分类枚举 `Standard` / `Variation` / `Trick` / `AiModern`、备注、后续分支及可选缓存评估值 `cached_score_lead`）；
   - `drill.rs`：定式闯关会话状态机（目标定式族、随机/轮询分支、错步判定与提示计数）。
3. **死活道场（新建 `src/dojo/`）**：
   - `mod.rs` / `problem.rs`：`DojoProblem`（题源 ID、主题 `LifeDeath` / `Tesuji` / `Endgame` / `Ko` / `FromMistake`、难度 `18K..9D`、先手方、ROI 矩形、`setup` 初始棋盘、参考正解/变招树、原棋局指纹引用）；
   - `srs.rs`：标准 SM-2 间隔重复调度器（`ease_factor`、`interval_days`、`reps`、`lapses`、`next_due_ms`、`review_rating: Again | Hard | Good | Easy`）；
   - `extract.rs`：错题提取器，直接复用 [tsumego.rs](file:///mnt/s790/project/kata_rs/crates/kata-core/src/tsumego.rs) 外围死活封锁框架，从指定实战节点裁剪目标角/边并生成自包含 `DojoProblem`（校验不破坏活棋边界、保留 `game_gen` 溯源）。
4. **段位与成长档案（新建 `src/rating/`）**：
   - `mod.rs` / `glicko2.rs`：纯数学 Glicko-2 实现（`rating`、`rd`、`volatility`、期次结算及段位映射）；
   - `campaign.rs`：`CampaignProgress`（十番棋 / 擂台升降赛 / 让子关进度、预设对手棋风档位与让子/贴目参数）；
   - `profile.rs`：本地 `PlayerProfile` 持久化（原子写入，与 `records.rs` 同级路径安全校验），聚合历盘五维雷达与双轨段位历史曲线。
5. **配置扩展（`src/config.rs`，全部 `#[serde(default)]` + `flatten extra`）**：
   - 默认 `game.rules = "chinese"`、`game.komi = 7.5`；
   - `JosekiConfig`：`enabled`、`active_pack_paths`、`show_ai_delta`、`corner_window_size`；
   - `DojoConfig`：`pack_dirs`、`daily_new_limit`、`default_judge_visits`、`auto_extract_blunder_loss`；
   - `RatingConfig`：`player_name`、`rating_file`、`track_game_history`、`default_campaign_id`。

### 3.2 `crates/kata-ai`
1. **着法标注与五维雷达（新建 `src/annotate.rs`）**：
   - `MoveAnnotation` 枚举：`Brilliant` (`!!`)、`Good` (`!`)、`Inaccuracy` (`?!`)、`Mistake` (`?`)、`Blunder` (`??`)、`Normal`；
   - 可配置阈值判定器（同时考虑失目 `points_lost`、胜率跌落、以及相对次佳着差距判定唯一解/妙手）；
   - `find_turning_points(nodes) -> Vec<NodeId>`（供「上一恶手 / 下一恶手」跳转）；
   - `compute_skill_radar(report) -> SkillRadar`（基于 [report.rs](file:///mnt/s790/project/kata_rs/crates/kata-ai/src/report.rs) 阶段统计输出归一化 0–100 的五维分值：布局 / 战斗 / 大局 / 官子 / 稳定度，并给出复盘推算棋力估算区间）。
2. **三层分阶提示（新建 `src/hint.rs`）**：
   - `HintTier::Direction`：从前二候选着点计算 5×5 聚焦框（裁剪到棋盘边界），输出给 `CoachPipeline` 的结构化事实提示请求，严禁泄露精确坐标；
   - `HintTier::Candidates`：返回前 3 候选坐标（隐藏具体胜率排序或仅给档位标签，供棋手权衡）；
   - `HintTier::Reveal`：完整最佳着点、变化图链及 `LoGos`/规则化解析文本。
3. **混合死活裁判（新建 `src/dojo_judge.rs`）**：
   - 先查 SGF 预设分支树（命中标记为正解/预设变招则零延迟响应）；
   - 未命中分支时，构造局部 ROI 查询交由 KataGo 在 `tsumego_frame` 局面下计算最顽强反击着；
   - 通过 ROI 内目标棋块归属度（ownership）均值与目数跃迁判定 `Solved` / `Failed` / `Ko` / `Continue`，返回反击手坐标与变化说明。

### 3.3 `crates/kata-engine`
- **零重复造轮子**：全面复用既有 `KataGoClient`、ROI 分析请求（`allowMoves` / `avoidMoves`）以及 [RAPACEGO_INTEGRATION.md](file:///mnt/s790/project/kata_rs/docs/research/RAPACEGO_INTEGRATION.md) 中规划的 `CoachTransport`（`LocalLlamaProcess` + `OpenAiCompatClient`）。
- **下载目录扩展（`src/download.rs`）**：在既有 `MODEL_CATALOG`（保持 CN IP 自动镜像回退）下增补可选非商业扩展条目：
  - `LoGos-7B` 量化 GGUF（附带 `license_notice: "CC BY-NC 4.0（仅非商业学习研究）"` 与 SHA256 校验）；
  - 可选 `Kogo's Joseki Dictionary`（附带非商业条款与作者署名链接回链校验）及精简基础定式/入门死活 SGF 包。
- **异步不变量**：所有定式 AI 体检、死活动态应手、分阶提示、战报复盘均携带 `game_gen` / `session_id` / `node_id` 与取消令牌，切题/退出试下推演即丢弃过期结果。

### 3.4 `crates/kata-ui`（CPUI `0.4.3`）
- **无 `cpui` 控制器子模块**：
  - `controller/joseki.rs`：四角实时匹配、分支推演、定式体检缓存触发、定式闯关推进；
  - `controller/dojo.rs`：题库扫描、错题抽取（调 `dojo::extract`）、混合裁判状态机、SM-2 结算与持久化；
  - `controller/rating.rs`：段位认定赛结算、十番棋 / 擂台升降赛 / 让子关启动与推进、五维雷达汇总与自战参考谱预设；
  - `controller/hint.rs`：三层分阶提示状态机（切换节点自动重置回 `None` 态）。
- **CPUI 视图层（严格遵循 `ui.sheet` / `512px ui.dialog` / `MODAL_IDS` 契约）**：
  - **分析标注与对比**：`movetree.rs` / `graph.rs` / `board/overlays.rs` 叠加 `!!`/`!`/`?!`/`?`/`??` 标注；绑定「上一恶手 / 下一恶手」快捷键；试下推演模式补充实战 vs AI 变化对比条。
  - **定式大全与闯关**：`studio.rs` 新增「定式」页签（实时显示当前角部定式名、分类徽章、AI 目差体检值），完整定式树浏览/下载/闯关入口放入 `ui.sheet`（`DLG_JOSEKI`）。
  - **死活道场**：独立全幅视图或 `ui.sheet`（`DLG_DOJO`），复盘/报告/指导棋页面新增「转为错题」一键按钮，并展示 SM-2 今日待复习计数。
  - **分阶提示叠加层**：顶部/右侧紧凑「提示」按钮按阶梯递进（1→2→3），棋盘 `overlays.rs` 渲染 5×5 半透明急所热区框与前三候选圈。
  - **段位认定赛 / 十番棋 / 擂台升降赛 / 五维战报卡**：`ui.sheet`（`DLG_RATING`）展示段位曲线、挑战关卡及纯 CPU 矢量五维雷达图；赛后提供战报卡预览与纯 CPU 离屏 PNG 导出。
  - **Esc 守卫与状态隔离**：`DLG_JOSEKI`、`DLG_DOJO`、`DLG_RATING`、`DLG_BATTLE_CARD` 全部注册至 `MODAL_IDS`；`ui.table` 采用延迟动作收集，`ui.file_dialog_result` 无条件轮询；所有单测使用临时目录，绝不触碰真实 `~/.katrain`。

### 3.5 `crates/kata-mcp` 生态扩展（零 `cpui`）
在既有 14 工具 / 4 资源及 [RAPACEGO_INTEGRATION.md](file:///mnt/s790/project/kata_rs/docs/research/RAPACEGO_INTEGRATION.md) 规划基础上增量扩展：
- **默认约定**：`new_game` 默认 `ruleset: "chinese"`、`komi: 7.5`。
- **新增工具**：
  - `joseki_lookup`：返回当前盘面四角 D4 归一化匹配的定式名称、后续分支分类与 AI 目差体检值；
  - `progressive_hint`：参数 `tier: 1 | 2 | 3`，返回热区框 + 事实提示 / 前 3 候选着点 / 完整变化图；
  - `dojo_extract_mistake`：将指定节点经 `tsumego_frame` 提取为 `DojoProblem` 并写入错题本；
  - `dojo_next_problem`：拉取今日 SM-2 到期题目及初始局面；
  - `game_annotations`：返回整盘 `!!`/`!`/`?!`/`?`/`??` 标注列表与关键转折手；
  - `player_skill_radar`：返回本地档案双轨段位与五维能力分值。
- **新增资源**：
  - `kata://joseki/current`
  - `kata://dojo/queue`
  - `kata://profile/rating`

---

## 四、三合一统一演进总路线图（KaTrain + RapaceGo + 天頂 Zen）

本路线图将 [RAPACEGO_INTEGRATION.md](file:///mnt/s790/project/kata_rs/docs/research/RAPACEGO_INTEGRATION.md) 的 Phase 1–3 与 Zen 四大板块整合为冲突最小化的并行轨道，待 Wave 2–3 收尾验收后依次推进：

### Phase A：讲棋内核 + 棋谱库 + 中国规则默认与术语统一 + 复盘升级（P0）
*目标：先完成中国规则 `7.5` 与传统术语统一，夯实「大白话讲棋 + 棋谱管理 + 深度复盘标注」地基。*

| 并行轨道 | 独占目录 | 核心交付与验收 |
|---|---|---|
| Track A1（Core） | `crates/kata-core/src/{sgf/patch.rs,sgf/formats.rs,records.rs,tree/mod.rs,types.rs,config.rs,i18n/extra.rs}` | `chinese` / `7.5` 默认规则与术语覆写（`布局`/`官子`/`变化图`/`拟人棋风模型`）、`CA[]` 优先双向编码、原子写、`.bak`、原位 `C[]` 补丁、`RecordLibrary`、`BranchTrash`、`mainline_sig`、`AncientArea` 座子、`.zgf` 解析、`CoachConfig`/`RecordsConfig` |
| Track A2（Engine） | `crates/kata-engine/src/{diagnostics.rs,coach_client.rs,updater.rs,local.rs,download.rs}` | 权重代际识别、多 GPU 自检、`CoachTransport`（LocalLlama + OpenAiCompat + 脱敏）、手动更新检查、`LoGos-7B` 非商用目录项 |
| Track A3（AI） | `crates/kata-ai/src/{coach/*,annotate.rs}` | `facts`/`verdict`/`prompt`/`sanitize`/`model`/`service` + `MoveAnnotation`（`!!`..`??`）、转折点定位、五维雷达计算（讲棋提示词统一中国围棋术语） |
| Track A4（UI & MCP） | `crates/kata-ui/src/{actions.rs,i18n.rs,controller/{coach,records,draft}.rs,views/{controls/studio.rs,modals/{mod,records,coach_ask}.rs}}`、`crates/kata-mcp/src/*` | 试下推演、`eval_settled`、急救刷新、棋谱库 `ui.sheet`、`讲解`/`解说词` 页签、新对局默认中国规则 `7.5` 目与切换联动、恶手标星与一键跳转、MCP 默认 `chinese`/`7.5` 与 `explain_move`/`game_annotations`/`records_*` |

- **验收门槛**：默认配置/新对局/MCP 均为中国规则 `7.5` 目；GBK/Big5 往返与 `.zgf` 单测、路径穿越与脱敏单测、3200 位 `%` 清洗 `<5ms`、低 visits 不覆盖高值、`Offscreen` 明/暗双主题 PNG（棋谱库、讲棋页签、恶手标注走势图）零裁切。

### Phase B：定式大全 + 死活道场 + 三层分阶教学（P1）
*目标：补齐围棋学习与纠错闭环，打造「实战错题自动出题 + KataGo 动态应手」王牌差异化体验。*

| 并行轨道 | 独占目录 | 核心交付与验收 |
|---|---|---|
| Track B1（Core） | `crates/kata-core/src/{joseki/*,dojo/*,config.rs}` | D4 8 对称角部哈希、SGF 定式树索引与闯关状态机、`DojoProblem`、SM-2、基于 `tsumego.rs` 的错题抽取器 |
| Track B2（AI） | `crates/kata-ai/src/{hint.rs,dojo_judge.rs}` | 三层分阶提示（确保一阶零坐标泄露）、SGF+KataGo ROI 混合死活裁判 |
| Track B3（Engine） | `crates/kata-engine/src/download.rs` | 可选 KJD 非商业定式包与精简基础定式/入门死活题包按需下载与署名头保留校验 |
| Track B4（UI & MCP） | `crates/kata-ui/src/{controller/{joseki,dojo,hint}.rs,views/{board/overlays.rs,modals/{joseki,dojo}.rs}}`、`crates/kata-mcp/src/*` | 侧栏「定式」页签与 `DLG_JOSEKI`、死活道场 `DLG_DOJO`、复盘「转为错题」按钮、分阶提示热区叠加、指导棋撤回联动点拨、MCP `joseki_lookup`/`progressive_hint`/`dojo_*` |

- **验收门槛**：D4 8 对称旋转/镜像等价哈希单测、SM-2 间隔曲线与跨局抽取防越界单测、混合裁判偏招反击集成测试（mock KataGo）、一阶提示无坐标泄露断言、`Offscreen` PNG（定式页签、5×5 提示热区、死活道场界面）。

### Phase C：段位认定赛 + 十番棋 / 擂台升降赛 + 成长战报 + OGS 可选（P2）
*目标：提供长期练棋正反馈体系与可选在线长期对局/观战。*

| 并行轨道 | 独占目录 | 核心交付与验收 |
|---|---|---|
| Track C1（Core） | `crates/kata-core/src/{rating/*,config.rs}` | Glicko-2 算法、十番棋 / 擂台升降赛 / 让子关配置、`PlayerProfile` 原子持久化与五维历史聚合 |
| Track C2（Engine, optional `ogs`） | `crates/kata-engine/src/ogs/*` | OGS 匿名观战拉谱、OAuth2+PKCE、REST 长期对局、429 指数退避 |
| Track C3（UI & MCP） | `crates/kata-ui/src/{controller/{rating,ogs}.rs,views/modals/{rating,battle_card,ogs}.rs}`、`crates/kata-mcp/src/*` | `DLG_RATING`（段位曲线/十番棋/擂台升降赛/自战预设）、纯 CPU 五维雷达战报卡与 PNG 导出、OGS `ui.sheet` + **活跃对局内核层硬阻断全部引擎/AI/Coach**、MCP `player_skill_radar` 与只读 `ogs_fetch_game` |

- **验收门槛**：Glicko-2 数值收敛与区间边界单测、战报卡 `Offscreen` PNG 导出视觉核验、活跃 OGS 对局零引擎请求泄漏测试、跨平台（macOS ARM64 / Linux / Windows GNU）`cargo check` 与 clippy 零警告。
