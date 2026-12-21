//! `MapNavigator` (`controls/navigator.rs`) for the web: map-app navigation
//! over a terrain built from the scene's own meshes, with a street view at
//! stations. The page forwards DOM events (CSS pixels) and calls `tick` and
//! `apply` once a frame; everything else — picking, gestures, flights — runs
//! here.

use super::*;
use crate::controls::{MapNavigator, NavMode, NavPose, Station};

#[wasm_bindgen]
pub struct WebMapNavigator {
    inner: MapNavigator,
}

impl Default for WebMapNavigator {
    fn default() -> Self {
        Self::new()
    }
}

#[wasm_bindgen]
impl WebMapNavigator {
    #[wasm_bindgen(constructor)]
    pub fn new() -> WebMapNavigator {
        WebMapNavigator {
            inner: MapNavigator::new(),
        }
    }

    /// Add a surface to the terrain: vertex positions `[x, y, z, …]`.
    #[wasm_bindgen(js_name = addTerrain)]
    pub fn add_terrain(&mut self, positions: &[f32]) {
        self.inner.terrain.add_triangles(positions);
    }

    /// The ground level where there is no terrain.
    #[wasm_bindgen(js_name = setGround)]
    pub fn set_ground(&mut self, y: f64) {
        self.inner.ground = y;
    }

    /// Add a street-view station: position, unit view direction, vertical
    /// field of view (degrees).
    #[wasm_bindgen(js_name = addStation)]
    #[allow(clippy::too_many_arguments)]
    pub fn add_station(&mut self, x: f64, y: f64, z: f64, fx: f64, fy: f64, fz: f64, fov: f64) {
        self.inner.stations.push(Station {
            pos: [x, y, z],
            forward: [fx, fy, fz],
            fov,
        });
    }

    #[wasm_bindgen(js_name = setViewport)]
    pub fn set_viewport(&mut self, w: f64, h: f64) {
        self.inner.set_viewport(w, h);
    }

    /// Advance flights, driving, held keys and gliding by `dt` seconds.
    pub fn tick(&mut self, dt: f64) {
        self.inner.tick(dt);
    }

    /// Put the camera (perspective) where the navigator says.
    pub fn apply(&self, camera: &mut WebCamera) {
        if let CameraInner::Perspective(c) = &mut camera.inner {
            self.inner.apply(c);
        }
    }

    // ---- input

    #[wasm_bindgen(js_name = pointerDown)]
    pub fn pointer_down(&mut self, id: i32, x: f64, y: f64, button: i32, modifier: bool) {
        self.inner.pointer_down(id, x, y, button, modifier);
    }

    /// Rotate and tilt from a control (the compass dragged).
    #[wasm_bindgen(js_name = rotateDown)]
    pub fn rotate_down(&mut self, id: i32, x: f64, y: f64) {
        self.inner.rotate_down(id, x, y);
    }

    #[wasm_bindgen(js_name = pointerMove)]
    pub fn pointer_move(&mut self, id: i32, x: f64, y: f64) {
        self.inner.pointer_move(id, x, y);
    }

    #[wasm_bindgen(js_name = pointerUp)]
    pub fn pointer_up(&mut self, id: i32, x: f64, y: f64) {
        self.inner.pointer_up(id, x, y);
    }

    #[wasm_bindgen(js_name = doubleClick)]
    pub fn double_click(&mut self, x: f64, y: f64) {
        self.inner.double_click(x, y);
    }

    /// Wheel in pixels; `ctrl` is a trackpad pinch.
    pub fn wheel(&mut self, x: f64, y: f64, dx: f64, dy: f64, ctrl: bool) {
        self.inner.wheel(x, y, dx, dy, ctrl);
    }

    #[wasm_bindgen(js_name = gestureStart)]
    pub fn gesture_start(&mut self) {
        self.inner.gesture_start();
    }

    #[wasm_bindgen(js_name = gestureChange)]
    pub fn gesture_change(&mut self, x: f64, y: f64, scale: f64, rotation: f64) {
        self.inner.gesture_change(x, y, scale, rotation);
    }

    /// Returns whether the key was used (call `preventDefault`).
    #[wasm_bindgen(js_name = keyDown)]
    pub fn key_down(&mut self, key: &str) -> bool {
        self.inner.key_down(key)
    }

    #[wasm_bindgen(js_name = keyUp)]
    pub fn key_up(&mut self, key: &str) {
        self.inner.key_up(key);
    }

    #[wasm_bindgen(js_name = clearKeys)]
    pub fn clear_keys(&mut self) {
        self.inner.clear_keys();
    }

    // ---- commands

    /// Zoom by `factor` (under 1 is in) about the middle of the view; in
    /// street view, narrow or widen the field of view.
    #[wasm_bindgen(js_name = zoomBy)]
    pub fn zoom_by(&mut self, factor: f64) {
        self.inner.zoom_middle(factor);
    }

    #[wasm_bindgen(js_name = resetNorth)]
    pub fn reset_north(&mut self) {
        self.inner.reset_north();
    }

    #[wasm_bindgen(js_name = toggleTilt)]
    pub fn toggle_tilt(&mut self) {
        self.inner.toggle_tilt();
    }

    #[wasm_bindgen(js_name = overview)]
    pub fn overview(&mut self, secs: f64) {
        self.inner.mode = NavMode::Map;
        let to = self.inner.overview();
        if secs > 0.0 {
            self.inner.fly_to(to, secs);
        } else {
            self.inner.pose = to;
        }
    }

    #[wasm_bindgen(js_name = enterStreet)]
    pub fn enter_street(&mut self, i: usize) {
        self.inner.enter_street(i);
    }

    #[wasm_bindgen(js_name = exitStreet)]
    pub fn exit_street(&mut self) {
        self.inner.exit_street();
    }

