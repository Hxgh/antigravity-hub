use std::cmp::Ordering;

use chrono::{DateTime, Utc};

use crate::models::{
    distinct_model_count, AccountHealthStatus, AccountRecord, AccountTier, T3ApplySettings,
    T3ApplyStrategy,
};

/// Protobuf zero-timestamp sentinel (1970-01-01T00:00:00Z..+24h) emitted when a full bucket has not started.
const EPOCH_SENTINEL_SECS: i64 = 86_400;

/// Rank candidates using the most recent local quota snapshot. This never invokes agy.
pub(crate) fn rank_accounts<'a>(
    accounts: impl IntoIterator<Item = &'a AccountRecord>,
    policy: &T3ApplySettings,
) -> Vec<&'a AccountRecord> {
    rank_accounts_at(accounts, policy, Utc::now())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum AvailabilityBand {
    Exhausted = 0,
    Unchecked = 1,
    Partial = 2,
    Low = 3,
    Sufficient = 4,
}

impl AvailabilityBand {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Exhausted => "exhausted",
            Self::Unchecked => "unchecked",
            Self::Partial => "partial",
            Self::Low => "low",
            Self::Sufficient => "sufficient",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct QuotaMetrics {
    pub(crate) band: AvailabilityBand,
    pub(crate) active_group_count: usize,
    pub(crate) sufficient_group_count: usize,
    pub(crate) min_remaining: f64,
    pub(crate) avg_remaining: f64,
    pub(crate) soonest_reset_ms: Option<i64>,
    pub(crate) has_expired_reset: bool,
}

fn official_tier_rank(tier: AccountTier) -> usize {
    match tier {
        AccountTier::Ultra20 => 0,
        AccountTier::Ultra5 => 1,
        AccountTier::Ultra => 2,
        AccountTier::Pro => 3,
        AccountTier::Jio => 4,
        AccountTier::Free => 5,
        AccountTier::Unknown => 6,
    }
}

fn meets_min_quota(remaining_percent: f64, min_quota_percent: u8) -> bool {
    if min_quota_percent == 0 {
        remaining_percent > 0.0
    } else {
        remaining_percent + 1e-9 >= f64::from(min_quota_percent)
    }
}

pub(crate) fn measure_quota(
    account: &AccountRecord,
    min_quota_percent: u8,
    now: DateTime<Utc>,
) -> QuotaMetrics {
    let Some(quota) = account.quota.as_ref().filter(|q| q.last_error.is_none()) else {
        return QuotaMetrics {
            band: AvailabilityBand::Unchecked,
            active_group_count: 0,
            sufficient_group_count: 0,
            min_remaining: -1.0,
            avg_remaining: -1.0,
            soonest_reset_ms: None,
            has_expired_reset: false,
        };
    };

    let non_empty_groups: Vec<_> = quota
        .groups
        .iter()
        .filter(|g| !g.buckets.is_empty())
        .collect();
    if non_empty_groups.is_empty() {
        return QuotaMetrics {
            band: AvailabilityBand::Unchecked,
            active_group_count: 0,
            sufficient_group_count: 0,
            min_remaining: -1.0,
            avg_remaining: -1.0,
            soonest_reset_ms: None,
            has_expired_reset: false,
        };
    }

    let mut group_mins = Vec::with_capacity(non_empty_groups.len());
    let mut sufficient_group_count = 0usize;
    let mut all_valid_pcts = Vec::new();
    let mut consumed_future_resets = Vec::new();
    let mut any_future_resets = Vec::new();
    let mut has_expired_reset = false;

    for group in &non_empty_groups {
        let mut group_pcts = Vec::new();
        for bucket in &group.buckets {
            if (0.0..=100.0).contains(&bucket.remaining_percent) {
                group_pcts.push(bucket.remaining_percent);
                all_valid_pcts.push(bucket.remaining_percent);
            }
            if let Some(reset_str) = bucket.reset_time.as_deref() {
                if let Ok(reset_dt) = DateTime::parse_from_rfc3339(reset_str) {
                    if reset_dt.timestamp() > EPOCH_SENTINEL_SECS {
                        if reset_dt > now {
                            let ms = reset_dt.timestamp_millis();
                            any_future_resets.push(ms);
                            if bucket.remaining_percent < 100.0 {
                                consumed_future_resets.push(ms);
                            }
                        } else if bucket.remaining_percent < 100.0 {
                            has_expired_reset = true;
                        }
                    }
                }
            }
        }
        if let Some(min_g) = group_pcts.into_iter().min_by(f64::total_cmp) {
            if meets_min_quota(min_g, min_quota_percent) {
                sufficient_group_count += 1;
            }
            group_mins.push(min_g);
        }
    }

    if group_mins.is_empty() {
        return QuotaMetrics {
            band: AvailabilityBand::Unchecked,
            active_group_count: non_empty_groups.len(),
            sufficient_group_count: 0,
            min_remaining: -1.0,
            avg_remaining: -1.0,
            soonest_reset_ms: None,
            has_expired_reset,
        };
    }

    let overall_min = group_mins.iter().copied().min_by(f64::total_cmp).unwrap_or(0.0);
    let max_group_min = group_mins.iter().copied().max_by(f64::total_cmp).unwrap_or(0.0);
    let avg_remaining = if all_valid_pcts.is_empty() {
        0.0
    } else {
        all_valid_pcts.iter().sum::<f64>() / all_valid_pcts.len() as f64
    };
    let band = if meets_min_quota(overall_min, min_quota_percent) {
        AvailabilityBand::Sufficient
    } else if overall_min > 0.0 {
        AvailabilityBand::Low
    } else if max_group_min > 0.0 {
        AvailabilityBand::Partial
    } else {
        AvailabilityBand::Exhausted
    };
    let soonest_reset_ms = consumed_future_resets
        .into_iter()
        .min()
        .or_else(|| any_future_resets.into_iter().min());

    QuotaMetrics {
        band,
        active_group_count: non_empty_groups.len(),
        sufficient_group_count,
        min_remaining: overall_min,
        avg_remaining,
        soonest_reset_ms,
        has_expired_reset,
    }
}

fn compare_soonest_reset_then_remaining(a: QuotaMetrics, b: QuotaMetrics) -> Ordering {
    match (a.soonest_reset_ms, b.soonest_reset_ms) {
        (Some(ra), Some(rb)) => ra
            .cmp(&rb)
            .then_with(|| b.min_remaining.total_cmp(&a.min_remaining))
            .then_with(|| b.avg_remaining.total_cmp(&a.avg_remaining)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => b
            .min_remaining
            .total_cmp(&a.min_remaining)
            .then_with(|| b.avg_remaining.total_cmp(&a.avg_remaining)),
    }
}

fn compare_strategy(a: QuotaMetrics, b: QuotaMetrics, strategy: T3ApplyStrategy) -> Ordering {
    match strategy {
        T3ApplyStrategy::HighestRemaining => b
            .min_remaining
            .total_cmp(&a.min_remaining)
            .then_with(|| b.avg_remaining.total_cmp(&a.avg_remaining)),
        T3ApplyStrategy::LowestRemaining => a
            .min_remaining
            .total_cmp(&b.min_remaining)
            .then_with(|| a.avg_remaining.total_cmp(&b.avg_remaining)),
        T3ApplyStrategy::SoonestReset => compare_soonest_reset_then_remaining(a, b),
    }
}

pub(crate) fn is_eligible_candidate(account: &AccountRecord) -> bool {
    !account.disabled
        && !account.t3_apply_locked
        && !account.oauth.refresh_token.trim().is_empty()
        && matches!(
            account.health_status,
            AccountHealthStatus::Healthy | AccountHealthStatus::Unchecked
        )
        && account.quota.as_ref().is_none_or(|q| q.last_error.is_none())
}

fn rank_accounts_at<'a>(
    accounts: impl IntoIterator<Item = &'a AccountRecord>,
    policy: &T3ApplySettings,
    now: DateTime<Utc>,
) -> Vec<&'a AccountRecord> {
    let mut candidates: Vec<_> = accounts
        .into_iter()
        .filter(|account| is_eligible_candidate(account))
        .map(|account| {
            let metrics = measure_quota(account, policy.min_quota_percent, now);
            (official_tier_rank(account.tier), metrics, account)
        })
        .collect();

