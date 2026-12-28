//! What a fabric is made of: the handful of measured numbers that decide how
//! it hangs, folds, stretches, catches the wind and tears.
//!
//! The numbers are the ones textile labs measure (Kawabata's KES-F and the
//! cantilever and drape tests), in SI units, so a preset can be checked
//! against a real swatch and a new fabric made from a datasheet:
//!
//! - **areal density** ρ (kg/m²) — "grams per square metre" over 1000;
//! - **tensile stiffness** along the warp and the weft (N/m: force per unit
//!   width per unit strain), and **in-plane shear stiffness** G (N/m). A
//!   woven fabric is stiff along its yarns and soft on the bias — G is two
//!   orders of magnitude below the tensile stiffness — and that is why it
//!   drapes into round folds over a corner rather than standing out like
//!   paper. Knits are soft in every direction and stretchiest across the
//!   courses (the weft);
//! - **bending rigidity** B along each direction (N·m, flexural rigidity per
//!   unit width). With ρ it fixes Peirce's *bending length*
//!   c = (B / ρg)^⅓, the overhang over which a strip bends down by 41.5° in the
//!   cantilever test; [`Fabric::bending_length`] gives it;
//! - **strain limit**: past a few percent a woven fabric's yarns are straight
//!   and it barely stretches at all (its stress–strain curve turns nearly
//!   vertical), so stretch beyond the limit is not allowed;
//! - **tear strain**: where yarns break, when tearing is on;
//! - **friction** against other surfaces and itself, and the aerodynamic
//!   **drag** coefficient of the sheet (lower for open, porous weaves such as
//!   chiffon, through which air passes).

/// A fabric's measured properties (see the module documentation).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fabric {
    pub name: &'static str,
    /// Areal density, kg/m².
    pub density: f32,
    /// Tensile stiffness along the warp (the material's first axis), N/m.
    pub warp_stiffness: f32,
    /// Tensile stiffness along the weft (second axis), N/m.
    pub weft_stiffness: f32,
    /// In-plane shear stiffness, N/m.
    pub shear_stiffness: f32,
    /// Bending rigidity for bending along the warp, N·m.
    pub warp_bending: f32,
    /// Bending rigidity for bending along the weft, N·m.
    pub weft_bending: f32,
    /// Strain along the yarns past which the fabric no longer stretches.
    pub stretch_limit: f32,
    /// Strain at which a yarn breaks, when tearing is on.
    pub tear_strain: f32,
    /// Stretch damping as a time constant, s (Rayleigh: damping over
    /// stiffness).
    pub stretch_damping: f32,
    /// Bending damping as a time constant, s.
    pub bend_damping: f32,
    /// Coulomb friction coefficient, against colliders and against itself.
    pub friction: f32,
    /// Aerodynamic drag coefficient for air through the sheet.
    pub drag: f32,
    /// Skin-friction coefficient for air along it.
    pub skin_drag: f32,
    /// Thickness, m: how far it stays off what it rests on.
    pub thickness: f32,
}

impl Fabric {
    /// Peirce's bending length along the warp, m: the overhang `2c` of a
    /// cantilevered strip droops 41.5° at its tip.
    pub fn bending_length(&self, gravity: f32) -> f32 {
        (self.warp_bending / (self.density * gravity)).cbrt()
    }

    /// Tensile stiffness along a direction at `angle` radians from the warp,
    /// N/m: the orthotropic sheet's compliance turned to that direction,
    /// `1/Y(φ) = cos⁴φ/Yw + sin⁴φ/Yf + cos²φ sin²φ/G` (no Poisson effect —
    /// fabrics have next to none that matters here). On the bias (45°) a
    /// woven fabric is about `4G`, a small fraction of either yarn direction.
    pub fn stiffness_at(&self, angle: f32) -> f32 {
        let (s, c) = angle.sin_cos();
        let (c2, s2) = (c * c, s * s);
        1.0 / (c2 * c2 / self.warp_stiffness
            + s2 * s2 / self.weft_stiffness
            + c2 * s2 / self.shear_stiffness)
    }

    /// Bending rigidity for bending in a direction at `angle` radians from
    /// the warp, N·m.
    pub fn bending_at(&self, angle: f32) -> f32 {
        let (s, c) = angle.sin_cos();
        self.warp_bending * c * c + self.weft_bending * s * s
    }

    /// The presets, lightest first.
    pub const ALL: [Fabric; 10] = [
        Fabric::CHIFFON,
        Fabric::SILK,
        Fabric::COTTON,
        Fabric::LINEN,
        Fabric::JERSEY,
        Fabric::WOOL,
        Fabric::VELVET,
        Fabric::DENIM,
        Fabric::CANVAS,
        Fabric::LEATHER,
    ];

