//! Layers: what is sculpted and what is painted, kept apart so that each
//! part can be turned down, hidden or thrown away.
//!
//! [`SculptLayers`] keeps a mesh as it was and, over it, layers of how far
//! each vertex has been moved. [`PaintLayers`] keeps pictures over each
//! other, each with its opacity and its way of mixing, and gives the one
//! picture they make. Paint layers are what a layered image file holds:
//! [`PaintLayers::to_psd`] and [`PaintLayers::from_psd`] take them to and
//! from [`Psd`], which [`write_psd`](crate::exporters::write_psd) and
//! [`parse_psd`](crate::loaders::parse_psd) write and read.

use super::{BrushError, Canvas, Sculptor};
use crate::core::{BufferAttribute, BufferGeometry};
use crate::loaders::psd::{Psd, PsdLayer, PsdMask};
use crate::math::Vector3;
use crate::textures::{Texture, TextureFormat};

/// How a layer's colours mix with what is under it: the separable modes of
/// image editors, by their usual names and formulas, on colours as they are
/// stored (encoded, not linear), which is how 8-bit image files mean them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum LayerBlend {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    /// Linear dodge.
    Add,
    Subtract,
    LinearBurn,
    Divide,
}

impl LayerBlend {
    pub const ALL: [LayerBlend; 16] = [
        LayerBlend::Normal,
        LayerBlend::Multiply,
        LayerBlend::Screen,
        LayerBlend::Overlay,
        LayerBlend::Darken,
        LayerBlend::Lighten,
        LayerBlend::ColorDodge,
        LayerBlend::ColorBurn,
        LayerBlend::HardLight,
        LayerBlend::SoftLight,
        LayerBlend::Difference,
        LayerBlend::Exclusion,
        LayerBlend::Add,
        LayerBlend::Subtract,
        LayerBlend::LinearBurn,
        LayerBlend::Divide,
    ];

    /// One channel of a colour `over` one `under`, both 0 to 1 and both
    /// wholly there.
    pub fn channel(self, under: f32, over: f32) -> f32 {
        let (b, s) = (under, over);
        let hard = |b: f32, s: f32| {
            if s <= 0.5 {
                2.0 * b * s
            } else {
                1.0 - 2.0 * (1.0 - b) * (1.0 - s)
            }
        };
        match self {
            LayerBlend::Normal => s,
            LayerBlend::Multiply => b * s,
            LayerBlend::Screen => b + s - b * s,
            LayerBlend::Overlay => hard(s, b),
            LayerBlend::Darken => b.min(s),
            LayerBlend::Lighten => b.max(s),
            LayerBlend::ColorDodge => {
                if b <= 0.0 {
                    0.0
                } else if s >= 1.0 {
                    1.0
                } else {
                    (b / (1.0 - s)).min(1.0)
                }
            }
            LayerBlend::ColorBurn => {
                if b >= 1.0 {
                    1.0
                } else if s <= 0.0 {
                    0.0
                } else {
                    1.0 - ((1.0 - b) / s).min(1.0)
                }
            }
            LayerBlend::HardLight => hard(b, s),
            LayerBlend::SoftLight => {
                if s <= 0.5 {
                    b - (1.0 - 2.0 * s) * b * (1.0 - b)
                } else {
                    let d = if b <= 0.25 {
                        ((16.0 * b - 12.0) * b + 4.0) * b
                    } else {
                        b.sqrt()
                    };
                    b + (2.0 * s - 1.0) * (d - b)
                }
            }
            LayerBlend::Difference => (b - s).abs(),
            LayerBlend::Exclusion => b + s - 2.0 * b * s,
            LayerBlend::Add => (b + s).min(1.0),
            LayerBlend::Subtract => (b - s).max(0.0),
            LayerBlend::LinearBurn => (b + s - 1.0).max(0.0),
            LayerBlend::Divide => {
                if s <= 0.0 {
                    1.0
                } else {
                    (b / s).min(1.0)
                }
            }
        }
    }

    /// A pixel `over` one `under`, at an opacity: the mode where both are
    /// there, each alone where the other is clear.
    pub fn pixel(self, under: [u8; 4], over: [u8; 4], opacity: f32) -> [u8; 4] {
        let sa = f32::from(over[3]) / 255.0 * opacity.clamp(0.0, 1.0);
        if sa <= 0.0 {
            return under;
        }
        let ba = f32::from(under[3]) / 255.0;
        let out = sa + ba * (1.0 - sa);
        let byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        let mix = |b: u8, s: u8| {
            let (b, s) = (f32::from(b) / 255.0, f32::from(s) / 255.0);
            let over = (1.0 - ba) * s + ba * self.channel(b, s);
            byte((sa * over + (1.0 - sa) * ba * b) / out)
        };
        [
            mix(under[0], over[0]),
            mix(under[1], over[1]),
            mix(under[2], over[2]),
            byte(out),
        ]
    }
}

