//! When two moving discs first touch: the test behind the crowd's promise
//! that no two agents ever overlap.

use threers_math::Vector2;

/// Moves stop this far short of touching, so that rounding cannot turn
/// contact into overlap.
pub(crate) const SKIN: f32 = 1e-4;

/// When, as a share of the step, two discs first touch, if they do.
///
/// `offset` is the first disc's centre less the second's, and each moves
/// by its `step` at a steady pace until its `share` of the step is up and
/// then stands still. Discs already touching or overlapping count as
/// touching at once if they are closing, and not at all if they are not.
pub(crate) fn pair_contact(
    offset: Vector2,
    step_a: Vector2,
    share_a: f32,
    step_b: Vector2,
    share_b: f32,
    radius: f32,
) -> Option<f32> {
    // The first moment in [0, until] that offset + relative t is within
    // the radius.
    let sweep = |offset: Vector2, relative: Vector2, until: f32| -> Option<f32> {
        let closing = offset.dot(relative);
        let c = offset.length_sq() - radius * radius;
        if c <= 0.0 {
            return (closing < 0.0 && until > 0.0).then_some(0.0);
        }
        let speed_sq = relative.length_sq();
        let discriminant = closing * closing - speed_sq * c;
        if closing >= 0.0 || discriminant <= 0.0 {
            return None;
        }
        let t = (-closing - discriminant.sqrt()) / speed_sq;
        (t < until).then_some(t.max(0.0))
    };
    // Both moving, then only the one with the larger share.
    let both = share_a.min(share_b);
    if let Some(t) = sweep(offset, step_a - step_b, both) {
        return Some(t);
    }
    let offset = offset + (step_a - step_b) * both;
    let (relative, rest) = if share_a > share_b {
        (step_a, share_a - both)
    } else {
        (-step_b, share_b - both)
    };
    sweep(offset, relative, rest).map(|t| both + t)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The moment of contact for two discs moving and stopping at random,
    /// against stepping both along their moves in ten-thousandths.
    #[test]
    fn contact_is_found_when_and_only_when_discs_meet() {
        let mut rng = threers_math::Rng::new(6);
        let (mut met, mut missed) = (0, 0);
        for _ in 0..8000 {
            let mut vec =
                |scale: f32| Vector2::new(rng.range(-scale, scale), rng.range(-scale, scale));
            let (offset, step_a, step_b) = (vec(3.0), vec(3.0), vec(3.0));
            let (share_a, share_b, radius) = (rng.f32(), rng.f32(), rng.range(0.3, 1.2));
            if offset.length() < radius + 0.01 {
                continue;
            }
            let at = |t: f32| (offset + step_a * t.min(share_a) - step_b * t.min(share_b)).length();
            const N: usize = 10_000;
            let brute = (0..=N)
                .map(|i| i as f32 / N as f32)
                .find(|&t| at(t) < radius);
            match (
                pair_contact(offset, step_a, share_a, step_b, share_b, radius),
                brute,
            ) {
                (Some(t), Some(b)) => {
                    met += 1;
                    assert!((t - b).abs() < 2e-3, "contact at {t}, stepping finds {b}");
                    assert!(at(t) >= radius - 1e-3);
                }
                (None, None) => missed += 1,
                // A graze: the closest approach is within stepping's reach of the radius.
                (found, _) => {
                    let closest = (0..=N)
                        .map(|i| at(i as f32 / N as f32))
                        .fold(f32::INFINITY, f32::min);
                    assert!(
                        (closest - radius).abs() < 2e-3,
                        "{found:?} with a closest approach of {closest} against {radius}"
                    );
                }
            }
        }
        assert!(met > 300 && missed > 300, "{met} met, {missed} missed");
    }
}