    /// A preset by name (case-insensitive).
    pub fn by_name(name: &str) -> Option<Fabric> {
        Fabric::ALL
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case(name))
            .copied()
    }

    /// Silk chiffon, 35 g/m²: sheer, open, floats on the air.
    pub const CHIFFON: Fabric = Fabric {
        name: "chiffon",
        density: 0.035,
        warp_stiffness: 3_000.0,
        weft_stiffness: 2_500.0,
        shear_stiffness: 8.0,
        warp_bending: 1.2e-7,
        weft_bending: 1.0e-7,
        stretch_limit: 0.04,
        tear_strain: 0.12,
        stretch_damping: 2e-4,
        bend_damping: 4e-3,
        friction: 0.35,
        drag: 0.7,
        skin_drag: 0.02,
        thickness: 0.000_2,
    };
    /// Silk charmeuse, 70 g/m²: fluid, falls in fine folds.
    pub const SILK: Fabric = Fabric {
        name: "silk",
        density: 0.07,
        warp_stiffness: 5_000.0,
        weft_stiffness: 4_000.0,
        shear_stiffness: 15.0,
        warp_bending: 1.2e-6,
        weft_bending: 1.0e-6,
        stretch_limit: 0.03,
        tear_strain: 0.15,
        stretch_damping: 2e-4,
        bend_damping: 4e-3,
        friction: 0.3,
        drag: 1.0,
        skin_drag: 0.015,
        thickness: 0.000_3,
    };
    /// Cotton poplin, 120 g/m²: a shirting.
    pub const COTTON: Fabric = Fabric {
        name: "cotton",
        density: 0.12,
        warp_stiffness: 12_000.0,
        weft_stiffness: 9_000.0,
        shear_stiffness: 40.0,
        warp_bending: 1.0e-5,
        weft_bending: 8.0e-6,
        stretch_limit: 0.03,
        tear_strain: 0.12,
        stretch_damping: 3e-4,
        bend_damping: 6e-3,
        friction: 0.55,
        drag: 1.15,
        skin_drag: 0.025,
        thickness: 0.000_4,
    };
    /// Linen, 170 g/m²: crisp, holds wide folds.
    pub const LINEN: Fabric = Fabric {
        name: "linen",
        density: 0.17,
        warp_stiffness: 16_000.0,
        weft_stiffness: 13_000.0,
        shear_stiffness: 60.0,
        warp_bending: 3.0e-5,
        weft_bending: 2.5e-5,
        stretch_limit: 0.02,
        tear_strain: 0.08,
        stretch_damping: 3e-4,
        bend_damping: 6e-3,
        friction: 0.6,
        drag: 1.15,
        skin_drag: 0.03,
        thickness: 0.000_5,
    };
    /// Cotton jersey, a knit, 180 g/m²: soft, and stretches far across the
    /// courses.
    pub const JERSEY: Fabric = Fabric {
        name: "jersey",
        density: 0.18,
        warp_stiffness: 250.0,
        weft_stiffness: 120.0,
        shear_stiffness: 60.0,
        warp_bending: 7.0e-6,
        weft_bending: 5.0e-6,
        stretch_limit: 0.45,
        tear_strain: 0.9,
        stretch_damping: 2e-3,
        bend_damping: 6e-3,
        friction: 0.6,
        drag: 1.1,
        skin_drag: 0.03,
        thickness: 0.000_8,
    };
    /// Wool flannel, 260 g/m².
    pub const WOOL: Fabric = Fabric {
        name: "wool",
        density: 0.26,
        warp_stiffness: 8_000.0,
        weft_stiffness: 7_000.0,
        shear_stiffness: 50.0,
        warp_bending: 4.0e-5,
        weft_bending: 3.5e-5,
        stretch_limit: 0.04,
        tear_strain: 0.15,
        stretch_damping: 5e-4,
        bend_damping: 8e-3,
        friction: 0.7,
        drag: 1.2,
        skin_drag: 0.04,
        thickness: 0.001_5,
    };
    /// Cotton velvet, 300 g/m²: heavy, deep folds, a pile that grips.
    pub const VELVET: Fabric = Fabric {
        name: "velvet",
        density: 0.30,
        warp_stiffness: 9_000.0,
        weft_stiffness: 8_000.0,
        shear_stiffness: 70.0,
        warp_bending: 5.0e-5,
        weft_bending: 4.5e-5,
        stretch_limit: 0.03,
        tear_strain: 0.12,
        stretch_damping: 5e-4,
        bend_damping: 8e-3,
        friction: 0.75,
        drag: 1.2,
        skin_drag: 0.05,
        thickness: 0.002,
    };
    /// 14 oz denim, 400 g/m²: stiff, stands in broad tubes.
    pub const DENIM: Fabric = Fabric {
        name: "denim",
        density: 0.40,
        warp_stiffness: 30_000.0,
        weft_stiffness: 20_000.0,
        shear_stiffness: 150.0,
        warp_bending: 2.8e-4,
        weft_bending: 2.0e-4,
        stretch_limit: 0.02,
        tear_strain: 0.1,
        stretch_damping: 5e-4,
        bend_damping: 1e-2,
        friction: 0.6,
        drag: 1.2,
        skin_drag: 0.03,
        thickness: 0.000_8,
    };
    /// Cotton duck canvas, 450 g/m².
    pub const CANVAS: Fabric = Fabric {
        name: "canvas",
        density: 0.45,
        warp_stiffness: 40_000.0,
        weft_stiffness: 35_000.0,
        shear_stiffness: 250.0,
        warp_bending: 6.0e-4,
        weft_bending: 5.0e-4,
        stretch_limit: 0.015,
        tear_strain: 0.08,
        stretch_damping: 5e-4,
        bend_damping: 1e-2,
        friction: 0.55,
        drag: 1.2,
        skin_drag: 0.03,
        thickness: 0.000_9,
    };
    /// Garment leather, 1.2 mm, 900 g/m²: not woven, so nearly as stiff in
    /// shear as in tension, and heavy.
    pub const LEATHER: Fabric = Fabric {
        name: "leather",
        density: 0.90,
        warp_stiffness: 20_000.0,
        weft_stiffness: 18_000.0,
        shear_stiffness: 2_000.0,
        warp_bending: 2.0e-3,
        weft_bending: 2.0e-3,
        stretch_limit: 0.06,
        tear_strain: 0.25,
        stretch_damping: 8e-4,
        bend_damping: 1.5e-2,
        friction: 0.8,
        drag: 1.2,
        skin_drag: 0.02,
        thickness: 0.001_2,
    };
}

impl Default for Fabric {
    fn default() -> Fabric {
        Fabric::COTTON
    }
}
