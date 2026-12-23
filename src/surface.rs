// SPDX-License-Identifier: GPL-3.0-only

//! A layer surface with its buffers. Only what changed is drawn, and only that is reported to the compositor.

use crate::canvas::{Rect, Scene, Target, damage};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::LayerSurface;
use smithay_client_toolkit::shm::Shm;
use smithay_client_toolkit::shm::slot::{Buffer, SlotPool};
use wayland_client::protocol::wl_shm::Format;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Dispatch, QueueHandle};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::WpFractionalScaleV1;
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;

pub struct Surface {
    pub layer: LayerSurface,
    pub viewport: Option<WpViewport>,
    pub fractional: Option<WpFractionalScaleV1>,
    /// Size in logical pixels. Zero until the compositor has configured the surface.
    pub size: (u32, u32),
    /// Insists on the keyboard focus.
    pub exclusive: bool,
    pixels: (i32, i32),
    pool: Option<SlotPool>,
    /// Each buffer with the scene that it shows.
    buffers: Vec<(Buffer, Scene)>,
    /// What the compositor shows.
    shown: Option<Scene>,
}

impl Surface {
    pub const fn new(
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
            pool: None,
            buffers: Vec::new(),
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
            self.pool = None;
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
        let pool = self.pool.as_mut().ok_or(())?;
        let (buffer, old) = &mut self.buffers[index];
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
        Ok(true)
    }

    fn free_buffer(&mut self, shm: &Shm) -> Result<usize, ()> {
        let (w, h) = self.pixels;
        let bytes = (w * h * 4) as usize;
        if self.pool.is_none() {
            let pool = SlotPool::new(bytes, shm)
                .inspect_err(|err| tracing::error!("no shared memory: {err}"));
            self.pool = pool.ok();
        }
        let pool = self.pool.as_mut().ok_or(())?;
        if let Some(index) = self
            .buffers
            .iter()
            .position(|(buffer, _)| buffer.canvas(pool).is_some())
        {
            return Ok(index);
        }
        if self.buffers.len() >= 2 {
            return Err(());
        }
        let (buffer, _) = pool
            .create_buffer(w, h, w * 4, Format::Argb8888)
            .map_err(|err| tracing::error!("cannot create a buffer: {err}"))?;
        self.buffers.push((buffer, Scene::new()));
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
