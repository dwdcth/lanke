# 烂柯棋道 · LanKe

**纯 Rust 原生跨平台围棋工作台与 MCP 服务** —— 集 KataGo 实时分析、17+ 棋风拟人对弈、智能 AI 讲棋、死活道场（SM-2 间隔复习）、定式大全演练、Glicko-2 段位赛、棋谱库 / 野狐搜谱、专业 3×3 摆棋编辑与 `lanke-mcp` 于一体，零 WebView / 零 Electron / 零 Python 运行时依赖。

> **LanKe** (*named after the classical legend of Wang Zhi watching immortals play Go*) is an independent pure-Rust Go/Baduk studio powered by [KataGo](https://github.com/lightvector/KataGo) and [CPUI](https://github.com/DEEIX-AI/cpui), with a built-in stdio MCP server (`lanke-mcp`).

---

## 核心特性

- **对弈与分析（KataGo 驱动）**
  - 支持中国规则（默认，7.5 目）、日韩规则、古谱数子（座子制）等 7 套规则，19×19 / 13×13 / 9×9 及非方盘。
  - 内置 17+ 可调棋风 AI（含参考段位、拟人棋风、破模仿棋、定型/简明、让子优化、失目采样等），支持教学悔棋、渐进三档提示、读秒与多引擎方案切换。
  - 五项盘面叠加（分支虚影、失误圆点、最佳选点气泡、Policy 直觉热图、领地形势判断），支持 ROI 局部框选、死活围框、双曲线胜率/目差图与可放大变化树。
- **AI 讲棋助手**
  - 支持本地 `llama-server`（如 GGUF 模型）或任意 OpenAI 兼容接口（双端点 `/v1/chat/completions` 与 `/v1/completions`）。
  - 严格基于 KataGo 客观数值与局部棋形事实生成讲解，支持当前手、候选对比、死活题、定式、整局复盘与断点续跑批讲解。
- **学棋与训练体系**
  - **死活道场 & 围棋教室**：内置 1,050 道经典古谱（《玄玄棋经》《碁经众妙》《围棋发阳论》）、24 道入门/官子/劫争题与 16 节课堂课程，支持实战错题一键提取与 SM-2 间隔重复复习。
  - **定式大全与演练**：D4 对称规范化实时匹配、分支演练与 KataGo 应手反馈。
  - **段位赛与战报卡**：本地 Glicko-2 评分、主题闯关赛及五维能力雷达 PNG 战报导出。
  - **棋谱库与联网**：本地 SGF / NGF / GIB / ZGF 管理与回收站、野狐围棋搜谱下载、OGS 联网观战（OAuth2 PKCE）。
- **专业棋谱编辑与易用性**
  - 3×3 九宫格工具箱：手动黑白摆子、拖曳连摆、标记（`△ ○ □ × A`）、9 项 SGF 评注（含 `IT` 有趣手）、内联笔记与 `N[...]` 跳转、50 步撤销/重做、`MN` 手数模式与底部循环切换按钮、镜像旋转/互换黑白（含 `KM`/`TB`/`TW`/`AR`/`LN`）、1024px 高清 PNG 导出（手数/坐标/标记/裁ROI 独立勾选）。
  - **100% JSON 国际化**：内置 10 语种统一 JSON 语言包（1,628 键，简体中文默认排第一），支持 `~/.lanke/locales/<lang>.json` 运行时免编译热覆盖。
  - **JSON 聚光灯新手引导 & 富悬停提示**：内置 11 步交互引导与 37 条悬停提示，支持 `~/.lanke/onboarding.json` 热覆盖，以及全可自定义快捷键面板。
- **原生 MCP 服务器（`lanke-mcp`）**
  - 通过标准 JSON-RPC 2.0（stdio）让外部 AI Agent 直接对弈、分析、读取棋谱库与道场队列。

---

## 工作区结构

| Crate | 职责 |
|---|---|
| `crates/kata-core` | 纯领域逻辑与编解码：规则引擎、SGF/NGF/GIB/ZGF 与 `KT` 分析编解码、棋树、道场/定式/段位/棋谱库、配置与 10 语种统一 JSON `i18n` |
| `crates/kata-engine` | KataGo Analysis 协议客户端、本地/远程 WebSocket 传输、分布式贡献、AI 讲棋 HTTP/SSE 客户端、OGS/野狐与资源下载 |
| `crates/kata-ai` | 可插拔 17+ AI 策略、Elo/段位标定表、失误报告、五维雷达、道场动态裁判与讲棋事实/提示词/消毒管道 |
| `crates/kata-ui` | `lanke` 桌面客户端（CPUI 0.4.3 纯 CPU 渲染、UI 无关 `AppController`、离屏 PNG 视觉回归测试） |
| `crates/kata-mcp` | `lanke-mcp` stdio MCP 服务端（零 GUI 依赖） |

---

## 构建与运行

```bash
# 编译桌面端（lanke）与 MCP 服务端（lanke-mcp）
cargo build --workspace --release

# 启动桌面端（可选传入 .sgf / .ngf / .gib / .zgf 文件）
cargo run --release --bin lanke -- [optional.sgf]

# 校验与测试
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

---

## KataGo Engine Setup

启动 `lanke` 后，点击右上角 **引擎状态徽标**（或按 `F8`）打开「引擎设置」：

1. **自动下载**：内置一键下载 KataGo 可执行文件与权重（支持国内镜像自动加速）。
2. **手动指定**：也可指向本机已有的 `katago` 可执行文件、神经网络权重（`.bin.gz`）和 `analysis_config.cfg`；或通过环境变量 `KATAGO_PATH` / `KATAGO_MODEL` / `KATAGO_HUMAN_MODEL` / `KATAGO_CONFIG` 发现。
3. **远程引擎**：支持连接局域网或云端 KataGo Analysis WebSocket 服务（`ws://` / `wss://`）。

---

## 棋谱数据库下载

LanKe 首次运行时会自动从内置种子库初始化本地棋谱库；如需更大的**开放棋谱库**（解压后约 198 MiB），可从 GitHub Releases 下载：

- **下载地址**：<https://github.com/dwdcth/lanke/releases/tag/db-v1>（资产 `lanke_db_open.zip`，122 MiB，SHA-256 `9bc9462613bd70c55952bbd1c32630833902dba53e67598836a81a47e0d39ca3`）
- **使用方法**：打开「棋谱库」抽屉 → 展开「目录管理」→ 点击「打开库压缩包…」选择下载的 zip，然后选择「原地解压并打开（记住路径）」（之后原 zip 可安全删除）或「导入到默认目录（复制合并）」；也可手动解压后通过「打开库目录…」直接挂载 `lanke_db_open` 目录。

---

## 数据与热覆盖目录

默认配置与数据目录位于 `~/.lanke/`（首次启动时若存在旧版 `~/.katrain/` 数据，会自动安全迁移至 `~/.lanke/`，并继续只读兼容已有引擎/模型文件）：

- 配置文件：`~/.lanke/config.json`（可通过 `--config <path>` 指定）
- 自定义语言包覆盖：`~/.lanke/locales/zh-CN.json`（或 `en.json`、`zh-TW.json` 等，单文件上限 4 MiB）
- 自定义新手引导覆盖：`~/.lanke/onboarding.json`

---

## MCP 配置示例（`lanke-mcp`）

```json
{
  "mcpServers": {
    "lanke": {
      "command": "/path/to/lanke-mcp",
      "args": [
        "--katago", "/path/to/katago",
        "--model", "/path/to/model.bin.gz",
        "--engine-config", "/path/to/analysis_config.cfg",
        "--sync-sgf", "/tmp/live_game.sgf"
      ]
    }
  }
}
```

无 GPU 环境可使用 `--mock` 离线体验完整规则与 AI 策略。

---

## 开源协议与致谢

本项目基于 [MIT License](LICENSE) 开源。
关于 KaTrain、KataGo、CPUI、RapaceGo 及内置公有领域古谱题库的完整致谢与来源声明，请参阅 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
