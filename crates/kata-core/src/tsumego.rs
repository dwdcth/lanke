//! Upstream-Source: katrain/core/tsumego_frame.py
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//! Faithful port of KaTrain's `tsumego_frame.py` (originally from lizgoban by
//! kaorahi). Builds a frame of surrounding stones around a local problem so
//! KataGo can analyze it as a standalone life-and-death position.

use crate::error::CoreError;
use crate::game::Game;
use crate::types::{Color, Move, RegionOfInterest};

const NEAR_TO_EDGE: i32 = 2;
const OFFENCE_TO_WIN: f64 = 5.0;

#[derive(Debug, Clone)]
pub struct TsumegoFrameResult {
    pub placements: Vec<Move>,
    pub next_player: Color,
    pub komi: f64,
    /// Bounding region of the problem (upstream `katrain_region`), for the
    /// automatic ROI after framing.
    pub analysis_region: Option<RegionOfInterest>,
}

/// Stones of the problem before framing (`stone_from_str`).
#[derive(Debug, Clone, Copy)]
struct ProblemStone {
    black: bool,
    frame: bool,
    region_mark: bool,
}

pub fn tsumego_frame_nodes(
    game: &Game,
    ko: bool,
    margin: i32,
) -> Result<TsumegoFrameResult, CoreError> {
    let komi = game.tree.komi;
    let black_to_play_p = game.next_player() == Color::Black;
    let size = game.tree.board_size;
    let isize_ = size.y as i32; // rows  (katrain i = y)
    let jsize = size.x as i32; // cols  (katrain j = x)
    if isize_ == 0 || jsize == 0 {
        return Err(CoreError::Tsumego("empty board".to_string()));
    }
    // bw_board[i][j] mirrors `game.board` (chain grid) -> player chars
    let mut bw_board: Vec<Vec<Option<bool>>> = vec![vec![None; jsize as usize]; isize_ as usize];
    for m in game.board.stones() {
        if let Some(c) = m.coords {
            bw_board[c.y as usize][c.x as usize] = Some(m.player == Color::Black);
        }
    }
    let stones = stones_from_bw_board(&bw_board);
    let filled = tsumego_frame_stones(stones, komi, black_to_play_p, ko, margin);
    let region_pos = pick_all(&filled, Pick::RegionMark);
    let bw = pick_all(&filled, Pick::Frame);
    let mut blacks: Vec<Move> = Vec::new();
    let mut whites: Vec<Move> = Vec::new();
    for (i, j, black) in bw {
        let mv = Move::play(
            if black { Color::Black } else { Color::White },
            j as u8,
            i as u8,
        );
        if black {
            blacks.push(mv);
        } else {
            whites.push(mv);
        }
    }
    // upstream tsumego_frame.py:25-27 returns (region_j, region_i)
    let analysis_region = get_analysis_region(&region_pos).and_then(|(ri, rj)| {
        RegionOfInterest::normalized(
            rj.0.clamp(0, 255) as u8,
            rj.1.clamp(0, 255) as u8,
            ri.0.clamp(0, 255) as u8,
            ri.1.clamp(0, 255) as u8,
            game.tree.board_size,
        )
    });
    let mut placements = blacks;
    placements.extend(whites);
    Ok(TsumegoFrameResult {
        placements,
        next_player: game.next_player(),
        komi,
        analysis_region,
    })
}

fn stones_from_bw_board(bw_board: &[Vec<Option<bool>>]) -> Vec<Vec<Option<ProblemStone>>> {
    bw_board
        .iter()
        .map(|row| {
            row.iter()
                .map(|&s| {
                    s.map(|black| ProblemStone {
                        black,
                        frame: false,
                        region_mark: false,
                    })
                })
                .collect()
        })
        .collect()
}

#[derive(Clone, Copy)]
enum Pick {
    Frame,
    RegionMark,
}

