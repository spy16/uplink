/// `4m`, `2h`, `3d` ago, or `in 2d` for a time ahead (rounded up, so a
/// deferral of 2d reads `in 2d`).
pub fn ago(ms: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let (secs, ahead) = ((now - ms).abs() / 1000, ms > now);
    let per = |unit: i64| {
        if ahead {
            (secs + unit - 1) / unit
        } else {
            secs / unit
        }
    };
    let span = match secs {
        s if s < 60 && !ahead => return "now".to_string(),
        s if s < 3600 => format!("{}m", per(60).max(1)),
        s if s < 86_400 => format!("{}h", per(3600)),
        _ => format!("{}d", per(86_400)),
    };
    if ahead { format!("in {span}") } else { span }
}