    candidates.sort_by(|(tier_a, ma, a), (tier_b, mb, b)| {
        mb.band
            .cmp(&ma.band)
            .then_with(|| mb.active_group_count.cmp(&ma.active_group_count))
            .then_with(|| match ma.band {
                AvailabilityBand::Sufficient => compare_strategy(*ma, *mb, policy.strategy),
                // Fallback below the sufficient floor always prefers more usable quota over ~1% accounts.
                AvailabilityBand::Low => mb
                    .min_remaining
                    .total_cmp(&ma.min_remaining)
                    .then_with(|| mb.avg_remaining.total_cmp(&ma.avg_remaining))
                    .then_with(|| compare_soonest_reset_then_remaining(*ma, *mb)),
                AvailabilityBand::Partial => mb
                    .sufficient_group_count
                    .cmp(&ma.sufficient_group_count)
                    .then_with(|| {
                        if ma.sufficient_group_count > 0 {
                            compare_strategy(*ma, *mb, policy.strategy)
                        } else {
                            mb.avg_remaining.total_cmp(&ma.avg_remaining)
                        }
                    })
                    .then_with(|| mb.avg_remaining.total_cmp(&ma.avg_remaining)),
                AvailabilityBand::Unchecked => Ordering::Equal,
                AvailabilityBand::Exhausted => mb
                    .has_expired_reset
                    .cmp(&ma.has_expired_reset)
                    .then_with(|| compare_soonest_reset_then_remaining(*ma, *mb)),
            })
            .then_with(|| tier_a.cmp(tier_b))
            .then_with(|| {
                distinct_model_count(&b.available_models)
                    .cmp(&distinct_model_count(&a.available_models))
            })
            .then_with(|| a.id.cmp(&b.id))
    });
    candidates
        .into_iter()
        .map(|(_, _, account)| account)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agy_runner::parse_usage_json_output;
    use crate::models::AccountTier;
    use serde_json::json;

