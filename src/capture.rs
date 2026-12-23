// SPDX-License-Identifier: GPL-3.0-only

//! Pictures of windows for the home view. The compositor copies a window into shared memory once, the picture is made
//! small right away, and the memory is given back. Nothing runs between two pictures.

use crate::canvas::Image;
use cosmic_client_toolkit::screencopy::{
    CaptureFrame, CaptureOptions, CaptureSession, CaptureSource, Formats, ScreencopyFrameData,
    ScreencopyHandler, ScreencopySessionData, ScreencopyState,
};
use smithay_client_toolkit::shm::Shm;
use smithay_client_toolkit::shm::slot::{Buffer, SlotPool};
use std::time::{Duration, Instant};
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_shm::Format;
use wayland_client::{Dispatch, QueueHandle};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1;
use wayland_protocols::ext::image_capture_source::v1::client::ext_image_capture_source_v1::ExtImageCaptureSourceV1;
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1;
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1;

/// Give up on a picture that takes longer.
const LIMIT: Duration = Duration::from_secs(2);
/// A window may change its size between the question for it and the copy.
const TRIES: u8 = 3;
/// Larger windows are not on a tablet.
const MAX_BYTES: usize = 64 << 20;

struct Wish {
    window: u32,
    due: Instant,
    tries: u8,
}

struct Shot {
    window: u32,
    tries: u8,
    since: Instant,
    session: CaptureSession,
    copy: Option<(SlotPool, Buffer, Format, (u32, u32))>,
}

pub struct Shots {
    state: ScreencopyState,
    wishes: Vec<Wish>,
    /// One at a time, so that there is never more than one large buffer.
    current: Option<Shot>,
}

impl Shots {
    pub const fn new(state: ScreencopyState) -> Self {
        Self {
            state,
            wishes: Vec::new(),
            current: None,
        }
    }

    pub fn state(&mut self) -> &mut ScreencopyState {
        &mut self.state
    }

    /// Asks for a picture of a window at `due`. A new wish replaces the old one for the same window.
    pub fn want(&mut self, window: u32, due: Instant) {
        self.wishes.retain(|wish| wish.window != window);
        self.wishes.push(Wish {
            window,
            due,
            tries: 0,
        });
    }

    pub fn forget(&mut self, window: u32) {
        self.wishes.retain(|wish| wish.window != window);
        self.current.take_if(|shot| shot.window == window);
    }

    pub fn next_wake(&self) -> Option<Instant> {
        match &self.current {
            Some(shot) => Some(shot.since + LIMIT),
            None => self.wishes.iter().map(|wish| wish.due).min(),
        }
    }

    /// Starts with the next picture if it is time for it.
    pub fn advance<D>(
        &mut self,
        now: Instant,
        qh: &QueueHandle<D>,
        find: impl Fn(u32) -> Option<ExtForeignToplevelHandleV1>,
    ) where
        D: Dispatch<ExtImageCaptureSourceV1, cosmic_client_toolkit::GlobalData>
            + Dispatch<ExtImageCopyCaptureSessionV1, ScreencopySessionData>
            + 'static,
    {
        self.current
            .take_if(|shot| now.duration_since(shot.since) >= LIMIT);
        while self.current.is_none() {
            let Some(at) = self.wishes.iter().position(|wish| wish.due <= now) else {
                return;
            };
            let wish = self.wishes.swap_remove(at);
            let Some(handle) = find(wish.window) else {
                continue;
            };
            let session = self.state.capturer().create_session(
                &CaptureSource::Toplevel(handle),
                CaptureOptions::empty(),
                qh,
                ScreencopySessionData::default(),
            );
            match session {
                Ok(session) => {
                    self.current = Some(Shot {
                        window: wish.window,
                        tries: wish.tries,
                        since: now,
                        session,
                        copy: None,
                    });
                }
                Err(err) => {
                    tracing::warn!("no pictures of windows: {err}");
                    self.wishes.clear();
                }
            }
        }
    }

    /// The compositor told the size. Asks for the copy.
    pub fn sized<D>(
        &mut self,
        session: &CaptureSession,
        formats: &Formats,
        shm: &Shm,
        qh: &QueueHandle<D>,
    ) where
        D: Dispatch<ExtImageCopyCaptureFrameV1, ScreencopyFrameData> + 'static,
    {
        let Some(shot) = &mut self.current else {
            return;
        };
        if shot.session != *session || shot.copy.is_some() {
            return;
        }
        let (w, h) = formats.buffer_size;
        let format = [
            Format::Xbgr8888,
            Format::Abgr8888,
            Format::Xrgb8888,
            Format::Argb8888,
        ]
        .into_iter()
        .find(|format| formats.shm_formats.contains(format));
        let bytes = w as usize * h as usize * 4;
        let copy = format
            .filter(|_| bytes > 0 && bytes <= MAX_BYTES)
            .and_then(|format| {
                let mut pool = SlotPool::new(bytes, shm).ok()?;
                let (buffer, _) = pool
                    .create_buffer(w as i32, h as i32, w as i32 * 4, format)
                    .ok()?;
                Some((pool, buffer, format, (w, h)))
            });
        let Some(copy) = copy else {
            tracing::warn!(
                "cannot take a picture of {w} x {h} in {:?}",
                formats.shm_formats
            );
            self.current = None;
            return;
        };
        shot.session
            .capture(copy.1.wl_buffer(), &[], qh, ScreencopyFrameData::default());
        shot.copy = Some(copy);
    }

