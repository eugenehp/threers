//! Declaring a frame.

use crate::plan::{Access, GraphError, Part, PassNode, ResourceId, ResourceNode, Use};
use wgpu::{BufferUsages, TextureUsages};

/// A transient texture's size and format. Two with equal descriptions may be
/// the same memory at different times in the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextureDesc {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Array layers.
    pub layers: u32,
    /// Mip levels.
    pub mips: u32,
    /// Samples a pixel: 1, or 4 for MSAA.
    pub samples: u32,
    /// Its format.
    pub format: wgpu::TextureFormat,
}

impl TextureDesc {
    /// One layer, one mip, one sample. A size of zero is taken as one.
    pub fn new(width: u32, height: u32, format: wgpu::TextureFormat) -> Self {
        Self {
            width: width.max(1),
            height: height.max(1),
            layers: 1,
            mips: 1,
            samples: 1,
            format,
        }
    }

    /// With array layers.
    pub fn layers(self, layers: u32) -> Self {
        Self { layers, ..self }
    }

    /// With mips.
    pub fn mips(self, mips: u32) -> Self {
        Self { mips, ..self }
    }

    /// With samples.
    pub fn samples(self, samples: u32) -> Self {
        Self { samples, ..self }
    }

    /// About how much memory it takes.
    pub fn bytes(&self) -> u64 {
        (0..self.mips)
            .map(|mip| {
                self.format.theoretical_memory_footprint(wgpu::Extent3d {
                    width: (self.width >> mip).max(1),
                    height: (self.height >> mip).max(1),
                    depth_or_array_layers: self.layers,
                })
            })
            .sum::<u64>()
            * u64::from(self.samples)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Desc {
    Texture(TextureDesc),
    Buffer(u64),
}

pub(crate) enum Imported<'a> {
    Texture(&'a wgpu::Texture),
    Buffer(&'a wgpu::Buffer),
}

pub(crate) struct Color {
    pub target: ResourceId,
    pub part: Part,
    pub clear: Option<wgpu::Color>,
    pub resolve: Option<ResourceId>,
}

pub(crate) struct Depth {
    pub target: ResourceId,
    pub part: Part,
    pub clear: Option<f32>,
    pub write: bool,
}

type Raster<'a> = Box<dyn FnOnce(&Context<'_>, &mut wgpu::RenderPass<'_>) + 'a>;
type Compute<'a> = Box<dyn FnOnce(&Context<'_>, &mut wgpu::ComputePass<'_>) + 'a>;
type Encode<'a> = Box<dyn FnOnce(&Context<'_>, &mut wgpu::CommandEncoder) + 'a>;
type External<'a> = Box<dyn FnOnce(&Context<'_>) + 'a>;

pub(crate) enum Work<'a> {
    Raster(Raster<'a>),
    Compute(Compute<'a>),
    Encode(Encode<'a>),
    External(External<'a>),
}

/// What a use needs the resource to have been made for.
#[derive(Clone, Copy)]
pub(crate) enum Usage {
    Texture(TextureUsages),
    Buffer(BufferUsages),
}

pub(crate) struct Pass<'a> {
    pub colors: Vec<Color>,
    pub depth: Option<Depth>,
    /// For each of the node's uses, in the same order.
    pub usages: Vec<Usage>,
    pub work: Work<'a>,
}

/// One frame: its resources and its passes. Build it, give it to
/// [`Runner::run`](crate::Runner::run), and build the next from scratch;
/// the textures behind it are kept by the runner.
///
/// `'a` is how long the passes may borrow what they draw.
#[derive(Default)]
pub struct Graph<'a> {
    pub(crate) resources: Vec<ResourceNode<Desc>>,
    pub(crate) imported: Vec<Option<Imported<'a>>>,
    pub(crate) nodes: Vec<PassNode>,
    pub(crate) passes: Vec<Pass<'a>>,
    pub(crate) error: Option<GraphError>,
}

impl<'a> Graph<'a> {
    /// An empty frame.
    pub fn new() -> Self {
        Self::default()
    }

    fn add(
        &mut self,
        name: &str,
        desc: Desc,
        (mips, layers): (u32, u32),
        from: Option<Imported<'a>>,
    ) -> ResourceId {
        self.resources.push(ResourceNode {
            name: name.to_owned(),
            desc,
            mips: mips.max(1),
            layers: layers.max(1),
            imported: from.is_some(),
        });
        self.imported.push(from);
        ResourceId::from_index(self.resources.len() - 1)
    }

    /// A texture that lives only as long as the passes that use it.
    pub fn texture(&mut self, name: &str, desc: TextureDesc) -> ResourceId {
        self.add(name, Desc::Texture(desc), (desc.mips, desc.layers), None)
    }

    /// A buffer that lives only as long as the passes that use it. Its
    /// contents start as anything.
    pub fn buffer(&mut self, name: &str, size: u64) -> ResourceId {
        self.add(name, Desc::Buffer(size), (1, 1), None)
    }

    /// A texture of your own: the screen, a render target, a history buffer.
    /// Passes that write it are always run. It needs the usages the passes
    /// put it to.
    pub fn import_texture(&mut self, name: &str, texture: &'a wgpu::Texture) -> ResourceId {
        let desc = TextureDesc {
            width: texture.width(),
            height: texture.height(),
            layers: texture.depth_or_array_layers(),
            mips: texture.mip_level_count(),
            samples: texture.sample_count(),
            format: texture.format(),
        };
        let parts = (desc.mips, desc.layers);
        self.add(
            name,
            Desc::Texture(desc),
            parts,
            Some(Imported::Texture(texture)),
        )
    }

    /// A buffer of your own.
    pub fn import_buffer(&mut self, name: &str, buffer: &'a wgpu::Buffer) -> ResourceId {
        self.add(
            name,
            Desc::Buffer(buffer.size()),
            (1, 1),
            Some(Imported::Buffer(buffer)),
        )
    }

    /// A texture's description; `None` for a buffer, or another graph's.
    pub fn desc(&self, texture: ResourceId) -> Option<TextureDesc> {
        match self.resources.get(texture.index())?.desc {
            Desc::Texture(desc) => Some(desc),
            Desc::Buffer(_) => None,
        }
    }

    /// Starts a pass. Say what it touches, then end with what it does:
    /// [`raster`](PassBuilder::raster), [`compute`](PassBuilder::compute),
    /// [`encode`](PassBuilder::encode) or [`external`](PassBuilder::external).
    pub fn pass<'g>(&'g mut self, name: &str) -> PassBuilder<'g, 'a> {
        PassBuilder {
            graph: self,
            node: PassNode {
                name: name.to_owned(),
                ..PassNode::default()
            },
            colors: Vec::new(),
            depth: None,
            usages: Vec::new(),
        }
    }
}

/// A pass being declared. See [`Graph::pass`].
#[must_use = "a pass is added by `raster`, `compute`, `encode` or `external`"]
pub struct PassBuilder<'g, 'a> {
    graph: &'g mut Graph<'a>,
    node: PassNode,
    colors: Vec<Color>,
    depth: Option<Depth>,
    usages: Vec<Usage>,
}

impl<'a> PassBuilder<'_, 'a> {
    fn uses(mut self, resource: ResourceId, access: Access, part: Part, usage: Usage) -> Self {
        let wrong = match self.graph.resources.get(resource.index()) {
            Some(r) => matches!(
                (r.desc, usage),
                (Desc::Texture(_), Usage::Buffer(_)) | (Desc::Buffer(_), Usage::Texture(_))
            )
            .then(|| GraphError::WrongKind {
                pass: self.node.name.clone(),
                resource: r.name.clone(),
            }),
            None => Some(GraphError::UnknownResource {
                pass: self.node.name.clone(),
            }),
        };
        if self.graph.error.is_none() {
            self.graph.error = wrong;
        }
        self.node.uses.push(Use {
            resource,
            access,
            part,
        });
        self.usages.push(usage);
        self
    }

