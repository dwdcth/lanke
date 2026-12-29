//! L1 geometric & rule-engine style feature extractor (`PerGameStyleVec`) and
//! D4-invariant opening/fuseki classifier.
//!
//! Pure safe Rust with stack-allocated board state (zero heap allocations per
//! move, zero `unsafe`). Reuses `kata_core`'s bottom-left `A1 = (0, 0)` coords
//! and [`kata_core::joseki::symmetry::apply_d4`].

use kata_core::joseki::symmetry::{D4Transform, apply_d4};
use kata_core::{BoardSize, Color, Coord, GameTree};

use crate::schema::{
    GameResultCode, OPENING_CHINESE, OPENING_CROSS_FUSEKI, OPENING_DOUBLE_STAR, OPENING_KOBAYASHI,
    OPENING_MINI_CHINESE, OPENING_MIRROR_GO, OPENING_SAN_SAN, OPENING_SANRENSEI, OPENING_SHUSAKU,
    OPENING_STAR_KOMOKU, OPENING_TAKAMOKU_MOKUHAZUSHI, OPENING_UNKNOWN, PerGameStyleVec,
    STYLE_FLAG_DRAW, STYLE_FLAG_HANDICAP, STYLE_FLAG_LOSS, STYLE_FLAG_STD19, STYLE_FLAG_WIN,
    VALID_CONTACT, VALID_CORNER_PREF, VALID_GAME_SAMPLE, VALID_OPENING_LOW, VALID_TENUKI,
};

const MAX_BOARD_DIM: usize = 25;
const MAX_CELLS: usize = MAX_BOARD_DIM * MAX_BOARD_DIM;

#[derive(Clone, Copy)]
struct TenukiRecord {
    ply: usize,
    side: usize, // 0 = Black, 1 = White
    was_tenuki: bool,
    counted: bool,
}

#[derive(Clone, Copy, Default)]
struct StyleAccum {
    plies: u16,
    low_num: u16,
    low_den: u16,
    contact_num: u16,
    contact_den: u16,
    first_contact_ply: u16,
    tenuki_num: u16,
    tenuki_den: u16,
    corners_occ: u8,
    stars_occ: u8,
    early_sansan: u8,
    ko_moves: u16,
    ko_inits: u16,
}

#[derive(Clone, Copy)]
struct ActiveKo {
    ko_pt: (usize, usize),
    opener_side: usize,
    created_ply: usize,
    fight_counted: bool,
}

struct StackBoard {
    w: usize,
    h: usize,
    cells: [u8; MAX_CELLS], // 0 = empty, 1 = Black, 2 = White
    stamp: [u32; MAX_CELLS],
    cur_stamp: u32,
}

impl StackBoard {
    fn new(size: BoardSize) -> Self {
        Self {
            w: (size.x as usize).min(MAX_BOARD_DIM),
            h: (size.y as usize).min(MAX_BOARD_DIM),
            cells: [0u8; MAX_CELLS],
            stamp: [0u32; MAX_CELLS],
            cur_stamp: 1,
        }
    }

    #[inline]
    fn idx(&self, x: usize, y: usize) -> usize {
        y * MAX_BOARD_DIM + x
    }

    #[inline]
    fn color_byte(c: Color) -> u8 {
        match c {
            Color::Black => 1,
            Color::White => 2,
        }
    }

    #[inline]
    fn neighbors(&self, x: usize, y: usize, out: &mut [(usize, usize); 4]) -> usize {
        let mut n = 0;
        if x > 0 {
            out[n] = (x - 1, y);
            n += 1;
        }
        if x + 1 < self.w {
            out[n] = (x + 1, y);
            n += 1;
        }
        if y > 0 {
            out[n] = (x, y - 1);
            n += 1;
        }
        if y + 1 < self.h {
            out[n] = (x, y + 1);
            n += 1;
        }
        n
    }

    fn next_stamp(&mut self) -> u32 {
        self.cur_stamp = self.cur_stamp.wrapping_add(1);
        if self.cur_stamp == 0 {
            self.stamp.fill(0);
            self.cur_stamp = 1;
        }
        self.cur_stamp
    }