    fn account(id: &str, tier: AccountTier, remaining: f64, reset: &str) -> AccountRecord {
        let quota = parse_usage_json_output(
            &json!({"command":{"data":{"groups":[{"name":"Gemini","buckets":[
                {"window":"weekly","remaining_fraction":0.95,"reset_time":"2026-01-07T00:00:00Z"},
                {"window":"5h","remaining_fraction":remaining,"reset_time":reset}
            ]}]}}})
            .to_string(),
        )
        .unwrap();
        serde_json::from_value(json!({
            "id": id,
            "email": format!("{id}@example.com"),
            "sourceFormat": "manual",
            "tier": tier,
            "healthStatus": "healthy",
            "oauth": {"refreshToken": "fixture"},
            "quota": quota,
            "createdAt": "2026-01-01T00:00:00Z",
            "updatedAt": "2026-01-01T00:00:00Z"
        }))
        .unwrap()
    }

    #[test]
    fn soonest_reset_and_lowest_remaining_require_sufficient_quota_first() {
        let now = "2026-01-01T00:00:00Z".parse().unwrap();
        let accounts = [
            // Low quota (<20%) despite resetting very soon in 1m — must drop to fallback tier.
            account("almost-empty", AccountTier::Ultra5, 0.05, "2026-01-01T00:01:00Z"),
            account("low-15", AccountTier::Pro, 0.15, "2026-01-01T00:02:00Z"),
            // Sufficient quota (>=20%) accounts:
            account("pro-soon", AccountTier::Pro, 0.69, "2026-01-01T00:10:00Z"),
            account("ultra-fast", AccountTier::Ultra5, 0.80, "2026-01-01T01:20:00+01:00"), // 00:20Z
            account("ultra-slow", AccountTier::Ultra5, 0.25, "2026-01-01T01:00:00Z"),
            account("free-high", AccountTier::Free, 0.95, "2026-01-01T00:40:00Z"),
            account("fresh-full", AccountTier::Pro, 1.0, ""),
        ];
        let sorted = |strategy, min_quota_percent| {
            rank_accounts_at(
                &accounts,
                &T3ApplySettings {
                    strategy,
                    min_quota_percent,
                    ..Default::default()
                },
                now,
            )
            .into_iter()
            .map(|account| account.id.as_str())
            .collect::<Vec<_>>()
        };

        // SoonestReset with 20% floor: sufficient accounts sorted by soonest reset (unused 100% last among sufficient),
        // then low-quota accounts sorted by highest remaining (15% ahead of 5%).
        assert_eq!(
            sorted(T3ApplyStrategy::SoonestReset, 20),
            [
                "pro-soon",
                "ultra-fast",
                "free-high",
                "ultra-slow",
                "fresh-full",
                "low-15",
                "almost-empty",
            ]
        );
        // LowestRemaining with 20% floor: lowest among sufficient (>=20%) first, never 5%.
        assert_eq!(
            sorted(T3ApplyStrategy::LowestRemaining, 20),
            [
                "ultra-slow",
                "pro-soon",
                "ultra-fast",
                "free-high",
                "fresh-full",
                "low-15",
                "almost-empty",
            ]
        );
        // HighestRemaining: sorted by highest min_remaining across tiers; low-quota Ultra5 never beats Pro 69%.
        assert_eq!(
            sorted(T3ApplyStrategy::HighestRemaining, 20),
            [
                "fresh-full",
                "free-high",
                "ultra-fast",
                "pro-soon",
                "ultra-slow",
                "low-15",
                "almost-empty",
            ]
        );
        // Raising the floor to 50% demotes ultra-slow (25%) below sufficient (>=50%) accounts.
        assert_eq!(
            sorted(T3ApplyStrategy::SoonestReset, 50),
            [
                "pro-soon",
                "ultra-fast",
                "free-high",
                "fresh-full",
                "ultra-slow",
                "low-15",
                "almost-empty",
            ]
        );
    }