    /// Samples all of a texture.
    pub fn samples(self, texture: ResourceId) -> Self {
        self.samples_part(texture, Part::ALL)
    }

    /// Samples some mips or layers, as a pass that fills one mip from the one
    /// above does.
    pub fn samples_part(self, texture: ResourceId, part: Part) -> Self {
        self.uses(
            texture,
            Access::Read,
            part,
            Usage::Texture(TextureUsages::TEXTURE_BINDING),
        )
    }

    /// Draws to a texture, as the next colour attachment: cleared first, or
    /// with `None` over what is there.
    pub fn color(self, texture: ResourceId, clear: Option<wgpu::Color>) -> Self {
        self.color_part(texture, Part::one(0, 0), clear)
    }

    /// Draws to one mip of one layer.
    pub fn color_part(
        mut self,
        texture: ResourceId,
        part: Part,
        clear: Option<wgpu::Color>,
    ) -> Self {
        self.colors.push(Color {
            target: texture,
            part,
            clear,
            resolve: None,
        });
        self.uses(
            texture,
            written(clear.is_some()),
            part,
            Usage::Texture(TextureUsages::RENDER_ATTACHMENT),
        )
    }

    /// Resolves the last colour attachment, a multisampled one, into
    /// `texture`.
    pub fn resolve(mut self, texture: ResourceId) -> Self {
        if let Some(last) = self.colors.last_mut() {
            last.resolve = Some(texture);
        }
        self.uses(
            texture,
            Access::Replace,
            Part::one(0, 0),
            Usage::Texture(TextureUsages::RENDER_ATTACHMENT),
        )
    }

