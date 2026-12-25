// SPDX-License-Identifier: GPL-3.0-only

//! A layer surface with its buffers. Only what changed is drawn, and only that is reported to the compositor.

use crate::canvas::{Rect, Scene, Target, damage};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::LayerSurface;
use smithay_client_toolkit::shm::Shm;
use smithay_client_toolkit::shm::slot::{Buffer, SlotPool};
use std::time::{Duration, Instant};
use wayland_client::protocol::wl_shm::Format;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Dispatch, QueueHandle};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::WpFractionalScaleV1;
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;

/// After this long without drawing, only the buffer that the compositor shows is kept.
const SPARE_TIME: Duration = Duration::from_secs(10);

/// A buffer in a pool of its own, so that dropping it frees its memory.
struct Frame {
    pool: SlotPool,
    buffer: Buffer,
    /// The scene that the buffer shows.
    scene: Scene,
}

pub struct Surface {
    pub layer: LayerSurface,
    pub viewport: Option<WpViewport>,
    pub fractional: Option<WpFractionalScaleV1>,
    /// Size in logical pixels. Zero until the compositor has configured the surface.
    pub size: (u32, u32),
    /// Insists on the keyboard focus.
    pub exclusive: bool,
    pixels: (i32, i32),
    buffers: Vec<Frame>,
    /// The buffer that was attached last.
    front: usize,
    /// When that was.
    drawn: Instant,
    /// What the compositor shows.
    shown: Option<Scene>,
}

impl Surface {
    pub fn new(
        layer: LayerSurface,
        viewport: Option<WpViewport>,
        fractional: Option<WpFractionalScaleV1>,
    ) -> Self {
        Self {
            layer,
            viewport,
            fractional,
            size: (0, 0),
            exclusive: false,
            pixels: (0, 0),
            buffers: Vec::new(),
            front: 0,
            drawn: Instant::now(),
            shown: None,
        }
    }

    pub fn wl_surface(&self) -> &WlSurface {
        self.layer.wl_surface()
    }

    pub const fn is_configured(&self) -> bool {
        self.size.0 > 0 && self.size.1 > 0
    }

    pub fn resize(&mut self, size: (u32, u32), scale: f32) {
        self.size = size;
        let pixels = (
            (size.0 as f32 * scale).round() as i32,
            (size.1 as f32 * scale).round() as i32,
        );
        if pixels != self.pixels {
            self.pixels = pixels;
            self.buffers.clear();
            self.front = 0;
            self.shown = None;
        }
        if let Some(viewport) = &self.viewport {
            viewport.set_destination(size.0 as i32, size.1 as i32);
        } else {
            self.wl_surface()
                .set_buffer_scale(scale.round().max(1.0) as i32);
        }
    }

    /// Puts the scene into a buffer and attaches it. The caller commits.
    ///
    /// Returns `Ok(false)` if nothing changed, and an error if the compositor still uses all buffers.
    pub fn attach(&mut self, scene: Scene, shm: &Shm) -> Result<bool, ()> {
        let (w, h) = self.pixels;
        let whole = Rect::new(0, 0, w, h);
        let changed = match &self.shown {
            Some(shown) => damage(shown, &scene),
            None => vec![whole],
        };
        if changed.is_empty() {
            return Ok(false);
        }
        let index = self.free_buffer(shm)?;
        let Frame {
            pool,
            buffer,
            scene: old,
        } = &mut self.buffers[index];
        let stale = if old.is_empty() {
            vec![whole]
        } else {
            damage(old, &scene)
        };
        let canvas = buffer.canvas(pool).ok_or(())?;
        // SAFETY: Any bytes are valid pixels, and the alignment is checked below.
        let (before, pixels, _) = unsafe { canvas.align_to_mut::<u32>() };
        if !before.is_empty() || pixels.len() < (w * h) as usize {
            return Err(());
        }
        let mut target = Target { pixels, w, h };
        for area in stale {
            target.draw(&scene, area);
        }
        old.clone_from(&scene);

        let surface = self.layer.wl_surface();
        buffer.attach_to(surface).map_err(|_| ())?;
        for area in changed {
            surface.damage_buffer(area.x, area.y, area.w, area.h);
        }
        self.shown = Some(scene);
        self.front = index;
        self.drawn = Instant::now();
        Ok(true)
    }

    /// When the spare buffer is to be freed, if there is one.
    pub fn trim_at(&self) -> Option<Instant> {
        (self.buffers.len() > 1).then(|| self.drawn + SPARE_TIME)
    }

    /// Frees the buffer that is not on the screen, once nothing was drawn for a while.
    pub fn trim(&mut self, now: Instant) {
        if self.trim_at().is_some_and(|at| now >= at) {
            self.buffers.swap(0, self.front);
            self.buffers.truncate(1);
            self.front = 0;
        }
    }

    fn free_buffer(&mut self, shm: &Shm) -> Result<usize, ()> {
        if let Some(index) = self
            .buffers
            .iter_mut()
            .position(|frame| frame.buffer.canvas(&mut frame.pool).is_some())
        {
            return Ok(index);
        }
        if self.buffers.len() >= 2 {
            return Err(());
        }
        let (w, h) = self.pixels;
        let bytes = (w * h * 4) as usize;
        // The pool hands out multiples of 64 bytes and would grow for a smaller rest.
        let mut pool = SlotPool::new(bytes.next_multiple_of(64), shm)
            .map_err(|err| tracing::error!("no shared memory: {err}"))?;
        let (buffer, _) = pool
            .create_buffer(w, h, w * 4, Format::Argb8888)
            .map_err(|err| tracing::error!("cannot create a buffer: {err}"))?;
        let mut scene = Scene::new();
        // Start from what is on the screen, so that only the changes have to be drawn. The compositor still holds that
        // buffer, but reading it does no harm.
        if let Some(front) = self.buffers.get_mut(self.front)
            && let Some(canvas) = buffer.canvas(&mut pool)
        {
            let shown = front.pool.raw_data_mut(&front.buffer.slot());
            canvas[..bytes].copy_from_slice(&shown[..bytes]);
            scene.clone_from(&front.scene);
        }
        self.buffers.push(Frame {
            pool,
            buffer,
            scene,
        });
        Ok(self.buffers.len() - 1)
    }

    pub fn request_frame<D>(&self, qh: &QueueHandle<D>)
    where
        D: Dispatch<wayland_client::protocol::wl_callback::WlCallback, WlSurface> + 'static,
    {
        self.wl_surface().frame(qh, self.wl_surface().clone());
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        if let Some(fractional) = &self.fractional {
            fractional.destroy();
        }
        if let Some(viewport) = &self.viewport {
            viewport.destroy();
        }
    }
}