    /// Collect chain containing `(sx, sy)` and count its distinct liberties.
    /// Returns `(chain_len, liberty_count, first_liberty_xy)`.
    fn inspect_chain(
        &mut self,
        sx: usize,
        sy: usize,
        chain_out: &mut [(usize, usize); MAX_CELLS],
    ) -> (usize, usize, Option<(usize, usize)>) {
        let target = self.cells[self.idx(sx, sy)];
        if target == 0 {
            return (0, 0, None);
        }
        let s_chain = self.next_stamp();
        let s_lib = self.next_stamp();
        let mut head = 0usize;
        let mut tail = 1usize;
        chain_out[0] = (sx, sy);
        self.stamp[self.idx(sx, sy)] = s_chain;
        let mut libs = 0usize;
        let mut first_lib = None;
        let mut nb = [(0usize, 0usize); 4];

        while head < tail {
            let (cx, cy) = chain_out[head];
            head += 1;
            let n = self.neighbors(cx, cy, &mut nb);
            for &(nx, ny) in &nb[..n] {
                let ni = self.idx(nx, ny);
                let col = self.cells[ni];
                if col == 0 {
                    if self.stamp[ni] != s_lib {
                        self.stamp[ni] = s_lib;
                        libs += 1;
                        if first_lib.is_none() {
                            first_lib = Some((nx, ny));
                        }
                    }
                } else if col == target && self.stamp[ni] != s_chain {
                    self.stamp[ni] = s_chain;
                    chain_out[tail] = (nx, ny);
                    tail += 1;
                }
            }
        }
        (tail, libs, first_lib)
    }

    fn place_setup(&mut self, c: Color, x: usize, y: usize) {
        if x < self.w && y < self.h {
            self.cells[self.idx(x, y)] = Self::color_byte(c);
        }
    }

    /// Check if quadrant `q` (0..4 on 19x19) is empty or holds only an isolated enemy star stone.
    fn quadrant_info(&self, q: usize, enemy_byte: u8) -> (usize, bool) {
        let xs = if q & 1 == 0 { 0..6 } else { 13..19 };
        let ys = if q & 2 == 0 { 0..6 } else { 13..19 };
        let star = (if q & 1 == 0 { 3 } else { 15 }, if q & 2 == 0 { 3 } else { 15 });
        let mut count = 0usize;
        let mut only_enemy_star = false;
        for y in ys {
            for x in xs.clone() {
                let v = self.cells[self.idx(x, y)];
                if v != 0 {
                    count += 1;
                    only_enemy_star = count == 1 && v == enemy_byte && (x, y) == star;
                }
            }
        }
        (count, only_enemy_star)
    }
}

#[inline]
fn corner_quadrant_19(x: usize, y: usize) -> Option<(usize, bool, bool)> {
    let qx = if x < 6 {
        0
    } else if x >= 13 {
        1
    } else {
        return None;
    };
    let qy = if y < 6 {
        0
    } else if y >= 13 {
        2
    } else {
        return None;
    };
    let star = (if qx == 0 { 3 } else { 15 }, if qy == 0 { 3 } else { 15 });
    let sansan = (if qx == 0 { 2 } else { 16 }, if qy == 0 { 2 } else { 16 });
    Some((qx | qy, (x, y) == star, (x, y) == sansan))
}

#[inline]
fn min_edge_line_19(x: usize, y: usize) -> usize {
    x.min(18 - x).min(y.min(18 - y)) + 1
}