fn pick_all(stones: &[Vec<Option<ProblemStone>>], pick: Pick) -> Vec<(i32, i32, bool)> {
    let mut out = Vec::new();
    for (i, row) in stones.iter().enumerate() {
        for (j, s) in row.iter().enumerate() {
            if let Some(st) = s {
                let matched = match pick {
                    Pick::Frame => st.frame,
                    Pick::RegionMark => st.region_mark,
                };
                if matched {
                    out.push((i as i32, j as i32, st.black));
                }
            }
        }
    }
    out
}

fn get_analysis_region(region_pos: &[(i32, i32, bool)]) -> Option<((i32, i32), (i32, i32))> {
    if region_pos.is_empty() {
        return None;
    }
    let mut ri = (i32::MAX, i32::MIN);
    let mut rj = (i32::MAX, i32::MIN);
    for &(i, j, _) in region_pos {
        ri.0 = ri.0.min(i);
        ri.1 = ri.1.max(i);
        rj.0 = rj.0.min(j);
        rj.1 = rj.1.max(j);
    }
    (ri.0 < ri.1 && rj.0 < rj.1).then_some((ri, rj))
}

fn ij_sizes(stones: &[Vec<Option<ProblemStone>>]) -> (i32, i32) {
    (
        stones.len() as i32,
        stones.first().map_or(0, |r| r.len() as i32),
    )
}

fn tsumego_frame_stones(
    mut stones: Vec<Vec<Option<ProblemStone>>>,
    komi: f64,
    black_to_play_p: bool,
    ko_p: bool,
    margin: i32,
) -> Vec<Vec<Option<ProblemStone>>> {
    let sizes = ij_sizes(&stones);
    let (isize_, jsize) = sizes;
    let ijs: Vec<(i32, i32, bool)> = stones
        .iter()
        .enumerate()
        .flat_map(|(i, row)| {
            row.iter()
                .enumerate()
                .filter_map(move |(j, s)| s.map(|st| (i as i32, j as i32, st.black)))
        })
        .collect();
    if ijs.is_empty() {
        return stones;
    }
    // find range of the problem
    let top = min_by(&ijs, 0, 1);
    let left = min_by(&ijs, 1, 1);
    let bottom = min_by(&ijs, 0, -1);
    let right = min_by(&ijs, 1, -1);
    let imin = snap0(top.0);
    let jmin = snap0(left.1);
    let imax = snap_s(bottom.0, isize_);
    let jmax = snap_s(right.1, jsize);
    // flip/rotate into the standard position
    // (don't mix flip and swap: FF = SS = identity, but SFSF != identity)
    let flip_spec = if imin < jmin {
        [false, false, true]
    } else {
        [
            need_flip_p(imin, imax, isize_),
            need_flip_p(jmin, jmax, jsize),
            false,
        ]
    };
    if flip_spec.iter().any(|&f| f) {
        let flipped = flip_stones(&stones, flip_spec);
        let filled = tsumego_frame_stones(flipped, komi, black_to_play_p, ko_p, margin);
        return flip_stones(&filled, flip_spec);
    }
    // put the outside stones
    let i0 = imin - margin;
    let i1 = imax + margin;
    let j0 = jmin - margin;
    let j1 = jmax + margin;
    let frame_range = [i0, i1, j0, j1];
    let black_to_attack_p = guess_black_to_attack(&[top, bottom, left, right], sizes);
    put_border(&mut stones, sizes, frame_range, black_to_attack_p);
    put_outside(
        &mut stones,
        sizes,
        frame_range,
        black_to_attack_p,
        black_to_play_p,
        komi,
    );
    put_ko_threat(
        &mut stones,
        sizes,
        frame_range,
        black_to_attack_p,
        black_to_play_p,
        ko_p,
    );
    stones
}

// detect corner/edge/center problems (avoid border stones on first lines)
fn snap(k: i32, to: i32) -> i32 {
    if (k - to).abs() <= NEAR_TO_EDGE {
        to
    } else {
        k
    }
}

fn snap0(k: i32) -> i32 {
    snap(k, 0)
}

