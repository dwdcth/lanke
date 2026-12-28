# RapaceGo（玄清围弈）深度调研与 `kata_rs` 有机融合设计文档

- **调研时间**：2026-12-28
- **调研对象**：`.ref/RapaceGo` @ `71ea28f`（tag `v0.1.31`，GitHub `https://github.com/Rapace7/RapaceGo`）
- **融合目标**：`/mnt/s790/project/kata_rs`（5 Crate 纯 Rust 架构：`kata-core` / `kata-engine` / `kata-ai` / `kata-ui` (CPUI `0.4.3`) / `kata-mcp`）
- **调研性质**：纯只读分析，未修改 `crates/` 下任何源码；本文件作为后续增量演进的架构蓝图与任务拆解依据。

---

## 一、项目概览、技术栈对比与合规红线

### 1.1 定位与架构对比
| 维度 | RapaceGo（玄清围弈 `v0.1.31`） | `kata_rs`（KaTrain RS） |
|---|---|---|
| 核心定位 | 双引擎协作：KataGo 算客观数值 + 本地 LoGos-7B 用大白话解释「为什么」 | KaTrain 完整原生 Rust 复刻 + 17 策略 AI + 10 语 i18n + `kata-mcp` Agent 接口 |
| 技术栈 | Electron `^44.5.1` + 原生 Canvas 2D / DOM（`main.js` 2,537 行、`preload.js` 118 行、`renderer/app.js` 9,559 行，`renderer/index.html` 771 行） | 纯 Rust 2024 + CPUI `0.4.3` 纯 CPU 原生渲染（零 WebView/GPU/Electron） |
| 运行时依赖 | 双 KataGo 子进程（`analyze` + `play/human`）+ 本地 `llama-server`（`127.0.0.1:8137` SSE） | 单/多 KataGo 进程（Local / Remote WS / Custom / Contribute）+ 独立内置下载器（CN IP 检测 + 镜像回退） |
| 国际化 | 仅简体中文硬编码（虽有 `README.en.md`） | 10 种语言内嵌上游 `.po` + 纯 CPU 矢量国旗 |
| 扩展生态 | 无 MCP / 无远程引擎 / 无 Contribute | `kata-mcp`（14 tools / 4 resources / 离线 mock）+ `Contribute` + `Remote WS` |
| 分发体积 | Electron 免安装包（Windows/macOS zip，未签名）+ 网盘 8.6 GB 懒人包 | 单体原生二进制（macOS ARM64 ~8.9 MB，自动按需下载引擎与模型） |

### 1.2 许可证与合规边界（必读）
1. **RapaceGo 本仓代码**：**MIT License**（`.ref/RapaceGo/LICENSE:1-21`）。可干净用 Rust/CPUI 重新实现其功能设计、算法思路与配置调优；若直接拷贝大段文案须保留 MIT 声明。
2. **KataGo / `llama.cpp`**：均为 MIT，可安全对接。
3. **LoGos-7B（`YichuanMa/LoGos-7B`）合规红线**（`.ref/RapaceGo/LICENSE:35-38`、`README.md:721-723`）：模型卡虽标 Apache-2.0，但其项目 README 声明训练数据为 **CC BY-NC 4.0（仅研究/非商业用途）**。**严禁**随商业产品打包分发；若在 UI 提供下载入口，必须显式提示非商用研究许可。
4. **音频素材版权红线**（`.ref/RapaceGo/renderer/app.js:6240`）：RapaceGo 的 `assets/audio/go_stone_0..4.wav`（含未使用的 `go_capture.wav`）注明「素材取自九宫争鼎开发包」，未在 `LICENSE` 声明开源许可。**严禁拷贝这些 WAV 文件**，继续保留 `kata_rs` 既有 MIT 音效。
5. **上游来源致谢**：RapaceGo 自身形势雾配色/Gamma/死子透明度源自 KaTrain（MIT，`renderer/app.js:6601-6612`），打劫判据采用 Sabaki `@sabaki/go-board`（MIT，`renderer/app.js:2125-2145`）。

---

## 二、RapaceGo 全量功能盘点（52 项）与重叠度标注

状态标注：
- 实现态：`[已实现]` / `[仅规划/文档]` / `[遗留/未接线]`
- 与 `kata_rs` 关系：**`[已有/更强]`** / **`[部分重叠·有细节值得吸收]`** / **`[净新增]`** / **`[跳过]`**