/// Extract L1 D4-invariant style vectors for Black & White and the opening code.
pub fn extract_l1_style_and_opening(
    tree: &GameTree,
    result: GameResultCode,
) -> (PerGameStyleVec, PerGameStyleVec, u16) {
    let size = tree.board_size;
    let is_std19 = size.x == 19 && size.y == 19;
    let mut board = StackBoard::new(size);

    let root = tree.node(tree.root);
    let mut black_setup = 0usize;
    for mv in &root.placements {
        if let Some(c) = mv.coords {
            board.place_setup(mv.player, c.x as usize, c.y as usize);
            if mv.player == Color::Black {
                black_setup += 1;
            }
        }
    }

    // Collect mainline moves once.
    let mut moves: Vec<(Color, Option<Coord>)> = Vec::new();
    let mut cur = tree.root;
    while let Some(&next) = tree.node(cur).children.first() {
        for mv in &tree.node(next).moves {
            moves.push((mv.player, mv.coords));
        }
        cur = next;
    }

    let is_handicap = black_setup >= 2
        || root
            .get_property("HA")
            .and_then(|s| s.trim().parse::<u8>().ok())
            .is_some_and(|h| h >= 2)
        || (moves.len() >= 2 && moves[0].0 == Color::Black && moves[1].0 == Color::Black);

    let mut acc = [StyleAccum::default(); 2];
    let mut chain_buf = [(0usize, 0usize); MAX_CELLS];
    let mut nb = [(0usize, 0usize); 4];
    let mut tenuki_hist: [Option<TenukiRecord>; 4] = [None; 4];

    // Active single-stone ko state.
    let mut active_ko: Option<ActiveKo> = None;
    let mut prev_move: Option<(Color, Option<(usize, usize)>)> = None;
    let mut total_plies = 0usize;
    let mut ko_marked_ply = [false; 4]; // ring buffer indexed by `ply % 4`
    let mut ply_side_hist = [0usize; 4]; // actual side per ply (handles handicap/white-first!)
    let mut corner_used = [false; 4]; // sticky 6x6 empty-corner tracker (caps corners_occ <= 4)

    for (ply, &(color, opt_coord)) in moves.iter().enumerate() {
        let side = usize::from(color == Color::White);
        let me = StackBoard::color_byte(color);
        let opp = 3 - me;
        ply_side_hist[ply % 4] = side;

        // FF[3] compatibility: `[tt]` (19, 19) on <= 19x19 is a Pass.
        let pos = opt_coord.and_then(|c| {
            if size.x <= 19 && size.y <= 19 && c.x == 19 && c.y == 19 {
                None
            } else if (c.x as usize) < board.w && (c.y as usize) < board.h {
                Some((c.x as usize, c.y as usize))
            } else {
                None
            }
        });

        let Some((x, y)) = pos else {
            // Preserve active_ko across Pass so recapture within window still rolls back.
            prev_move = Some((color, None));
            tenuki_hist[ply % 4] = None;
            ko_marked_ply[ply % 4] = false;
            if active_ko.is_some_and(|ko| ply > ko.created_ply + 3) {
                active_ko = None;
            }
            total_plies = ply + 1;
            continue;
        };

        let ci = board.idx(x, y);
        if board.cells[ci] != 0 {
            // Illegal occupation on wild SGF: graceful fallback.
            if ply >= 60 {
                break;
            }
            return empty_style_vectors(moves.len() as u16, is_handicap, is_std19, result);
        }

        // Detect contact BEFORE removing captured enemy chains!
        let n_nb = board.neighbors(x, y, &mut nb);
        let mut is_contact = false;
        for &(nx, ny) in &nb[..n_nb] {
            if board.cells[board.idx(nx, ny)] == opp {
                is_contact = true;
                break;
            }
        }

        // Check corner quadrant BEFORE placing the stone (sticky so recaptures don't inflate denominator).
        let corner_evt = if is_std19 && !is_handicap && ply < 30 {
            corner_quadrant_19(x, y).map(|(q, is_star, is_sansan)| {
                let (cnt, only_enemy_star) = board.quadrant_info(q, opp);
                let is_empty = !corner_used[q] && ply < 20 && cnt == 0;
                corner_used[q] = true;
                (is_empty, is_star, only_enemy_star && is_sansan)
            })
        } else {
            None
        };

        // Place stone & remove captured enemy chains.
        board.cells[ci] = me;
        let mut captured_total = 0usize;
        let mut last_captured = None;
        for &(nx, ny) in &nb[..n_nb] {
            if board.cells[board.idx(nx, ny)] == opp {
                let (clen, libs, _) = board.inspect_chain(nx, ny, &mut chain_buf);
                if libs == 0 {
                    for &(rx, ry) in &chain_buf[..clen] {
                        board.cells[board.idx(rx, ry)] = 0;
                        last_captured = Some((rx, ry));
                    }
                    captured_total += clen;
                }
            }
        }

        // Check self-capture legality (suicide on wild SGF).
        let (my_chain_len, my_libs, my_first_lib) = board.inspect_chain(x, y, &mut chain_buf);
        if my_libs == 0 {
            if ply >= 60 {
                break;
            }
            return empty_style_vectors(moves.len() as u16, is_handicap, is_std19, result);
        }

        // Strict single-stone ko vs snapback check.
        let formed_single_ko = captured_total == 1
            && my_chain_len == 1
            && my_libs == 1
            && last_captured.is_some()
            && my_first_lib == last_captured;

        // Require actual single-stone capture for ko recapture rollback.
        let is_ko_recapture = captured_total == 1
            && active_ko.is_some_and(|ko| ko.ko_pt == (x, y) && ply == ko.created_ply + 3);

        // 3-move single-ko rollback on tenuki & ko fight counting!
        ko_marked_ply[ply % 4] = false;
        let mut rolled_back_ko = false;
        if is_ko_recapture
            && let Some(ko) = active_ko
        {
            rolled_back_ko = true;
            // Roll back t+1 (ko threat) and t+2 (ko answer) tenuki records.
            for p_rb in [ko.created_ply + 1, ko.created_ply + 2] {
                if let Some(rec) = tenuki_hist[p_rb % 4].take()
                    && rec.ply == p_rb
                    && rec.counted
                {
                    acc[rec.side].tenuki_den = acc[rec.side].tenuki_den.saturating_sub(1);
                    if rec.was_tenuki {
                        acc[rec.side].tenuki_num = acc[rec.side].tenuki_num.saturating_sub(1);
                    }
                }
                if !ko_marked_ply[p_rb % 4] {
                    ko_marked_ply[p_rb % 4] = true;
                    let rb_side = ply_side_hist[p_rb % 4];
                    acc[rb_side].ko_moves = acc[rb_side].ko_moves.saturating_add(1);
                }
            }
            if !ko_marked_ply[ko.created_ply % 4] {
                ko_marked_ply[ko.created_ply % 4] = true;
                acc[ko.opener_side].ko_moves = acc[ko.opener_side].ko_moves.saturating_add(1);
            }
            ko_marked_ply[ply % 4] = true;
            acc[side].ko_moves = acc[side].ko_moves.saturating_add(1);
            if !ko.fight_counted {
                acc[ko.opener_side].ko_inits = acc[ko.opener_side].ko_inits.saturating_add(1);
            }
            if formed_single_ko && let Some(cap) = last_captured {
                active_ko = Some(ActiveKo {
                    ko_pt: cap,
                    opener_side: ko.opener_side,
                    created_ply: ply,
                    fight_counted: true,
                });
            } else {
                active_ko = None;
            }
        } else if active_ko.is_some_and(|ko| ply > ko.created_ply + 3) {
            active_ko = if formed_single_ko && let Some(cap) = last_captured {
                Some(ActiveKo {
                    ko_pt: cap,
                    opener_side: side,
                    created_ply: ply,
                    fight_counted: false,
                })
            } else {
                None
            };
        } else if active_ko.is_none()
            && formed_single_ko
            && let Some(cap) = last_captured
        {
            // Do not overwrite an unresolved ko window with a secondary threat ko.
            active_ko = Some(ActiveKo {
                ko_pt: cap,
                opener_side: side,
                created_ply: ply,
                fight_counted: false,
            });
        }

        // Accumulate L1 stats.
        let sa = &mut acc[side];
        sa.plies = sa.plies.saturating_add(1);

        // 1. Opening 2nd/3rd line territory ratio (19x19, ply < 60, exclude 1st line & ko recapture).
        if is_std19 && ply < 60 && !rolled_back_ko {
            let line = min_edge_line_19(x, y);
            if line >= 2 {
                sa.low_den = sa.low_den.saturating_add(1);
                if line == 2 || line == 3 {
                    sa.low_num = sa.low_num.saturating_add(1);
                }
            }
        }

        // 2. Contact move ratio (ply < 150, non-ko-recapture).
        if ply < 150 && !rolled_back_ko {
            sa.contact_den = sa.contact_den.saturating_add(1);
            if is_contact {
                sa.contact_num = sa.contact_num.saturating_add(1);
                if sa.first_contact_ply == 0 {
                    sa.first_contact_ply = (ply + 1) as u16;
                }
            }
        }

        // 3. Tenuki ratio (ply 4..180, after non-pass opponent move, non-ko-recapture).
        tenuki_hist[ply % 4] = None;
        if (4..180).contains(&ply)
            && !rolled_back_ko
            && let Some((pc, Some((px, py)))) = prev_move
            && pc != color
        {
            let cheb = x.abs_diff(px).max(y.abs_diff(py));
            let is_tenuki = cheb >= 5;
            sa.tenuki_den = sa.tenuki_den.saturating_add(1);
            if is_tenuki {
                sa.tenuki_num = sa.tenuki_num.saturating_add(1);
            }
            tenuki_hist[ply % 4] = Some(TenukiRecord {
                ply,
                side,
                was_tenuki: is_tenuki,
                counted: true,
            });
        }

        // 4. Corner preference & early 3-3 invasions.
        if let Some((is_empty_corner, is_star, is_early_sansan)) = corner_evt {
            if is_empty_corner {
                sa.corners_occ = sa.corners_occ.saturating_add(1);
                if is_star {
                    sa.stars_occ = sa.stars_occ.saturating_add(1);
                }
            }
            if is_early_sansan {
                sa.early_sansan = sa.early_sansan.saturating_add(1);
            }
        }

        prev_move = Some((color, Some((x, y))));
        total_plies = ply + 1;
    }

    let opening = if is_std19 && !is_handicap {
        classify_opening(&moves)
    } else {
        OPENING_UNKNOWN
    };

    let (fb, fw) = result_flags(result);
    let base_flags = (if is_handicap { STYLE_FLAG_HANDICAP } else { 0 })
        | (if is_std19 { STYLE_FLAG_STD19 } else { 0 });
    let bv = finalize_vec(acc[0], total_plies as u16, is_std19, base_flags | fb);
    let wv = finalize_vec(acc[1], total_plies as u16, is_std19, base_flags | fw);
    (bv, wv, opening)
}

