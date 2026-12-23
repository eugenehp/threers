//! The box tree.

use super::layout::TextMeasure;
use super::style::Style;

/// A node of a [`Ui`]: a slot and the generation of what lives in it.
///
/// A removed node's slot is reused by the next node added, under a new
/// generation, so an id kept past [`Ui::remove`] never reaches the node that
/// took its place: [`Ui::contains`] says it is gone, and the accessors panic
/// on it rather than answer for a stranger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub(crate) usize, pub(crate) u32);

/// What a node draws besides its box (background and borders).
#[derive(Debug, Clone, PartialEq)]
pub enum NodeKind {
    /// Only its box and children.
    Box,
    /// One line of text, in the node's font and colour (`white-space: nowrap`).
    Text(String),
    /// SVG path data in a `view_box` (x, y, width, height), scaled to the
    /// content box: stroked with `stroke` px lines and/or filled, in the
    /// node's colour (`currentColor`).
    Path {
        d: Vec<String>,
        view_box: [f32; 4],
        stroke: Option<f32>,
        fill: bool,
    },
    /// An image, fitted to the content box by `object-fit` (see
    /// [`image`](super::image)).
    Image { image: super::image::ImageRef },
    /// A texture the renderer has under `id` (a video frame, a camera, a
    /// 3D view), `width × height` texels, fitted like an image. Painters
    /// that have no such textures draw nothing for it.
    Surface { id: u64, width: u32, height: u32 },
}

