use super::Camera;
use crate::math::{Matrix4, Vector3};

/// How FOV maps to the film back (Blender sensor fit).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SensorFit {
    #[default]
    Auto,
    Horizontal,
    Vertical,
}

/// Projection model for the camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProjectionKind {
    #[default]
    Perspective,
    /// 360° × 180° equirectangular (latitude-longitude).
    Equirectangular,
    /// Fisheye with field covering up to ~180°+ (uses `fov` as max angle).
    FisheyeEquidistant,
    /// Reflective mirror-ball / angular map.
    MirrorBall,
}

#[derive(Debug, Clone)]
pub struct PerspectiveCamera {
    pub position: Vector3,
    pub target: Vector3,
    pub up: Vector3,
    /// The vertical field of view, in **radians** (where [`new`](Self::new)
    /// takes degrees): read and set it in degrees with
    /// [`fov_degrees`](Self::fov_degrees) and
    /// [`set_fov_degrees`](Self::set_fov_degrees).
    pub fov: f32,
    pub aspect: f32,
    pub near: f32,
    pub far: f32,
    /// Focus distance for DoF / path-tracer aperture (world units). `0` = auto.
    pub focus_distance: f32,
    /// Aperture radius for shallow DoF. `0` = pinhole.
    pub aperture: f32,
    /// F-stop — the photographic way to say the same thing as
    /// [`aperture`](Self::aperture), which takes precedence when both are set.
    /// `0` = unused. See [`PerspectiveCamera::lens`] for the conversion and
    /// what it assumes about scale.
    pub f_stop: f32,
    /// Diaphragm blades, shaping the bokeh. Below three the aperture is a
    /// circle; at or above it is a regular polygon, as a stopped-down iris is.
    pub aperture_blades: u32,
    /// Anamorphic squeeze (`1` = spherical). `2` gives bokeh twice as tall as
    /// it is wide, as a 2x anamorphic lens does.
    pub anamorphic_ratio: f32,
    /// Sensor width in millimetres, three.js's `filmGauge`. Only the f-stop
    /// conversion reads it; the projection matrix is driven by `fov`.
    pub film_gauge: f32,
    /// Lens shift as a fraction of the sensor (±0.5 ≈ half-frame).
    pub shift_x: f32,
    pub shift_y: f32,
    pub sensor_fit: SensorFit,
    pub projection: ProjectionKind,
    /// When set, overrides the computed perspective matrix (Reflector oblique clip).
    pub projection_override: Option<[f32; 16]>,
    /// Channel mask — meshes are drawn iff this intersects `Object3D::layers`.
    pub layers: crate::core::Layers,
    /// When set, the view matrix as given — three.js's `matrixWorldInverse` of
    /// a camera whose world matrix is not a pure rotation and translation (a
    /// scaled parent). `position`, `target` and `up` still describe its pose.
    pub view_override: Option<super::ViewOverride>,
    /// When set, only this patch of the full picture is rendered (see
    /// [`ViewOffset`](super::ViewOffset)).
    pub view_offset: Option<super::ViewOffset>,
    /// three.js `zoom`, for level of detail only: an LOD picks its level
    /// for the camera's distance divided by it, as three.js's does. The
    /// projection does not read it — zoom the picture with `fov`. Default 1.
    pub zoom: f32,
}

impl PerspectiveCamera {
    /// `fov_deg` matches three.js's degree-based API.
    /// The vertical field of view in **degrees**, which is the unit
    /// [`new`](Self::new) takes and the unit three.js uses.
    ///
    /// [`fov`](Self::fov) itself is radians. Both spellings exist because the
    /// mismatch is a trap worth closing: reading `camera.fov` and calling
    /// `.to_radians()` on it — which looks right, and which `new` makes look
    /// right — scales it by 57 and fails silently, because almost everything
    /// downstream still produces a picture.
    pub fn fov_degrees(&self) -> f32 {
        self.fov.to_degrees()
    }

    /// Set the vertical field of view in degrees.
    pub fn set_fov_degrees(&mut self, degrees: f32) {
        self.fov = degrees.to_radians();
    }