fn result_flags(result: GameResultCode) -> (u8, u8) {
    match result {
        GameResultCode::BlackResign
        | GameResultCode::BlackTime
        | GameResultCode::BlackForfeit
        | GameResultCode::BlackPoints(_) => (STYLE_FLAG_WIN, STYLE_FLAG_LOSS),
        GameResultCode::WhiteResign
        | GameResultCode::WhiteTime
        | GameResultCode::WhiteForfeit
        | GameResultCode::WhitePoints(_) => (STYLE_FLAG_LOSS, STYLE_FLAG_WIN),
        GameResultCode::Jigo => (STYLE_FLAG_DRAW, STYLE_FLAG_DRAW),
        GameResultCode::Unknown | GameResultCode::Void => (0, 0),
    }
}

fn empty_style_vectors(
    move_count: u16,
    is_handicap: bool,
    is_std19: bool,
    result: GameResultCode,
) -> (PerGameStyleVec, PerGameStyleVec, u16) {
    let (fb, fw) = result_flags(result);
    let base = (if is_handicap { STYLE_FLAG_HANDICAP } else { 0 })
        | (if is_std19 { STYLE_FLAG_STD19 } else { 0 });
    (
        PerGameStyleVec {
            move_count,
            flags: base | fb,
            ..PerGameStyleVec::default()
        },
        PerGameStyleVec {
            move_count,
            flags: base | fw,
            ..PerGameStyleVec::default()
        },
        OPENING_UNKNOWN,
    )
}

