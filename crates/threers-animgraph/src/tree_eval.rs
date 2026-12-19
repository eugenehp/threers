//! Evaluating a blend tree: weights, lap lengths, poses, events, root steps.
//!
//! Each evaluation is three sweeps over the nodes, which are stored inputs
//! first. Forward: every node's weights over its inputs, and how long its
//! lap is. Backward from the output: every node's share of the output, so
//! that clips nobody is listening to are not sampled and do not report
//! events. Forward again: the poses (or, when advancing, the root steps).

use crate::blend_space::blend_1d;
use crate::error::AnimError;
use crate::events::{emit_crossings, EventSink, EventTag, Ramp, Span};
use crate::params::Params;
use crate::pose::{add_delta, sum_add, sum_finish, sum_start, Pose, Transform};
use crate::root_motion::RootDelta;
use crate::tree::{BlendTree, Kind};
use threers_math::Vector2;

/// A weight as read from a parameter: non-finite and negative count as zero.
fn clean(w: f32) -> f32 {
    if w.is_finite() && w > 0.0 {
        w
    } else {
        0.0
    }
}

fn unit(w: f32) -> f32 {
    clean(w).min(1.0)
}

impl BlendTree {
    /// First sweep: the weights of every node over its inputs, and the
    /// length of every node's lap.
    fn prepare(&mut self, params: &Params) {
        for i in 0..self.nodes.len() {
            let node = &self.nodes[i];
            let w = &mut self.weights[i];
            let duration = match &node.kind {
                Kind::Clip { clip, .. } => clip.duration(),
                Kind::Blend { weights } => {
                    let mut total = 0.0;
                    for (slot, weight) in w.iter_mut().zip(weights) {
                        *slot = clean(weight.value(params));
                        total += *slot;
                    }
                    if total > 0.0 {
                        w.iter_mut().for_each(|v| *v /= total);
                    } else if let Some(first) = w.first_mut() {
                        *first = 1.0;
                    }
                    blended(&self.durations, &node.inputs, w)
                }
                Kind::Blend1D { param, thresholds } => {
                    w.fill(0.0);
                    let (a, b, t) = blend_1d(thresholds, params.float(*param));
                    w[a] = 1.0 - t;
                    if b != a {
                        w[b] = t;
                    }
                    blended(&self.durations, &node.inputs, w)
                }
                Kind::Blend2D { x, y, space } => {
                    w.fill(0.0);
                    let at = Vector2::new(params.float(*x), params.float(*y));
                    for (index, weight) in space.weights(at) {
                        if weight > 0.0 {
                            w[index] = weight;
                        }
                    }
                    blended(&self.durations, &node.inputs, w)
                }
                Kind::Additive { weight, .. } | Kind::Masked { weight, .. } => {
                    w[0] = 1.0;
                    w[1] = unit(weight.value(params));
                    self.durations[node.inputs[0]]
                }
                Kind::Post(_) => {
                    w[0] = 1.0;
                    self.durations[node.inputs[0]]
                }
            };
            self.durations[i] = duration;
        }
    }

    /// Second sweep: how much of the output each node accounts for.
    fn share(&mut self) {
        self.shares.fill(0.0);
        if let Some(root) = self.shares.get_mut(self.root) {
            *root = 1.0;
        }
        for i in (0..self.nodes.len()).rev() {
            let share = self.shares[i];
            if share <= 0.0 {
                continue;
            }
            for (k, &input) in self.nodes[i].inputs.iter().enumerate() {
                self.shares[input] += share * self.weights[i][k];
            }
        }
    }

    /// How many seconds one lap of the tree takes under these parameters:
    /// the lengths of its clips, averaged by their weights. Zero for a tree
    /// with no nodes.
    pub fn duration(&mut self, params: &Params) -> f32 {
        self.prepare(params);
        self.durations.get(self.root).copied().unwrap_or(0.0)
    }

    /// The tree's pose at a point of its lap, into the tree's own buffer.
    ///
    /// "cycles" counts laps: its whole part is how many have gone by and its
    /// fraction is where in the lap every clip is sampled. With "looping"
    /// off the clips hold their last pose from one lap on.
    pub fn evaluate(&mut self, params: &Params, cycles: f64, looping: bool) -> &[Transform] {
        if self.nodes.is_empty() {
            return &[];
        }
        self.prepare(params);
        self.share();
        let phase = phase_of(cycles, looping);
        for i in 0..self.nodes.len() {
            if self.shares[i] <= 0.0 {
                continue;
            }
            let node = &self.nodes[i];
            let (before, rest) = self.poses.split_at_mut(i);
            let out = &mut rest[0][..];
            let w = &self.weights[i];
            match &node.kind {
                Kind::Clip { clip, .. } => {
                    clip.sample((phase * clip.duration() as f64) as f32, out);
                    if let Some(rm) = &self.root_motion
                        && !clip.is_additive()
                    {
                        out[rm.joint] = rm.residual(&out[rm.joint]);
                    }
                }
                Kind::Blend { .. } | Kind::Blend1D { .. } | Kind::Blend2D { .. } => {
                    let mut started = false;
                    for (k, &input) in node.inputs.iter().enumerate() {
                        let weight = w[k];
                        if weight <= 0.0 {
                            continue;
                        }
                        if weight >= 1.0 {
                            // The only input with any weight: its pose as it is.
                            out.copy_from_slice(&before[input]);
                            started = false;
                            break;
                        }
                        if started {
                            sum_add(out, &before[input], weight);
                        } else {
                            sum_start(out, &before[input], weight);
                            started = true;
                        }
                    }
                    if started {
                        sum_finish(out);
                    }
                }
                Kind::Additive { mask, .. } => {
                    out.copy_from_slice(&before[node.inputs[0]]);
                    if w[1] > 0.0 {
                        let delta = &before[node.inputs[1]];
                        for (j, (o, d)) in out.iter_mut().zip(delta).enumerate() {
                            let weight = w[1] * mask.as_ref().map_or(1.0, |m| m.weight(j));
                            *o = add_delta(o, d, weight);
                        }
                    }
                }
                Kind::Masked { mask, .. } => {
                    out.copy_from_slice(&before[node.inputs[0]]);
                    if w[1] > 0.0 {
                        let overlay = &before[node.inputs[1]];
                        for (j, (o, p)) in out.iter_mut().zip(overlay).enumerate() {
                            *o = o.lerp(p, w[1] * mask.weight(j));
                        }
                    }
                }
                Kind::Post(op) => {
                    out.copy_from_slice(&before[node.inputs[0]]);
                    op.apply(&self.skeleton, params, out);
                }
            }
        }
        &self.poses[self.root]
    }