    /// How many pixels one world unit covers at `distance` from the camera,
    /// given a viewport `height` in pixels.
    ///
    /// The number anything sub-pixel needs: a hair, a thread, a spark, a point
    /// sprite — anything that has to be widened to a pixel and faded rather
    /// than left to alias. Deriving it by hand means getting the fov units
    /// right, which is the trap above.
    pub fn pixels_per_unit(&self, distance: f32, height: f32) -> f32 {
        height * 0.5 / (self.fov * 0.5).tan() / distance.max(1e-6)
    }

    pub fn new(fov_deg: f32, aspect: f32, near: f32, far: f32) -> Self {
        Self {
            position: Vector3::new(0.0, 0.0, 5.0),
            target: Vector3::ZERO,
            up: Vector3::UP,
            fov: fov_deg.to_radians(),
            aspect,
            near,
            far,
            focus_distance: 0.0,
            aperture: 0.0,
            f_stop: 0.0,
            aperture_blades: 0,
            anamorphic_ratio: 1.0,
            film_gauge: 35.0,
            shift_x: 0.0,
            shift_y: 0.0,
            sensor_fit: SensorFit::Auto,
            projection: ProjectionKind::Perspective,
            projection_override: None,
            layers: crate::core::Layers::default(),
            view_override: None,
            view_offset: None,
            zoom: 1.0,
        }
    }

    /// The projection of the full picture, before any
    /// [`view_offset`](Self::view_offset).
    pub fn full_projection(&self) -> Matrix4 {
        if let Some(m) = self.projection_override {
            return Matrix4 { elements: m };
        }
        // Panoramic kinds still expose a perspective matrix for the raster
        // path; specialised integrators read `projection` directly.
        if self.shift_x.abs() > 1e-8 || self.shift_y.abs() > 1e-8 {
            Matrix4::perspective_with_shift(
                self.fov,
                self.aspect,
                self.near,
                self.far,
                self.shift_x,
                self.shift_y,
            )
        } else {
            Matrix4::perspective(self.fov, self.aspect, self.near, self.far)
        }
    }

