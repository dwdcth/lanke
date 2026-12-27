use kata_core::Lang;

pub fn interp1d(_points: &[(f64, f64)], _x: f64) -> f64 {
    0.0
}

pub fn interp2d(_xs: &[f64], _ys: &[f64], _grid: &[&[f64]], _x: f64, _y: f64) -> f64 {
    0.0
}

pub fn format_rank_label(rank: f64, lang: Lang) -> String {
    if !rank.is_finite() {
        return "-".to_string();
    }
    let rounded = rank.round() as i32;
    match lang {
        Lang::ZhCn => {
            if rounded >= 1 {
                format!("{rounded}段")
            } else {
                format!("{}级", 1 - rounded)
            }
        }
        Lang::En => {
            if rounded >= 1 {
                format!("{rounded}d")
            } else {
                format!("{}k", 1 - rounded)
            }
        }
    }
}
