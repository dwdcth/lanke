//! Original CC0 starter joseki dictionary covering classic corner openings
//! and modern AI patterns, authored directly for `kata_rs` in traditional
//! Chinese Go terminology.

pub const BUILTIN_JOSEKI_META_NAME: &str = "基础定式起步树（CC0 原创）";
pub const BUILTIN_JOSEKI_META_LICENSE: &str = "CC0-1.0（公有领域原创基础定式）";
pub const BUILTIN_JOSEKI_META_SOURCE: &str = "kata_rs builtin starter";

/// 19×19 SGF anchored in the top-right corner (`pd` = Q16 = star, `qd` = R16,
/// `qc` = R17 = 3-3, `od` = P16, etc.). Every branch is canonicalized by D4
/// symmetry so it automatically matches all four corners and color swaps.
pub const BUILTIN_JOSEKI_SGF: &str = r#"(;GM[1]FF[4]SZ[19]AP[kata_rs]GN[基础定式起步树]
C[CC0 原创基础定式起步树：涵盖星位、小目、三三、高目与目外常用定式。]
(;B[pd]C[星位占角：均衡兼顾实地与外势。]
  (;W[qc]C[【AI新型】 星位点三三：现代 AI 最常选的直取角地手法。]
    (;B[qd]C[【正着】 挡：与白棋交换角地与外势。]
      (;W[pc]C[【正着】 退：稳守角地。]
        (;B[oc]C[【正着】 扳：封锁上方并形成厚势。]
          (;W[ob]C[【正着】 扳：争取先手活角。]
            (;B[nb]C[【正着】 贴：继续压迫，取外势。])
            (;B[nc]C[【变招】 退：简明定型，防白反击。]))
          (;W[od]C[【骗招】 断：过度反击，需注意征子与局部计算。]))
        (;B[od]C[【变招】 长：厚重定型，外势更强。]))
      (;W[rd]C[【正着】 爬：取边地并准备做活。]
        (;B[re]C[【正着】 扳：紧气封锁。]
          (;W[pc]C[【正着】 退回角内。])))))
  (;W[qf]C[【正着】 星位小飞挂：最经典的挂角方式。]
    (;B[nd]C[【正着】 拆边守角：均衡布局。]
      (;W[qc]C[【正着】 进三三：常见转战手法。])
      (;W[qj]C[【变招】 拆边：先占右边大场。]))
    (;B[pf]C[【变招】 靠压：积极作战。])
    (;B[qh]C[【变招】 一间低夹：主动进攻白挂角子。]
      (;W[qg]C[【正着】 靠：就地腾挪。]
        (;B[pg]C[【正着】 扳：先手定型。]))
      (;W[qc]C[【变招】 点三三：脱先转战角地。])))
  (;W[qg]C[【变招】 星位一间高挂：重视外势与中腹方向。]
    (;B[mc]C[【正着】 拆二或守角：平稳应手。])
    (;B[qc]C[【变招】 守角：先巩固角地。])))
(;B[qd]C[小目占角：偏重角地实利，变化丰富。]
  (;W[oc]C[【正着】 小目小飞挂：最常见的挂角着法。]
    (;B[pe]C[【正着】 一间低夹或小飞应。]
      (;W[qc]C[【变招】 点三三。])
      (;W[qf]C[【正着】 小飞出头。]))
    (;B[qg]C[【正着】 拆边 / 缔角：稳守右侧。]))
  (;W[od]C[【变招】 小目一间高挂：重在配合外势。]
    (;B[pc]C[【正着】 靠：稳健护角。]
      (;W[nc]C[【正着】 退：简单定型。]))
    (;B[qc]C[【变招】 实守角地。])))
(;B[qc]C[三三占角：一子直接守住角部实地。]
  (;W[pd]C[【变招】 肩冲 / 镇压：限制三三外势。]
    (;B[qd]C[【正着】 粘：稳守角地。])))
(;B[od]C[高目占角：重视外势与中腹配合。]
  (;W[qc]C[【正着】 挂角 / 进三三：取实地试应手。]
    (;B[qd]C[【正着】 挡：配合高目成势。])))
(;B[qe]C[目外占角：兼顾角地与边路发展。]
  (;W[qc]C[【正着】 入角：试探黑棋厚薄。]
    (;B[pd]C[【正着】 压：向外发展。])))
)"#;