    /// The pose [evaluate](Self::evaluate) last produced.
    pub fn output(&self) -> &[Transform] {
        self.poses.get(self.root).map_or(&[], |p| &p[..])
    }

    /// [evaluate](Self::evaluate), copied into a pose of the caller's.
    pub fn evaluate_into(
        &mut self,
        params: &Params,
        cycles: f64,
        looping: bool,
        out: &mut Pose,
    ) -> Result<(), AnimError> {
        if self.nodes.is_empty() {
            return Err(AnimError::Empty);
        }
        if out.len() != self.joint_count() {
            return Err(AnimError::JointCount {
                expected: self.joint_count(),
                found: out.len(),
            });
        }
        out.joints_mut()
            .copy_from_slice(self.evaluate(params, cycles, looping));
        Ok(())
    }

    /// Moves playback along a span of laps: reports the events of every clip
    /// that has a share of the output, and returns the root step (the
    /// identity unless root motion is on).
    ///
    /// The step is the clips' steps blended by the same weights as their
    /// poses. The weights are those of the parameters as they are now, taken
    /// as constant over the span.
    pub fn advance<S: EventSink + ?Sized>(
        &mut self,
        params: &Params,
        span: Span,
        tag: EventTag,
        sink: &mut S,
    ) -> RootDelta {
        self.advance_ramped(params, span, tag, None, sink)
    }

    /// [advance](Self::advance) for a stretch of a cross-fade, over which
    /// the tree's share of the layer changes as "ramp" says.
    pub(crate) fn advance_ramped<S: EventSink + ?Sized>(
        &mut self,
        params: &Params,
        span: Span,
        tag: EventTag,
        ramp: Option<Ramp>,
        sink: &mut S,
    ) -> RootDelta {
        if self.nodes.is_empty() {
            return RootDelta::IDENTITY;
        }
        self.prepare(params);
        self.share();
        for i in 0..self.nodes.len() {
            let share = self.shares[i];
            if share <= 0.0 {
                continue;
            }
            let node = &self.nodes[i];
            let w = &self.weights[i];
            let (before, rest) = self.steps.split_at_mut(i);
            rest[0] = match &node.kind {
                Kind::Clip { clip, events } => {
                    if !events.is_empty() {
                        let tag = EventTag {
                            weight: tag.weight * share,
                            ..tag
                        };
                        emit_crossings(events, span, clip.duration(), tag, ramp, sink);
                    }
                    match &self.root_motion {
                        Some(rm) => rm.delta(clip.as_ref(), span.from, span.to, span.looping),
                        None => RootDelta::IDENTITY,
                    }
                }
                Kind::Blend { .. } | Kind::Blend1D { .. } | Kind::Blend2D { .. } => {
                    let mut sum: Option<RootDelta> = None;
                    for (k, &input) in node.inputs.iter().enumerate() {
                        let weight = w[k];
                        if weight <= 0.0 {
                            continue;
                        }
                        if weight >= 1.0 {
                            sum = Some(before[input]);
                            break;
                        }
                        match &mut sum {
                            Some(s) => s.accumulate(&before[input], weight),
                            None => sum = Some(before[input].scaled(weight)),
                        }
                    }
                    sum.map_or(RootDelta::IDENTITY, |s| s.finished())
                }
                Kind::Additive { .. } | Kind::Post(_) => before[node.inputs[0]],
                Kind::Masked { mask, .. } => {
                    let base = before[node.inputs[0]];
                    match &self.root_motion {
                        Some(rm) if w[1] > 0.0 => {
                            base.lerp(&before[node.inputs[1]], w[1] * mask.weight(rm.joint))
                        }
                        _ => base,
                    }
                }
            };
        }
        self.steps[self.root]
    }
}

/// Where in its lap a clip is sampled.
fn phase_of(cycles: f64, looping: bool) -> f64 {
    if !cycles.is_finite() || cycles <= 0.0 {
        0.0
    } else if looping {
        cycles - cycles.floor()
    } else {
        cycles.min(1.0)
    }
}

/// The lap lengths of a node's inputs, averaged by its weights.
fn blended(durations: &[f32], inputs: &[usize], weights: &[f32]) -> f32 {
    inputs
        .iter()
        .zip(weights)
        .map(|(&i, &w)| durations[i] * w)
        .sum()
}