    /// Tests against a depth texture and writes it: cleared first, or with
    /// `None` over what is there.
    pub fn depth(self, texture: ResourceId, clear: Option<f32>) -> Self {
        self.depth_part(texture, Part::one(0, 0), clear)
    }

    /// The same for one layer, such as a shadow cascade.
    pub fn depth_part(mut self, texture: ResourceId, part: Part, clear: Option<f32>) -> Self {
        self.depth = Some(Depth {
            target: texture,
            part,
            clear,
            write: true,
        });
        self.uses(
            texture,
            written(clear.is_some()),
            part,
            Usage::Texture(TextureUsages::RENDER_ATTACHMENT),
        )
    }

    /// Tests against a depth texture without writing it. The pass may sample
    /// it too.
    pub fn depth_test(mut self, texture: ResourceId) -> Self {
        let part = Part::one(0, 0);
        self.depth = Some(Depth {
            target: texture,
            part,
            clear: None,
            write: false,
        });
        self.uses(
            texture,
            Access::Read,
            part,
            Usage::Texture(TextureUsages::RENDER_ATTACHMENT),
        )
    }

    /// Binds a texture for storage.
    pub fn storage_texture(self, texture: ResourceId, access: Access, part: Part) -> Self {
        self.uses(
            texture,
            access,
            part,
            Usage::Texture(TextureUsages::STORAGE_BINDING),
        )
    }

    /// Binds a storage buffer.
    pub fn storage(self, buffer: ResourceId, access: Access) -> Self {
        self.uses(
            buffer,
            access,
            Part::ALL,
            Usage::Buffer(BufferUsages::STORAGE),
        )
    }

    /// Reads a buffer some other way: `UNIFORM`, `VERTEX`, `INDEX` or
    /// `INDIRECT`.
    pub fn reads_buffer(self, buffer: ResourceId, usage: BufferUsages) -> Self {
        self.uses(buffer, Access::Read, Part::ALL, Usage::Buffer(usage))
    }

    /// Copies from a texture or buffer.
    pub fn copies_from(self, resource: ResourceId) -> Self {
        let usage = self.copy(resource, TextureUsages::COPY_SRC, BufferUsages::COPY_SRC);
        self.uses(resource, Access::Read, Part::ALL, usage)
    }

    /// Copies over all of a texture or buffer.
    pub fn copies_to(self, resource: ResourceId) -> Self {
        let usage = self.copy(resource, TextureUsages::COPY_DST, BufferUsages::COPY_DST);
        self.uses(resource, Access::Replace, Part::ALL, usage)
    }

    fn copy(&self, resource: ResourceId, texture: TextureUsages, buffer: BufferUsages) -> Usage {
        match self.graph.resources.get(resource.index()).map(|r| r.desc) {
            Some(Desc::Buffer(_)) => Usage::Buffer(buffer),
            _ => Usage::Texture(texture),
        }
    }

    /// Uses a resource in a way the graph does not see, such as through
    /// commands an [`external`](Self::external) pass submits. It must already
    /// have the usages that needs, so this is for imported resources.
    pub fn touches(self, resource: ResourceId, access: Access) -> Self {
        let usage = match self.graph.resources.get(resource.index()).map(|r| r.desc) {
            Some(Desc::Buffer(_)) => Usage::Buffer(BufferUsages::empty()),
            _ => Usage::Texture(TextureUsages::empty()),
        };
        self.uses(resource, access, Part::ALL, usage)
    }