    /// Renders only the patch `(x, y, width, height)` of a `full_width` ×
    /// `full_height` picture (see [`ViewOffset`](super::ViewOffset)); the
    /// aspect stays the full picture's.
    pub fn set_view_offset(
        &mut self,
        full_width: f32,
        full_height: f32,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> &mut Self {
        self.view_offset = Some(super::ViewOffset {
            full_width,
            full_height,
            x,
            y,
            width,
            height,
        });
        self
    }

    /// The whole picture again.
    pub fn clear_view_offset(&mut self) -> &mut Self {
        self.view_offset = None;
        self
    }

    /// Where `point` shows on a `width` × `height` screen, pixels from the
    /// top left, and how far ahead of the camera it is; `None` behind the
    /// camera (or nearer than `near`). Ignores any view offset.
    pub fn to_screen(&self, point: Vector3, width: f32, height: f32) -> Option<(f32, f32, f32)> {
        let forward = (self.target - self.position).normalize();
        let right = forward.cross(self.up).normalize();
        let up = right.cross(forward);
        let d = point - self.position;
        let depth = d.dot(forward);
        if depth < self.near.max(1e-6) {
            return None;
        }
        let half = (self.fov / 2.0).tan() * depth;
        let x = d.dot(right) / (half * self.aspect);
        let y = d.dot(up) / half;
        Some(((x + 1.0) / 2.0 * width, (1.0 - y) / 2.0 * height, depth))
    }

    pub fn look_at(&mut self, target: Vector3) -> &mut Self {
        self.target = target;
        self
    }

    /// Focus on `point`: [`focus_distance`](Self::focus_distance) set to
    /// its distance along the view axis, which is where a thin lens's plane
    /// of focus has to be for it to be sharp — Blender's *Focus on Object*.
    /// Aim the camera first; it reads `position` and `target`.
    pub fn focus_on(&mut self, point: Vector3) -> &mut Self {
        let axis = self.target - self.position;
        if axis.length_sq() > 0.0 {
            self.focus_distance = (point - self.position).dot(axis.normalize()).max(1e-4);
        }
        self
    }

    /// Focal length in millimetres, from the field of view and the sensor —
    /// three.js's `getFocalLength()`.
    pub fn focal_length_mm(&self) -> f32 {
        0.5 * self.film_gauge / (self.fov * 0.5).tan()
    }

    /// This camera's lens, with [`f_stop`](Self::f_stop) resolved into an
    /// aperture radius.
    ///
    /// # The one assumption
    ///
    /// An f-number is a ratio of two lengths *on the camera* — focal length
    /// over aperture diameter — and a ray tracer needs the aperture as a
    /// radius **in the scene**. Nothing in a scene graph says how large a
    /// millimetre is, so the conversion has to assume, and this assumes what
    /// Blender assumes: **one world unit is one metre**.
    ///
    /// So a 50 mm lens at f/2.8 gives `0.050 / (2 x 2.8)` = 8.9 mm of aperture
    /// radius, and defocuses a scene built in metres the way the real lens
    /// would. In a scene built at some other scale the blur will be wrong by
    /// that scale, which is why [`aperture`](Self::aperture) exists and why it
    /// wins when both are set: it is in world units and assumes nothing.
    pub fn lens(&self) -> super::Lens {
        let aperture = if self.aperture > 0.0 {
            self.aperture
        } else if self.f_stop > 0.0 {
            // Radius, not diameter, and metres, not millimetres.
            (self.focal_length_mm() / 1000.0) / (2.0 * self.f_stop)
        } else {
            0.0
        };
        super::Lens {
            aperture,
            focus_distance: self.focus_distance.max(0.0),
            blades: self.aperture_blades,
            anamorphic: if self.anamorphic_ratio > 0.0 {
                self.anamorphic_ratio
            } else {
                1.0
            },
        }
    }
}

impl Camera for PerspectiveCamera {
    fn view_matrix(&self) -> Matrix4 {
        self.view_override
            .and_then(|o| o.for_pose(self.position, self.target, self.up))
            .unwrap_or_else(|| Matrix4::look_at(self.position, self.target, self.up))
    }
    fn look_at(&mut self, target: Vector3) {
        self.target = target;
    }
    fn lens(&self) -> super::Lens {
        PerspectiveCamera::lens(self)
    }
    fn projection_matrix(&self) -> Matrix4 {
        let m = self.full_projection();
        match self.view_offset {
            Some(v) => v.apply(m),
            None => m,
        }
    }

    fn position(&self) -> Vector3 {
        self.position
    }
    fn set_aspect(&mut self, aspect: f32) {
        self.aspect = aspect;
    }
    fn near_far(&self) -> (f32, f32) {
        (self.near, self.far)
    }
    fn layers(&self) -> crate::core::Layers {
        self.layers
    }
    fn zoom(&self) -> f32 {
        self.zoom
    }
}

#[cfg(test)]
mod to_screen_tests {
    use super::*;

    #[test]
    fn a_point_ahead_lands_where_it_should() {
        let mut camera = PerspectiveCamera::new(90.0, 2.0, 0.1, 100.0);
        camera.position = Vector3::new(0.0, 0.0, 0.0);
        camera.target = Vector3::new(0.0, 0.0, -1.0);
        camera.up = Vector3::new(0.0, 1.0, 0.0);
        // Dead ahead: the middle.
        let (x, y, depth) = camera
            .to_screen(Vector3::new(0.0, 0.0, -5.0), 200.0, 100.0)
            .unwrap();
        assert!((x - 100.0).abs() < 1e-3 && (y - 50.0).abs() < 1e-3 && (depth - 5.0).abs() < 1e-5);
        // 45° up, at a 90° field of view: the top edge.
        let (_, y, _) = camera
            .to_screen(Vector3::new(0.0, 5.0, -5.0), 200.0, 100.0)
            .unwrap();
        assert!(y.abs() < 1e-3);
        // Right, at twice as wide: the right edge.
        let (x, _, _) = camera
            .to_screen(Vector3::new(10.0, 0.0, -5.0), 200.0, 100.0)
            .unwrap();
        assert!((x - 200.0).abs() < 1e-3);
        assert!(camera
            .to_screen(Vector3::new(0.0, 0.0, 5.0), 200.0, 100.0)
            .is_none());
    }
}
