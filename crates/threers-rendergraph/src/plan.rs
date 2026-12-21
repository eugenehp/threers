//! Working out a frame from what its passes say they touch.
//!
//! Passes run in the order they were declared. A read sees the writes declared
//! before it, so there is no ordering to solve and no cycle to find, and a
//! frame is as predictable as the code that built it. What planning adds:
//!
//! - **Dropping passes.** One that writes only what nothing later reads is left
//!   out, and so is whatever fed only it.
//! - **Sharing memory.** Two transient resources of the same description whose
//!   uses do not overlap get one physical resource.
//! - **Saying no.** Reading what was never written, or sampling a texture
//!   while drawing to it, is an error naming the pass and the resource.

use std::fmt;

/// A resource in a graph. Only means something to the graph that made it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ResourceId(pub(crate) u32);

impl ResourceId {
    /// The resource at a position, for planning without [`Graph`](crate::Graph).
    pub fn from_index(index: usize) -> Self {
        Self(index as u32)
    }

    /// Its position among the graph's resources.
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// Which mips and layers of a texture an access touches. Buffers are one mip
/// and one layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Part {
    /// The first mip.
    pub mip: u32,
    /// How many mips.
    pub mips: u32,
    /// The first layer.
    pub layer: u32,
    /// How many layers.
    pub layers: u32,
}

impl Part {
    /// Every mip and layer.
    pub const ALL: Self = Self {
        mip: 0,
        mips: u32::MAX,
        layer: 0,
        layers: u32::MAX,
    };

    /// One mip, all layers.
    pub fn mip(mip: u32) -> Self {
        Self {
            mip,
            mips: 1,
            ..Self::ALL
        }
    }

    /// One layer, all mips.
    pub fn layer(layer: u32) -> Self {
        Self {
            layer,
            layers: 1,
            ..Self::ALL
        }
    }

    /// One mip of one layer.
    pub fn one(mip: u32, layer: u32) -> Self {
        Self {
            mip,
            mips: 1,
            layer,
            layers: 1,
        }
    }

    /// This part cut to a resource of `mips` by `layers`; `None` if it
    /// starts outside, or holds nothing.
    fn within(self, mips: u32, layers: u32) -> Option<Self> {
        if self.mip >= mips || self.layer >= layers || self.mips == 0 || self.layers == 0 {
            return None;
        }
        Some(Self {
            mip: self.mip,
            mips: self.mips.min(mips - self.mip),
            layer: self.layer,
            layers: self.layers.min(layers - self.layer),
        })
    }

    fn overlaps(self, other: Self) -> bool {
        self.mip < other.mip + other.mips
            && other.mip < self.mip + self.mips
            && self.layer < other.layer + other.layers
            && other.layer < self.layer + self.layers
    }
}

/// What a pass does to a resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Access {
    /// Uses what is there.
    Read,
    /// Replaces it whatever was there: a clear, or a draw or dispatch that
    /// covers all of the part.
    Replace,
    /// Changes it, keeping or using what was there: a loaded attachment, a
    /// blend, an atomic.
    Modify,
}

/// One resource one pass touches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Use {
    /// Which.
    pub resource: ResourceId,
    /// How.
    pub access: Access,
    /// Which mips and layers.
    pub part: Part,
}

/// What planning needs to know of a pass.
#[derive(Debug, Clone, Default)]
pub struct PassNode {
    /// For errors and timings.
    pub name: String,
    /// What it touches.
    pub uses: Vec<Use>,
    /// Kept even when nothing reads what it writes: a readback, a present.
    pub effect: bool,
}

/// What planning needs to know of a resource. Two transient ones with equal
/// descriptions may share memory.
#[derive(Debug, Clone)]
pub struct ResourceNode<D> {
    /// For errors.
    pub name: String,
    /// Whatever makes two resources interchangeable.
    pub desc: D,
    /// Mips, 1 for a buffer.
    pub mips: u32,
    /// Layers, 1 for a buffer.
    pub layers: u32,
    /// Made outside the graph, holding something already and read by someone
    /// afterwards. Never shared, and a pass that writes it is kept.
    pub imported: bool,
}

/// Why a graph cannot run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphError {
    /// A pass uses a part of a transient resource no pass before it wrote.
    /// Transient memory holds whatever its last user left, so this is never
    /// what was meant.
    ReadBeforeWrite {
        /// The pass that reads.
        pass: String,
        /// What it reads.
        resource: String,
    },
    /// A pass reads and writes, or writes twice, the same part of a resource.
    Conflict {
        /// The pass.
        pass: String,
        /// The resource.
        resource: String,
    },
    /// A use of mips or layers the resource does not have.
    OutOfRange {
        /// The pass.
        pass: String,
        /// The resource.
        resource: String,
    },
    /// A use of a resource of another graph.
    UnknownResource {
        /// The pass.
        pass: String,
    },
    /// A texture where a buffer goes, or the other way round.
    WrongKind {
        /// The pass.
        pass: String,
        /// The resource.
        resource: String,
    },
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ReadBeforeWrite { pass, resource } => write!(
                f,
                "pass {pass:?} uses {resource:?}, which no pass before it has written"
            ),
            Self::Conflict { pass, resource } => write!(
                f,
                "pass {pass:?} writes {resource:?} and also uses the same part of it"
            ),
            Self::OutOfRange { pass, resource } => write!(
                f,
                "pass {pass:?} uses mips or layers {resource:?} does not have"
            ),
            Self::UnknownResource { pass } => {
                write!(f, "pass {pass:?} uses a resource of another graph")
            }
            Self::WrongKind { pass, resource } => write!(
                f,
                "pass {pass:?} uses {resource:?} as a texture and it is a buffer, or the reverse"
            ),
        }
    }
}