fn finalize_vec(a: StyleAccum, move_count: u16, is_std19: bool, flags: u8) -> PerGameStyleVec {
    let mut valid_mask = 0u8;
    if move_count >= 30 && a.plies >= 15 {
        valid_mask |= VALID_GAME_SAMPLE;
    }
    let opening_low_line_ratio = if is_std19 && a.low_den >= 6 {
        valid_mask |= VALID_OPENING_LOW;
        f32::from(a.low_num) / f32::from(a.low_den)
    } else {
        0.0
    };
    let contact_move_ratio = if a.contact_den >= 10 {
        valid_mask |= VALID_CONTACT;
        f32::from(a.contact_num) / f32::from(a.contact_den)
    } else {
        0.0
    };
    let tenuki_ratio = if a.tenuki_den >= 10 {
        valid_mask |= VALID_TENUKI;
        f32::from(a.tenuki_num) / f32::from(a.tenuki_den)
    } else {
        0.0
    };
    let star_point_ratio = if is_std19 && a.corners_occ >= 1 {
        valid_mask |= VALID_CORNER_PREF;
        f32::from(a.stars_occ) / f32::from(a.corners_occ)
    } else {
        0.0
    };
    let ko_move_ratio = if a.plies > 0 {
        f32::from(a.ko_moves) / f32::from(a.plies)
    } else {
        0.0
    };
    PerGameStyleVec {
        move_count,
        player_plies: a.plies,
        corners_occupied: a.corners_occ,
        valid_mask,
        flags,
        opening_low_line_ratio,
        contact_move_ratio,
        first_contact_ply: f32::from(a.first_contact_ply),
        tenuki_ratio,
        star_point_ratio,
        early_sansan_invasions: f32::from(a.early_sansan),
        ko_move_ratio,
        ko_fights_initiated: f32::from(a.ko_inits),
        ..PerGameStyleVec::default()
    }
}