    #[test]
    fn ties_on_full_quota_or_reset_time_prefer_higher_official_tier() {
        let now = "2026-01-01T00:00:00Z".parse().unwrap();
        let accounts = [
            account("free", AccountTier::Free, 1.0, ""),
            account("jio", AccountTier::Jio, 1.0, ""),
            account("pro", AccountTier::Pro, 1.0, ""),
            account("ultra5", AccountTier::Ultra5, 1.0, ""),
            account("ultra20", AccountTier::Ultra20, 1.0, ""),
        ];
        for strategy in [
            T3ApplyStrategy::HighestRemaining,
            T3ApplyStrategy::SoonestReset,
            T3ApplyStrategy::LowestRemaining,
        ] {
            let ranked: Vec<_> = rank_accounts_at(
                &accounts,
                &T3ApplySettings {
                    strategy,
                    ..Default::default()
                },
                now,
            )
            .into_iter()
            .map(|a| a.id.as_str())
            .collect();
            assert_eq!(ranked, ["ultra20", "ultra5", "pro", "jio", "free"]);
        }
    }

    #[test]
    fn weekly_or_secondary_group_bottleneck_demotes_account_and_tracks_stale_resets() {
        let now = "2026-01-01T03:00:00Z".parse().unwrap();
        // 5h is 90% (+30m), but weekly is 8% (<20%), so effective quota is Low.
        let mut weekly_capped = account("weekly-capped", AccountTier::Pro, 0.9, "2026-01-01T03:30:00Z");
        weekly_capped.quota = parse_usage_json_output(
            &json!({"command":{"data":{"groups":[{"name":"Gemini","buckets":[
                {"window":"weekly","remaining_fraction":0.08,"reset_time":"2026-01-05T00:00:00Z"},
                {"window":"5h","remaining_fraction":0.90,"reset_time":"2026-01-01T03:30:00Z"}
            ]}]}}})
            .to_string(),
        )
        .ok();

        // Both groups sufficient (70%, 60%), resets in +2h.
        let mut healthy = account("healthy", AccountTier::Pro, 0.7, "2026-01-01T05:00:00Z");
        healthy.quota = parse_usage_json_output(
            &json!({"command":{"data":{"groups":[
                {"name":"Gemini","buckets":[{"window":"5h","remaining_fraction":0.70,"reset_time":"2026-01-01T05:00:00Z"}]},
                {"name":"Claude","buckets":[{"window":"5h","remaining_fraction":0.60,"reset_time":"2026-01-01T06:00:00Z"}]}
            ]}}})
            .to_string(),
        )
        .ok();

        // Claude is 5% (+5m) even though Gemini is 95%: demoted to Low.
        let mut claude_low = account("claude-low", AccountTier::Ultra, 0.95, "2026-01-01T05:00:00Z");
        claude_low.quota = parse_usage_json_output(
            &json!({"command":{"data":{"groups":[
                {"name":"Gemini","buckets":[{"window":"5h","remaining_fraction":0.95,"reset_time":"2026-01-01T05:00:00Z"}]},
                {"name":"Claude","buckets":[{"window":"5h","remaining_fraction":0.05,"reset_time":"2026-01-01T03:05:00Z"}]}
            ]}}})
            .to_string(),
        )
        .ok();

        // Stale exhausted (0% with reset_time already passed at 02:00Z) vs future exhausted (+1h).
        let stale_exhausted = account("stale-0", AccountTier::Pro, 0.0, "2026-01-01T02:00:00Z");
        let future_exhausted = account("future-0", AccountTier::Pro, 0.0, "2026-01-01T04:00:00Z");

        assert!(measure_quota(&stale_exhausted, 20, now).has_expired_reset);
        assert!(!measure_quota(&healthy, 20, now).has_expired_reset);

        let ranked: Vec<_> = rank_accounts_at(
            [&future_exhausted, &stale_exhausted, &claude_low, &weekly_capped, &healthy],
            &T3ApplySettings {
                strategy: T3ApplyStrategy::SoonestReset,
                min_quota_percent: 20,
                ..Default::default()
            },
            now,
        )
        .into_iter()
        .map(|a| a.id.as_str())
        .collect();
        assert_eq!(
            ranked,
            ["healthy", "claude-low", "weekly-capped", "stale-0", "future-0"]
        );
    }