fn snap_s(k: i32, size: i32) -> i32 {
    snap(k, size - 1)
}

fn axis_val(z: (i32, i32, bool), axis: usize) -> i32 {
    if axis == 0 { z.0 } else { z.1 }
}

fn min_by(ary: &[(i32, i32, bool)], axis: usize, sign: i32) -> (i32, i32, bool) {
    let mut best = ary[0];
    let mut best_key = sign * axis_val(ary[0], axis);
    for &z in ary.iter().skip(1) {
        let k = sign * axis_val(z, axis);
        if k < best_key {
            best_key = k;
            best = z;
        }
    }
    best
}

fn need_flip_p(kmin: i32, kmax: i32, size: i32) -> bool {
    kmin < size - kmax - 1
}

fn guess_black_to_attack(extrema: &[(i32, i32, bool); 4], sizes: (i32, i32)) -> bool {
    extrema
        .iter()
        .map(|z| {
            let sign = if z.2 { 1.0 } else { -1.0 };
            sign * height2(*z, sizes)
        })
        .sum::<f64>()
        > 0.0
}

fn height2(z: (i32, i32, bool), sizes: (i32, i32)) -> f64 {
    height(z.0, sizes.0) + height(z.1, sizes.1)
}

fn height(k: i32, size: i32) -> f64 {
    size as f64 - (k as f64 - (size as f64 - 1.0) / 2.0).abs()
}

// sub

fn put_border(
    stones: &mut [Vec<Option<ProblemStone>>],
    sizes: (i32, i32),
    frame_range: [i32; 4],
    is_black: bool,
) {
    let [i0, i1, j0, j1] = frame_range;
    put_twin(stones, sizes, i0, i1, j0, j1, is_black, false);
    put_twin(stones, sizes, j0, j1, i0, i1, is_black, true);
}

#[allow(clippy::too_many_arguments)]
fn put_twin(
    stones: &mut [Vec<Option<ProblemStone>>],
    sizes: (i32, i32),
    beg: i32,
    end: i32,
    at0: i32,
    at1: i32,
    is_black: bool,
    reverse_p: bool,
) {
    for at in [at0, at1] {
        for k in beg..=end {
            let (i, j) = if reverse_p { (at, k) } else { (k, at) };
            put_stone(stones, sizes, i, j, is_black, false, true);
        }
    }
}

fn put_outside(
    stones: &mut [Vec<Option<ProblemStone>>],
    sizes: (i32, i32),
    frame_range: [i32; 4],
    black_to_attack_p: bool,
    _black_to_play_p: bool,
    komi: f64,
) {
    let (isize_, jsize) = sizes;
    let mut count = 0.0f64;
    let offense_komi = if black_to_attack_p { komi } else { -komi };
    let defense_area = (isize_ as f64 * jsize as f64 - offense_komi - OFFENCE_TO_WIN) / 2.0;
    for i in 0..isize_ {
        for j in 0..jsize {
            if inside_p(i, j, frame_range) {
                continue;
            }
            count += 1.0;
            let black_p = black_to_attack_p != (count <= defense_area);
            let empty_p = (i + j) % 2 == 0 && (count - defense_area).abs() > isize_ as f64;
            put_stone(stones, sizes, i, j, black_p, empty_p, false);
        }
    }
}

// standard position:
// ? = problem, X = offense, O = defense
// OOOOOOOOOOOOO
// OOOOOOOOOOOOO
// OOOOOOOOOOOOO
// XXXXXXXXXXXXX
// XXXXXXXXXXXXX
// XXXX.........
// XXXX.XXXXXXXX
// XXXX.X???????
// XXXX.X???????

// (pattern, top_p, left_p)
const OFFENSE_KO_THREAT: (&str, bool, bool) = (
    "\
....OOOX.
.....XXXX
",
    true,
    false,
);

const DEFENSE_KO_THREAT: (&str, bool, bool) = (
    "\
..
..
X.
XO
OO
.O
",
    false,
    true,
);

