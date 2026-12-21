//! Each pass's time on the GPU's own clock.
//!
//! Read back without waiting, so what is reported is a recent frame, not the
//! last one.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

const IDLE: u8 = 0;
const WAITING: u8 = 1;
const READY: u8 = 2;

/// Query sets hold at most 4096; two to a pass.
const MOST: usize = 2048;

pub(crate) struct Timer {
    set: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    staging: wgpu::Buffer,
    capacity: usize,
    /// Milliseconds a tick.
    period: f32,
    state: Arc<AtomicU8>,
    /// The passes of the frame being read back.
    names: Vec<String>,
    pub times: Vec<(String, f32)>,
}

impl Timer {
    /// `None` without timestamp queries.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, passes: usize) -> Option<Self> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let capacity = passes.next_power_of_two().clamp(16, MOST);
        let buffer = |label, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: capacity as u64 * 16,
                usage,
                mapped_at_creation: false,
            })
        };
        Some(Self {
            set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("render graph timer"),
                ty: wgpu::QueryType::Timestamp,
                count: capacity as u32 * 2,
            }),
            resolved: buffer(
                "render graph timer",
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            ),
            staging: buffer(
                "render graph timer readback",
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            ),
            capacity,
            period: queue.get_timestamp_period() / 1.0e6,
            state: Arc::new(AtomicU8::new(IDLE)),
            names: Vec::new(),
            times: Vec::new(),
        })
    }

    pub fn fits(&self, passes: usize) -> bool {
        passes <= self.capacity || self.capacity == MOST
    }

    /// Collects a finished readback. True if this frame can be timed.
    pub fn begin(&mut self) -> bool {
        if self.state.load(Ordering::Acquire) == READY {
            if let Ok(view) = self.staging.slice(..).get_mapped_range() {
                let tick = |i: usize| {
                    view.get(i * 8..i * 8 + 8)
                        .and_then(|b| b.try_into().ok())
                        .map_or(0, u64::from_le_bytes)
                };
                self.times = self
                    .names
                    .drain(..)
                    .enumerate()
                    // Out of order is a mark some drivers leave unwritten.
                    .map(|(i, name)| {
                        let ticks = tick(2 * i + 1).saturating_sub(tick(2 * i));
                        (name, ticks as f32 * self.period)
                    })
                    .collect();
            }
            self.staging.unmap();
            self.state.store(IDLE, Ordering::Release);
        }
        self.names.clear();
        self.state.load(Ordering::Acquire) == IDLE
    }

    /// Two slots for a pass, or `None` when they have run out.
    fn slots(&mut self, name: &str) -> Option<(u32, u32)> {
        let i = self.names.len();
        (i < self.capacity).then(|| {
            self.names.push(name.to_owned());
            (2 * i as u32, 2 * i as u32 + 1)
        })
    }

    pub fn raster(&mut self, name: &str) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        let (begin, end) = self.slots(name)?;
        Some(wgpu::RenderPassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: Some(begin),
            end_of_pass_write_index: Some(end),
        })
    }

    pub fn compute(&mut self, name: &str) -> Option<wgpu::ComputePassTimestampWrites<'_>> {
        let (begin, end) = self.slots(name)?;
        Some(wgpu::ComputePassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: Some(begin),
            end_of_pass_write_index: Some(end),
        })
    }

    pub fn resolve(&self, encoder: &mut wgpu::CommandEncoder) {
        let n = self.names.len() as u32 * 2;
        if n > 0 {
            encoder.resolve_query_set(&self.set, 0..n, &self.resolved, 0);
            encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.staging, 0, u64::from(n) * 8);
        }
    }

    /// After the submit: starts the readback.
    pub fn end(&mut self) {
        if self.names.is_empty() {
            return;
        }
        self.state.store(WAITING, Ordering::Release);
        let state = self.state.clone();
        self.staging
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |r| {
                state.store(if r.is_ok() { READY } else { IDLE }, Ordering::Release);
            });
    }
}