/// A laid-out box: the border box, in pixels from the top-left of the UI.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }

    /// Whether a pointer at `(x, y)` is over the box, as Chrome hit-tests:
    /// the pixel `[x, x+1) × [y, y+1)` overlapping it, so a box starting at
    /// 60.95 is under a pointer at 60.
    pub fn hit(&self, x: f32, y: f32) -> bool {
        x + 1.0 > self.x && y + 1.0 > self.y && x < self.x + self.width && y < self.y + self.height
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Node {
    pub style: Style,
    pub kind: NodeKind,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub rect: Rect,
    pub removed: bool,
    /// For a scrolling box: the height of its content and how far it is
    /// scrolled, as last laid out.
    pub scroll_height: f32,
    pub scrolled: f32,
    /// Sideways, likewise: the content's width and how far it is scrolled.
    pub scroll_width: f32,
    pub scrolled_x: f32,
    /// A wrapped text node's lines, as last laid out.
    pub lines: Vec<String>,
    /// The width of each line as drawn (the text alone when it has no
    /// `lines`), for underlines and styled runs.
    pub line_widths: Vec<f32>,
    /// Styled runs over the text (see [`Ui::set_text_runs`]).
    pub runs: Option<Vec<super::rich_text::TextRun>>,
    /// Where each run's piece of each line goes, as last laid out.
    pub pieces: Vec<super::rich_text::Piece>,
    /// It reads right to left, as last laid out.
    pub rtl: bool,
    /// Its shape is drawn the other way round (`rtl-flip`, here or round
    /// it, where it reads right to left).
    pub flipped: bool,
    /// What it means to assistive technology (see [`super::a11y`]).
    pub semantics: Option<super::a11y::Semantics>,
    /// Which tenant of the slot this is (see [`NodeId`]).
    pub generation: u32,
    /// Changed, or something inside changed, since it was last laid out.
    pub dirty: bool,
    /// Content sizes measured for it, by `(width, height base)` bits: good
    /// for the pass in `measured_pass`, or for as long as the node stays
    /// clean inside a [`Ui::cache_layout`] boundary.
    pub measured: Vec<Measured>,
    pub measured_pass: u64,
    /// The layout pass that last placed it itself (not from a cache).
    pub placed_pass: u64,
    /// For a [`Ui::cache_layout`] boundary: the subtree as its last layout
    /// left it, and the box it was given.
    pub cache: Option<Box<LayoutCache>>,
    pub cache_boundary: bool,
    /// Painted after the rest, by this priority (see [`Ui::defer`]).
    pub deferred: Option<i32>,
    /// Placed against an anchor after layout (see [`Ui::anchor`]).
    pub anchor: Option<super::layers::Anchor>,
    /// Where in the source the node was added, for the inspector.
    pub origin: Option<&'static std::panic::Location<'static>>,
    /// Styles by state (see [`states`](super::states)).
    pub states: Option<Box<super::states::StateStyles>>,
    /// A group name, for group-hover styles.
    pub group: Option<String>,
    /// What style sheets know it by: its tag, id, classes, and the
    /// declarations of its own that go over theirs (see
    /// [`stylesheet`](crate::stylesheet)).
    pub ident: Option<Box<crate::stylesheet::Ident>>,
    /// A text node's colour is its parent's, as CSS inherits `color`, until
    /// it is given its own (see [`Ui::color_of`]).
    pub inherit_color: bool,
    /// A text node's font (family, size, weight, line height, style,
    /// wrapping) follows its parent's when that is restyled, as CSS
    /// inherits them, until it is given a style of its own.
    pub inherit_font: bool,
    /// For a box: which of its font's parts it takes from its parent (see
    /// [`inheritable`]), decided from the style it was given.
    pub inherits: u8,
    /// A path node's shape turned, scaled or moved (see
    /// [`Ui::set_path_transform`]).
    pub transform: Option<super::transform::Transformation>,
    /// A path node drawn along a stretch of its outline (see
    /// [`Ui::set_path_trim`]).
    pub trim: Option<super::trim::Trim>,
    /// Styles by a container's width (see [`Ui::container_query`]).
    pub query: Option<Box<super::responsive::ContainerQuery>>,
}

/// A content size, under the bits of the width and height base it was
/// measured for.
pub(crate) type Measured = (Option<u32>, Option<u32>, (f32, f32));

/// What laying out a cached subtree produced, to be put back when it is
/// given the same box again with nothing inside it changed.
#[derive(Debug, Clone)]
pub(crate) struct LayoutCache {
    pub rect: Rect,
    pub layout_units: bool,
    pub nodes: Vec<(usize, Rect, Vec<String>, f32, f32)>,
}

impl Node {
    fn new(style: Style, kind: NodeKind, parent: Option<NodeId>, generation: u32) -> Self {
        Node {
            style,
            kind,
            parent,
            children: vec![],
            rect: Rect::default(),
            removed: false,
            scroll_height: 0.0,
            scroll_width: 0.0,
            scrolled_x: 0.0,
            scrolled: 0.0,
            lines: vec![],
            line_widths: vec![],
            runs: None,
            pieces: vec![],
            rtl: false,
            flipped: false,
            semantics: None,
            generation,
            dirty: true,
            measured: vec![],
            measured_pass: 0,
            placed_pass: 0,
            cache: None,
            cache_boundary: false,
            deferred: None,
            anchor: None,
            origin: None,
            query: None,
            states: None,
            group: None,
            ident: None,
            inherit_color: false,
            inherit_font: false,
            inherits: 0,
            transform: None,
            trim: None,
        }
    }
}

/// A tree of styled boxes. Node 0 is the root.
#[derive(Debug, Clone)]
pub struct Ui {
    pub(crate) nodes: Vec<Node>,
    /// What a gone node's id gets in a release build (see
    /// [`crate::mistake`]): read as an empty box, its changes dropped.
    pub(crate) scratch: Box<Node>,
    /// Removed slots, for the next nodes added.
    pub(crate) free: Vec<usize>,
    /// Whether layout puts boxes on Blink's 1/64 px grid (see
    /// [`Ui::set_layout_units`]).
    pub(crate) layout_units: bool,
    /// Counts layouts, so a measurement knows which one it was taken in.
    pub(crate) pass: u64,
    /// Text already broken into lines, across layouts (`layout::WrapMemo`):
    /// a tree built again, or laid out again, wraps only what changed.
    pub(crate) wrap_memo: crate::layout::WrapMemo,
    /// Scrolling boxes moved since the last layout and nothing else
    /// ([`set_scroll_top`](Self::set_scroll_top)): the next layout moves
    /// their content instead of laying the tree out again.
    pub(crate) scrolls_pending: Vec<NodeId>,
    /// Sticky boxes moved to stay in view, and by how much, as last placed.
    pub(crate) stuck: Vec<(NodeId, f32)>,
    /// Fixed boxes this deferred (to undo when they stop being fixed).
    pub(crate) fixed_deferred: Vec<NodeId>,
    /// The viewport of the last layout.
    pub(crate) viewport: (f32, f32),
    /// Built on the first hit test after the boxes change.
    pub(crate) hits: std::sync::OnceLock<super::layers::HitIndex>,
    /// Animations running (see [`Ui::animate`]).
    pub(crate) animations: Vec<super::animation::Running>,
    /// Device pixels per UI pixel, which scroll offsets are snapped to.
    pub(crate) pixel_ratio: f32,
    /// What the pointer and keyboard are doing (see [`Ui::set_interaction`]).
    pub(crate) interaction: super::states::Interaction,
    /// Whether text can be selected at all (see [`Ui::set_text_selection`]).
    pub(crate) text_selection: bool,
    /// The theme asked for, and the system's appearance (see
    /// [`Ui::appearance`]).
    pub(crate) theme: super::states::Theme,
    pub(crate) system_appearance: super::states::Appearance,
    /// App-wide values, one per type (see [`Ui::set_global`]).
    pub(crate) globals: super::globals::Globals,
    /// Values, colours, text size and motion flowing down (see
    /// [`environment`](super::environment)).
    pub(crate) env: super::environment::Env,
    /// Nodes leaving with a transition (see [`transitions`](super::transitions)).
    pub(crate) leaving: Vec<(NodeId, f32)>,
    /// Containers showing the first child that fits (see [`fits`](super::fits)).
    pub(crate) fits: Vec<(NodeId, Vec<super::Display>)>,
    /// Boxes following another's place (see [`matched`](super::matched)).
    pub(crate) matched: Vec<super::matched::Matched>,
    /// Properties pulled by springs (see [`springs`](super::springs)).
    pub(crate) springs: Vec<super::springs::Sprung>,
    /// Values stated for ancestors (see [`preferences`](super::preferences)).
    /// The modal dialog open, if one is: the accessibility tree is it
    /// alone (see [`Ui::set_accessibility_modal`]).
    pub(crate) a11y_modal: Option<NodeId>,
    /// Messages for assistive technology to read, with an id each, and
    /// whether they interrupt (see [`Ui::announce`]).
    pub(crate) announcements: Vec<(u64, String, bool)>,
    pub(crate) announced: u64,
    /// Draw a focus ring where a focused node has no focus style of its own.
    pub(crate) focus_ring: bool,
    /// Boxes that settle on snap points (see [`scroll_snap`](super::scroll_snap)).
    pub(crate) snaps: Vec<(NodeId, super::scroll_snap::Snap)>,
    pub(crate) prefs: Vec<(NodeId, std::any::TypeId, std::rc::Rc<dyn std::any::Any>)>,
    /// Seconds stepped so far (see [`Ui::step`]), the clock `auto`
    /// scrollbars fade by.
    pub(crate) clock: f64,
    /// The host called [`Ui::step`] since the input's last tick: the tick
    /// leaves the animations to it.
    pub(crate) host_steps: bool,
    /// Nodes that flicker (see [`flicker`](super::flicker)).
    pub(crate) flickers: Vec<(NodeId, super::flicker::Flicker)>,
    /// For each scrolling box with an `auto` scrollbar: the scroll offset it
    /// was last seen at, and when its bar was last used.
    pub(crate) scrollbar_use: std::collections::HashMap<NodeId, (f32, f64)>,
}

impl Default for Ui {
    fn default() -> Self {
        Self::new()
    }
}

impl Ui {
    /// A new, empty tree, for an app that builds its UI again on every
    /// change: it keeps what this one learned that a rebuild would only
    /// work out again — its text already broken into lines (with an app's
    /// whole sidebar of paragraphs, most of a layout) — and its layout units.
    pub fn fresh(&mut self) -> Ui {
        let mut ui = Ui::new();
        ui.layout_units = self.layout_units;
        ui.wrap_memo = std::mem::take(&mut self.wrap_memo);
        ui
    }

    pub fn new() -> Self {
        Self {
            nodes: vec![Node::new(Style::default(), NodeKind::Box, None, 0)],
            scratch: Box::new(Node::new(Style::default(), NodeKind::Box, None, u32::MAX)),
            free: vec![],
            layout_units: false,
            pass: 0,
            wrap_memo: Default::default(),
            scrolls_pending: Vec::new(),
            stuck: Vec::new(),
            fixed_deferred: Vec::new(),
            viewport: (0.0, 0.0),
            hits: std::sync::OnceLock::new(),
            animations: vec![],
            pixel_ratio: 1.0,
            interaction: Default::default(),
            text_selection: true,
            theme: Default::default(),
            system_appearance: Default::default(),
            globals: Default::default(),
            env: Default::default(),
            leaving: vec![],
            fits: vec![],
            matched: vec![],
            springs: vec![],
            prefs: vec![],
            snaps: vec![],
            a11y_modal: None,
            announcements: vec![],
            announced: 0,
            focus_ring: true,
            clock: 0.0,
            host_steps: false,
            flickers: vec![],
            scrollbar_use: Default::default(),
        }
    }

    /// Lays boxes out on Blink's `LayoutUnit` grid (1/64 px), as a page's
    /// are, where float error is all that keeps one off it: a position or
    /// size within 1/512 px of the grid is put on it. Off by default.
    ///
    /// Where text lands decides how it rasterizes: Skia puts glyphs on
    /// quarter pixels, so a run laid out at 976.6199 px is drawn a quarter
    /// pixel left of the same run at Blink's 976.625. A UI meant to match a
    /// page pixel for pixel turns this on (and puts its own geometry on the
    /// grid with [`super::layout_unit`]).
    /// Device pixels per UI pixel (a display's scale factor): scroll
    /// offsets are laid out on whole device pixels, as a browser scrolls.
    pub fn set_pixel_ratio(&mut self, ratio: f32) {
        let ratio = if ratio.is_finite() && ratio > 0.0 {
            ratio
        } else {
            1.0
        };
        if self.pixel_ratio != ratio {
            self.pixel_ratio = ratio;
            self.invalidate_layout();
        }
    }

    pub fn set_layout_units(&mut self, on: bool) {
        if self.layout_units != on {
            self.layout_units = on;
            self.invalidate_layout();
        }
    }

    pub fn root(&self) -> NodeId {
        NodeId(0, self.nodes[0].generation)
    }

    /// Whether `id` is a node of this tree: added and not removed since.
    pub fn contains(&self, id: NodeId) -> bool {
        self.nodes
            .get(id.0)
            .is_some_and(|n| n.generation == id.1 && !n.removed)
    }

    /// The node `id` names, or a panic naming the mistake: an id from
    /// another tree, or one whose node was removed (its slot may since hold
    /// another).
    #[track_caller]
    pub(crate) fn node(&self, id: NodeId) -> &Node {
        if self.contains(id) {
            return &self.nodes[id.0];
        }
        crate::mistake::report(format_args!(
            "{id:?} is not in this Ui: it was removed, or is another tree's"
        ));
        &self.scratch
    }

    #[track_caller]
    pub(crate) fn node_mut(&mut self, id: NodeId) -> &mut Node {
        if self.contains(id) {
            return &mut self.nodes[id.0];
        }
        crate::mistake::report(format_args!(
            "{id:?} is not in this Ui: it was removed, or is another tree's"
        ));
        // (fresh each time: nothing written to it is kept)
        *self.scratch = Node::new(Style::default(), NodeKind::Box, None, u32::MAX);
        &mut self.scratch
    }

    /// Whether `id` is in this tree; where it isn't, the mistake reported
    /// (a panic in debug builds: see [`crate::mistake`]) for the caller to
    /// skip what it was doing.
    #[track_caller]
    pub(crate) fn check(&self, id: NodeId) -> bool {
        if self.contains(id) {
            return true;
        }
        crate::mistake::report(format_args!(
            "{id:?} is not in this Ui: it was removed, or is another tree's"
        ));
        false
    }

    /// How many nodes the tree has (the root included).
    pub fn live_nodes(&self) -> usize {
        self.nodes.len() - self.free.len()
    }

    /// How many node slots the tree holds, live or free: its memory, which
    /// removing and adding nodes reuses rather than grows.
    pub fn slots(&self) -> usize {
        self.nodes.len()
    }

    /// The id of what lives in slot `index` now.
    pub(crate) fn id_at(&self, index: usize) -> NodeId {
        NodeId(index, self.nodes[index].generation)
    }

    /// Marks `id` and every ancestor as needing layout. Always to the root:
    /// an ancestor can be dirty already (a `display: none` box is never laid
    /// out, so never cleaned) and still have clean ancestors above it.
    pub(crate) fn touch(&mut self, id: NodeId) {
        if !self.contains(id) {
            return;
        }
        self.invalidate_hits();
        self.env.beams_stale = true;
        let mut at = Some(id.0);
        while let Some(i) = at {
            let n = &mut self.nodes[i];
            n.dirty = true;
            n.measured.clear();
            at = n.parent.map(|p| p.0);
        }
    }

    /// Scrolls `id` to `top` (as `scroll_top`) without laying the tree out
    /// again: a scroll moves what the box holds and nothing else, so the
    /// next [`layout`](Self::layout) moves its content's boxes by as much —
    /// a frame of a long sidebar scrolled costs a walk of its boxes, not a
    /// layout of them, text and all. A box with scroll-driven transitions
    /// is laid out again as before.
    pub(crate) fn set_scroll_top(&mut self, id: NodeId, top: f32) {
        if !self.check(id) {
            return;
        }
        if self.style(id).scroll_top == top {
            return;
        }
        if self.env.scroll_transitions.iter().any(|(c, _)| *c == id)
            || !self.env.carousels.is_empty()
            || !self.env.cylinders.is_empty()
        {
            self.style_mut(id).scroll_top = top;
            return;
        }
        self.nodes[id.0].style.scroll_top = top;
        // what layout caches around it hold has it where it was
        for a in self.ancestors(id).collect::<Vec<_>>() {
            self.nodes[a.0].cache = None;
        }
        self.invalidate_hits();
        if !self.scrolls_pending.contains(&id) {
            self.scrolls_pending.push(id);
        }
        self.env.repaint.set(true);
    }

    /// Whether all that changed of `id`'s style (it was `was`) is where it's
    /// scrolled, or the `top` of an absolute box: then it's moved, with no
    /// layout. (A scroll bar's thumb is, at every step of a scroll: the
    /// whole tree was laid out for it.)
    fn only_moved(&mut self, id: NodeId, was: &Style) -> bool {
        let is = &self.nodes[id.0].style;
        let (top, scroll_top) = (is.top, is.scroll_top);
        let same = |s: &Style| {
            let mut s = s.clone();
            (s.top, s.scroll_top) = (was.top, was.scroll_top);
            s.same_layout(was)
        };
        if self.pass == 0 || self.nodes[id.0].dirty || self.nodes[0].dirty || !same(is) {
            return false;
        }
        if top == was.top {
            // (as `set_scroll_top` is told of it)
            self.nodes[id.0].style.scroll_top = was.scroll_top;
            self.set_scroll_top(id, scroll_top);
            return true;
        }
        let (super::style::Length::Px(to), super::style::Length::Px(from)) = (top, was.top) else {
            return false;
        };
        // (in a box that scrolls, where it is may be how far that goes; and
        // what's placed by it, or sized by both its ends, isn't only moved)
        let absolute = is.position == crate::style::Position::Absolute
            && is.bottom == super::style::Length::Auto;
        if scroll_top != was.scroll_top
            || !absolute
            || self.ancestors(id).any(|a| self.style(a).clip)
        {
            return false;
        }
        let by = to - from;
        let mut stack = vec![id.0];
        while let Some(i) = stack.pop() {
            let s = &self.nodes[i].style;
            if s.display == crate::style::Display::None
                || (i != id.0 && s.position == crate::style::Position::Fixed)
            {
                continue;
            }
            self.nodes[i].rect.y += by;
            stack.extend(self.nodes[i].children.iter().map(|c| c.0));
        }
        for a in self.ancestors(id).collect::<Vec<_>>() {
            self.nodes[a.0].cache = None;
        }
        self.place_anchored();
        self.touch_paint();
        true
    }

    /// The pending scrolls applied: each box's offset worked out as layout
    /// does (clamped to its content, on whole device pixels but at its end),
    /// its content moved by the change.
    fn apply_scrolls(&mut self) {
        self.unstick();
        for id in std::mem::take(&mut self.scrolls_pending) {
            if !self.contains(id) {
                continue;
            }
            let n = &self.nodes[id.0];
            let s = &n.style;
            let visible = (n.rect.height - s.border.vertical()).max(0.0);
            let end = (n.scroll_height - visible).max(0.0);
            let scrolled = s.scroll_top.clamp(0.0, end);
            let ratio = self.pixel_ratio;
            let scrolled = if scrolled < end {
                ((scrolled * ratio).round() / ratio).min(end)
            } else {
                end
            };
            let delta = scrolled - n.scrolled;
            if delta == 0.0 {
                continue;
            }
            self.nodes[id.0].scrolled = scrolled;
            let mut stack: Vec<usize> = self.nodes[id.0].children.iter().map(|c| c.0).collect();
            while let Some(i) = stack.pop() {
                let s = &self.nodes[i].style;
                if s.display == crate::style::Display::None
                    || s.position == crate::style::Position::Fixed
                {
                    continue;
                }
                self.nodes[i].rect.y -= delta;
                stack.extend(self.nodes[i].children.iter().map(|c| c.0));
            }
        }
        self.place_sticky();
        self.place_anchored();
        self.invalidate_hits();
    }

    /// How many layout passes have run: what a test reads to see that a
    /// change was only drawn.
    pub fn layout_passes(&self) -> u64 {
        self.pass
    }

    /// Asks for a repaint without a layout: what changed is how boxes look,
    /// not where they go.
    pub(crate) fn touch_paint(&mut self) {
        self.invalidate_hits();
        self.env.beams_stale = true;
        self.env.repaint.set(true);
    }

    /// Forgets every measurement and cached layout. Call it when the text
    /// measurer starts measuring differently (a font loaded, the scale
    /// changed): what [`Ui::cache_layout`] kept was measured by the old one.
    pub fn invalidate_layout(&mut self) {
        for n in &mut self.nodes {
            n.dirty = true;
            n.measured.clear();
            n.cache = None;
        }
    }

    /// Makes `id` a layout cache boundary: while
    /// nothing inside it changes and it is given the same box, a layout puts
    /// back what the last one computed for its subtree instead of measuring
    /// and placing it again, and the measurements inside it are kept from
    /// one layout to the next.
    ///
    /// Changes go through the tree's own methods ([`Ui::style_mut`],
    /// [`Ui::set_text`], adding and removing), which is how it knows. What it
    /// cannot know is that the [`TextMeasure`] passed to [`Ui::layout`]
    /// measures as it did last time: when that changes, call
    /// [`Ui::invalidate_layout`]. The result is the same layout either way —
    /// the cache only skips work whose answer is already known. A boundary
    /// given the same box moved is put back moved (with layout units, only by
    /// whole device pixels), its places then within float rounding of what
    /// laying it out gives.
    pub fn cache_layout(&mut self, id: NodeId, on: bool) {
        let n = self.node_mut(id);
        n.cache_boundary = on;
        if !on {
            n.cache = None;
        }
    }

    /// How many nodes the last [`Ui::layout`] laid out itself, as against
    /// putting back from a [`Ui::cache_layout`] boundary.
    pub fn laid_out_last(&self) -> usize {
        self.nodes
            .iter()
            .filter(|n| n.placed_pass == self.pass && !n.removed)
            .count()
    }

    #[track_caller]
    fn add(&mut self, parent: NodeId, mut style: Style, kind: NodeKind) -> NodeId {
        // (a parent gone: the root, in a release build)
        let parent = if self.check(parent) {
            parent
        } else {
            self.root()
        };
        // A box without a font of its own: its parent's (CSS inherits it).
        let inherits = if matches!(kind, NodeKind::Box) {
            inheritable(&style)
        } else {
            0
        };
        inherit_into(&self.nodes[parent.0].style, &mut style, inherits);
        let origin = Some(std::panic::Location::caller());
        let id = match self.free.pop() {
            Some(i) => {
                let generation = self.nodes[i].generation;
                self.nodes[i] = Node {
                    origin,
                    ..Node::new(style, kind, Some(parent), generation)
                };
                NodeId(i, generation)
            }
            None => {
                self.nodes.push(Node {
                    origin,
                    ..Node::new(style, kind, Some(parent), 0)
                });
                NodeId(self.nodes.len() - 1, 0)
            }
        };
        self.nodes[parent.0].children.push(id);
        self.nodes[id.0].inherits = inherits;
        self.touch(parent);
        // Style sheets style it at the next layout.
        if !self.env.sheets.is_empty() {
            self.env.sheets_fresh.push(id);
        }
        if self.nodes[id.0].style.transform.is_some() {
            self.sync_css_transform(id);
        }
        id
    }

    /// A box child of `parent`.
    #[track_caller]
    pub fn add_box(&mut self, parent: NodeId, style: Style) -> NodeId {
        self.add(parent, style, NodeKind::Box)
    }

    /// A line of text under `parent`, with `parent`'s font and colour (CSS
    /// inheritance of `color` and `font-*`).
    #[track_caller]
    pub fn add_text(&mut self, parent: NodeId, text: impl Into<String>) -> NodeId {
        let p = &self.node(parent).style;
        let style = Style {
            color: p.color,
            font_family: p.font_family.clone(),
            font_size: p.font_size,
            font_weight: p.font_weight,
            line_height: p.line_height,
            line_through: p.line_through,
            wrap: p.wrap,
            keep_newlines: p.keep_newlines,
            text_align: p.text_align,
            line_clamp: p.line_clamp,
            italic: p.italic,
            vertical: p.vertical,
            underline: p.underline,
            decoration_wavy: p.decoration_wavy,
            decoration_color: p.decoration_color,
            text_extras: p.text_extras.clone(),
            letter_spacing: p.letter_spacing,
            ..Style::default()
        };
        let id = self.add(parent, style, NodeKind::Text(text.into()));
        self.nodes[id.0].inherit_color = true;
        self.nodes[id.0].inherit_font = true;
        if self.text_scale() != 1.0 {
            self.scale_text(id);
        }
        if self.bold_text() {
            self.embolden_text(id);
        }
        id
    }

    /// The colour `id` paints text and shapes in, as CSS inherits `color`: a
    /// text node's own once it has been given one (by [`set_style`](Self::set_style)),
    /// else the nearest box's above it that has a colour of its own (given
    /// in CSS, white too, or other than the default white); a box's or a
    /// shape's own, likewise. So a
    /// panel recoloured for the dark appearance, or a button's hover
    /// colour, reaches the text inside.
    pub fn color_of(&self, id: NodeId) -> super::style::Rgba {
        const DEFAULT: super::style::Rgba = [1.0, 1.0, 1.0, 1.0];
        let n = &self.nodes[id.0];
        if matches!(n.kind, NodeKind::Text(_)) && !n.inherit_color {
            return n.style.color;
        }
        let skip = usize::from(matches!(n.kind, NodeKind::Text(_)));
        self.ancestors(id)
            .skip(skip)
            .map(|a| &self.nodes[a.0].style)
            .find(|s| s.color_set || s.color != DEFAULT)
            .map_or(DEFAULT, |s| s.color)
    }

    /// An icon or other vector shape (see [`NodeKind::Path`]).
    #[track_caller]
    pub fn add_path(
        &mut self,
        parent: NodeId,
        style: Style,
        d: Vec<String>,
        view_box: [f32; 4],
        stroke: Option<f32>,
        fill: bool,
    ) -> NodeId {
        self.add(
            parent,
            style,
            NodeKind::Path {
                d,
                view_box,
                stroke,
                fill,
            },
        )
    }

    /// Replaces a path node's data (`d`), keeping its view box, stroke and
    /// fill. Does nothing to a node that is not a path.
    pub fn set_path_data(&mut self, id: NodeId, d: Vec<String>) {
        if !self.check(id) {
            return;
        }
        if let NodeKind::Path {
            view_box,
            stroke,
            fill,
            d: old,
        } = self.kind(id).clone()
            && old != d
        {
            self.set_kind(
                id,
                NodeKind::Path {
                    d,
                    view_box,
                    stroke,
                    fill,
                },
            );
        }
    }

    /// Removes `id` and its subtree, freeing their slots for new nodes.
    /// Removing a node already gone does nothing; removing the root removes
    /// everything inside it, and keeps the root.
    pub fn remove(&mut self, id: NodeId) {
        if !self.contains(id) {
            return;
        }
        if id.0 == 0 {
            self.clear_children(id);
            return;
        }
        if let Some(p) = self.nodes[id.0].parent {
            self.nodes[p.0].children.retain(|&c| c != id);
            self.touch(p);
        }
        let mut stack = vec![id.0];
        while let Some(i) = stack.pop() {
            let n = &mut self.nodes[i];
            stack.extend(n.children.iter().map(|c| c.0));
            // Emptied, so a removed subtree holds no memory, and marked under
            // the next generation, so its old ids stop naming it.
            *n = Node {
                removed: true,
                ..Node::new(
                    Style::default(),
                    NodeKind::Box,
                    None,
                    n.generation.wrapping_add(1),
                )
            };
            self.free.push(i);
        }
    }

    /// Moves `id` and everything inside it by `(dx, dy)` after layout (for
    /// an app placing something as a renderer would, by its own rounding).
    pub fn offset(&mut self, id: NodeId, dx: f32, dy: f32) {
        if !self.check(id) {
            return;
        }
        // The next layout puts it back where layout would, so it must run.
        self.touch(id);
        self.offset_laid_out(id, dx, dy);
    }

    /// Moves `id`'s subtree as part of layout (anchoring): the result is
    /// the layout's, so nothing is marked for another.
    pub(crate) fn offset_laid_out(&mut self, id: NodeId, dx: f32, dy: f32) {
        self.invalidate_hits();
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            self.nodes[n.0].rect.x += dx;
            self.nodes[n.0].rect.y += dy;
            stack.extend(self.nodes[n.0].children.iter().copied());
        }
    }

    /// Moves `child` (a child of `parent`) to position `index` among its
    /// siblings (CSS `order`).
    pub fn move_child(&mut self, parent: NodeId, child: NodeId, index: usize) {
        let children = &mut self.node_mut(parent).children;
        if let Some(i) = children.iter().position(|&c| c == child) {
            children.remove(i);
            children.insert(index.min(children.len()), child);
            self.touch(parent);
        }
    }

    /// Moves `child` from wherever it is to the end of `parent`'s children
    /// (the DOM's `appendChild` of an attached node).
    pub fn reparent(&mut self, child: NodeId, parent: NodeId) {
        if !self.check(parent) || !self.check(child) {
            return;
        }
        if let Some(p) = self.node(child).parent {
            self.nodes[p.0].children.retain(|&c| c != child);
            self.touch(p);
        }
        self.nodes[child.0].parent = Some(parent);
        self.nodes[parent.0].children.push(child);
        self.touch(child);
    }

    /// Removes every child of `id`.
    pub fn clear_children(&mut self, id: NodeId) {
        for c in self.node(id).children.clone() {
            self.remove(c);
        }
    }

    #[track_caller]
    pub fn style(&self, id: NodeId) -> &Style {
        &self.node(id).style
    }

    /// The node's style, to change in place. Marks it for layout, whether or
    /// not anything is then changed.
    #[track_caller]
    pub fn style_mut(&mut self, id: NodeId) -> &mut Style {
        if !self.contains(id) {
            // (the scratch node's, dropped)
            return &mut self.node_mut(id).style;
        }
        self.touch(id);
        &mut self.nodes[id.0].style
    }

    #[track_caller]
    /// Changes `id`'s style with `f`. On a node with state or appearance
    /// styles, it changes the style they go over (which [`style_mut`](Self::style_mut)
    /// would not: the next change of state puts that back), and they go
    /// over it again.
    pub fn update_style(&mut self, id: NodeId, f: impl FnOnce(&mut Style)) {
        if !self.check(id) {
            return;
        }
        let font_before = inherited_of(&self.node(id).style);
        let before = Moving::of(&self.node(id).style);
        if let Some(base) = self
            .node_mut(id)
            .states
            .as_mut()
            .and_then(|s| s.base.as_mut())
        {
            f(base);
            // (`restyle` moves what transitions)
            let _ = before;
            self.restyle(id);
        } else {
            let was = self.node(id).style.clone();
            f(&mut self.nodes[id.0].style);
            // Only how it looks changed: drawn again, not laid out.
            if was.same_layout(&self.nodes[id.0].style) {
                if was != self.nodes[id.0].style {
                    self.touch_paint();
                }
            } else if self.only_moved(id, &was) {
            } else {
                self.touch(id);
            }
            self.style_moved(id, before, true);
        }
        // A new font: on to what inherits it.
        if inherited_of(&self.nodes[id.0].style) != font_before
            && matches!(self.nodes[id.0].kind, NodeKind::Box)
        {
            self.inherit_text_style(id);
            self.pass_inherited_down(id);
        }
    }

    pub fn set_style(&mut self, id: NodeId, mut style: Style) {
        if !self.check(id) {
            return;
        }
        // A box without a font family of its own takes its parent's (before
        // comparing, or every restyle would look like a change).
        let font_before = inherited_of(&self.nodes[id.0].style);
        let before = Moving::of(&self.nodes[id.0].style);
        if matches!(self.nodes[id.0].kind, NodeKind::Box) {
            let inherits = inheritable(&style);
            self.nodes[id.0].inherits = inherits;
            if let Some(p) = self.nodes[id.0].parent {
                inherit_into(&self.nodes[p.0].style.clone(), &mut style, inherits);
            }
        }
        // A node with state styles takes this as its style out of every
        // state, and the state it is in goes on top.
        if let Some(states) = &mut self.node_mut(id).states {
            states.base = Some(style);
            self.restyle(id);
            if inherited_of(&self.nodes[id.0].style) != font_before {
                self.pass_inherited_down(id);
            }
            return;
        }
        if self.node(id).style != style {
            let text = matches!(self.nodes[id.0].kind, NodeKind::Text(_));
            // A text node given a colour of its own stops inheriting one,
            // and given a style of its own, its font too.
            if text && style.color != self.nodes[id.0].style.color {
                self.nodes[id.0].inherit_color = false;
            }
            if text {
                self.nodes[id.0].inherit_font = false;
            }
            if self.nodes[id.0].style.same_layout(&style) {
                self.touch_paint();
            } else {
                self.touch(id);
            }
            let weight = style.font_weight;
            self.nodes[id.0].style = style;
            self.style_moved(id, before, true);
            if text {
                self.rescale_text_after_set(id);
                self.reembolden_text(id, weight);
            } else {
                self.inherit_text_style(id);
                if inherited_of(&self.nodes[id.0].style) != font_before {
                    self.pass_inherited_down(id);
                }
            }
        }
    }

    /// `id`'s font (family, size, weight, line height, alignment) and
    /// `white-space`, on to
    /// the boxes under it that do not set their own (and on to their text),
    /// as CSS inherits it.
    pub(crate) fn pass_inherited_down(&mut self, id: NodeId) {
        let parent = self.nodes[id.0].style.clone();
        for c in self.nodes[id.0].children.clone() {
            if !matches!(self.nodes[c.0].kind, NodeKind::Box) {
                continue;
            }
            let before = inherited_of(&self.nodes[c.0].style);
            let inherits = self.nodes[c.0].inherits;
            if let Some(base) = self.nodes[c.0]
                .states
                .as_mut()
                .and_then(|s| s.base.as_mut())
            {
                inherit_into(&parent, base, inherits);
            }
            inherit_into(&parent, &mut self.nodes[c.0].style, inherits);
            if inherited_of(&self.nodes[c.0].style) == before {
                continue;
            }
            self.touch(c);
            self.inherit_text_style(c);
            self.pass_inherited_down(c);
        }
    }

    /// The text right inside `id` takes its font again (a button restyled
    /// bold keeps no lighter text), as CSS inherits it.
    pub(crate) fn inherit_text_style(&mut self, id: NodeId) {
        let p = self.nodes[id.0].style.clone();
        let texts: Vec<NodeId> = self
            .children(id)
            .iter()
            .copied()
            .filter(|&c| {
                matches!(self.nodes[c.0].kind, NodeKind::Text(_)) && self.nodes[c.0].inherit_font
            })
            .collect();
        for c in texts {
            let s = &self.nodes[c.0].style;
            let same = s.font_family == p.font_family
                && s.text_align == p.text_align
                && self.own_weight(c) == p.font_weight
                && s.italic == p.italic
                && s.wrap == p.wrap
                && s.keep_newlines == p.keep_newlines
                && s.letter_spacing == p.letter_spacing
                && s.text_extras == p.text_extras
                && (
                    s.line_through,
                    s.underline,
                    s.decoration_wavy,
                    s.decoration_color,
                ) == (
                    p.line_through,
                    p.underline,
                    p.decoration_wavy,
                    p.decoration_color,
                )
                && self
                    .env
                    .unscaled
                    .get(&c)
                    .map_or((s.font_size, s.line_height), |u| *u)
                    == (p.font_size, p.line_height);
            if same {
                continue;
            }
            self.touch(c);
            let s = &mut self.nodes[c.0].style;
            s.font_family = p.font_family.clone();
            s.font_weight = p.font_weight;
            s.italic = p.italic;
            s.wrap = p.wrap;
            s.keep_newlines = p.keep_newlines;
            s.text_align = p.text_align;
            s.font_size = p.font_size;
            s.line_height = p.line_height;
            s.letter_spacing = p.letter_spacing;
            s.text_extras.clone_from(&p.text_extras);
            // Its box's decoration, given later (a class, a state): drawn
            // through its text, as CSS draws it.
            s.line_through = p.line_through;
            s.underline = p.underline;
            s.decoration_wavy = p.decoration_wavy;
            s.decoration_color = p.decoration_color;
            if self.text_scale() != 1.0 {
                self.env.unscaled.insert(c, (p.font_size, p.line_height));
                self.scale_text(c);
            }
            self.reembolden_text(c, p.font_weight);
        }
    }

    #[track_caller]
    pub fn kind(&self, id: NodeId) -> &NodeKind {
        &self.node(id).kind
    }

    #[track_caller]
    pub(crate) fn add_kind(&mut self, parent: NodeId, style: Style, kind: NodeKind) -> NodeId {
        self.add(parent, style, kind)
    }

    pub(crate) fn set_kind(&mut self, id: NodeId, kind: NodeKind) {
        if !self.check(id) {
            return;
        }
        self.touch(id);
        self.nodes[id.0].kind = kind;
    }

    /// Replaces a text node's text.
    #[track_caller]
    /// Text node `id`'s lines as last laid out: as wrapped, clamped or
    /// ellipsised; its text whole when it was none of those.
    pub fn text_lines_of(&self, id: NodeId) -> Vec<String> {
        let n = self.node(id);
        match &n.kind {
            NodeKind::Text(t) if n.lines.is_empty() => vec![t.clone()],
            NodeKind::Text(_) => n.lines.clone(),
            _ => vec![],
        }
    }

    pub fn set_text(&mut self, id: NodeId, text: impl Into<String>) {
        if !self.check(id) {
            return;
        }
        let kind = NodeKind::Text(text.into());
        if self.node(id).kind != kind {
            self.touch(id);
            self.nodes[id.0].kind = kind;
        }
    }

    #[track_caller]
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        &self.node(id).children
    }

    #[track_caller]
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).parent
    }

    /// The border box from the last [`layout`](Self::layout).
    #[track_caller]
    pub fn rect(&self, id: NodeId) -> Rect {
        self.node(id).rect
    }

    /// Lays the tree out in a `width × height` viewport. Nothing is done
    /// when nothing has changed since the last layout at this size, so
    /// calling it every frame, or
    /// several times a frame, costs nothing while nothing happens. Changes
    /// through the tree's methods count; a [`TextMeasure`] that starts
    /// measuring differently does not — call [`Ui::invalidate_layout`].
    pub fn layout(&mut self, width: f32, height: f32, text: &mut dyn TextMeasure) {
        // Text measured as it is shown: its case, its figures.
        let mut shown = super::paint::ExtrasMeasure(text);
        let text: &mut dyn TextMeasure = &mut shown;
        // Beams follow their styles: put on, changed or fading out.
        if self.env.beams_stale || self.env.beams_still != self.env.reduce_motion {
            self.env.beams_stale = false;
            self.env.beams_still = self.env.reduce_motion;
            self.sync_beams();
        }
        // A frame is coming: what asked for a repaint gets it.
        self.env.repaint.set(false);
        if self.pass > 0 && !self.nodes[0].dirty && self.viewport == (width, height) {
            // only scrolled: the content moved, the rest as it was
            if !self.scrolls_pending.is_empty() {
                self.apply_scrolls();
            }
            return;
        }
        self.scrolls_pending.clear();
        // laid out afresh: sticky boxes back where the flow has them
        self.stuck.clear();
        self.defer_fixed();
        let new_width = self.viewport.0 != width;
        self.viewport = (width, height);
        // Styles for window widths (`When::min_width`) before the layout
        // that uses them.
        if new_width {
            self.restyle_for_width();
        }
        // Style sheets' rules, on what changed since they were last applied.
        self.apply_stylesheets();
        self.resolve_directions();
        super::layout::layout(self, width, height, text);
        // Container queries restyle by what layout found, and a restyle can
        // move what they read: lay out again until they settle (in two
        // more at most, given containment).
        for _ in 0..2 {
            let queries = self.apply_container_queries() | self.restyle_for_containers();
            let ratios = self.apply_aspect_ratios();
            if !(self.apply_fits(text) | queries | ratios) {
                break;
            }
            super::layout::layout(self, width, height, text);
        }
        self.mirror_layout();
        self.place_carousels();
        self.place_cylinders();
        self.place_scroll_transitions();
        // Indicators placed for the first time (or at once) need their
        // boxes laid out; animated ones move from the next frame.
        if self.place_matched() {
            super::layout::layout(self, width, height, text);
            self.mirror_layout();
        }
        self.place_sticky();
        self.place_anchored();
        self.place_links(text);
        self.place_figures(text);
        self.invalidate_hits();
        // What asked to be shown (a field's caret), where this layout put
        // it: laid out again if that scrolled its line (once: the second
        // has nothing to show)
        let reveal = std::mem::take(&mut self.env.reveal_x);
        for &id in &reveal {
            if self.contains(id) {
                self.scroll_into_view_x(id);
            }
        }
        if !reveal.is_empty() && self.nodes[0].dirty {
            self.layout(width, height, text);
        }
    }

    /// Scrolls `id` into view sideways after the next layout, with the
    /// places it gives (a caret moved by the text that is laid out then).
    pub(crate) fn reveal_x_after_layout(&mut self, id: NodeId) {
        if !self.env.reveal_x.contains(&id) {
            self.env.reveal_x.push(id);
        }
        self.touch(id);
    }

    /// The deepest visible node containing `(x, y)`, last painted first —
    /// deferred nodes before the rest. Looked up in an index of the boxes
    /// as last laid out (see [`layers`](super::layers)).
    pub fn hit_test(&self, x: f32, y: f32) -> Option<NodeId> {
        // Boxes turned in 3D are hit where they are drawn (see `depth`).
        if !self.env.transforms3d.is_empty() || !self.env.parallax.is_empty() {
            return self.hit_through_transforms(x, y);
        }
        self.hits
            .get_or_init(|| super::layers::HitIndex::build(self))
            .hit(self, x, y)
    }

    /// Boxes with an `aspect-ratio` and no height of their own get the
    /// height their width gives. Returns whether any changed (lay out
    /// again).
    fn apply_aspect_ratios(&mut self) -> bool {
        let mut changed = false;
        for i in 0..self.nodes.len() {
            let ratio = self.nodes[i].style.aspect_ratio;
            if self.nodes[i].removed || ratio <= 0.0 {
                continue;
            }
            let id = self.id_at(i);
            let ours = self.env.aspect_heights.get(&id).copied();
            let free = match self.nodes[i].style.height {
                super::Length::Auto => true,
                super::Length::Px(v) => ours == Some(v),
                _ => false,
            };
            let width = self.nodes[i].rect.width;
            if !free || width <= 0.0 {
                continue;
            }
            let want = width / ratio;
            if self.nodes[i].style.height != super::Length::Px(want) {
                self.nodes[i].style.height = super::Length::Px(want);
                self.env.aspect_heights.insert(id, want);
                self.touch(id);
                changed = true;
            }
        }
        changed
    }

    /// The pointer's shape at `(x, y)`: the [`Style::cursor`] of the node
    /// there or its nearest ancestor that sets one, as CSS inherits it;
    /// [`Cursor::Default`](super::Cursor::Default) over nothing that does.
    pub fn cursor_at(&self, x: f32, y: f32) -> super::Cursor {
        self.hit_test(x, y)
            .map_or(super::Cursor::Default, |n| self.cursor_of(n))
    }

    /// The cursor `id` shows: its own, or its nearest ancestor's.
    pub fn cursor_of(&self, id: NodeId) -> super::Cursor {
        self.ancestors(id)
            .map(|n| self.nodes[n.0].style.cursor)
            .find(|c| *c != super::Cursor::Auto)
            .unwrap_or(super::Cursor::Default)
    }

    pub(crate) fn is_positioned(&self, id: NodeId) -> bool {
        self.nodes[id.0].style.position != super::style::Position::Static
    }

    /// `id`'s children in painting order: in-flow boxes first, then
    /// positioned ones (`relative`, `absolute`), each in tree order — CSS's
    /// order without `z-index`.
    pub fn paint_order(&self, id: NodeId) -> Vec<NodeId> {
        self.paint_order_iter(id).collect()
    }

    /// [`Ui::paint_order`] without collecting it.
    pub(crate) fn paint_order_iter(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let children = &self.node(id).children;
        let stacked = children.iter().any(|&c| self.nodes[c.0].style.z_index != 0);
        // With a `z-index` among them: below zero first, then in-flow boxes,
        // the positioned ones, and those above zero; each in tree order.
        let sorted = stacked.then(|| {
            let layer = |c: NodeId| {
                let z = self.nodes[c.0].style.z_index;
                (z.signum(), z, self.is_positioned(c) as u8)
            };
            let mut v: Vec<NodeId> = children.clone();
            v.sort_by_key(|&c| {
                let (sign, z, positioned) = layer(c);
                match sign {
                    0 => (1, 0, positioned),
                    _ => (if sign < 0 { 0 } else { 2 }, z, 0),
                }
            });
            v
        });
        let plain = (!stacked).then(|| {
            let in_flow = children.iter().copied().filter(|&c| !self.is_positioned(c));
            in_flow.chain(children.iter().copied().filter(|&c| self.is_positioned(c)))
        });
        sorted
            .into_iter()
            .flatten()
            .chain(plain.into_iter().flatten())
    }

    /// A scrolling box's content height and the height it shows (its
    /// padding box), and how far it is scrolled, as last laid out.
    pub fn scroll_extent(&self, id: NodeId) -> (f32, f32, f32) {
        let n = self.node(id);
        let s = &n.style;
        (
            n.scroll_height,
            (n.rect.height - s.border.vertical()).max(0.0),
            n.scrolled,
        )
    }

    /// [`scroll_extent`](Self::scroll_extent) sideways: the content's width,
    /// the view's, and how far it is scrolled, as last laid out.
    pub fn scroll_extent_x(&self, id: NodeId) -> (f32, f32, f32) {
        let n = self.node(id);
        (
            n.scroll_width,
            (n.rect.width - n.style.border.horizontal()).max(0.0),
            n.scrolled_x,
        )
    }

    /// Scrolls `container` sideways to `offset`, inside its extent.
    pub fn scroll_to_x(&mut self, container: NodeId, offset: f32) {
        let (content, view, _) = self.scroll_extent_x(container);
        let to = offset.clamp(0.0, (content - view).max(0.0));
        if self.style(container).scroll_left != to {
            self.style_mut(container).scroll_left = to;
        }
    }

    /// The innermost scrolling box among `id` and its ancestors.
    pub fn scroll_container(&self, id: NodeId) -> Option<NodeId> {
        self.ancestors(id).find(|n| self.nodes[n.0].style.scroll)
    }

    /// `id` and its ancestors, innermost first.
    pub fn ancestors(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let first = self.check(id).then_some(id);
        std::iter::successors(first, move |n| self.nodes[n.0].parent)
    }
}