/// D4-invariant 19x19 opening/fuseki classifier inspecting the first 10 moves.
pub fn classify_opening(moves: &[(Color, Option<Coord>)]) -> u16 {
    if moves.len() < 4 {
        return OPENING_UNKNOWN;
    }
    let size = BoardSize::square(19);
    let mut b_pts: Vec<(u8, u8)> = Vec::new();
    let mut w_pts: Vec<(u8, u8)> = Vec::new();
    for &(c, oc) in moves.iter().take(10) {
        if let Some(p) = oc
            && p.x < 19
            && p.y < 19
        {
            if c == Color::Black {
                b_pts.push((p.x, p.y));
            } else {
                w_pts.push((p.x, p.y));
            }
        }
    }
    if b_pts.len() < 2 || w_pts.len() < 2 {
        return OPENING_UNKNOWN;
    }

    // 1. Mirror Go: White mirrors Black across (9, 9) for >= 3 of first 4 pairs.
    let pairs = b_pts.len().min(w_pts.len()).min(4);
    if pairs >= 3 {
        let mirrored = (0..pairs)
            .filter(|&i| w_pts[i].0 == 18 - b_pts[i].0 && w_pts[i].1 == 18 - b_pts[i].1)
            .count();
        if mirrored >= 3 {
            return OPENING_MIRROR_GO;
        }
    }

    let is_star = |p: (u8, u8)| matches!(p, (3, 3) | (3, 15) | (15, 3) | (15, 15));
    let is_komoku = |p: (u8, u8)| {
        matches!(
            p,
            (2, 3) | (3, 2) | (2, 15) | (3, 16) | (16, 3) | (15, 2) | (16, 15) | (15, 16)
        )
    };
    let is_sansan = |p: (u8, u8)| matches!(p, (2, 2) | (2, 16) | (16, 2) | (16, 16));
    let is_takamoku_moku = |p: (u8, u8)| {
        matches!(
            p,
            (3, 4)
                | (4, 3)
                | (2, 4)
                | (4, 2)
                | (3, 14)
                | (4, 15)
                | (2, 14)
                | (4, 16)
                | (15, 4)
                | (14, 3)
                | (16, 4)
                | (14, 2)
                | (15, 14)
                | (14, 15)
                | (16, 14)
                | (14, 16)
        )
    };

    // Check Sanrensei / Chinese / Mini-Chinese / Kobayashi / Shusaku under all 8 D4 symmetries!
    for sym in 0..8u8 {
        let tf = |p: (u8, u8)| -> (u8, u8) {
            let c = apply_d4(size, Coord::new(p.0, p.1), D4Transform(sym));
            (c.x, c.y)
        };
        let bs: Vec<(u8, u8)> = b_pts.iter().copied().take(4).map(tf).collect();
        let has_b = |pt: (u8, u8)| bs.contains(&pt);

        // Sanrensei: right-side (15,15) + (15,3) + midpoint side star (15,9)
        if has_b((15, 15)) && has_b((15, 3)) && has_b((15, 9)) {
            return OPENING_SANRENSEI;
        }
        // Chinese (low R9=(16,8) or high Q9=(15,8)): 4-4 at (15,15) + 3-4 at (16,3) + side stone
        if has_b((15, 15)) && has_b((16, 3)) && (has_b((16, 8)) || has_b((15, 8))) {
            return OPENING_CHINESE;
        }
        // Mini-Chinese: 4-4 at (15,15) + 3-4 at (16,3) + shifted stone (16,9)/(15,9)
        if has_b((15, 15)) && has_b((16, 3)) && (has_b((16, 9)) || has_b((15, 9))) {
            return OPENING_MINI_CHINESE;
        }
        // Kobayashi: 4-4 at (15,15) + 3-4 at (16,3) + 3rd-line extension (12,2)/(11,2)
        if has_b((15, 15)) && has_b((16, 3)) && (has_b((12, 2)) || has_b((11, 2)) || has_b((13, 2))) {
            return OPENING_KOBAYASHI;
        }
        // Shusaku: 3-4 at (16,3) + diagonally opposite 3-4 at (2,15) + kosumi (15,4)/(14,4)
        if has_b((16, 3)) && has_b((2, 15)) && (has_b((15, 4)) || has_b((14, 4))) {
            return OPENING_SHUSAKU;
        }
    }

    // First-4 moves checks (order-preserving, D4 invariant).
    let first4: Vec<(u8, u8)> = moves
        .iter()
        .take(4)
        .filter_map(|(_, o)| o.map(|p| (p.x, p.y)))
        .collect();
    if first4.iter().any(|&p| is_sansan(p)) {
        return OPENING_SAN_SAN;
    }
    if first4.iter().any(|&p| is_takamoku_moku(p)) {
        return OPENING_TAKAMOKU_MOKUHAZUSHI;
    }

    // Cross fuseki: B occupies diagonally opposite corners, W occupies the other two.
    let corner_id = |p: (u8, u8)| -> Option<u8> {
        let qx = if p.0 < 6 {
            0
        } else if p.0 >= 13 {
            1
        } else {
            return None;
        };
        let qy = if p.1 < 6 {
            0
        } else if p.1 >= 13 {
            2
        } else {
            return None;
        };
        Some(qx | qy)
    };
    if let (Some(b0), Some(b1), Some(w0), Some(w1)) = (
        corner_id(b_pts[0]),
        corner_id(b_pts[1]),
        corner_id(w_pts[0]),
        corner_id(w_pts[1]),
    ) && (b0 ^ b1) == 3
        && (w0 ^ w1) == 3
        && b0 != w0
        && b0 != w1
    {
        return OPENING_CROSS_FUSEKI;
    }

    if is_star(b_pts[0]) && is_star(b_pts[1]) {
        return OPENING_DOUBLE_STAR;
    }
    if (is_star(b_pts[0]) && is_komoku(b_pts[1])) || (is_komoku(b_pts[0]) && is_star(b_pts[1])) {
        return OPENING_STAR_KOMOKU;
    }
    OPENING_UNKNOWN
}
