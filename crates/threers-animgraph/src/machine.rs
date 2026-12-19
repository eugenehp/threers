//! State machines: which blend tree is playing, and when to change.
//!
//! A machine holds states, each with a blend tree, and transitions between
//! them. Building one is plain data entry; [Animator](crate::Animator)
//! checks the whole of it against its parameters when the machine is added
//! as a layer, and from then on running it allocates nothing.
//!
//! States can be grouped into sub state machines, to any depth. A group
//! does two things. A transition can aim at the group, and lands on the
//! group's entry state. And a transition can leave from the group, in which
//! case it can fire from every state inside it: one "to hit reaction" drawn
//! from the group "locomotion" covers idle, walk and run. A transition
//! leaving from the top machine itself, [StateMachine::ROOT], is the
//! any-state transition.

use crate::error::AnimError;
use crate::params::{ParamId, ParamKind, Params, Weight};
use crate::pose::Transform;
use crate::tree::BlendTree;
use threers_math::easing::Easing;

/// A handle to a state of a [StateMachine].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StateId(pub u32);

/// A handle to a machine inside a [StateMachine]: the top one or a sub
/// state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MachineId(pub u32);

/// A handle to a transition of a [StateMachine].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TransitionId(pub u32);

/// A state: a blend tree and how it is played.
#[derive(Debug, Clone)]
pub struct State {
    pub name: String,
    pub tree: BlendTree,
    /// Playback rate: 1 is the clips' own speed. Negative reads as zero;
    /// playback does not run backward.
    pub speed: Weight,
    /// Whether the tree's clips repeat. When not, they hold their last pose
    /// once a lap is done, while the state's clock goes on counting.
    pub looping: bool,
}

impl State {
    /// A looping state at normal speed.
    pub fn new(name: &str, tree: BlendTree) -> Self {
        Self {
            name: name.to_owned(),
            tree,
            speed: Weight::Constant(1.0),
            looping: true,
        }
    }

    pub fn looping(mut self, looping: bool) -> Self {
        self.looping = looping;
        self
    }

    pub fn speed(mut self, speed: Weight) -> Self {
        self.speed = speed;
        self
    }
}

/// How a float is compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FloatTest {
    Greater,
    Less,
}

/// How an int is compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntTest {
    Greater,
    Less,
    Equal,
    NotEqual,
}

/// One thing that must hold for a transition to fire.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Condition {
    Float(ParamId, FloatTest, f32),
    Int(ParamId, IntTest, i32),
    /// The bool parameter has this value.
    Bool(ParamId, bool),
    /// The trigger is up. Firing the transition brings it down.
    Trigger(ParamId),
}

impl Condition {
    pub(crate) fn holds(&self, params: &Params) -> bool {
        match *self {
            Self::Float(id, FloatTest::Greater, v) => params.float(id) > v,
            Self::Float(id, FloatTest::Less, v) => params.float(id) < v,
            Self::Int(id, IntTest::Greater, v) => params.int(id) > v,
            Self::Int(id, IntTest::Less, v) => params.int(id) < v,
            Self::Int(id, IntTest::Equal, v) => params.int(id) == v,
            Self::Int(id, IntTest::NotEqual, v) => params.int(id) != v,
            Self::Bool(id, v) => params.bool(id) == v,
            Self::Trigger(id) => params.bool(id),
        }
    }

    fn check(&self, params: &Params) -> Result<(), AnimError> {
        match *self {
            Self::Float(id, _, v) => {
                if !v.is_finite() {
                    return Err(AnimError::NonFinite {
                        what: "condition threshold",
                    });
                }
                params.expect(id, ParamKind::Float)
            }
            Self::Int(id, _, _) => params.expect(id, ParamKind::Int),
            Self::Bool(id, _) => params.expect(id, ParamKind::Bool),
            Self::Trigger(id) => params.expect(id, ParamKind::Trigger),
        }
    }
}

/// Where a transition leaves from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    State(StateId),
    /// Any state inside this machine, however deep. With
    /// [StateMachine::ROOT], any state at all.
    Machine(MachineId),
}

/// Where a transition goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    State(StateId),
    /// The machine's entry state.
    Machine(MachineId),
}

/// How long a cross-fade takes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FadeTime {
    Seconds(f32),
    /// A fraction of one lap of the state being left, at the rate it is
    /// playing when the transition fires.
    SourceLaps(f32),
}