/// What a box inherits: family, size, weight, line height, alignment,
/// white space, letter spacing and the text's extras.
type Inherited = (
    String,
    u32,
    crate::FontWeight,
    Option<u32>,
    crate::style::TextAlign,
    (bool, bool),
    u32,
    crate::style::TextExtras,
);

/// What a box inherits, for telling whether it changed.
fn inherited_of(s: &Style) -> Inherited {
    (
        s.font_family.clone(),
        s.font_size.to_bits(),
        s.font_weight,
        s.line_height.map(f32::to_bits),
        s.text_align,
        (s.wrap, s.keep_newlines),
        s.letter_spacing.to_bits(),
        s.text_extras.clone(),
    )
}

const FAMILY: u8 = 1;
const SIZE: u8 = 2;
const LINE: u8 = 4;
const WEIGHT: u8 = 8;
const ALIGN: u8 = 16;
/// `white-space`: `wrap` and `keep_newlines` together.
const WHITE_SPACE: u8 = 32;
const LETTER_SPACING: u8 = 64;
/// `text-transform`, `text-shadow` and `font-variant-numeric` together.
const TEXT_EXTRAS: u8 = 128;

/// Which parts of its font a box given `s` takes from its parent: those
/// neither given in CSS (`*_set`) nor given another value than the default
/// in code (a `Style { font_size: 13.0, .. }` keeps its own); the line
/// height only with the size (kept in pixels, it is not the parent's for a
/// size of its own).
pub(crate) fn inheritable(s: &Style) -> u8 {
    let d = default_font();
    let mut m = 0;
    if !s.font_family_set && s.font_family == d.font_family {
        m |= FAMILY;
    }
    if !s.font_size_set && s.font_size == d.font_size {
        m |= SIZE;
        if !s.line_height_set && s.line_height.is_none() {
            m |= LINE;
        }
    }
    if !s.font_weight_set && s.font_weight == d.font_weight {
        m |= WEIGHT;
    }
    if !s.text_align_set && s.text_align == d.text_align {
        m |= ALIGN;
    }
    if !s.white_space_set && s.wrap == d.wrap && s.keep_newlines == d.keep_newlines {
        m |= WHITE_SPACE;
    }
    if !s.letter_spacing_set && s.letter_spacing == d.letter_spacing {
        m |= LETTER_SPACING;
    }
    if !s.text_extras_set && s.text_extras == d.text_extras {
        m |= TEXT_EXTRAS;
    }
    m
}

