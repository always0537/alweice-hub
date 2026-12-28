use hub_agent_base::quota::{ExtraUsage, QuotaGroup, QuotaWindow};

use super::*;

const NOW: i64 = 1_000_000;

/// The main group with these windows (`id`, used, resets at).
fn quota(
    available: bool,
    spending_until: Option<i64>,
    windows: &[(&str, u64, Option<i64>)],
) -> Quota {
    Quota {
        groups: vec![QuotaGroup {
            id: MAIN_GROUP.to_string(),
            label: None,
            title: None,
            windows: windows
                .iter()
                .map(|(id, used_bp, resets_at)| QuotaWindow {
                    id: id.to_string(),
                    label: id.to_string(),
                    used_bp: *used_bp,
                    resets_at: *resets_at,
                })
                .collect(),
        }],
        extra: Some(ExtraUsage {
            available,
            spending_until,
        }),
    }
}

fn at(until: i64, spending: bool) -> Option<Pause> {
    Some(Pause { until, spending })
}

#[test]
fn a_nearly_full_window_holds_back_until_every_full_one_reset() {
    let of =
        |windows: &[(&str, u64, Option<i64>)]| pause_at(&quota(true, None, windows), None, NOW);
    let (soon, later) = (Some(NOW + 100), Some(NOW + 900));
    assert_eq!(of(&[("5h", 9499, soon), ("7d", 5000, later)]), None);
    assert_eq!(
        of(&[("5h", 9500, soon), ("7d", 5000, later)]),
        at(NOW + 100, false)
    );
    assert_eq!(
        of(&[("5h", 9500, soon), ("7d", 9900, later)]),
        at(NOW + 900, false)
    );
    // Reset since, or no telling when.
    assert_eq!(of(&[("5h", 10_000, Some(NOW))]), None);
    assert_eq!(of(&[("5h", 10_000, None)]), None);
    // A window of one model.
    assert_eq!(of(&[("model:Fable", 10_000, soon)]), None);
}

#[test]
fn only_an_account_with_extra_usage_is_held_back() {
    let full = [("5h", 10_000, Some(NOW + 100))];
    assert_eq!(pause_at(&quota(false, None, &full), None, NOW), None);
    let mut unknown = quota(true, None, &full);
    unknown.extra = None;
    assert_eq!(pause_at(&unknown, None, NOW), None);
}

#[test]
fn spending_extra_usage_holds_back_whatever_the_windows_say() {
    let spending = |until| pause_at(&quota(true, Some(until), &[]), None, NOW);
    assert_eq!(spending(NOW + 50), at(NOW + 50, true));
    assert_eq!(spending(NOW), None);
}

#[test]
fn the_user_lets_it_go_on_up_to_that_reset_only() {
    let full = quota(true, None, &[("5h", 9_900, Some(NOW + 100))]);
    assert_eq!(pause_at(&full, Some(NOW + 100), NOW), None);
    // The same reset, read a second apart.
    assert_eq!(pause_at(&full, Some(NOW + 99), NOW), None);
    let next = quota(true, None, &[("5h", 9_900, Some(NOW + 18_100))]);
    assert_eq!(
        pause_at(&next, Some(NOW + 100), NOW),
        at(NOW + 18_100, false)
    );
}