/// Whether, and by what, a cross-fade in progress can be cut short.
///
/// A cross-fade that is cut is not undone. The blend it had reached is
/// frozen and becomes what the new transition fades from, so the pose never
/// jumps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Interruption {
    /// Nothing: the fade runs to its end.
    #[default]
    None,
    /// Other transitions out of the state being left.
    Source,
    /// Transitions out of the state being entered.
    Destination,
    /// Either, those of the state being left tried first.
    SourceThenDestination,
    /// Either, those of the state being entered tried first.
    DestinationThenSource,
}

/// A way from one state to another.
#[derive(Debug, Clone, PartialEq)]
pub struct Transition {
    pub source: Source,
    pub target: Target,
    /// All of these must hold. For "this or that", add two transitions.
    pub conditions: Vec<Condition>,
    /// A point on the source state's clock, in laps, that must be reached
    /// for the transition to fire.
    ///
    /// On a looping state a value up to 1 is a point of every lap: 0.9
    /// fires nine tenths of the way round, on whichever lap the conditions
    /// hold. Otherwise it is a point that only has to have been passed: 3.0
    /// fires once three laps are done, and on a state that does not loop,
    /// 1.0 fires when its clip has played out.
    ///
    /// The transition fires at that instant, not at the end of the update
    /// in which it was passed: the rest of the update is spent in the fade.
    pub exit_time: Option<f32>,
    pub fade: FadeTime,
    /// The shape of the fade: maps the fraction of the fade's time gone by
    /// to the weight of the state being entered.
    pub curve: Easing,
    /// Where on its clock, in laps, the entered state starts.
    pub offset: f32,
    pub interruption: Interruption,
    /// For a transition leaving from a machine: whether it may fire when
    /// its target is the very state it would be leaving.
    pub can_target_self: bool,
}

impl Transition {
    /// An instant, unconditional transition; the builder methods add the rest.
    pub fn new(source: Source, target: Target) -> Self {
        Self {
            source,
            target,
            conditions: Vec::new(),
            exit_time: None,
            fade: FadeTime::Seconds(0.0),
            curve: Easing::Linear,
            offset: 0.0,
            interruption: Interruption::None,
            can_target_self: false,
        }
    }

    /// From one state to another.
    pub fn between(from: StateId, to: StateId) -> Self {
        Self::new(Source::State(from), Target::State(to))
    }

    pub fn when(mut self, condition: Condition) -> Self {
        self.conditions.push(condition);
        self
    }

    pub fn exit_time(mut self, laps: f32) -> Self {
        self.exit_time = Some(laps);
        self
    }

    /// A cross-fade of this many seconds.
    pub fn fade(mut self, seconds: f32) -> Self {
        self.fade = FadeTime::Seconds(seconds);
        self
    }

    pub fn fade_time(mut self, fade: FadeTime) -> Self {
        self.fade = fade;
        self
    }

    pub fn curve(mut self, curve: Easing) -> Self {
        self.curve = curve;
        self
    }

    pub fn offset(mut self, laps: f32) -> Self {
        self.offset = laps;
        self
    }

    pub fn interruption(mut self, interruption: Interruption) -> Self {
        self.interruption = interruption;
        self
    }

    pub fn can_target_self(mut self, allowed: bool) -> Self {
        self.can_target_self = allowed;
        self
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Group {
    pub parent: Option<usize>,
    pub entry: Option<Target>,
}

/// The cross-fade in progress.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Fade {
    pub transition: usize,
    /// The state being left. When "frozen", what is faded from is not this
    /// state but the snapshot taken when the fade began.
    pub from: usize,
    pub frozen: bool,
    pub to: usize,
    /// Seconds.
    pub elapsed: f64,
    pub duration: f64,
}

/// What a machine is doing, for inspection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FadeStatus {
    pub transition: TransitionId,
    /// The state being left. "None" when the fade is from a frozen blend:
    /// after an interruption, or when a state transitions to itself.
    pub from: Option<StateId>,
    pub to: StateId,
    /// The fraction of the fade's time gone by.
    pub progress: f32,
    /// The weight of the state being entered: the curve at "progress", kept
    /// within 0 to 1 as it is when poses are blended (a curve that
    /// overshoots does not push a pose past the state it is fading to).
    pub weight: f32,
}