/// One picture of a [`PaintLayers`].
#[derive(Debug, Clone, PartialEq)]
pub struct PaintLayer {
    pub name: String,
    /// 0 to 1.
    pub opacity: f32,
    pub visible: bool,
    pub blend: LayerBlend,
    /// RGBA, a row at a time from the first row of the texture's data, not
    /// premultiplied: as many pixels as the stack is wide and high.
    pub pixels: Vec<u8>,
    /// What hides parts of it without changing its pixels: one number a
    /// pixel, 0 hides and 255 shows. None shows all of it.
    pub mask: Option<Vec<u8>>,
}

impl PaintLayer {
    /// A pixel as it shows: its own, less what the mask hides.
    fn shown(&self, i: usize) -> [u8; 4] {
        let p = &self.pixels[i * 4..i * 4 + 4];
        let a = match &self.mask {
            Some(m) => ((u32::from(p[3]) * u32::from(m[i]) + 127) / 255) as u8,
            None => p[3],
        };
        [p[0], p[1], p[2], a]
    }
}

/// Pictures over each other, the first at the bottom.
///
/// ```
/// use threers::brush::{Brush, LayerBlend, PaintLayers};
/// use threers::{Color, SphereGeometry, Vector3};
///
/// let ball = SphereGeometry::new(1.0, 32, 16);
/// let mut layers = PaintLayers::new(128, 64);
/// layers.add_filled("Base", [200, 200, 200, 255]);
/// let dirt = layers.add("Dirt");
/// layers.layers[dirt].blend = LayerBlend::Multiply;
///
/// // Paint on the layer through the mesh, then put it back.
/// let mut canvas = layers.canvas(dirt, &ball)?;
/// canvas.start(&Brush::new(0.5).strength(1.0), Vector3::new(0.0, 0.0, 1.0), Color::from_hex(0x804020));
/// canvas.end();
/// layers.take(dirt, &canvas);
///
/// let with = layers.flatten();
/// layers.layers[dirt].visible = false;
/// assert_ne!(with, layers.flatten());
/// assert!(layers.flatten().chunks(4).all(|p| p == [200, 200, 200, 255]));
/// # Ok::<(), threers::brush::BrushError>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct PaintLayers {
    width: u32,
    height: u32,
    pub layers: Vec<PaintLayer>,
}

impl PaintLayers {
    pub fn new(width: u32, height: u32) -> PaintLayers {
        PaintLayers {
            width: width.max(1),
            height: height.max(1),
            layers: Vec::new(),
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// A clear layer on top. Gives its number.
    pub fn add(&mut self, name: &str) -> usize {
        self.add_filled(name, [0; 4])
    }

    /// A layer of one colour on top. Gives its number.
    pub fn add_filled(&mut self, name: &str, fill: [u8; 4]) -> usize {
        self.layers.push(PaintLayer {
            name: name.into(),
            opacity: 1.0,
            visible: true,
            blend: LayerBlend::Normal,
            pixels: fill.repeat(self.width as usize * self.height as usize),
            mask: None,
        });
        self.layers.len() - 1
    }

    /// The one picture the visible layers make, RGBA. Clear where no layer
    /// has anything.
    pub fn flatten(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.width as usize * self.height as usize * 4];
        for layer in self.layers.iter().filter(|l| l.visible && l.opacity > 0.0) {
            for (i, under) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let mixed = layer.blend.pixel(
                    [under[0], under[1], under[2], under[3]],
                    layer.shown(i),
                    layer.opacity,
                );
                under.copy_from_slice(&mixed);
            }
        }
        out
    }

    /// [`flatten`](Self::flatten) as a texture for a material.
    pub fn texture(&self) -> Texture {
        let format = TextureFormat::Rgba8UnormSrgb;
        Texture::new(self.width, self.height, format, self.flatten())
    }

    /// A canvas to paint one layer with, through the mesh that wears it.
    /// [`take`](Self::take) puts what was painted back.
    ///
    /// # Errors
    /// If the mesh cannot be painted on.
    ///
    /// # Panics
    /// If there is no such layer.
    pub fn canvas(&self, layer: usize, geometry: &BufferGeometry) -> Result<Canvas, BrushError> {
        let format = TextureFormat::Rgba8UnormSrgb;
        let pixels = self.layers[layer].pixels.clone();
        Canvas::on(
            geometry,
            Texture::new(self.width, self.height, format, pixels),
        )
    }

    /// Makes a layer what a canvas of it now shows.
    ///
    /// # Panics
    /// If there is no such layer, or the canvas is of another size.
    pub fn take(&mut self, layer: usize, canvas: &Canvas) {
        let t = canvas.texture();
        assert_eq!((t.width, t.height), (self.width, self.height));
        self.layers[layer].pixels.clone_from(&t.data);
    }