    /// Stand at station `i`, looking its way (or keeping the heading).
    #[wasm_bindgen(js_name = goTo)]
    pub fn go_to(&mut self, i: usize, keep_look: bool, secs: f64) {
        self.inner.go_to(i, keep_look, secs);
    }

    pub fn step(&mut self, sign: f64) {
        self.inner.step(sign);
    }

    #[wasm_bindgen(js_name = toggleDrive)]
    pub fn toggle_drive(&mut self) {
        self.inner.toggle_drive();
    }

    /// Fly the map to look at (x, z) from `distance`, keeping the heading.
    #[wasm_bindgen(js_name = flyOver)]
    pub fn fly_over(&mut self, x: f64, z: f64, distance: f64) {
        let n = &self.inner;
        let y = n.terrain.height_at(x, z).unwrap_or(n.ground);
        let to = n.orbit_pose(
            [x, y, z],
            distance,
            n.pose.heading,
            n.pose.pitch.clamp(-1.55, -0.3),
        );
        self.inner.mode = NavMode::Map;
        self.inner.fly_to(to, 0.9);
    }

    /// Set the pose outright: position, heading and pitch (radians), fov
    /// (degrees); `street` puts it in street view at station `station`.
    #[wasm_bindgen(js_name = setPose)]
    #[allow(clippy::too_many_arguments)]
    pub fn set_pose(
        &mut self,
        x: f64,
        y: f64,
        z: f64,
        heading: f64,
        pitch: f64,
        fov: f64,
        street: bool,
        station: usize,
    ) {
        self.inner.pose = NavPose {
            pos: [x, y, z],
            heading,
            pitch,
            fov,
        };
        self.inner.mode = if street {
            NavMode::Street
        } else {
            NavMode::Map
        };
        self.inner.current = station;
    }

    // ---- state, for the page's chrome

    #[wasm_bindgen(getter)]
    pub fn street(&self) -> bool {
        self.inner.mode == NavMode::Street
    }

    #[wasm_bindgen(getter)]
    pub fn picking(&self) -> bool {
        self.inner.picking
    }

    #[wasm_bindgen(setter)]
    pub fn set_picking(&mut self, on: bool) {
        self.inner.picking = on && self.inner.mode == NavMode::Map;
        if !on {
            self.inner.hover = None;
        }
    }

    #[wasm_bindgen(getter)]
    pub fn driving(&self) -> bool {
        self.inner.driving
    }

    #[wasm_bindgen(getter)]
    pub fn flying(&self) -> bool {
        self.inner.is_flying()
    }

    #[wasm_bindgen(getter)]
    pub fn dragging(&self) -> bool {
        self.inner.is_dragging()
    }

    #[wasm_bindgen(getter)]
    pub fn current(&self) -> usize {
        self.inner.current
    }

    /// The station a click would enter while picking, or −1.
    #[wasm_bindgen(getter)]
    pub fn hover(&self) -> i32 {
        self.inner.hover.map_or(-1, |i| i as i32)
    }

    /// `[x, y, z, heading, pitch, fov]`.
    #[wasm_bindgen(getter)]
    pub fn pose(&self) -> Vec<f64> {
        let p = &self.inner.pose;
        vec![p.pos[0], p.pos[1], p.pos[2], p.heading, p.pitch, p.fov]
    }

    #[wasm_bindgen(getter)]
    pub fn altitude(&self) -> f64 {
        self.inner.altitude()
    }

    /// `[x, y, z]` in the middle of the view.
    #[wasm_bindgen(js_name = lookPoint)]
    pub fn look_point(&self) -> Vec<f64> {
        self.inner.look_point().to_vec()
    }

    #[wasm_bindgen(js_name = metresPerPixel)]
    pub fn metres_per_pixel(&self) -> f64 {
        self.inner.metres_per_pixel()
    }

    /// `[x, y, z]` under a screen point, empty for sky.
    pub fn pick(&self, x: f64, y: f64) -> Vec<f64> {
        self.inner.pick(x, y).map_or(Vec::new(), |p| p.to_vec())
    }

    /// The surface height at (x, z), NaN where there is none.
    #[wasm_bindgen(js_name = heightAt)]
    pub fn height_at(&self, x: f64, z: f64) -> f64 {
        self.inner.terrain.height_at(x, z).unwrap_or(f64::NAN)
    }

    /// `[x0, z0, x1, z1]` of the terrain, empty without any.
    #[wasm_bindgen(js_name = terrainBounds)]
    pub fn terrain_bounds(&self) -> Vec<f64> {
        self.inner
            .terrain
            .bounds()
            .map_or(Vec::new(), |b| b.to_vec())
    }

    /// `[lowest, highest]` surface.
    #[wasm_bindgen(js_name = terrainRange)]
    pub fn terrain_range(&self) -> Vec<f64> {
        let (a, b) = self.inner.terrain.range();
        vec![a, b]
    }

    /// Every station on screen: `[x, y, x, y, …]`, NaN for those behind.
    #[wasm_bindgen(js_name = stationsOnScreen)]
    pub fn stations_on_screen(&self) -> Vec<f32> {
        self.inner
            .stations
            .iter()
            .flat_map(|s| match self.inner.project(s.pos) {
                Some((x, y, _)) => [x as f32, y as f32],
                None => [f32::NAN; 2],
            })
            .collect()
    }

    /// The nearest station to (x, z) within `within` metres, or −1.
    #[wasm_bindgen(js_name = nearestStation)]
    pub fn nearest_station(&self, x: f64, z: f64, within: f64) -> i32 {
        self.inner
            .nearest_station([x, 0.0, z], within)
            .map_or(-1, |i| i as i32)
    }
}