/// A state machine and its playback state.
#[derive(Debug, Clone)]
pub struct StateMachine {
    pub(crate) states: Vec<State>,
    /// Per state: the machine it is directly inside.
    pub(crate) homes: Vec<usize>,
    pub(crate) groups: Vec<Group>,
    pub(crate) transitions: Vec<Transition>,
    /// Per state: the transitions that can fire from it, in priority order.
    pub(crate) candidates: Vec<Vec<u32>>,
    /// Per transition: the state it lands on.
    pub(crate) landings: Vec<usize>,
    /// Per state: its clock, in laps since it was entered.
    pub(crate) cycles: Vec<f64>,
    /// Per state: whether it has not advanced since it was entered.
    pub(crate) fresh: Vec<bool>,
    pub(crate) current: usize,
    pub(crate) fade: Option<Fade>,
    pub(crate) snapshot: Vec<Transform>,
    pub(crate) output: Vec<Transform>,
    pub(crate) bound: bool,
}

impl Default for StateMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl StateMachine {
    /// The top machine: the one every state and sub state machine is inside.
    pub const ROOT: MachineId = MachineId(0);

    pub fn new() -> Self {
        Self {
            states: Vec::new(),
            homes: Vec::new(),
            groups: vec![Group {
                parent: None,
                entry: None,
            }],
            transitions: Vec::new(),
            candidates: Vec::new(),
            landings: Vec::new(),
            cycles: Vec::new(),
            fresh: Vec::new(),
            current: 0,
            fade: None,
            snapshot: Vec::new(),
            output: Vec::new(),
            bound: false,
        }
    }

    fn group(&self, machine: MachineId) -> Result<usize, AnimError> {
        let index = machine.0 as usize;
        if index < self.groups.len() {
            Ok(index)
        } else {
            Err(AnimError::UnknownMachine { machine: machine.0 })
        }
    }

    fn state(&self, state: StateId) -> Result<usize, AnimError> {
        let index = state.0 as usize;
        if index < self.states.len() {
            Ok(index)
        } else {
            Err(AnimError::UnknownState { state: state.0 })
        }
    }

    /// Adds a state to the top machine. The first state added to a machine
    /// is its entry unless [set_entry](Self::set_entry) says otherwise.
    pub fn add_state(&mut self, state: State) -> StateId {
        self.push_state(0, state)
    }

    /// Adds a state to a machine.
    pub fn add_state_in(&mut self, machine: MachineId, state: State) -> Result<StateId, AnimError> {
        let group = self.group(machine)?;
        Ok(self.push_state(group, state))
    }

    fn push_state(&mut self, group: usize, state: State) -> StateId {
        self.states.push(state);
        self.homes.push(group);
        let id = StateId(self.states.len() as u32 - 1);
        self.groups[group].entry.get_or_insert(Target::State(id));
        self.bound = false;
        id
    }

    /// Adds a sub state machine inside "parent".
    pub fn add_machine(&mut self, parent: MachineId) -> Result<MachineId, AnimError> {
        let parent = self.group(parent)?;
        self.groups.push(Group {
            parent: Some(parent),
            entry: None,
        });
        let id = MachineId(self.groups.len() as u32 - 1);
        self.groups[parent].entry.get_or_insert(Target::Machine(id));
        self.bound = false;
        Ok(id)
    }

    /// Names the state, or sub state machine, a machine is entered at. It
    /// must be directly inside that machine.
    pub fn set_entry(&mut self, machine: MachineId, entry: Target) -> Result<(), AnimError> {
        let group = self.group(machine)?;
        let home = match entry {
            Target::State(s) => Some(self.homes[self.state(s)?]),
            Target::Machine(m) => self.groups[self.group(m)?].parent,
        };
        if home != Some(group) {
            return Err(AnimError::EntryOutside { machine: machine.0 });
        }
        self.groups[group].entry = Some(entry);
        self.bound = false;
        Ok(())
    }

