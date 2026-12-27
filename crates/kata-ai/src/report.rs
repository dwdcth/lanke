use kata_core::Game;

#[derive(Debug, Clone, Default)]
pub struct PlayerReportStats {
    pub num_moves: usize,
    pub accuracy: Option<f64>,
    pub mean_point_loss: f64,
    pub aim_weighted_loss: f64,
    pub max_point_loss: f64,
    pub estimated_rank: Option<f64>,
    pub mistake_buckets: Vec<usize>,
    pub top_move_matches: usize,
}

#[derive(Debug, Clone)]
pub struct GameReport {
    pub black: PlayerReportStats,
    pub white: PlayerReportStats,
    pub thresholds: Vec<f64>,
    pub depth_filter: Option<(usize, usize)>,
}

pub fn generate_game_report(
    _game: &Game,
    thresholds: &[f64],
    depth_filter: Option<(usize, usize)>,
) -> GameReport {
    GameReport {
        black: PlayerReportStats {
            mistake_buckets: vec![0; thresholds.len()],
            ..PlayerReportStats::default()
        },
        white: PlayerReportStats {
            mistake_buckets: vec![0; thresholds.len()],
            ..PlayerReportStats::default()
        },
        thresholds: thresholds.to_vec(),
        depth_filter,
    }
}