### A. 棋盘、对弈、规则与分支树
| # | 功能 | 状态 | 与 `kata_rs` 关系 | `.ref/RapaceGo` 证据 |
|---|---|---|---|---|
| 1 | 9/13/19 路 + 中/日/韩/**明清古谱（座子+还棋头 `ancient-area`, `tax=ALL`）** | `[已实现]` | 中/日/韩 `[已有]`；**明清古谱 `[净新增]`** | `renderer/app.js:57-89`, `index.html:360-366` |
| 2 | 让子 2–9 子标准星位布局（让子自动白先、贴目归 0） | `[已实现]` | `[已有]` | `renderer/app.js:245-275,4703-4707` |
| 3 | `humanSLProfile` 三套档位（`rank_20k–9d` / `preaz` / `proyear_1800–2023`）热切换 | `[已实现]` | `[已有]`（`ai:human` / `ai:pro`） | `renderer/app.js:5711-5774`, `main.js:1203-1211` |
| 4 | 拟人落子配方 C（`humanPrior × exp(utility/0.5)`） | `[已实现]` | `[部分重叠]` | `renderer/app.js:5814-5867`, `main.js:1204-1210` |
| 5 | `play` / `free` 摆棋切换 + 「接手确认」弹窗 | `[已实现]` | `[部分重叠]`（`kata_rs` 靠棋手卡直接切） | `renderer/app.js:4729-4788`, `index.html:745-767` |
| 6 | 棋规校验（提子/禁自杀/Sabaki 盘面级 `koFromBoard` 劫判据） | `[已实现]` | `[已有/更强]`（`kata-core/src/board.rs` 无预拦截缺陷） | `renderer/app.js:2103-2291` |
| 7 | **试下（Draft 草稿模式）**：任意回看点进入，快照保存/恢复，不污染树/SGF/时钟 | `[已实现]` | **`[净新增]`（P1）** | `renderer/app.js:2669-2777` |
| 8 | 停一手/悔棋/认输/AI 认输/**双 pass 2000v 终局数子结算** | `[已实现]` | `[部分重叠]`（双 pass 补全 + `at0`/`gameGen` 防串位值得吸收） | `renderer/app.js:664-696,2787-3056` |
| 9 | 计时器 5 档预设 + 读秒先扣后判 + 最后 10s 蜂鸣 + 超时判负 | `[已实现]` | `[部分重叠]`（按 `sideToMove(n-1)` 归属扣表防漂移值得吸收） | `renderer/app.js:6292-6582` |
| 10 | 真分支树（原地挂 `_p/_cs/_ex/_sc/_an`）+ 落子只走一手 | `[已实现]` | `[已有/更强]`（`kata-core` 原生 Arena `NodeId` 树） | `renderer/app.js:635-754,1199-1255` |
| 11 | 提升主变 + **独立确认窗删除分支 + `branchTrash` 按原下标撤销删除** | `[已实现]` | `[部分重叠]`（**可撤销删除+确认窗值得吸收**） | `renderer/app.js:964-1126,1938-1962` |
| 12 | 水平串珠树（默认折叠侧支/`+n` 角标/绿线来路链/放大弹窗/全部收起） | `[已实现]` | `[部分重叠]`（**折展与绿线高亮值得吸收**） | `renderer/app.js:1273-1962`, `index.html:328-346` |
| 13 | 早期分支设计草案（`12a` 后缀、`b` 键回岔口、旁支全盘讲解等） | `[仅规划/文档]` | `[部分参考]`（`move_label` 可选） | `docs/分支功能设计方案.md:11-23,110-120` |

### B. AI 讲解 / 本地 LLM（LoGos）—— **核心差异化净新增**
| # | 功能 | 状态 | 与 `kata_rs` 关系 | `.ref/RapaceGo` 证据 |
|---|---|---|---|---|
| 14 | **讲解这手**（三段式：结论→道理 SSE 流式打字机→KataGo 对照） | `[已实现]` | **`[净新增]`（P0）** | `renderer/app.js:8801-8955`, `index.html:88-99` |
| 15 | **推荐落点讲解**（逐点解释前 4 推荐点，单份快照 + 局面变化提示） | `[已实现]` | **`[净新增]`（P0）** | `renderer/app.js:8606-8799`, `index.html:106-114` |
| 16 | **全盘讲解**（复用 `.review.json` `cands` + 每 8 手落盘 `.coach.json` + 断点续讲 + `COACH_VER` + 主线指纹 `sg`） | `[已实现]` | **`[净新增]`（P0）** | `renderer/app.js:8985-9499` |
| 17 | **全盘讲解前双询问窗**（先问是否跳过胜率重算，再问续跑还是重跑） | `[已实现]` | **`[净新增]`（P0）** | `renderer/app.js:9118-9226`, `index.html:302-308` |
| 18 | **文本清洗与坐标校验**（流式温和清洗 / 定稿正则清洗 / `stripPercentClaims` / 前置 `coordOk` / 去重 / 自动重试） | `[已实现]` | **`[净新增]`（P0）** | `renderer/app.js:8234-8570` |

### C. 引擎、多显卡与权重管理
| # | 功能 | 状态 | 与 `kata_rs` 关系 | `.ref/RapaceGo` 证据 |
|---|---|---|---|---|
| 19 | **双 KataGo + 单 Llama 按需手动加载/卸载/暂停**（启动零显存） | `[已实现]` | **`[净新增]`（P1）**（`kata_rs` 现支持懒启动，缺顶栏状态灯菜单与显式卸载） | `main.js:500-544,887-928`, `renderer/app.js:5982-6140` |
| 20 | **急救「刷新」按钮**（释放卡死 `anaBusy`/`anaQueue`/错误态卸载重载） | `[已实现]` | **`[净新增]`（P1）** | `renderer/app.js:6154-6217`, `index.html:42-45` |
| 21 | 启动探针 + 自动重启(3 次) + **权重代际错误透传**（`newer/old/invalid version`） | `[已实现]` | `[部分重叠]`（**权重代际正则识别值得吸收**） | `main.js:619-670,705-792,1149-1164` |
| 22 | 双后端自动选型 + `.bin`/`.bin.gz` 通配 | `[已实现]` | `[部分重叠]`（支持 `.bin` 无压缩权重值得吸收） | `main.js:112-251,397-468,1914-1933` |
| 23 | **引擎与多显卡兼容性自检**（`katago version` + 全 GPU 排序 + `llama-server --list-devices`） | `[已实现]` | **`[净新增]`（P1）** | `main.js:1938-2151`, `renderer/app.js:7393-7452` |
| 24 | 权重自动扫描 + 最近 8 个自定义权重记忆 | `[已实现]` | `[部分重叠]`（`kata_rs` Wave 1/2 已加本地候选下拉） | `main.js:256-282,1887-1933,2355-2381` |
| 25 | 便携路径 + `pruneEngineLogs`（仅留 20 个日志） | `[已实现]` | `[部分重叠]` | `main.js:31-86,1762-1778` |
| 26 | `下载讲解模型.bat`（ModelScope + GitHub 3 分卷合并 + 精确字节校验） | `[已实现]` | `[跳过]`（Windows `.bat`，改为跨平台 `download.rs`） | `下载讲解模型.bat:1-175` |
| 27 | 多显卡懒人包分包方案 | `[仅规划/文档]` | `[跳过]`（8.6GB 网盘包不适合作代码仓分发） | `docs/懒人包多显卡版本规划.md:67-178` |

### D. 批量复盘与分析调度
| # | 功能 | 状态 | 与 `kata_rs` 关系 | `.ref/RapaceGo` 证据 |
|---|---|---|---|---|
| 28 | 整盘复盘（`analyzeTurns` 单次批量、三阶段、Top8 失误、`cands` 复用） | `[已实现]` | `[已有/更强]`（`kata-ai::report` 更完整；可补存 `cands` 供全盘讲解复用） | `renderer/app.js:4051-4625` |
| 29 | **复盘/讲解 Sidecar 持久化 + 主线指纹 `mainlineSig` + 头 400B 嗅探 `cv`** | `[已实现]` | **`[净新增]`（P0）** | `renderer/app.js:755-764,4456-4490,9011-9110`, `main.js:1458-1486` |
| 30 | 单飞分析调度 + 补算队列（上限 40）+ 25s 超时 + 6s 卡死自愈 | `[已实现]` | `[部分重叠]`（`kata_rs` 有优先级队列与 `terminate_all`） | `renderer/app.js:4999-5505` |
| 31 | **精度收敛门槛 `evalSettled`**（`< 0.9 * visits` 显示 `…` 且禁止低覆盖高） | `[已实现]` | **`[净新增]`（P1）** | `renderer/app.js:5527-5572` |

### E. 胜率条与可视化
| # | 功能 | 状态 | 与 `kata_rs` 关系 | `.ref/RapaceGo` 证据 |
|---|---|---|---|---|
| 32 | 实时胜率条（左黑右白，随回看切换） | `[已实现]` | `[部分重叠]` | `renderer/app.js:2470-2525`, `index.html:168-181` |
| 33 | 推荐点圈（Top 4）+「计算中… N」指示 | `[已实现]` | `[已有]` | `renderer/app.js:282-287,401-456,5068-5075` |
| 34 | 悬停变化图 PV（延迟 1s，最多 8 手） | `[已实现]` | `[已有]` | `renderer/app.js:6699-6765` |
| 35 | 形势雾 / 方块 + 死子变淡 | `[已实现]` | `[已有]` | `renderer/app.js:6607-6695` |
| 36 | 双纵轴走势图（自适应量程 + 失误圆点 + 当前手竖线） | `[已实现]` | `[已有]`（Wave 2 已加动态量程 + 点损曲线） | `renderer/app.js:6780-6906` |
| 37 | 盘面细节（四边坐标、手数、红三角末手标、回看分支预览框） | `[已实现]` | `[部分重叠]` | `renderer/app.js:353-539` |
| 38 | 手数列表（含 branches 角标、草稿标、`…` 收敛占位） | `[已实现]` | `[部分重叠]` | `renderer/app.js:6913-7024` |

### F. SGF、棋谱库与历史记录
| # | 功能 | 状态 | 与 `kata_rs` 关系 | `.ref/RapaceGo` 证据 |
|---|---|---|---|---|
| 39 | SGF 完整树读写（`AB/AW/AE`、变体、`zz` 题集） | `[已实现]` | `[已有/更强]` | `renderer/app.js:3148-3530` |
| 40 | **`C[]` 解说词展示与节点级原位补丁写回**（不重序列化全树）+ `zz` 题集计数 | `[已实现]` | **`[净新增]`（P1）** | `renderer/app.js:3532-3636,7026-7206` |
| 41 | **`CA[]` 优先编码检测 + 保持原编码写回 + 原子写盘 + `.bak` + 回收站联动** | `[已实现]` | `[部分重叠]`（Wave 1 已有 `chardetng`/`encoding_rs` 解码，缺 `CA[]` 优先/回写/原子写/`.bak`） | `main.js:1495-1720` |
| 42 | **本地棋谱库管理**（搜索/备注 `GN[]`/多选导入/覆盖 `.bak`/删联动/改棋手名/自定义目录迁移） | `[已实现]` | **`[净新增]`（P0）** | `main.js:1381-1415,1787-1830`, `renderer/app.js:3721-4035` |
| 43 | `records:rename`（联动改名 `.review`/`.coach`） | `[遗留/未接线]` | 并入 `RecordLibrary` 正式接线 | `main.js:1681-1701` |

### G. 在线对弈（OGS）
| # | 功能 | 状态 | 与 `kata_rs` 关系 | `.ref/RapaceGo` 证据 |
|---|---|---|---|---|
| 44 | OGS 联网对弈与匿名观战复盘（REST 长期对局、OAuth2+PKCE、对局中禁分析） | `[仅规划/文档]` | **`[净新增]`（P2，Phase 3 可选）** | `docs/OGS对弈方案.md:1-610`, `docs/OGS调研笔记.md:1-306` |

### H. UI / UX、系统集成与 QA
| # | 功能 | 状态 | 与 `kata_rs` 关系 | `.ref/RapaceGo` 证据 |
|---|---|---|---|---|
| 45 | 三栏布局 + 未开局 `noGame` 门禁 | `[已实现]` | `[部分重叠]` | `renderer/index.html:10-296`, `style.css:28-331` |
| 46 | 基于物理键码的快捷键（`Ctrl+Shift+D` 链路自检等） | `[已实现]` | `[已有]` | `renderer/app.js:7212-7345` |
| 47 | **手动检查更新**（GitHub `/releases/latest` + 网页兜底，默认零隐蔽联网） | `[已实现]` | **`[净新增]`（P1）** | `main.js:2167-2258`, `renderer/app.js:7477-7540` |
| 48 | Windows `.lnk` 快捷方式 / Electron 菜单 / Sticky 目录帮助页 | `[已实现]` | 帮助页可吸收；`.lnk`/Electron 菜单 `[跳过]` | `main.js:1321-1354,2467-2513` |
| 49 | 落子音效池（15 `Audio` 元素防掐断 + RMS 归一） | `[已实现]` | `[已有]`（禁拷 WAV 素材） | `renderer/app.js:6255-6284` |
| 50 | 多语言 i18n | `[未实现]` | `[已有/更强]`（`kata_rs` 已支持 10 语 `.po`） | `renderer/index.html:2` |
| 51 | 遗留小缺陷（`relaunchTimer` 未清、`chk-treenum` 未同步） | `[已实现]` | 仅警示 | `main.js:868`, `renderer/app.js:2553-2561` |
| 52 | `dev/` 95 个 Electron/CDP 测试与静态 lint 脚本 | `[已实现]` | `[跳过]`（Rust 已有类型检查 + 无头单测 + `cpui::Offscreen`） | `dev/README.md:36-85` |

---

## 三、值得铭记的工程精华（来自 RapaceGo 实测踩坑）

### 3.1 KataGo `engine.cfg` 实测调优（仅 8 行生效）
| 参数 | RapaceGo 取值 | 工程价值 |
|---|---|---|
| `reportAnalysisWinratesAs` | `SIDETOMOVE`（`engine.cfg:38`） | 统一轮走方视角，前端只换算一次 |
| `numAnalysisThreads` / `numSearchThreadsPerAnalysisThread` | `1` / `16`（`engine.cfg:106-107`） | 交互单局面优先低延迟 |
| **`nnMaxBatchSize`** | **`16`（原默认 64，`engine.cfg:168`）** | 避免 transformer 启动逐 batch 预热，**启动时间 7.9s → 2.9s**，搜索仅慢 ~10% |
| `nnCacheSizePowerOfTwo` / `nnMutexPoolSizePowerOfTwo` | `23` / `17`（`engine.cfg:188,190`） | 大转置缓存与低锁竞争 |
| `nnRandomize` | `true`（`engine.cfg:192`） | 对称方向随机化 |
- Human 权重启动必须传 `-override-config humanSLProfile=rank_3d`，否则 KataGo 会 FATAL 退出（`main.js:585-587`）。
- 复盘时 `reportDuringSearchEvery` 传 `1000000` 屏蔽中间帧（传 `0` 会报错，`main.js:1185-1210`）。

### 3.2 LoGos 讲棋 Prompt v10 防幻觉设计（核心方法论）
1. **权责硬隔离**：`COACH_VER = 10` —— 胜率/目差/优劣分级/对照点全部由 KataGo 与程序计算写入，LLM 只解释「为什么」（`renderer/app.js:7946,8042-8059`）。
2. **旁观讲棋人身份**：System Prompt 明确禁止代入对局方，显式区分 `X/O` 记录与 `1/-1/0` 矩阵及 A–T（跳 I）坐标（`renderer/app.js:7875-7880`）。
3. **预填（Prefill）控结构**：
   - 选点讲解用条件句预填：`如果黑棋下在C3，`（防模型把候选点当已落之手）；
   - 分析讲解传**含当前手**的盘面，并由程序按 `vGrade` 轮换插入口语结论开头（`renderer/app.js:7992-8060`）。
4. **程序计算「核对过的事实」紧贴预填句**：`posKind`（星位/小目/三三/几线/中腹）、`touchFacts`（八邻己/敌子，空角明示「未碰未挨」）、`cornerFacts`（四角 4×4 黑白子数），把「空位禁用碰/靠/挡/断/扳」写为独立规矩（`renderer/app.js:8088-8203`）。
5. **不把禁词当例句写进 Prompt**（7B 模仿强、越禁越写），改由流式温和清洗 `cleanCoachTextLive` 与定稿 `cleanCoachText` + 线性复杂度 `stripPercentClaims`（先判 `contains('%')`）+ 前置 `coordOk` 校验 + 连续句去重（≥8 字）完成（`renderer/app.js:8234-8449`）。
6. **`cache_prompt: true`**：全盘讲解复用共同前缀显著提速（`main.js:960-962`）。

### 3.3 关键不变量与防坑总结
- **Prompt 变更必升 `COACH_PROMPT_VERSION`**：否则 `.coach.json` 缓存锁死旧文本。
- **`coord_ok` 必须在拼装预填头之前校验**：否则永远为真。
- **「当前手数」≠「主线总手数」**：导出命名、全盘讲解范围、sidecar 读写上限一律以 `mainline_nodes()` 为准。
- **复用子节点 ≠ 换棋**：往前走复用已有子节点时恢复该节点讲解/分析，仅新建分支时清空。
- **所有异步任务（数子/讲解/分析/更新）必验 `game_gen` + `node_id` + `aborted`**。
- **严禁照搬 Electron `innerHTML` 拼接弹窗**（`renderer/app.js:9118-9140`；注：`main.js:1166` 为纯文本 `weightVersionComplain`）；CPUI 原生纯文本组件天然免疫 XSS。

---

## 四、五 Crate 有机融合架构设计

> 架构红线：`kata-core`、`kata-engine`、`kata-ai`、`kata-mcp` 及 `kata-ui/src/{actions.rs,controller.rs,controller/*,view_model.rs}` **严禁引入 `cpui`**。

### 4.1 `crates/kata-core`
1. **明清古谱规则**：`src/types.rs` 新增 `Ruleset::AncientArea`（映射 KataGo `"ancient-area"` + `tax: "ALL"`）与 `seat_stones(board_size) -> Vec<Move>`（NE/SW 黑、NW/SE 白、白先、不贴目）。
2. **SGF 原位补丁与编码保真**（新建 `src/sgf/patch.rs`）：
   - `index_sgf_nodes(text)`、`patch_comment_at_node(...)`、`patch_root_property(text, key, value)`（`GN`/`PB`/`PW`）、`count_root_trees(text)`；
   - `read_sgf_with_encoding(path)`（`CA[]` 优先于 `chardetng`）、`write_sgf_preserving_encoding(...)`（直接复用 `encoding_rs`，并返回 `unencodable_chars` 警告清单）；
   - `write_file_atomic(path, bytes)` + `backup_record_once(path)`（`.bak`）。
3. **本地棋谱库**（新建 `src/records.rs`）：
   - `RecordEntry`（含 `has_review`/`has_coach`/`coach_version`——仅读 `.coach.json` 前 400B 提取 `cv`）与 `RecordLibrary`（`list`/`read`/`save`/`import_files`/`rename` 联动 sidecar/`trash_delete` 联动回收/`set_note`/`set_players`/`save_review`/`read_review`/`save_coach`/`read_coach`/`migrate_dir`）。
   - 安全边界：`safe_record_name()` + `canonicalize` 验证不逃逸出 `root`。
4. **树与对局增强**（`src/tree/mod.rs`、`src/game/mod.rs`）：
   - `BranchTrash` + `delete_branch_undoable` + `restore_branch`（校验 `tree_gen` 防跨局错贴）；
   - `mainline_sig(&tree)`、`is_prefix_of_mainline(node)`、`mainline_divergence_at(node)`、`move_label(node)`；
   - `DraftSnapshot`（试下模式隔离快照）与 `pub game_gen: u64`。
5. **强类型配置扩展**（`src/config.rs`，全部 `#[serde(default)]` + `flatten extra`）：
   - `CoachConfig`：`backend`（`LocalLlama` / `OpenAiCompat` / `Disabled`）、`llama_server_path`、`model_path`、`port`、`temperature`、`max_tokens`、`api_base_url`、`api_model`、`api_key_env`（**只存环境变量名，不落盘明文 Key**）、`lazy_load`、`prompt_lang`；
   - `RecordsConfig`：`dir`、`tighten_comments`；
   - `EngineConfig` 增补：`lazy_start`、`settled_visit_ratio`（默认 `0.9`）；
   - `GeneralConfig` 增补：`last_update_check_ms`；
   - `OgsConfig`（Phase 3 预留）：`enabled`、`client_id`、`api_base`、`poll_interval_secs`、`enforce_disable_analysis`（**默认 `true` 硬锁**）。

### 4.2 `crates/kata-engine`
1. **硬件与版本自检**（新建 `src/diagnostics.rs`）：
   - `classify_weight_version_error(stderr_line)`（命中太新/太旧/无效权重）；
   - `probe_katago_backend(exe)`（`katago version`，15s 超时）；
   - `probe_llama_devices(exe)`（`llama-server --list-devices`，20s 超时）；
   - `detect_system_gpus()`（跨平台枚举全部 GPU 并按 `NVIDIA > AMD > Apple > Intel` 排序，给出精确构建包建议）。
2. **流式 LLM 客户端**（新建 `src/coach_client.rs`）：
   - `pub trait CoachTransport: Send + Sync`（`health_check` + `stream_completion` 接收 `cancel: &AtomicBool`）；
   - `LocalLlamaProcess`（`127.0.0.1` 回环 `/health` 3m 轮询 + SSE `/completion` + `cache_prompt: true` + 退出强杀防孤儿）；
   - `OpenAiCompatClient`（复用 `ureq` + TLS，Bearer Token 从 env/Keyring 注入，非回环强制 HTTPS）；
   - 全局 `redact_secrets()` 掩码 `Bearer ...` / `sk-...` / `api_key=...`。
3. **手动检查更新**（新建 `src/updater.rs`）：`check_latest_release`（GitHub API `/releases/latest` + 网页兜底，仅用户点击触发，复用 `download.rs` TLS）。
4. **`local.rs` 增强**：stderr 接入权重代际分类；支持 `unload` / `pause` / `resume`；支持 `.bin` 无压缩权重识别。
5. **（Phase 3）`src/ogs/`**（可选 Cargo feature `ogs`）：REST 长期对局 + 匿名观战 + OAuth2 PKCE + 429 指数退避。

### 4.3 `crates/kata-ai`
新建纯计算、零 IO 模块 `src/coach/`（100% 可单元测试）：
- `facts.rs`：`position_kind`、`touch_facts`、`corner_facts`
- `verdict.rs`：`VerdictGrade`、`hand_verdict`、`verdict_lead`（确定性轮换词池）、`best_point_note`
- `prompt.rs`：`COACH_PROMPT_VERSION`、`build_explain_prompt`、`build_pick_prompt`（支持多语言模板；外部 SGF 注释/棋手名以边界符隔离防注入）
- `sanitize.rs`：`strip_percent_claims`（线性复杂度）、`clean_coach_text`、`dedupe_repeat_sentences`、`trim_coach_tail`、`coord_ok`、`is_usable`
- `model.rs`：`CoachRecordFile`、`CoachEntry`、`PickSnapshot`、`batch_ask_plan`
- `service.rs`：`CoachPipeline`（单通道互斥、`cancel`、`game_gen` 校验、`aborted` 不入库）

### 4.4 `crates/kata-ui`（CPUI `0.4.3`）
- **无 `cpui` 层**（`actions.rs` / `bus.rs` / `controller/{coach,records,draft,ogs}.rs` / `view_model.rs`）：
  - 新 `UserAction`：`LoadEngineGroup` / `UnloadEngineGroup` / `PauseAnalysis` / `ResumeAnalysis` / `RefreshEngine` / `RunCompatCheck` / `CheckAppUpdate`、`ToggleDraftMode` / `RequestDeleteBranch` / `ConfirmDeleteBranch` / `UndoDeleteBranch`、`OpenRecord` / `SaveCurrentToRecords` / `ImportRecords` / `RenameRecord` / `DeleteRecord` / `SetRecordNote` / `SetRecordPlayers` / `SaveCommentAtCurrent`、`ExplainCurrentMove` / `ExplainTopPicks` / `StartBatchCoach` / `StopBatchCoach` / `CancelCoach`、`RequestTerminalScore`。
  - 内核级守卫：`eval_settled`（`< 0.9 * visits` 显示 `…` 不覆盖高 visits）、双 pass 2000v 终局数子、回看态禁悔棋/停一手、有手数开新局/读谱二次确认、计时器按 `sideToMove(n-1)` 归属；Phase 3 活跃 OGS 对局态在内核层硬阻断一切引擎/AI/Coach 调用。
- **CPUI 视图层**：
  - 大面板（棋谱库表格、放大分支树、OGS 列表）一律走 **`ui.sheet(...)`** 或全屏覆盖层，不硬塞进 `512px` `ui.dialog`；
  - 所有新弹窗/抽屉（`DLG_RECORDS`, `DLG_BATCH_ASK_REVIEW`, `DLG_BATCH_ASK_COACH`, `DLG_CONFIRM`, `DLG_TREE_ZOOM`, `DLG_OGS`）纳入 `MODAL_IDS` 与 Esc 守卫；
  - `ui.table` 延迟动作收集 + `ui.key(stable_id, ...)` + `ui.file_dialog_result` 无条件每帧轮询 + `*_autofilled` 防抢输入；
  - 顶栏增加紧凑 `KataGo` / `Coach` 双状态灯菜单 + 急救「刷新」键 + `● 试下中` 徽标；
  - 右栏 `studio.rs` 扩展 `讲解(Coach)` 与 `解说词(Comment)` 页签；棋手卡支持直改姓名写回 `PB`/`PW`；
  - `movetree.rs` 保留正交石面渲染，叠加默认折叠侧支、`+N`/`▾` 角标、绿线来路高亮、删除确认窗与放大视图。

### 4.5 `crates/kata-mcp` 生态扩展（零 `cpui`）
在现有 14 工具 / 4 资源基础上增量扩展（完全向后兼容）：
- **工具**：`explain_move`（**无 LLM 也能返回完整结构化几何事实包**，外部 Agent 即可实现零幻觉讲棋！）、`explain_candidates`、`records_list` / `records_open` / `records_save`、`edit_comment`、`diagnose_engine`、`branch_action`（含 `undo_delete_branch` / `draft_toggle`）；Phase 3 仅暴露**匿名只读** `ogs_fetch_game`（严禁暴露对局代打工具）。
- **资源**：`kata://game/coach_facts`、`kata://game/comments`、`kata://records/index`。

---

## 五、取舍清单（明确不照搬项）

| 跳过项 | 原因 |
|---|---|
| Electron / Node / Chromium / `preload.js` | `kata_rs` 为纯 Rust + CPUI 原生桌面，无 WebView 开销 |
| `dev/` 下 95 个 CDP/DOM/IPC 脚本 | Rust 编译期类型检查 + 无头 `AppController` 单测 + `cpui::Offscreen` 更高效可靠 |
| `.bat` / `.ps1` / Windows `.lnk` 快捷方式 | `kata_rs` 已内置跨平台 `download.rs` 下载与镜像回退 |
| 8.6 GB 多显卡懒人包 | 按平台/后端按需下载更轻量且避免 1.18.1 / 1.18.2 分裂 |
| 重复的 AI 对弈与简化复盘报告 | `kata-ai` 已有 17 策略 + ELO 标定 + 分阶段复杂度/Top5 报告 |
| 手工 GBK/Big5 反查表 | `kata-core` 已有 `chardetng` + `encoding_rs` 原生双向转码 |
| 硬编码中文 UI / `innerHTML` 拼接 | 保留 10 语 `.po` 与 CPUI 纯文本组件 |
| `go_stone_*.wav` / `go_capture.wav` | 来源为第三方开发包，未声明开源许可 |
| OGS 实时快棋 WebSocket / 机器人 / 题集跳题 | 维护重、防作弊边界复杂；仅保留长期对局与匿名观战选项及「第 N/M 题」计数 |

---

## 六、分阶段实施路线图

> 当前 `wK:p2` 正在执行 KaTrain 1:1 对齐 Wave 2（`kata-ui`），Phase 1 可在 Wave 2–3 收尾合入后启动（或先在独立轨道开发零冲突的 `kata-core` / `kata-engine` / `kata-ai`）。

### Phase 1：讲棋内核 + 棋谱库 + 诊断与编码强化（P0）
| 并行轨道 | 独占目录 | 核心交付与验收 |
|---|---|---|
| Track 1A（Core） | `crates/kata-core/src/{sgf/patch.rs,records.rs,tree/mod.rs,types.rs,config.rs}` | `CA[]` 优先双向编码、原子写、`.bak`、原位补丁、`RecordLibrary`、`BranchTrash`、`mainline_sig`、`AncientArea` 座子、`CoachConfig`/`RecordsConfig`；单测覆盖 GBK/Big5 往返、路径穿越拒绝、删除联动回收、座子颜色、跨局恢复拒绝 |
| Track 1B（Engine） | `crates/kata-engine/src/{diagnostics.rs,coach_client.rs,updater.rs,local.rs}` | 权重代际错误识别、多 GPU 枚举、`katago version` + `llama-server --list-devices`、`CoachTransport`（LocalLlama + OpenAiCompat + 脱敏）、手动更新检查；mock SSE/超时/取消/脱敏/双 GPU 排序单测 |
| Track 1C（AI Coach） | `crates/kata-ai/src/coach/*` | `facts`/`verdict`/`prompt`/`sanitize`/`model`/`service`；空角不误报碰、3200 位 `%` 清洗 <5ms、`coord_ok` 前置、`batch_ask_plan` 5 分支矩阵单测 |
| Track 1D（MCP） | `crates/kata-mcp/src/{tools.rs,resources.rs,session.rs}` | `explain_move`（事实包优先）、`explain_candidates`、`records_*`、`edit_comment`、`diagnose_engine`、`kata://game/coach_facts`；集成测试验证无 LLM 事实包输出与非法路径拦截 |

### Phase 2：CPUI 桌面融合与交互精修（P0/P1）
| 并行轨道 | 独占目录 | 核心交付与验收 |
|---|---|---|
| Track 2A（Controller） | `crates/kata-ui/src/{actions.rs,bus.rs,controller/*}` | `Draft` 快照、`eval_settled`、双 pass 2000v 终局数子、按需加载/卸载/暂停/急救刷新、非报错打磨；纯无头单测覆盖低 visits 不覆盖高值、试下退出丢弃异步结果、时钟按手数归属 |
| Track 2B（棋谱库与讲棋 UI） | `crates/kata-ui/src/views/{controls/studio.rs,modals/records.rs,modals/coach_ask.rs}` | `Coach` 与 `Comment` 页签、`ui.sheet` 棋谱库（搜索/徽章/导入/覆盖/改名/删）、双询问窗；`Offscreen` 明/暗双主题 PNG 验收 |
| Track 2C（顶栏/树/设置） | `crates/kata-ui/src/views/{movetree.rs,modals/settings.rs,controls/playback.rs}` | 状态灯菜单 + 急救刷新 + 试下徽标；Settings 补 Coach/Records/CompatCheck/Update；MoveTree 折叠/绿线/删除确认窗与撤销/放大视图；500 步随机树操作不变量测试 + PNG 验收 |

### Phase 3：OGS 长期对局与匿名观战（P2，可选 feature `ogs`）
| 并行轨道 | 独占目录 | 核心交付与验收 |
|---|---|---|
| Track 3A（OGS Client） | `crates/kata-engine/src/ogs/*` | 匿名观战拉谱、OAuth2+PKCE、REST 长期对局、429 退避、token 轮换；mock HTTP 集成测试 |
| Track 3B（OGS UI & 防作弊闸） | `crates/kata-ui/src/controller/ogs.rs`, `views/modals/ogs.rs` | `ui.sheet` 对局列表、**活跃对局内核层硬阻断全部引擎/AI/Coach**、退出恢复；集成测试证实零引擎请求泄漏 |