    /// Adds a transition. Among the transitions that could fire at the same
    /// instant, the one leaving from the outermost machine wins, then
    /// inward, the state's own last; within one source, the one added first.
    pub fn add_transition(&mut self, transition: Transition) -> Result<TransitionId, AnimError> {
        match transition.source {
            Source::State(s) => self.state(s)?,
            Source::Machine(m) => self.group(m)?,
        };
        match transition.target {
            Target::State(s) => self.state(s)?,
            Target::Machine(m) => self.group(m)?,
        };
        let seconds = match transition.fade {
            FadeTime::Seconds(s) | FadeTime::SourceLaps(s) => s,
        };
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(AnimError::BadDuration);
        }
        if transition
            .exit_time
            .is_some_and(|e| !e.is_finite() || e < 0.0)
        {
            return Err(AnimError::OutOfRange { what: "exit time" });
        }
        if !transition.offset.is_finite() || transition.offset < 0.0 {
            return Err(AnimError::OutOfRange {
                what: "transition offset",
            });
        }
        self.transitions.push(transition);
        self.bound = false;
        Ok(TransitionId(self.transitions.len() as u32 - 1))
    }

    /// The state a target leads to: a machine's entry, followed down.
    fn landing(&self, target: Target) -> Result<usize, AnimError> {
        let mut target = target;
        // An entry is always directly inside its machine, so this goes one
        // level down per step and ends.
        loop {
            match target {
                Target::State(s) => return self.state(s),
                Target::Machine(m) => {
                    target = self.groups[self.group(m)?]
                        .entry
                        .ok_or(AnimError::NoEntry { machine: m.0 })?;
                }
            }
        }
    }

    /// Checks the machine against a parameter set and a joint count, sizes
    /// its buffers and puts it at its entry state.
    pub(crate) fn bind(&mut self, params: &Params, joints: usize) -> Result<(), AnimError> {
        for state in &self.states {
            if state.tree.joint_count() != joints {
                return Err(AnimError::JointCount {
                    expected: joints,
                    found: state.tree.joint_count(),
                });
            }
            state.tree.check_params(params)?;
            state.speed.check(params)?;
        }
        for t in &self.transitions {
            for c in &t.conditions {
                c.check(params)?;
            }
        }
        let entry = self.landing(Target::Machine(Self::ROOT))?;
        self.landings = self
            .transitions
            .iter()
            .map(|t| self.landing(t.target))
            .collect::<Result<_, _>>()?;

        // Each state's transitions, outermost source first.
        let mut chain = Vec::new();
        self.candidates = (0..self.states.len())
            .map(|s| {
                chain.clear();
                let mut group = Some(self.homes[s]);
                while let Some(g) = group {
                    chain.push(g);
                    group = self.groups[g].parent;
                }
                let mut list = Vec::new();
                for &g in chain.iter().rev() {
                    for (i, t) in self.transitions.iter().enumerate() {
                        let from_here = t.source == Source::Machine(MachineId(g as u32));
                        if from_here && (t.can_target_self || self.landings[i] != s) {
                            list.push(i as u32);
                        }
                    }
                }
                for (i, t) in self.transitions.iter().enumerate() {
                    if t.source == Source::State(StateId(s as u32)) {
                        list.push(i as u32);
                    }
                }
                list
            })
            .collect();

        self.cycles = vec![0.0; self.states.len()];
        self.fresh = vec![true; self.states.len()];
        self.snapshot = vec![Transform::IDENTITY; joints];
        self.output = vec![Transform::IDENTITY; joints];
        self.current = entry;
        self.fade = None;
        self.bound = true;
        Ok(())
    }

    pub fn state_count(&self) -> usize {
        self.states.len()
    }

    /// A state's name; "None" for an id this machine did not hand out.
    pub fn state_name(&self, state: StateId) -> Option<&str> {
        self.states.get(state.0 as usize).map(|s| s.name.as_str())
    }

    /// The state the machine is in. During a cross-fade this is the state
    /// being left; it becomes the one being entered when the fade ends.
    pub fn current_state(&self) -> StateId {
        StateId(self.current as u32)
    }

    /// The cross-fade in progress, if there is one.
    pub fn fade_status(&self) -> Option<FadeStatus> {
        let fade = self.fade.as_ref()?;
        let progress = fade.progress();
        Some(FadeStatus {
            transition: TransitionId(fade.transition as u32),
            from: (!fade.frozen).then_some(StateId(fade.from as u32)),
            to: StateId(fade.to as u32),
            progress,
            weight: self.transitions[fade.transition]
                .curve
                .apply(progress)
                .clamp(0.0, 1.0),
        })
    }

    /// A state's clock: laps since it was last entered. Zero for a state
    /// that has not been entered, or an id this machine did not hand out.
    pub fn laps(&self, state: StateId) -> f64 {
        self.cycles.get(state.0 as usize).copied().unwrap_or(0.0)
    }
}

impl Fade {
    pub(crate) fn progress_at(&self, elapsed: f64) -> f32 {
        if self.duration > 0.0 {
            (elapsed / self.duration).clamp(0.0, 1.0) as f32
        } else {
            1.0
        }
    }

    pub(crate) fn progress(&self) -> f32 {
        self.progress_at(self.elapsed)
    }
}