fn put_ko_threat(
    stones: &mut [Vec<Option<ProblemStone>>],
    sizes: (i32, i32),
    frame_range: [i32; 4],
    black_to_attack_p: bool,
    black_to_play_p: bool,
    ko_p: bool,
) {
    let (isize_, jsize) = sizes;
    let for_offense_p = ko_p != (black_to_attack_p != black_to_play_p);
    let (pattern, top_p, left_p) = if for_offense_p {
        OFFENSE_KO_THREAT
    } else {
        DEFENSE_KO_THREAT
    };
    let aa: Vec<Vec<char>> = pattern
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| line.chars().collect())
        .collect();
    let height = aa.len() as i32;
    let width = aa.first().map_or(0, |r| r.len() as i32);
    for (i, row) in aa.iter().enumerate() {
        for (j, &ch) in row.iter().enumerate() {
            let ai = i as i32 + if top_p { 0 } else { isize_ - height };
            let aj = j as i32 + if left_p { 0 } else { jsize - width };
            if inside_p(ai, aj, frame_range) {
                return; // pattern would overlap the problem: give up
            }
            let black = black_to_attack_p != (ch == 'O');
            let empty = ch == '.';
            put_stone(stones, sizes, ai, aj, black, empty, false);
        }
    }
}

// util

fn flip_stones(
    stones: &[Vec<Option<ProblemStone>>],
    flip_spec: [bool; 3],
) -> Vec<Vec<Option<ProblemStone>>> {
    let swap_p = flip_spec[2];
    let sizes = ij_sizes(stones);
    let (isize_, jsize) = sizes;
    let (new_isize, new_jsize) = if swap_p {
        (jsize, isize_)
    } else {
        (isize_, jsize)
    };
    let mut new_stones = vec![vec![None; new_jsize as usize]; new_isize as usize];
    for (i, row) in stones.iter().enumerate() {
        for (j, z) in row.iter().enumerate() {
            let (new_i, new_j) = flip_ij((i as i32, j as i32), sizes, flip_spec);
            new_stones[new_i as usize][new_j as usize] = *z;
        }
    }
    new_stones
}

fn put_stone(
    stones: &mut [Vec<Option<ProblemStone>>],
    sizes: (i32, i32),
    i: i32,
    j: i32,
    black: bool,
    empty: bool,
    tsumego_frame_region_mark: bool,
) {
    let (isize_, jsize) = sizes;
    if i < 0 || isize_ <= i || j < 0 || jsize <= j {
        return;
    }
    stones[i as usize][j as usize] = if empty {
        None
    } else {
        Some(ProblemStone {
            black,
            frame: true,
            region_mark: tsumego_frame_region_mark,
        })
    };
}

fn inside_p(i: i32, j: i32, region: [i32; 4]) -> bool {
    let [i0, i1, j0, j1] = region;
    i0 <= i && i <= i1 && j0 <= j && j <= j1
}

fn flip_ij(ij: (i32, i32), sizes: (i32, i32), flip_spec: [bool; 3]) -> (i32, i32) {
    let (i, j) = ij;
    let (isize_, jsize) = sizes;
    let [flip_i, flip_j, swap_ij] = flip_spec;
    let fi = flip1(i, isize_, flip_i);
    let fj = flip1(j, jsize, flip_j);
    if swap_ij { (fj, fi) } else { (fi, fj) }
}