    #[test]
    fn ranks_multi_group_and_usable_accounts_ahead_of_exhausted_ones() {
        let now = "2026-01-01T00:00:00Z".parse().unwrap();
        let mut two_groups = account("two-groups", AccountTier::Unknown, 0.9, "2026-01-01T02:00:00Z");
        two_groups.quota = parse_usage_json_output(
            &json!({"command":{"data":{"groups":[
                {"name":"Gemini Models","buckets":[{"window":"5h","remaining_fraction":0.9,"reset_time":"2026-01-01T02:00:00Z"}]},
                {"name":"Claude and GPT models","buckets":[{"window":"5h","remaining_fraction":1.0,"reset_time":""}]}
            ]}}})
            .to_string(),
        )
        .ok();
        let one_group = account("one-group", AccountTier::Unknown, 1.0, "");
        let exhausted = account("exhausted", AccountTier::Pro, 0.0, "2026-01-01T00:30:00Z");
        let unchecked = serde_json::from_value::<AccountRecord>(json!({
            "id": "unchecked",
            "email": "unchecked@example.com",
            "sourceFormat": "manual",
            "tier": "unknown",
            "healthStatus": "unchecked",
            "oauth": {"refreshToken": "fixture"},
            "createdAt": "2026-01-01T00:00:00Z",
            "updatedAt": "2026-01-01T00:00:00Z"
        }))
        .unwrap();

        for strategy in [
            T3ApplyStrategy::HighestRemaining,
            T3ApplyStrategy::LowestRemaining,
            T3ApplyStrategy::SoonestReset,
        ] {
            let ranked: Vec<_> = rank_accounts_at(
                [&exhausted, &unchecked, &one_group, &two_groups],
                &T3ApplySettings {
                    strategy,
                    ..Default::default()
                },
                now,
            )
            .into_iter()
            .map(|a| a.id.as_str())
            .collect();
            assert_eq!(ranked, ["two-groups", "one-group", "unchecked", "exhausted"]);
        }
    }

    #[test]
    fn omits_unavailable_and_locked_accounts_and_falls_back_to_unknown_quota() {
        let now = "2026-01-01T00:00:00Z".parse().unwrap();
        let a = account("known", AccountTier::Pro, 0.5, "2026-01-01T00:02:00Z");
        let mut missing = account("a-missing", AccountTier::Pro, 0.5, "");
        missing.quota = None;
        let mut quota_err = a.clone();
        quota_err.id = "quota-err".into();
        quota_err.quota.as_mut().unwrap().last_error = Some("transient".into());
        let mut no_refresh = a.clone();
        no_refresh.oauth.refresh_token.clear();
        let mut locked = a.clone();
        locked.t3_apply_locked = true;
        let mut paused = a.clone();
        paused.disabled = true;
        let mut failed = a.clone();
        failed.health_status = AccountHealthStatus::ValidationRequired;
        let ranked = rank_accounts_at(
            [&missing, &quota_err, &no_refresh, &locked, &paused, &failed, &a],
            &T3ApplySettings::default(),
            now,
        );
        assert_eq!(
            ranked.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
            ["known", "a-missing"]
        );
    }

    #[test]
    fn validates_policy_and_deserializes_legacy_plan_order_cleanly() {
        let defaults = T3ApplySettings::default();
        assert_eq!(defaults.min_quota_percent, 20);
        assert_eq!(
            serde_json::from_value::<T3ApplySettings>(json!({})).unwrap(),
            defaults
        );
        assert_eq!(
            serde_json::from_value::<T3ApplySettings>(json!({
                "limit": 2,
                "strategy": "soonest_reset",
                "planOrder": ["ultra20", "pro", "free"]
            }))
            .unwrap(),
            T3ApplySettings {
                limit: 2,
                strategy: T3ApplyStrategy::SoonestReset,
                min_quota_percent: 20,
            }
        );
        assert!(defaults.validate().is_ok());
        assert!(T3ApplySettings {
            limit: 0,
            ..defaults.clone()
        }
        .validate()
        .is_err());
        assert!(T3ApplySettings {
            min_quota_percent: 101,
            ..defaults.clone()
        }
        .validate()
        .is_err());
        assert_eq!(defaults.strategy, T3ApplyStrategy::HighestRemaining);
    }
}