    /// Makes one layer of a layer and the one under it: the picture they
    /// made, as a normal layer in the lower one's place and by its name.
    /// Where the lower one is clear the upper one's mode had nothing to mix
    /// with, so the whole stack's picture can only change if the lower one
    /// had a mode of its own. Does nothing to the bottom layer.
    pub fn merge_down(&mut self, layer: usize) {
        if layer == 0 || layer >= self.layers.len() {
            return;
        }
        let top = self.layers.remove(layer);
        let under = &mut self.layers[layer - 1];
        let pair = PaintLayers {
            width: self.width,
            height: self.height,
            layers: vec![
                PaintLayer {
                    blend: LayerBlend::Normal,
                    visible: true,
                    ..under.clone()
                },
                PaintLayer {
                    visible: true,
                    ..top
                },
            ],
        };
        under.pixels = pair.flatten();
        under.opacity = 1.0;
        // What the masks hid is gone from the pixels now.
        under.mask = None;
    }

    /// The layers as a layered image, each as large as the whole.
    pub fn to_psd(&self) -> Psd {
        let layers = self.layers.iter().map(|l| PsdLayer {
            name: l.name.clone(),
            group: Vec::new(),
            left: 0,
            top: 0,
            width: self.width,
            height: self.height,
            opacity: l.opacity,
            visible: l.visible,
            blend: l.blend,
            rgba: l.pixels.clone(),
            mask: l.mask.as_ref().map(|m| PsdMask {
                left: 0,
                top: 0,
                width: self.width,
                height: self.height,
                outside: 255,
                disabled: false,
                pixels: m.clone(),
            }),
            adjustment: None,
        });
        Psd {
            width: self.width,
            height: self.height,
            layers: layers.collect(),
            composite: Some(self.flatten()),
        }
    }

    /// The layers of a layered image, each spread to the size of the whole.
    /// An image with no layers gives its one picture as one layer.
    pub fn from_psd(psd: &Psd) -> PaintLayers {
        let mut out = PaintLayers::new(psd.width, psd.height);
        // A layer that only changes what is under it is not a picture.
        for l in psd.layers.iter().filter(|l| !l.rgba.is_empty()) {
            out.layers.push(PaintLayer {
                name: l.name.clone(),
                opacity: l.opacity,
                visible: l.visible,
                blend: l.blend,
                pixels: l.spread(psd.width, psd.height),
                // A mask that is turned off is left behind.
                mask: l
                    .mask
                    .as_ref()
                    .filter(|m| !m.disabled)
                    .map(|m| m.spread(psd.width, psd.height)),
            });
        }
        if let (true, Some(whole)) = (out.layers.is_empty(), &psd.composite) {
            let at = out.add("Background");
            out.layers[at].pixels.clone_from(whole);
        }
        out
    }
}

/// One layer of a [`SculptLayers`]: how far it moves each vertex.
#[derive(Debug, Clone, PartialEq)]
pub struct SculptLayer {
    pub name: String,
    /// How much of it there is: 1 all, 0 none, and beyond either for more
    /// or for the opposite.
    pub strength: f32,
    pub visible: bool,
    offsets: Vec<Vector3>,
}

impl SculptLayer {
    /// How far it moves each vertex at full strength.
    pub fn offsets(&self) -> &[Vector3] {
        &self.offsets
    }
}

/// A mesh as it was, and layers of sculpting over it.
///
/// Sculpt the mesh as the layers now make it, then
/// [`capture`](Self::capture) the result into one of them: the layer takes
/// up whatever the others do not already account for.
///
/// ```
/// use threers::brush::{Brush, SculptLayers, Tool};
/// use threers::{SphereGeometry, Vector3};
///
/// let ball = SphereGeometry::new(1.0, 48, 24);
/// let mut layers = SculptLayers::new(&ball)?;
/// let bump = layers.add("Bump");
///
/// let mut s = layers.sculptor()?;
/// s.tool = Tool::Draw;
/// s.brush = Brush::new(0.4).strength(0.5);
/// s.start(Vector3::new(0.0, 0.0, 1.0));
/// s.end();
/// layers.capture(bump, &s.geometry())?;
///
/// // Half of it, and then none.
/// let top = |l: &SculptLayers| l.geometry().positions().unwrap().fold(0.0f32, |m, p| m.max(p.z));
/// let full = top(&layers);
/// layers.layers[bump].strength = 0.5;
/// assert!(top(&layers) < full && top(&layers) > 1.0);
/// layers.layers[bump].visible = false;
/// assert!((top(&layers) - 1.0).abs() < 1e-5);
/// # Ok::<(), threers::brush::BrushError>(())
/// ```
#[derive(Debug, Clone)]
pub struct SculptLayers {
    base: BufferGeometry,
    places: Vec<Vector3>,
    pub layers: Vec<SculptLayer>,
}