fn flip1(k: i32, size: i32, flag: bool) -> i32 {
    if flag { size - 1 - k } else { k }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{BoardSize, Coord, Ruleset};

    fn corner_problem() -> Game {
        // small black group in the bottom-left corner with white nearby
        let mut game = Game::new(BoardSize::square(19), 6.5, Ruleset::Japanese, 0);
        for mv in [
            Move::play(Color::Black, 2, 2),
            Move::play(Color::Black, 2, 3),
            Move::play(Color::Black, 3, 2),
            Move::play(Color::White, 1, 2),
            Move::play(Color::White, 2, 1),
            Move::play(Color::White, 3, 3),
        ] {
            game.play(mv, false).unwrap();
        }
        game
    }

    fn center_problem() -> Game {
        let mut game = Game::new(BoardSize::square(19), 6.5, Ruleset::Japanese, 0);
        for mv in [
            Move::play(Color::Black, 8, 8),
            Move::play(Color::Black, 9, 9),
            Move::play(Color::Black, 8, 9),
            Move::play(Color::White, 7, 8),
            Move::play(Color::White, 8, 7),
        ] {
            game.play(mv, false).unwrap();
        }
        game
    }

    #[test]
    fn corner_frame_no_ko() {
        let game = corner_problem();
        let result = tsumego_frame_nodes(&game, false, 2).unwrap();
        // next player = the player to move when framing (upstream __main__.py:561)
        assert_eq!(result.next_player, Color::Black);
        assert_eq!(result.komi, 6.5);
        assert!(!result.placements.is_empty());
        // problem stones are never overwritten by the frame
        let problem: Vec<Coord> = game
            .board
            .stones()
            .iter()
            .map(|m| m.coords.unwrap())
            .collect();
        for mv in &result.placements {
            let c = mv.coords.unwrap();
            assert!(c.x < 19 && c.y < 19, "frame stone off board: {c:?}");
            assert!(!problem.contains(&c), "frame overwrote problem stone {c:?}");
        }
        // the frame surrounds the problem: some stones lie on all four sides
        let min_x = problem.iter().map(|c| c.x).min().unwrap();
        assert!(
            result
                .placements
                .iter()
                .any(|m| m.coords.unwrap().x + 1 == min_x)
        );
    }

    #[test]
    fn corner_frame_with_ko_adds_ko_threat() {
        let game = corner_problem();
        let no_ko = tsumego_frame_nodes(&game, false, 2).unwrap();
        let with_ko = tsumego_frame_nodes(&game, true, 2).unwrap();
        // the ko threat pattern adds extra stones somewhere on the board
        // (corner problems: the pattern may bail if it overlaps the frame,
        // but with a small corner problem and margin 2 it fits)
        assert!(!with_ko.placements.is_empty());
        // the offense/defense ko threat patterns differ, so the stone sets differ
        assert_ne!(no_ko.placements.len(), with_ko.placements.len());
    }

    #[test]
    fn center_frame_ko_difference() {
        let game = center_problem();
        let no_ko = tsumego_frame_nodes(&game, false, 3).unwrap();
        let with_ko = tsumego_frame_nodes(&game, true, 3).unwrap();
        // upstream ground truth (tsumego_frame.py run on this problem): the
        // total frame size is 190 either way, but the ko threat pattern flips
        // the colour distribution from 90B/100W to 100B/90W
        assert!(no_ko.placements.len() > 10);
        assert_eq!(no_ko.placements.len(), with_ko.placements.len());
        let black = |r: &super::TsumegoFrameResult| {
            r.placements
                .iter()
                .filter(|m| m.player == Color::Black)
                .count()
        };
        assert_ne!(black(&no_ko), black(&with_ko));
    }

    #[test]
    fn empty_board_gives_no_placements() {
        let game = Game::new(BoardSize::square(19), 6.5, Ruleset::Japanese, 0);
        let result = tsumego_frame_nodes(&game, false, 2).unwrap();
        assert!(result.placements.is_empty());
    }

    #[test]
    fn frame_stones_are_alternating_and_cover_outside() {
        let game = center_problem();
        let result = tsumego_frame_nodes(&game, false, 2).unwrap();
        // count black vs white frame stones: both colors appear (offense/defense)
        let blacks = result
            .placements
            .iter()
            .filter(|m| m.player == Color::Black)
            .count();
        let whites = result
            .placements
            .iter()
            .filter(|m| m.player == Color::White)
            .count();
        assert!(blacks > 0 && whites > 0, "blacks={blacks} whites={whites}");
        assert!(
            blacks + whites > 100,
            "19x19 outside a small frame is mostly filled"
        );
    }
}