impl std::error::Error for GraphError {}

/// What to run, and where each transient resource lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The passes to run, by position, in order.
    pub passes: Vec<usize>,
    /// For each resource, its physical one; `None` if it is imported or no
    /// pass that runs uses it.
    pub slots: Vec<Option<usize>>,
    /// For each physical resource, the first resource that uses it, whose
    /// description it has.
    pub physical: Vec<ResourceId>,
}

impl Plan {
    /// How many passes were left out of `total`.
    pub fn dropped(&self, total: usize) -> usize {
        total - self.passes.len()
    }
}

/// Plans a frame.
///
/// # Errors
///
/// A [`GraphError`] for the first pass that asks for something impossible.
/// Passes that would be dropped are checked too, so a graph does not start
/// failing the day something reads them.
pub fn plan<D: PartialEq>(
    resources: &[ResourceNode<D>],
    passes: &[PassNode],
) -> Result<Plan, GraphError> {
    let uses = check(resources, passes)?;

    // Backwards: `needed` is what a later pass, or someone after the frame,
    // still wants. A pass that replaces all of a resource ends the need for
    // whatever was in it before.
    let mut needed: Vec<bool> = resources.iter().map(|r| r.imported).collect();
    let mut keep = vec![false; passes.len()];
    for (at, pass) in passes.iter().enumerate().rev() {
        let wanted = pass.effect
            || uses[at]
                .iter()
                .any(|u| u.access != Access::Read && needed[u.resource.index()]);
        if !wanted {
            continue;
        }
        keep[at] = true;
        for u in &uses[at] {
            let r = &resources[u.resource.index()];
            let whole = u.part.mips == r.mips && u.part.layers == r.layers;
            if u.access == Access::Replace && whole {
                needed[u.resource.index()] = false;
            }
        }
        for u in &uses[at] {
            if u.access != Access::Replace {
                needed[u.resource.index()] = true;
            }
        }
    }
    let order: Vec<usize> = (0..passes.len()).filter(|&p| keep[p]).collect();

    // First and last use of each, among the passes that run.
    let mut life: Vec<Option<(usize, usize)>> = vec![None; resources.len()];
    for &at in &order {
        for u in &uses[at] {
            let span = &mut life[u.resource.index()];
            *span = Some(span.map_or((at, at), |(first, _)| (first, at)));
        }
    }
    let mut by_start: Vec<usize> = (0..resources.len())
        .filter(|&r| !resources[r].imported && life[r].is_some())
        .collect();
    by_start.sort_by_key(|&r| (life[r], r));
    let mut slots = vec![None; resources.len()];
    let mut physical: Vec<ResourceId> = Vec::new();
    let mut free_after: Vec<usize> = Vec::new();
    for r in by_start {
        let Some((first, last)) = life[r] else {
            continue;
        };
        let slot = (0..physical.len()).find(|&s| {
            free_after[s] < first && resources[physical[s].index()].desc == resources[r].desc
        });
        let slot = slot.unwrap_or_else(|| {
            physical.push(ResourceId(r as u32));
            free_after.push(0);
            physical.len() - 1
        });
        free_after[slot] = last;
        slots[r] = Some(slot);
    }
    Ok(Plan {
        passes: order,
        slots,
        physical,
    })
}

/// Every use cut to its resource's size, or what is wrong with one.
fn check<D>(
    resources: &[ResourceNode<D>],
    passes: &[PassNode],
) -> Result<Vec<Vec<Use>>, GraphError> {
    let mut written: Vec<Vec<bool>> = resources
        .iter()
        .map(|r| vec![r.imported; r.mips as usize * r.layers as usize])
        .collect();
    let mut all = Vec::with_capacity(passes.len());
    for pass in passes {
        let mut cut: Vec<Use> = Vec::with_capacity(pass.uses.len());
        for u in &pass.uses {
            let r =
                resources
                    .get(u.resource.index())
                    .ok_or_else(|| GraphError::UnknownResource {
                        pass: pass.name.clone(),
                    })?;
            let part = u
                .part
                .within(r.mips, r.layers)
                .ok_or_else(|| GraphError::OutOfRange {
                    pass: pass.name.clone(),
                    resource: r.name.clone(),
                })?;
            let clash = cut.iter().any(|o| {
                o.resource == u.resource
                    && o.part.overlaps(part)
                    && (o.access != Access::Read || u.access != Access::Read)
            });
            if clash {
                return Err(GraphError::Conflict {
                    pass: pass.name.clone(),
                    resource: r.name.clone(),
                });
            }
            cut.push(Use { part, ..*u });
        }
        // Reads first: a pass does not see its own writes.
        for u in cut.iter().filter(|u| u.access != Access::Replace) {
            let r = &resources[u.resource.index()];
            if cells(u.part, r.mips).any(|c| !written[u.resource.index()][c]) {
                return Err(GraphError::ReadBeforeWrite {
                    pass: pass.name.clone(),
                    resource: r.name.clone(),
                });
            }
        }
        for u in cut.iter().filter(|u| u.access == Access::Replace) {
            let r = &resources[u.resource.index()];
            for c in cells(u.part, r.mips) {
                written[u.resource.index()][c] = true;
            }
        }
        all.push(cut);
    }
    Ok(all)
}

fn cells(part: Part, mips: u32) -> impl Iterator<Item = usize> {
    (part.layer..part.layer + part.layers).flat_map(move |layer| {
        (part.mip..part.mip + part.mips).map(move |mip| (layer * mips + mip) as usize)
    })
}
