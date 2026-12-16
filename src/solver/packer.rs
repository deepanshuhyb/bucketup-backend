use std::collections::BTreeMap;

use uuid::Uuid;

use crate::{
    dto::SelectedPackDto,
    solver::types::CatalogPack,
};

#[derive(Debug, Clone)]
pub struct PackCoverResult {
    pub purchased_quantity_base: i32,
    pub leftover_quantity_base: i32,
    pub total_cost_minor_units: i32,
    pub packs: Vec<SelectedPackDto>,
}

/// Deterministic bounded minimum-cost pack cover with leftover tie-breaker.
pub fn pack_ingredient(
    required_quantity_base: i32,
    catalog_packs: &[CatalogPack],
    price_overrides: &BTreeMap<Uuid, i32>,
) -> PackCoverResult {
    if required_quantity_base <= 0 || catalog_packs.is_empty() {
        return PackCoverResult {
            purchased_quantity_base: 0,
            leftover_quantity_base: 0,
            total_cost_minor_units: 0,
            packs: Vec::new(),
        };
    }

    // Build effective (pack_idx, qty, price, overridden)
    let effective: Vec<(usize, i32, i32, bool)> = catalog_packs
        .iter()
        .enumerate()
        .map(|(idx, p)| {
            if let Some(&ov) = price_overrides.get(&p.id) {
                (idx, p.pack_quantity_base.max(1), ov.max(1), true)
            } else {
                (idx, p.pack_quantity_base.max(1), p.price_minor_units.max(1), false)
            }
        })
        .collect();

    // Find best value pack (lowest cost per base unit) for prefix reduction on huge quantities
    let max_pack_qty = effective.iter().map(|e| e.1).max().unwrap_or(1);
    let mut pre_counts = vec![0i32; catalog_packs.len()];
    let mut rem_req = required_quantity_base;

    if rem_req > max_pack_qty * 4 {
        if let Some(&(best_idx, best_qty, _, _)) = effective.iter().min_by(|a, b| {
            let ra = (a.2 as f64) / (a.1 as f64);
            let rb = (b.2 as f64) / (b.1 as f64);
            ra.total_cmp(&rb).then_with(|| b.1.cmp(&a.1))
        }) {
            let bulk_units = (rem_req - max_pack_qty * 2) / best_qty;
            if bulk_units > 0 {
                pre_counts[best_idx] += bulk_units;
                rem_req -= bulk_units * best_qty;
            }
        }
    }

    // Run exact DP over [0 .. rem_req + max_pack_qty]
    let limit = (rem_req + max_pack_qty) as usize;
    let inf = i64::MAX / 4;
    let mut dp = vec![inf; limit + 1];
    let mut choice: Vec<Option<usize>> = vec![None; limit + 1];
    dp[0] = 0;

    for q in 0..=limit {
        if dp[q] >= inf {
            continue;
        }
        for (e_idx, &(_orig_idx, p_qty, p_price, _)) in effective.iter().enumerate() {
            let next_q = (q + p_qty as usize).min(limit);
            let next_cost = dp[q] + p_price as i64;
            if next_cost < dp[next_q] {
                dp[next_q] = next_cost;
                choice[next_q] = Some(e_idx);
            }
        }
    }

    // Pick min-cost state >= rem_req, tie-breaking on smallest qty (least leftover)
    let mut best_q = limit;
    let mut best_cost = inf;
    for (q, &cost) in dp.iter().enumerate().skip(rem_req as usize) {
        if cost < best_cost {
            best_cost = cost;
            best_q = q;
        }
    }

    // Reconstruct DP counts (note: clamped transitions at `limit` only happen if rem_req == limit,
    // which cannot happen because max_pack_qty >= 1; reconstruct safely by checking exact step)
    let mut dp_counts = vec![0i32; catalog_packs.len()];
    let mut cur = best_q;
    // Fallback if best_q == limit and came from clamping
    if cur > 0 && choice[cur].is_none() {
        cur = rem_req as usize;
    }
    while cur > 0 {
        if let Some(e_idx) = choice[cur] {
            let (orig_idx, p_qty, p_price, _) = effective[e_idx];
            dp_counts[orig_idx] += 1;
            let prev = cur.saturating_sub(p_qty as usize);
            if dp[prev] + (p_price as i64) == dp[cur] {
                cur = prev;
            } else {
                // Clamped edge case safety: find any valid predecessor
                let mut found = false;
                for q_try in (cur.saturating_sub(p_qty as usize))..cur {
                    if dp[q_try] + (p_price as i64) == dp[cur] {
                        cur = q_try;
                        found = true;
                        break;
                    }
                }
                if !found {
                    break;
                }
            }
        } else {
            break;
        }
    }

    let mut total_purchased = 0i32;
    let mut total_cost = 0i32;
    let mut selected = Vec::new();

    for (idx, pk) in catalog_packs.iter().enumerate() {
        let cnt = pre_counts[idx] + dp_counts[idx];
        if cnt <= 0 {
            continue;
        }
        let unit_price = price_overrides
            .get(&pk.id)
            .copied()
            .unwrap_or(pk.price_minor_units)
            .max(1);
        let is_overridden = price_overrides.contains_key(&pk.id);
        total_purchased += cnt * pk.pack_quantity_base;
        total_cost += cnt * unit_price;
        selected.push(SelectedPackDto {
            store_pack_id: pk.id,
            pack_label: pk.pack_label.clone(),
            pack_quantity_base: pk.pack_quantity_base,
            count: cnt,
            unit_price_minor_units: unit_price,
            is_price_overridden: is_overridden,
        });
    }

    let leftover = (total_purchased - required_quantity_base).max(0);
    PackCoverResult {
        purchased_quantity_base: total_purchased,
        leftover_quantity_base: leftover,
        total_cost_minor_units: total_cost,
        packs: selected,
    }
}

pub fn build_store_search_url(template: &str, canonical_name: &str) -> String {
    let encoded: String = canonical_name
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b' ' => "%20".to_string(),
            other => format!("%{:02X}", other),
        })
        .collect();
    template.replace("{query}", &encoded)
}