impl SculptLayers {
    /// # Errors
    /// If the mesh has no places.
    pub fn new(base: &BufferGeometry) -> Result<SculptLayers, BrushError> {
        let places: Vec<Vector3> = base
            .positions()
            .ok_or_else(|| BrushError("the mesh has no positions".into()))?
            .collect();
        Ok(SculptLayers {
            base: base.clone(),
            places,
            layers: Vec::new(),
        })
    }

    /// The mesh under the layers.
    pub fn base(&self) -> &BufferGeometry {
        &self.base
    }

    /// A layer that moves nothing yet, on top. Gives its number.
    pub fn add(&mut self, name: &str) -> usize {
        self.layers.push(SculptLayer {
            name: name.into(),
            strength: 1.0,
            visible: true,
            offsets: vec![Vector3::ZERO; self.places.len()],
        });
        self.layers.len() - 1
    }

    /// Where each vertex is with the layers as they are.
    pub fn positions(&self) -> Vec<Vector3> {
        let mut out = self.places.clone();
        for l in self
            .layers
            .iter()
            .filter(|l| l.visible && l.strength != 0.0)
        {
            for (p, o) in out.iter_mut().zip(&l.offsets) {
                *p = *p + *o * l.strength;
            }
        }
        out
    }

    /// The mesh with the layers as they are: the base's own attributes,
    /// with its places moved and its normals made again.
    pub fn geometry(&self) -> BufferGeometry {
        let mut g = self.base.clone();
        let flat = self.positions().iter().flat_map(|p| p.to_array()).collect();
        g.set_attribute("position", BufferAttribute::new(flat, 3));
        if !self.layers.is_empty() {
            crate::utils::compute_vertex_normals(&mut g);
        }
        g
    }

    /// A sculptor of the mesh as the layers now make it.
    ///
    /// # Errors
    /// If the mesh cannot be sculpted.
    pub fn sculptor(&self) -> Result<Sculptor, BrushError> {
        Sculptor::new(&self.geometry())
    }

    /// Takes a sculpted mesh into a layer: the layer comes to hold whatever
    /// takes the stack from what it makes now to `sculpted`, so that the
    /// stack then makes `sculpted`.
    ///
    /// # Errors
    /// If there is no such layer, if it is hidden or of no strength — it
    /// could not show what it was given — or if `sculpted` has other
    /// vertices than the base, as it has once a sculptor's
    /// [`detail`](Sculptor::detail) has made new triangles.
    pub fn capture(&mut self, layer: usize, sculpted: &BufferGeometry) -> Result<(), BrushError> {
        let now = self.positions();
        let l = self
            .layers
            .get_mut(layer)
            .ok_or_else(|| BrushError(format!("there is no layer {layer}")))?;
        if !l.visible || l.strength == 0.0 {
            return Err(BrushError(format!(
                "layer {:?} is hidden or of no strength",
                l.name
            )));
        }
        let to: Vec<Vector3> = sculpted
            .positions()
            .ok_or_else(|| BrushError("the sculpted mesh has no positions".into()))?
            .collect();
        if to.len() != now.len() {
            return Err(BrushError(format!(
                "the sculpted mesh has {} vertices and the base {}",
                to.len(),
                now.len()
            )));
        }
        for ((o, to), now) in l.offsets.iter_mut().zip(to).zip(now) {
            *o = *o + (to - now) * (1.0 / l.strength);
        }
        Ok(())
    }

    /// Makes a layer part of the base, as strongly as it now shows, and
    /// takes it off the stack. A hidden layer is only taken off.
    pub fn bake(&mut self, layer: usize) {
        if layer >= self.layers.len() {
            return;
        }
        let l = self.layers.remove(layer);
        if l.visible {
            for (p, o) in self.places.iter_mut().zip(&l.offsets) {
                *p = *p + *o * l.strength;
            }
            let flat = self.places.iter().flat_map(|p| p.to_array()).collect();
            self.base
                .set_attribute("position", BufferAttribute::new(flat, 3));
            crate::utils::compute_vertex_normals(&mut self.base);
        }
    }

    /// The base with every layer as a morph target of its name's number,
    /// relative to it — so that a mesh can be given the layers' strengths
    /// as morph influences, and they can be keyed.
    pub fn morph_targets(&self) -> BufferGeometry {
        let mut g = self.base.clone();
        let targets = self.layers.iter().map(|l| {
            let flat = l.offsets.iter().flat_map(|o| o.to_array()).collect();
            BufferAttribute::new(flat, 3)
        });
        g.morph_attributes
            .insert("position".into(), targets.collect());
        g.morph_targets_relative = true;
        g
    }
}

#[cfg(test)]
mod tests;