    /// Runs whether or not anything reads what it writes: for a pass that
    /// matters outside the graph.
    pub fn keep(mut self) -> Self {
        self.node.effect = true;
        self
    }

    fn finish(self, work: Work<'a>) {
        self.graph.nodes.push(self.node);
        self.graph.passes.push(Pass {
            colors: self.colors,
            depth: self.depth,
            usages: self.usages,
            work,
        });
    }

    /// Draws, in a render pass on the attachments named.
    pub fn raster(self, run: impl FnOnce(&Context<'_>, &mut wgpu::RenderPass<'_>) + 'a) {
        self.finish(Work::Raster(Box::new(run)));
    }

    /// Dispatches, in a compute pass.
    pub fn compute(self, run: impl FnOnce(&Context<'_>, &mut wgpu::ComputePass<'_>) + 'a) {
        self.finish(Work::Compute(Box::new(run)));
    }

    /// Records straight into the command encoder: copies, or passes of its
    /// own. Not timed.
    pub fn encode(self, run: impl FnOnce(&Context<'_>, &mut wgpu::CommandEncoder) + 'a) {
        self.finish(Work::Encode(Box::new(run)));
    }

    /// Runs something that submits its own commands, such as `threers`'s
    /// `Renderer::render_to`. What the graph has recorded is submitted first.
    /// Not timed.
    pub fn external(self, run: impl FnOnce(&Context<'_>) + 'a) {
        self.finish(Work::External(Box::new(run)));
    }
}

fn written(cleared: bool) -> Access {
    if cleared {
        Access::Replace
    } else {
        Access::Modify
    }
}

/// What a running pass has: the device, and the resources it declared.
pub struct Context<'r> {
    /// The device.
    pub device: &'r wgpu::Device,
    /// The queue.
    pub queue: &'r wgpu::Queue,
    pub(crate) node: &'r PassNode,
    pub(crate) textures: &'r [Option<&'r wgpu::Texture>],
    pub(crate) buffers: &'r [Option<&'r wgpu::Buffer>],
}

impl Context<'_> {
    fn declared(&self, id: ResourceId) -> bool {
        self.node.uses.iter().any(|u| u.resource == id)
    }

    /// A texture the pass declared. The same texture comes back frame after
    /// frame while the graph stays the same, so a bind group can be kept by
    /// comparing it.
    ///
    /// # Panics
    ///
    /// If the pass did not declare it: the graph would not know to keep it.
    pub fn texture(&self, id: ResourceId) -> &wgpu::Texture {
        self.textures
            .get(id.index())
            .copied()
            .flatten()
            .filter(|_| self.declared(id))
            .unwrap_or_else(|| panic!("pass {:?} did not declare this texture", self.node.name))
    }

    /// A buffer the pass declared.
    ///
    /// # Panics
    ///
    /// If the pass did not declare it.
    pub fn buffer(&self, id: ResourceId) -> &wgpu::Buffer {
        self.buffers
            .get(id.index())
            .copied()
            .flatten()
            .filter(|_| self.declared(id))
            .unwrap_or_else(|| panic!("pass {:?} did not declare this buffer", self.node.name))
    }

    /// A view of all of a texture, to sample: an array if it has layers, and
    /// the depth alone of a depth-stencil one.
    ///
    /// # Panics
    ///
    /// If the pass did not declare it.
    pub fn view(&self, id: ResourceId) -> wgpu::TextureView {
        let texture = self.texture(id);
        let format = texture.format();
        texture.create_view(&wgpu::TextureViewDescriptor {
            aspect: if format.has_depth_aspect() {
                wgpu::TextureAspect::DepthOnly
            } else {
                wgpu::TextureAspect::All
            },
            ..Default::default()
        })
    }

    /// A view of one mip of one layer.
    ///
    /// # Panics
    ///
    /// If the pass did not declare it.
    pub fn view_of(&self, id: ResourceId, mip: u32, layer: u32) -> wgpu::TextureView {
        one(self.texture(id), mip, layer)
    }
}

pub(crate) fn one(texture: &wgpu::Texture, mip: u32, layer: u32) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2),
        base_mip_level: mip,
        mip_level_count: Some(1),
        base_array_layer: layer,
        array_layer_count: Some(1),
        ..Default::default()
    })
}