/// `s` given the parts of `parent`'s font that `inherits` names.
pub(crate) fn inherit_into(parent: &Style, s: &mut Style, inherits: u8) {
    if inherits & FAMILY != 0 {
        s.font_family.clone_from(&parent.font_family);
    }
    if inherits & SIZE != 0 {
        s.font_size = parent.font_size;
    }
    if inherits & LINE != 0 {
        s.line_height = parent.line_height;
    }
    if inherits & WEIGHT != 0 {
        s.font_weight = parent.font_weight;
    }
    if inherits & ALIGN != 0 {
        s.text_align = parent.text_align;
    }
    if inherits & WHITE_SPACE != 0 {
        s.wrap = parent.wrap;
        s.keep_newlines = parent.keep_newlines;
    }
    if inherits & LETTER_SPACING != 0 {
        s.letter_spacing = parent.letter_spacing;
    }
    if inherits & TEXT_EXTRAS != 0 {
        s.text_extras.clone_from(&parent.text_extras);
    }
}

/// What of a style moves when it changes and transitions (CSS
/// `transition`), and its `transform`: kept from before a change.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Moving {
    transition: f32,
    transform: Option<crate::depth::Transform3d>,
    colors: [crate::style::Rgba; 3],
    background: Option<crate::style::Rgba>,
    opacity: f32,
    /// width, height, left, top, right, bottom
    sizes: [super::Length; 6],
}

