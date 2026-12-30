# Third-Party Notices & Acknowledgements

LanKe (烂柯棋道) is an independent pure-Rust desktop Go studio and MCP server.
It gratefully acknowledges and builds upon the following open-source projects
and public-domain works:

## KaTrain (MIT License)
- Repository: <https://github.com/sanderland/katrain>
- Original concept of Go training studio workflows, calibrated Elo/rank
  interpolation tables, 17 AI strategy formulas, SGF/KT analysis storage format,
  and initial baseline translations (now maintained as unified JSON locales in
  `crates/kata-core/assets/locales/`).
- Copyright (c) Sanderland and KaTrain contributors, MIT License.

## KataGo (MIT License)
- Repository: <https://github.com/lightvector/KataGo>
- Analysis Engine JSON-lines protocol and neural network Go evaluation.

## CPUI
- Repository: <https://github.com/DEEIX-AI/cpui>
- Pure-CPU native desktop UI rendering framework used by `lanke`.

## Additional Inspirations & Data Sources
- **RapaceGo**: Inspiration for grounded AI commentary workflows, diagnostic
  fact extraction, and text sanitization guardrails.
- **Classical Go Problem Collections (Public Domain)**: Xuanxuan Qijing
  (《玄玄棋经》), Gokyo Shumyo (《碁经众妙》), and Igo Hatsuyo-ron (《围棋发阳论》)
  shipped in `crates/kata-core/assets/dojo/` — see
  [`crates/kata-core/assets/dojo/NOTICE.txt`](crates/kata-core/assets/dojo/NOTICE.txt)
  for full transcription provenance.
- **Optional External Resource Packs**: Kogo's Joseki Dictionary is downloaded
  only on explicit user action with original copyright attribution preserved.