    /// The copy is there. Returns the window and its picture, `height` pixels high.
    pub fn ready(
        &mut self,
        frame: &CaptureFrame,
        size: impl Fn(f32) -> (u32, u32),
        radius: f32,
    ) -> Option<(u32, Image)> {
        let session = frame.session::<ScreencopyFrameData>();
        let mut shot = self
            .current
            .take_if(|shot| session.as_ref() == Some(&shot.session))?;
        let (pool, buffer, format, (w, h)) = shot.copy.as_mut()?;
        let swap = matches!(format, Format::Xbgr8888 | Format::Abgr8888);
        let pixels = buffer.canvas(pool)?;
        let picture = shrink(pixels, (*w, *h), size(*w as f32 / *h as f32), swap, radius);
        Some((shot.window, picture))
    }

    pub fn failed(&mut self, frame: &CaptureFrame, now: Instant) {
        let session = frame.session::<ScreencopyFrameData>();
        if let Some(shot) = self
            .current
            .take_if(|shot| session.as_ref() == Some(&shot.session))
            && shot.tries < TRIES
        {
            self.wishes.push(Wish {
                window: shot.window,
                due: now + Duration::from_millis(300),
                tries: shot.tries + 1,
            });
        }
    }

    pub fn stopped(&mut self, session: &CaptureSession) {
        self.current.take_if(|shot| shot.session == *session);
    }
}

pub fn bind<D: ScreencopyHandler>(globals: &GlobalList, qh: &QueueHandle<D>) -> Shots
where
    D: 'static,
    D: Dispatch<wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1, cosmic_client_toolkit::GlobalData>,
    D: Dispatch<wayland_protocols::ext::image_capture_source::v1::client::ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1, cosmic_client_toolkit::GlobalData>,
    D: Dispatch<wayland_protocols::ext::image_capture_source::v1::client::ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1, cosmic_client_toolkit::GlobalData>,
    D: Dispatch<cosmic_client_toolkit::cosmic_protocols::image_capture_source::v1::client::zcosmic_workspace_image_capture_source_manager_v1::ZcosmicWorkspaceImageCaptureSourceManagerV1, cosmic_client_toolkit::GlobalData>,
{
    Shots::new(ScreencopyState::new(globals, qh))
}

/// Makes a picture smaller by averaging, cuts what does not have the shape of `size`, and rounds the corners.
/// `swap` is for pixels with red in the lowest byte.
fn shrink(source: &[u8], from: (u32, u32), size: (u32, u32), swap: bool, radius: f32) -> Image {
    let (sw, sh) = (from.0 as usize, from.1 as usize);
    let (w, h) = (size.0.max(1) as usize, size.1.max(1) as usize);
    // The part of the window that is shown: all of its height or all of its width, from the top left corner.
    let scale = (sw as f32 / w as f32).min(sh as f32 / h as f32);
    let edge = |i: usize, max: usize| ((i as f32 * scale).round() as usize).min(max);
    let mut data = vec![0; w * h];
    for y in 0..h {
        let top = edge(y, sh - 1);
        let bottom = edge(y + 1, sh).max(top + 1);
        for x in 0..w {
            let left = edge(x, sw - 1);
            let right = edge(x + 1, sw).max(left + 1);
            let mut sum = [0u32; 3];
            for line in top..bottom {
                let start = line * sw * 4;
                for pixel in source[start + left * 4..start + right * 4].chunks_exact(4) {
                    for (sum, part) in sum.iter_mut().zip(pixel) {
                        *sum += u32::from(*part);
                    }
                }
            }
            let count = ((bottom - top) * (right - left)) as u32;
            let [a, g, b] = sum.map(|sum| (sum + count / 2) / count);
            let (red, blue) = if swap { (a, b) } else { (b, a) };
            data[y * w + x] = 0xff00_0000 | (red << 16) | (g << 8) | blue;
        }
    }
    round(&mut data, w, h, radius);
    Image {
        w: w as i32,
        h: h as i32,
        data,
    }
}

fn round(data: &mut [u32], w: usize, h: usize, radius: f32) {
    let radius = radius.min(w.min(h) as f32 / 2.0);
    let corner = radius.ceil() as usize;
    for y in 0..corner {
        for x in 0..corner {
            let (dx, dy) = (radius - (x as f32 + 0.5), radius - (y as f32 + 0.5));
            let coverage = (radius - dx.hypot(dy) + 0.5).clamp(0.0, 1.0);
            for at in [
                y * w + x,
                y * w + w - 1 - x,
                (h - 1 - y) * w + x,
                (h - 1 - y) * w + w - 1 - x,
            ] {
                data[at] = crate::canvas::scale(data[at], (coverage * 255.0) as u32);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_picture_has_the_colours_and_round_corners() {
        // Red on the left, blue on the right, with red in the lowest byte.
        let source: Vec<u8> = (0..40 * 20)
            .flat_map(|i| {
                if i % 40 < 20 {
                    [200, 0, 0, 0]
                } else {
                    [0, 0, 100, 0]
                }
            })
            .collect();
        let image = shrink(&source, (40, 20), (20, 10), true, 4.0);
        assert_eq!((image.w, image.h), (20, 10));
        assert_eq!(image.data[5 * 20 + 2], 0xffc8_0000);
        assert_eq!(image.data[5 * 20 + 17], 0xff00_0064);
        assert_eq!(image.data[0] >> 24, 0);
        assert_eq!(image.data[10 * 20 - 1] >> 24, 0);
    }

    #[test]
    fn odd_sizes_stay_inside_of_the_source() {
        let source = vec![255; 7 * 5 * 4];
        for size in [(3, 2), (7, 5), (13, 9), (1, 1)] {
            let image = shrink(&source, (7, 5), size, false, 0.0);
            assert!(image.data.iter().all(|pixel| *pixel == u32::MAX));
        }
    }
}
