//! Client-side prediction: acting on input now, and squaring it with the
//! server later.
//!
//! The client cannot wait a round trip to see its own player move. So it
//! applies each input to its own copy of the state the moment it is made,
//! and remembers the input. When a snapshot arrives saying "this is your
//! state after input *n*", the client takes that state as the truth, drops
//! the inputs up to *n*, and applies the remembered ones after *n* on top of
//! it again. If the simulation is deterministic and the server applied the
//! same inputs, the result is exactly the state the client already had and
//! nothing visibly happens. If the server knew something the client did not
//! — a collision, a hit — the client has been rolled back and replayed onto
//! the corrected past, and its present is consistent with the server again.

use crate::component::Encode;
use crate::error::PredictionError;
use crate::input::{ClientFrame, MAX_FRAME_INPUTS};
use std::collections::VecDeque;

/// The rules of the game, as far as prediction needs them: how one input
/// changes a state.
///
/// `step` must be deterministic — the same state and input giving the same
/// state bit for bit, on the client and the server — or every snapshot
/// becomes a correction. Floating point is fine as long as both sides run
/// the same code on the same kind of machine; a fixed timestep belongs
/// inside the step, not in the input.
pub trait Simulation {
    type State: Clone + PartialEq;
    type Input: Clone;

    fn step(&self, state: &mut Self::State, input: &Self::Input);
}

struct Pending<S: Simulation> {
    sequence: u32,
    input: S::Input,
    /// The predicted state after this input.
    after: S::State,
}

/// What a reconciliation found and did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reconciliation {
    /// The input sequence number the server state was after.
    pub acked: u32,
    /// Whether the server's state differed from what was predicted for that
    /// point. `false` means the prediction was exact and nothing was redone.
    pub mispredicted: bool,
    /// Inputs applied again on top of the server's state.
    pub replayed: usize,
}

/// Predicts one client's own state ahead of the server.
pub struct Predictor<S: Simulation> {
    simulation: S,
    /// The state after every input made so far.
    state: S::State,
    /// The last state the server confirmed, and the input it was after.
    confirmed: S::State,
    acked: u32,
    /// Inputs after `acked`, oldest first, consecutive.
    pending: VecDeque<Pending<S>>,
    next_sequence: u32,
    capacity: usize,
    mispredictions: u64,
}

impl<S: Simulation> Predictor<S> {
    /// Starts from `initial`, which must be the state the server starts
    /// this client from. At most `capacity` inputs may be awaiting
    /// acknowledgement at once.
    pub fn new(simulation: S, initial: S::State, capacity: usize) -> Self {
        Self {
            simulation,
            confirmed: initial.clone(),
            state: initial,
            acked: 0,
            pending: VecDeque::new(),
            next_sequence: 1,
            capacity,
            mispredictions: 0,
        }
    }

    /// Applies an input to the predicted state and remembers it; returns
    /// the sequence number it was given.
    pub fn predict(&mut self, input: S::Input) -> Result<u32, PredictionError> {
        if self.pending.len() >= self.capacity {
            return Err(PredictionError::BufferFull {
                capacity: self.capacity,
            });
        }
        let sequence = self.next_sequence;
        self.simulation.step(&mut self.state, &input);
        self.pending.push_back(Pending {
            sequence,
            input,
            after: self.state.clone(),
        });
        self.next_sequence = sequence.saturating_add(1);
        Ok(sequence)
    }

    /// The predicted state: the one to draw.
    pub fn state(&self) -> &S::State {
        &self.state
    }

    /// The last state the server confirmed.
    pub fn confirmed(&self) -> &S::State {
        &self.confirmed
    }

    /// The newest input sequence number the server has acknowledged.
    pub fn acked(&self) -> u32 {
        self.acked
    }

    /// Inputs made and not yet acknowledged, oldest first.
    pub fn pending(&self) -> impl Iterator<Item = (u32, &S::Input)> + '_ {
        self.pending.iter().map(|p| (p.sequence, &p.input))
    }

    /// How many reconciliations found the prediction wrong.
    pub fn mispredictions(&self) -> u64 {
        self.mispredictions
    }

    /// The frame to send the server now: every unacknowledged input, up to
    /// the frame limit, and the snapshot acknowledgement given.
    pub fn frame(&self, ack_tick: Option<u32>) -> ClientFrame<S::Input>
    where
        S::Input: Encode,
    {
        ClientFrame {
            ack_tick,
            first_sequence: self.pending.front().map_or(0, |p| p.sequence),
            inputs: self
                .pending
                .iter()
                .take(MAX_FRAME_INPUTS)
                .map(|p| p.input.clone())
                .collect(),
        }
    }

    /// Takes the server's word for the state after input `acked`, and
    /// replays the inputs made since on top of it.
    ///
    /// Gives `None`, and does nothing, for an acknowledgement older than one
    /// already reconciled: a snapshot that arrived out of order.
    pub fn reconcile(&mut self, server_state: S::State, acked: u32) -> Option<Reconciliation> {
        if acked < self.acked {
            return None;
        }
        // What this side believed the state after `acked` was.
        let predicted = if acked == self.acked {
            Some(&self.confirmed)
        } else {
            self.pending
                .iter()
                .find(|p| p.sequence == acked)
                .map(|p| &p.after)
        };
        let mispredicted = predicted != Some(&server_state);
        while self.pending.front().is_some_and(|p| p.sequence <= acked) {
            self.pending.pop_front();
        }
        self.acked = acked;
        // An acknowledgement of an input not yet made can only come from a
        // confused server; follow it rather than reuse its numbers.
        self.next_sequence = self.next_sequence.max(acked.saturating_add(1));
        let mut replayed = 0;
        if mispredicted {
            self.mispredictions += 1;
            let mut state = server_state.clone();
            for pending in self.pending.iter_mut() {
                self.simulation.step(&mut state, &pending.input);
                pending.after = state.clone();
                replayed += 1;
            }
            self.state = state;
        }
        self.confirmed = server_state;
        Some(Reconciliation {
            acked,
            mispredicted,
            replayed,
        })
    }
}
