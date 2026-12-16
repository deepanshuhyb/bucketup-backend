use crate::solver::types::ShoppingWindow;

/// Split plan duration into deterministic shopping windows:
/// - With fridge: max 7 days per window (balanced tail if remainder <= 2)
/// - Without fridge: max 4 days per window
pub fn build_shopping_windows(days: i32, has_fridge: bool) -> Vec<ShoppingWindow> {
    let clamped_days = days.max(1);
    let max_window = if has_fridge { 7 } else { 4 };

    let mut lengths = Vec::new();
    let mut remaining = clamped_days;
    while remaining > 0 {
        let len = remaining.min(max_window);
        lengths.push(len);
        remaining -= len;
    }

    // Avoid a tiny 1-2 day tail restock when total > max_window by balancing the last two windows
    if lengths.len() >= 2 {
        let last_idx = lengths.len() - 1;
        if lengths[last_idx] <= 2 {
            let combined = lengths[last_idx - 1] + lengths[last_idx];
            lengths[last_idx - 1] = (combined + 1) / 2;
            lengths[last_idx] = combined / 2;
        }
    }

    let mut windows = Vec::with_capacity(lengths.len());
    let mut cursor = 1;
    for (idx, len) in lengths.into_iter().enumerate() {
        windows.push(ShoppingWindow {
            trip_index: (idx + 1) as i32,
            start_day: cursor,
            end_day: cursor + len - 1,
            duration_days: len,
        });
        cursor += len;
    }

    windows
}