impl Moving {
    pub(crate) fn of(s: &Style) -> Self {
        Self {
            transition: s.transition,
            transform: s.transform,
            colors: [s.color, s.border_color, [0.0; 4]],
            background: s.background,
            opacity: s.opacity,
            sizes: [s.width, s.height, s.left, s.top, s.right, s.bottom],
        }
    }
}

impl Ui {
    /// After `id`'s style changed from `before`: its `transform` put where
    /// painting and hit testing find it, and with a `transition`, what
    /// changed moving there from where it was (its colours and opacity
    /// too, with `colors`: state styles move theirs themselves).
    pub(crate) fn style_moved(&mut self, id: NodeId, before: Moving, colors: bool) {
        use super::animation::{Animation, Property, Value};
        let now = Moving::of(&self.nodes[id.0].style);
        if now == before {
            return;
        }
        if now.transform != before.transform {
            self.sync_css_transform(id);
        }
        let seconds = now.transition.max(before.transition);
        if seconds <= 0.0 {
            return;
        }
        let mut moves: Vec<(Property, Value, Value)> = vec![];
        if colors {
            let c = [Property::Color, Property::BorderColor];
            for (i, p) in c.into_iter().enumerate() {
                if now.colors[i] != before.colors[i] {
                    moves.push((
                        p,
                        Value::Color(before.colors[i]),
                        Value::Color(now.colors[i]),
                    ));
                }
            }
            if now.background != before.background {
                let (a, b) = (
                    before.background.unwrap_or([0.0; 4]),
                    now.background.unwrap_or([0.0; 4]),
                );
                moves.push((Property::Background, Value::Color(a), Value::Color(b)));
            }
            if now.opacity != before.opacity {
                moves.push((
                    Property::Opacity,
                    Value::Number(before.opacity),
                    Value::Number(now.opacity),
                ));
            }
        }
        let sizes = [
            Property::Width,
            Property::Height,
            Property::Left,
            Property::Top,
            Property::Right,
            Property::Bottom,
        ];
        for (i, p) in sizes.into_iter().enumerate() {
            if let (super::Length::Px(a), super::Length::Px(b)) = (before.sizes[i], now.sizes[i])
                && a != b
            {
                moves.push((p, Value::Number(a), Value::Number(b)));
            }
        }
        if now.transform != before.transform {
            let d = crate::depth::Transform3d::default();
            let (a, b) = (before.transform.unwrap_or(d), now.transform.unwrap_or(d));
            let parts = [
                (Property::RotateZ, a.rotate_z, b.rotate_z),
                (Property::RotateX, a.rotate_x, b.rotate_x),
                (Property::RotateY, a.rotate_y, b.rotate_y),
                (Property::Scale, a.scale, b.scale),
                (Property::TranslateX, a.translate_x, b.translate_x),
                (Property::TranslateY, a.translate_y, b.translate_y),
                (Property::ScaleX, a.scale_x, b.scale_x),
                (Property::ScaleY, a.scale_y, b.scale_y),
                (Property::Depth, a.depth, b.depth),
            ];
            for (p, from, to) in parts {
                if from != to {
                    moves.push((p, Value::Number(from), Value::Number(to)));
                }
            }
        }
        for (p, from, to) in moves {
            self.animate(id, Animation::new(p, from, to, seconds));
        }
    }

    /// `id`'s style's `transform`, as the transform it is painted and hit
    /// through (unless one was set on it in code since).
    pub(crate) fn sync_css_transform(&mut self, id: NodeId) {
        let t = self.nodes[id.0].style.transform;
        let identity = t.is_none_or(|t| {
            t == crate::depth::Transform3d {
                origin: t.origin,
                ..Default::default()
            }
        });
        if identity {
            if self.env.css_transforms.remove(&id) {
                self.env.transforms3d.remove(&id);
            }
        } else if let Some(t) = t {
            self.env.transforms3d.insert(id, t);
            self.env.css_transforms.insert(id);
        }
        self.invalidate_hits();
        self.touch_paint();
    }
}

/// The defaults of what is inherited, made once.
fn default_font() -> &'static Style {
    static D: std::sync::OnceLock<Style> = std::sync::OnceLock::new();
    D.get_or_init(Style::default)
}
