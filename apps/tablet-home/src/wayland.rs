// SPDX-License-Identifier: GPL-3.0-only

//! The connection to the compositor and the main loop. The program sleeps unless something moves or happens.

use crate::capture::{self, Shots};
use crate::icons;
use crate::paint::Resources;
use crate::services::{self, Command, Request};
use crate::sound::{Sound, Stream};
use crate::surface::Surface;
use crate::tasks::{self, Tasks, Window};
use crate::ui::{CardKind, Effect, Host, Key, Ui};
use crate::view::sheet_margin;
use crate::watch::{self, Change, Watch};
use calloop::timer::{TimeoutAction, Timer};
use calloop::{EventLoop, LoopHandle, RegistrationToken, channel};
use calloop_wayland_source::WaylandSource;
use cosmic_client_toolkit::cosmic_protocols::toplevel_info::v1::client::zcosmic_toplevel_handle_v1;
use cosmic_client_toolkit::cosmic_protocols::toplevel_management::v1::client::zcosmic_toplevel_manager_v1::ZcosmicToplelevelManagementCapabilitiesV1;
use cosmic_client_toolkit::screencopy::{
    CaptureFrame, CaptureSession, FailureReason, Formats, Frame,
    ScreencopyHandler, ScreencopyState,
};
use cosmic_client_toolkit::toplevel_info::{ToplevelInfoHandler, ToplevelInfoState};
use cosmic_client_toolkit::toplevel_management::{ToplevelManagerHandler, ToplevelManagerState};
use smithay_client_toolkit::activation::{ActivationHandler, ActivationState, RequestDataExt};
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState, Region};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{
    KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers,
};
use smithay_client_toolkit::seat::pointer::{
    CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, ThemedPointer,
};
use smithay_client_toolkit::seat::touch::TouchHandler;
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure,
};
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{
    delegate_activation, delegate_compositor, delegate_keyboard,
    delegate_layer, delegate_output, delegate_pointer, delegate_registry, delegate_seat,
    delegate_shm, delegate_touch, registry_handlers,
};
use smithay_client_toolkit::shm::slot::SlotPool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_shm::Format;
use wayland_client::protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface, wl_touch};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{
    Event as FractionalScaleEvent, WpFractionalScaleV1,
};
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3;
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::{
    ContentHint, ContentPurpose, Event as TextInputEvent, ZwpTextInputV3,
};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;

/// The card of an application. The compositor does not know this name, so it stays above windows.
const CARD_NAMESPACE: &str = "cosmic-ext-tablet-card";
/// The compositor treats the surfaces with this name as the home screen.
const NAMESPACE: &str = "cosmic-ext-tablet-home";
/// Margin of the closed sheet. Far enough outside for every screen in every orientation, so that turning the screen does
/// not show it.
const PARKED: i32 = 8000;
/// The top bar and the dock are not higher than this together. More means that the sizes do not belong together.
const BARS_MAX: u32 = 200;
/// Anything higher than this is the top bar and a dock, not the top bar alone.
const TOP_BAR_MAX: u32 = 56;
/// The usual top bar. Counts until it was seen alone, when the dock was there from the start.
const TOP_BAR: u32 = 32;

/// How much of what the bars take is at the top. The layer shell only tells how much they take together.
const fn top_bar(bars: u32, last: u32) -> u32 {
    if bars > 0 && bars <= TOP_BAR_MAX { bars } else { last }
}
/// Without a frame callback for this long the surface is covered. Motion goes on without it.
const FRAME_LIMIT: Duration = Duration::from_millis(50);
const BUTTON_LEFT: u32 = 0x110;
const BUTTON_RIGHT: u32 = 0x111;

pub fn run(command: Option<Command>) {
    let (events, event_queue) = channel::channel();
    let Some(requests) = services::start(command, events.clone()) else {
        // The running instance got the command.
        return;
    };
    let connection = match Connection::connect_to_env() {
        Ok(connection) => connection,
        Err(err) => {
            tracing::error!("cannot connect to the compositor: {err}");
            std::process::exit(1);
        }
    };
    let (globals, queue) = registry_queue_init::<App>(&connection).expect("no registry");
    let qh = queue.handle();
    let mut event_loop: EventLoop<'static, App> = EventLoop::try_new().expect("no event loop");
    let handle = event_loop.handle();
    WaylandSource::new(connection.clone(), queue)
        .insert(handle.clone())
        .expect("cannot watch the connection");

    let (icons_done, icon_queue) = channel::channel();
    let (changes, change_queue) = channel::channel();
    let (streams, stream_queue) = channel::channel();
    let missing = |name: &str| -> ! {
        tracing::error!("the compositor does not support {name}");
        std::process::exit(1);
    };
    let compositor =
        CompositorState::bind(&globals, &qh).unwrap_or_else(|_| missing("wl_compositor"));
    let layer_shell = LayerShell::bind(&globals, &qh).unwrap_or_else(|_| missing("layer shell"));
    let shm = Shm::bind(&globals, &qh).unwrap_or_else(|_| missing("wl_shm"));
    let registry = RegistryState::new(&globals);
    let mut app = App {
        seats: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        toplevels: ToplevelInfoState::try_new(&registry, &qh),
        manager: ToplevelManagerState::try_new(&registry, &qh),
        places: Vec::new(),
        shots: capture::bind(&globals, &qh),
        registry,
        activation: ActivationState::bind(&globals, &qh).ok(),
        viewporter: globals.bind(&qh, 1..=1, ()).ok(),
        fractional: globals.bind(&qh, 1..=1, ()).ok(),
        text_inputs: globals.bind(&qh, 1..=1, ()).ok(),
        compositor,
        layer_shell,
        shm,
        qh,
        handle: handle.clone(),
        surfaces: None,
        card: None,
        events,
        streams,
        sound: None,
        ui: Ui::new(Resources::new(icons::loader(icons_done))),
        requests,
        seat: None,
        keyboard: None,
        pointer: None,
        touch: None,
        modifiers: Modifiers::default(),
        serial: 0,
        finger_host: Vec::new(),
        touch_clock: None,
        text_input: None,
        composing: Composing::default(),
        dirty: true,
        prepare_sheet: true,
        moving: false,
        waiting: None,
        margin: PARKED,
        top_bar: TOP_BAR,
        watch: None,
        pictures: false,
        timer: None,
        reload_at: None,
        minute: jiff::ZonedDateTime::now().minute(),
    };
    app.create_surfaces();
    if let Some(command) = command {
        app.ui.state.command(command);
    }

    app.watch = watch::start(changes);
    handle
        .insert_source(event_queue, |event, (), app: &mut App| {
            if let channel::Event::Msg(event) = event {
                app.service_event(event);
            }
        })
        .expect("cannot watch the services");
    handle
        .insert_source(icon_queue, |event, (), app: &mut App| {
            if let channel::Event::Msg(icon) = event {
                app.ui.res.icon_loaded(icon);
                app.dirty = true;
                app.prepare_sheet = true;
            }
        })
        .expect("cannot watch the icons");
    handle
        .insert_source(change_queue, |event, (), app: &mut App| {
            if let channel::Event::Msg(change) = event {
                app.file_changed(change);
            }
        })
        .expect("cannot watch the files");
    handle
        .insert_source(stream_queue, |event, (), app: &mut App| {
            if let channel::Event::Msg(streams) = event {
                // Without a card this changes nothing on the screen.
                let dirty = app.dirty || app.ui.state.card.is_some();
                app.touch_time();
                app.dirty = dirty;
                app.ui.state.set_streams(streams);
            }
        })
        .expect("cannot watch the sound");

    loop {
        app.update();
        if let Err(err) = event_loop.dispatch(None, &mut app) {
            tracing::error!("lost the connection to the compositor: {err}");
            std::process::exit(1);
        }
    }
}

struct Surfaces {
    home: Surface,
    sheet: Surface,
}

/// The card of an application, only while it is open.
struct CardSurfaces {
    /// One pixel, stretched over the screen. It takes all touches, so their places do not move with the card.
    veil: Surface,
    veil_pool: SlotPool,
    /// Its opacity from 0 to 255.
    dark: Option<u8>,
    card: Surface,
    /// Left, upper edge, width and height that the compositor was asked for.
    place: [i32; 4],
}

impl CardSurfaces {
    fn darken(&mut self, dark: u8) -> bool {
        if self.dark == Some(dark) || !self.veil.is_configured() {
            return false;
        }
        let Ok((buffer, canvas)) = self.veil_pool.create_buffer(1, 1, 4, Format::Argb8888) else {
            return false;
        };
        canvas[..4].copy_from_slice(&(u32::from(dark) << 24).to_ne_bytes());
        let surface = self.veil.wl_surface();
        if buffer.attach_to(surface).is_err() {
            return false;
        }
        surface.damage_buffer(0, 0, 1, 1);
        self.dark = Some(dark);
        true
    }
}

impl Surfaces {
    fn host(&self, surface: &wl_surface::WlSurface) -> Option<Host> {
        if surface == self.home.wl_surface() {
            Some(Host::Home)
        } else if surface == self.sheet.wl_surface() {
            Some(Host::Sheet)
        } else {
            None
        }
    }

    fn get(&mut self, host: Host) -> &mut Surface {
        match host {
            Host::Home => &mut self.home,
            Host::Sheet => &mut self.sheet,
            Host::Card => unreachable!("the card has surfaces of its own"),
        }
    }
}

/// The state of the input method protocol.
#[derive(Default)]
struct Composing {
    /// A text field has the focus.
    wanted: bool,
    /// One of the surfaces has the keyboard focus.
    entered: bool,
    enabled: bool,
    sent: String,
    commit: String,
    preedit: String,
    delete_before: usize,
}

struct App {
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    toplevels: Option<ToplevelInfoState>,
    manager: Option<ToplevelManagerState>,
    /// What the compositor knows about the icons of the windows
    places: Vec<(u32, [i32; 4])>,
    shots: Shots,
    activation: Option<ActivationState>,
    viewporter: Option<WpViewporter>,
    fractional: Option<WpFractionalScaleManagerV1>,
    text_inputs: Option<ZwpTextInputManagerV3>,
    compositor: CompositorState,
    layer_shell: LayerShell,
    shm: Shm,
    qh: QueueHandle<Self>,
    handle: LoopHandle<'static, Self>,

    surfaces: Option<Surfaces>,
    card: Option<CardSurfaces>,
    events: channel::Sender<services::Event>,
    streams: channel::Sender<Vec<Stream>>,
    /// Only while somebody has to know what plays.
    sound: Option<Sound>,
    ui: Ui,
    requests: UnboundedSender<Request>,

    seat: Option<wl_seat::WlSeat>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<ThemedPointer>,
    touch: Option<wl_touch::WlTouch>,
    modifiers: Modifiers,
    /// Of the last input. The compositor wants it with a request to start something.
    serial: u32,
    /// The surface that each finger went down on.
    finger_host: Vec<(i32, Host)>,
    /// When the last finger went down, in the time of the events and in ours.
    touch_clock: Option<(u32, Instant)>,
    text_input: Option<ZwpTextInputV3>,
    composing: Composing,

    /// Something happened that may change what is on the screen.
    dirty: bool,
    /// Draw the sheet although nobody sees it, so that it is ready.
    prepare_sheet: bool,
    moving: bool,
    /// When the compositor was asked to tell when the next frame is due.
    waiting: Option<Instant>,
    margin: i32,
    /// Height of the bar above, without the dock below.
    top_bar: u32,
    watch: Option<Watch>,
    /// The row of open windows is on.
    pictures: bool,
    timer: Option<(Instant, RegistrationToken)>,
    reload_at: Option<Instant>,
    minute: i8,
}

impl App {
    fn new_surface(&self, layer: Layer, name: &'static str) -> Surface {
        let surface = self.compositor.create_surface(&self.qh);
        let viewport = self
            .viewporter
            .as_ref()
            .map(|viewporter| viewporter.get_viewport(&surface, &self.qh, ()));
        let fractional = viewport
            .as_ref()
            .and(self.fractional.as_ref())
            .map(|manager| manager.get_fractional_scale(&surface, &self.qh, ()));
        let layer =
            self.layer_shell
                .create_layer_surface(&self.qh, surface, layer, Some(name), None);
        layer.set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
        Surface::new(layer, viewport, fractional)
    }

    /// Makes, moves, draws and removes the card. Returns whether it waits for the next frame.
    fn show_card(&mut self) -> bool {
        let Some(([x, y, w, h], dark)) = self.ui.state.card_place() else {
            if self.card.take().is_some() {
                self.finger_host.retain(|(_, host)| *host != Host::Card);
            }
            return false;
        };
        let place = [x, y, w, h].map(|length| length.round() as i32);
        if self.card.is_none() {
            let Ok(veil_pool) = SlotPool::new(256, &self.shm) else {
                return false;
            };
            let veil = self.new_surface(Layer::Overlay, CARD_NAMESPACE);
            veil.layer.set_anchor(Anchor::all());
            veil.layer.set_exclusive_zone(-1);
            veil.layer.commit();
            let card = self.new_surface(Layer::Overlay, CARD_NAMESPACE);
            card.layer.set_anchor(Anchor::TOP | Anchor::LEFT);
            card.layer.set_exclusive_zone(-1);
            card.layer
                .set_keyboard_interactivity(KeyboardInteractivity::None);
            card.layer.set_size(place[2] as u32, place[3] as u32);
            card.layer.set_margin(place[1], 0, 0, place[0]);
            if let Ok(region) = Region::new(&self.compositor) {
                card.wl_surface()
                    .set_input_region(Some(region.wl_region()));
            }
            card.layer.commit();
            self.card = Some(CardSurfaces {
                veil,
                veil_pool,
                dark: None,
                card,
                place,
            });
            return false;
        }
        let scene = self.ui.card_scene();
        let Some(surfaces) = &mut self.card else {
            return false;
        };
        if surfaces.darken((dark * 255.0).round() as u8) {
            surfaces.veil.layer.commit();
        }
        let mut changed = false;
        if surfaces.place != place {
            let layer = &surfaces.card.layer;
            layer.set_margin(place[1], 0, 0, place[0]);
            if surfaces.place[2..] != place[2..] {
                layer.set_size(place[2] as u32, place[3] as u32);
            }
            surfaces.place = place;
            changed = true;
        }
        // While the size changes the old picture stays.
        let fits = surfaces.card.size == (place[2] as u32, place[3] as u32);
        if surfaces.card.is_configured() && fits {
            match surfaces.card.attach(scene, &self.shm) {
                Ok(drawn) => changed |= drawn,
                Err(()) => self.dirty = true,
            }
        }
        if changed {
            if surfaces.card.is_configured() {
                surfaces.card.request_frame(&self.qh);
            }
            surfaces.card.layer.commit();
        }
        changed && surfaces.card.is_configured()
    }

    fn create_surfaces(&mut self) {
        if self.surfaces.is_some() {
            return;
        }
        let create = |zone: i32, margin: i32| {
            let surface = self.new_surface(Layer::Bottom, NAMESPACE);
            let layer = &surface.layer;
            layer.set_anchor(Anchor::all());
            layer.set_exclusive_zone(zone);
            layer.set_margin(margin, 0, -margin, 0);
            layer.commit();
            surface
        };
        let home = create(-1, 0);
        // This one stays below the panel, which also tells how high the panel is.
        let sheet = create(0, PARKED);
        self.surfaces = Some(Surfaces { home, sheet });
        self.margin = PARKED;
        self.waiting = None;
        self.dirty = true;
        self.prepare_sheet = true;
    }

    /// Whether it is one of the surfaces of the card.
    fn card_configured(&mut self, layer: &LayerSurface, size: (u32, u32)) -> bool {
        let scale = self.ui.res.scale;
        let Some(card) = &mut self.card else {
            return false;
        };
        for surface in [&mut card.veil, &mut card.card] {
            if surface.layer.wl_surface() == layer.wl_surface() {
                if size.0 > 0 && size.1 > 0 && surface.size != size {
                    surface.resize(size, scale);
                    // The screen turned: the veil has to be stretched again.
                    card.dark = None;
                    self.dirty = true;
                }
                return true;
            }
        }
        false
    }

    fn configured(&mut self, host: Host, size: (u32, u32)) {
        let scale = self.ui.res.scale;
        let Some(surfaces) = &mut self.surfaces else {
            return;
        };
        let surface = surfaces.get(host);
        if size.0 == 0 || size.1 == 0 || surface.size == size {
            return;
        }
        surface.resize(size, scale);
        if host == Host::Sheet
            && let Ok(region) = Region::new(&self.compositor)
        {
            // All but the round corners. The compositor can skip what is behind.
            let (w, h) = (size.0 as i32, size.1 as i32);
            region.add(0, 32, w, h - 32);
            region.add(32, 0, w - 64, 32);
            surface
                .wl_surface()
                .set_opaque_region(Some(region.wl_region()));
        }
        let (home, sheet) = (surfaces.home.size, surfaces.sheet.size);
        if host == Host::Home {
            self.picture_all();
        }
        if host == Host::Sheet {
            self.ui.state.resize(host, (size.0 as f32, size.1 as f32));
        }
        if home.1 > 0 {
            // While the screen turns the sizes do not belong together.
            let panel = if home.0 == sheet.0 {
                home.1.saturating_sub(sheet.1)
            } else {
                0
            };
            let panel = if panel <= BARS_MAX { panel } else { 0 };
            self.top_bar = top_bar(panel, self.top_bar);
            let above = self.top_bar.min(panel);
            self.ui.state.inset = above as f32;
            self.ui.state.below = (panel - above) as f32;
            self.ui
                .state
                .resize(Host::Home, (home.0 as f32, (home.1 - panel) as f32));
        }
        self.dirty = true;
        self.prepare_sheet = true;
    }

    // Open windows

    fn window_changed(&mut self, handle: &ExtForeignToplevelHandleV1) {
        let Some(info) = self.toplevels.as_ref().and_then(|state| state.info(handle)) else {
            return;
        };
        let window = Window {
            id: handle.id().protocol_id(),
            app_id: info.app_id.clone(),
            title: info.title.clone(),
            active: info
                .state
                .contains(&zcosmic_toplevel_handle_v1::State::Activated),
        };
        if let Some(leads_elsewhere) = self.ui.state.retitled(&window) {
            if leads_elsewhere {
                self.touch_time();
            }
            return;
        }
        self.touch_time();
        let (id, active, now) = (window.id, window.active, self.ui.state.now);
        let changed = self.ui.state.window_changed(window);
        if changed && active {
            // It covers this surface.
            self.drop_touch();
        }
        let has_picture = self
            .ui
            .state
            .tasks
            .find(id)
            .is_some_and(|task| task.picture.is_some());
        if self.ui.state.task_area().is_none() {
            // Nobody sees the pictures. Turning the screen asks for them.
        } else if changed && !active {
            // What the window looks like now is what it looks like in the row. Going home comes first.
            self.shots.want(id, now + Duration::from_millis(350));
        } else if !has_picture && (changed || !active) {
            // Once it had time to draw something.
            self.shots.want(id, now + Duration::from_millis(2000));
        }
    }

    /// Windows change their shape with the screen.
    fn picture_all(&mut self) {
        let due = Instant::now() + Duration::from_millis(900);
        for task in &self.ui.state.tasks.all {
            self.shots.want(task.id, due);
        }
    }

    fn act_on_window(&self, window: u32, close: bool) {
        let handle = self.toplevels.as_ref().and_then(|state| {
            let mut all = state.toplevels();
            all.find(|info| info.foreign_toplevel.id().protocol_id() == window)
                .and_then(|info| info.cosmic_toplevel.clone())
        });
        let (Some(manager), Some(handle)) = (&self.manager, handle) else {
            tracing::warn!("the compositor does not let this program control windows");
            return;
        };
        if close {
            manager.manager.close(&handle);
        } else if let Some(seat) = &self.seat {
            manager.manager.activate(&handle, seat);
        }
    }

    /// Tells the compositor where the windows have their icons.
    fn tell_places(&mut self) {
        let (Some(manager), Some(surfaces)) = (&self.manager, &self.surfaces) else {
            return;
        };
        let places = self.ui.state.icon_places();
        if places == self.places {
            return;
        }
        let toplevels = self.toplevels.iter().flat_map(ToplevelInfoState::toplevels);
        for info in toplevels {
            let id = info.foreign_toplevel.id().protocol_id();
            let place = |places: &[(u32, [i32; 4])]| {
                places.iter().find(|(window, _)| *window == id).map(|p| p.1)
            };
            let (new, old) = (place(&places), place(&self.places));
            if let Some(handle) = &info.cosmic_toplevel
                && new != old
            {
                // An empty one takes it back.
                let [x, y, w, h] = new.unwrap_or_default();
                let surface = surfaces.home.wl_surface();
                manager.manager.set_rectangle(handle, surface, x, y, w, h);
            }
        }
        self.places = places;
    }

    fn set_scale(&mut self, scale: f32) {
        if scale == self.ui.res.scale {
            return;
        }
        self.ui.res.set_scale(scale);
        self.picture_all();
        if let Some(surfaces) = &mut self.surfaces {
            for surface in [&mut surfaces.home, &mut surfaces.sheet] {
                if surface.is_configured() {
                    surface.resize(surface.size, scale);
                }
            }
        }
        if let Some(card) = &mut self.card
            && card.card.is_configured()
        {
            card.card.resize(card.card.size, scale);
        }
        self.dirty = true;
        self.prepare_sheet = true;
    }

    // Main loop

    /// Runs after every batch of events. Draws at most once per frame of the screen.
    fn update(&mut self) {
        let now = Instant::now();
        if self.reload_at.is_some_and(|at| now >= at) {
            self.reload_at = None;
            self.ui.state.now = now;
            self.ui.state.reload_apps();
            if let Some(watch) = &mut self.watch {
                watch.refresh();
            }
            self.ui.res.retry_icons();
            self.dirty = true;
            self.prepare_sheet = true;
        }
        let minute = jiff::ZonedDateTime::now().minute();
        self.dirty |=
            minute != self.minute || self.ui.state.next_wake().is_some_and(|at| now >= at);
        self.minute = minute;

        let frame_due = self
            .waiting
            .is_none_or(|since| now.duration_since(since) >= FRAME_LIMIT);
        if (self.dirty || self.moving) && frame_due {
            self.waiting = None;
            self.dirty = false;
            self.frame(now);
        }
        let pictures = self.ui.state.task_area().is_some();
        if pictures && !self.pictures {
            self.picture_all();
        } else if !pictures && self.pictures {
            self.ui.state.tasks.forget_pictures();
        }
        self.pictures = pictures;
        if pictures {
            let toplevels = &self.toplevels;
            self.shots.advance(now, &self.qh, |window| {
                find_window(toplevels.as_ref()?, window)
            });
        }
        if self.ui.state.wants_sound() != self.sound.is_some() {
            self.sound = if self.sound.is_none() {
                Sound::start(self.streams.clone())
            } else {
                None
            };
            if self.sound.is_none() {
                self.ui.state.set_streams(Vec::new());
            }
        }
        self.run_effects();
        if !self.moving {
            self.tell_places();
        }
        self.sync_keyboard();
        self.sync_text_input();
        if let Some(surfaces) = &mut self.surfaces {
            surfaces.home.trim(now);
            surfaces.sheet.trim(now);
        }
        if let Some(card) = &mut self.card {
            card.card.trim(now);
        }
        self.set_timer(now);
    }

    fn frame(&mut self, now: Instant) {
        let was_visible = self.ui.state.sheet_is_visible();
        self.moving = self.ui.state.tick(now);
        let Some(surfaces) = &mut self.surfaces else {
            return;
        };
        let state = &self.ui.state;
        let visible = state.sheet_is_visible();
        // The sheet was cleared when it closed.
        self.prepare_sheet |= was_visible && !visible;
        let covered = state.sheet.pos <= 0.0 && visible;

        let mut asked = false;
        let has_card = state.card.is_some() || self.card.is_some();
        if surfaces.home.is_configured() && !covered {
            let scene = self.ui.home_scene();
            match surfaces.home.attach(scene, &self.shm) {
                Ok(true) => {
                    surfaces.home.request_frame(&self.qh);
                    surfaces.home.layer.commit();
                    asked = true;
                }
                Ok(false) => {}
                // Try again when a buffer comes back.
                Err(()) => self.dirty = true,
            }
        }
        if surfaces.sheet.is_configured() {
            let margin = if visible {
                sheet_margin(&self.ui.state.sheet, surfaces.sheet.size.1 as f32)
            } else {
                PARKED
            };
            let moved = margin != self.margin;
            if moved {
                self.margin = margin;
                surfaces.sheet.layer.set_margin(margin, 0, -margin, 0);
            }
            let mut drawn = false;
            if visible || self.prepare_sheet {
                let scene = self.ui.sheet_scene();
                match surfaces.sheet.attach(scene, &self.shm) {
                    Ok(changed) => {
                        drawn = changed;
                        self.prepare_sheet = false;
                    }
                    Err(()) => self.dirty = true,
                }
            }
            if moved || drawn {
                if visible {
                    surfaces.sheet.request_frame(&self.qh);
                    asked = true;
                }
                surfaces.sheet.layer.commit();
            }
        }
        if has_card {
            asked |= self.show_card();
        }
        let Some(surfaces) = &mut self.surfaces else {
            return;
        };
        if !asked && (self.moving || self.dirty) {
            // Nothing visible changed in this step, but the motion goes on.
            let surface = if covered {
                &surfaces.sheet
            } else {
                &surfaces.home
            };
            surface.request_frame(&self.qh);
            surface.layer.commit();
            asked = true;
        }
        if asked {
            self.waiting = Some(now);
        }
    }

    /// Sets the alarm for the next thing that happens by itself.
    fn set_timer(&mut self, now: Instant) {
        let clock = jiff::ZonedDateTime::now();
        let into_minute = Duration::from_secs(clock.second().clamp(0, 59).unsigned_abs().into())
            + Duration::from_nanos(clock.subsec_nanosecond().unsigned_abs().into());
        let minute =
            now + Duration::from_secs(60).saturating_sub(into_minute) + Duration::from_millis(5);
        let frame = self
            .waiting
            .filter(|_| self.dirty || self.moving)
            .map(|since| since + FRAME_LIMIT);
        let trim = self.surfaces.as_ref().and_then(|surfaces| {
            let card = self.card.as_ref().map(|card| &card.card);
            let all = [&surfaces.home, &surfaces.sheet].into_iter().chain(card);
            all.filter_map(Surface::trim_at).min()
        });
        let next = [
            Some(minute),
            trim,
            frame,
            self.reload_at,
            self.ui.state.next_wake(),
            self.shots
                .next_wake()
                .filter(|_| self.ui.state.task_area().is_some()),
        ]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(minute);
        if let Some((at, token)) = self.timer.take() {
            // The minute is computed anew each time and comes out slightly different.
            if at > now && at <= next && next.duration_since(at) < Duration::from_millis(2) {
                self.timer = Some((at, token));
                return;
            }
            self.handle.remove(token);
        }
        let token = self
            .handle
            .insert_source(Timer::from_deadline(next), |_, (), app| {
                app.timer = None;
                TimeoutAction::Drop
            })
            .ok();
        self.timer = token.map(|token| (next, token));
    }

    fn run_effects(&mut self) {
        for effect in std::mem::take(&mut self.ui.state.effects) {
            match effect {
                Effect::Launch { app, action } => {
                    self.drop_touch();
                    let id = app.id.clone();
                    self.request_token(
                        id,
                        Request::Launch {
                            app,
                            action,
                            token: None,
                        },
                    );
                }
                Effect::Run(command) => {
                    let id = command.first().cloned().unwrap_or_default();
                    self.request_token(
                        id,
                        Request::Run {
                            command,
                            token: None,
                        },
                    );
                }
                Effect::Media(command) => _ = self.requests.send(Request::Media(command)),
                Effect::Like(track, like) => _ = self.requests.send(Request::Like(track, like)),
                Effect::Recents => _ = self.requests.send(Request::Recents),
                Effect::Dismiss(ids) => _ = self.requests.send(Request::Dismiss(ids)),
                Effect::Activate(window) => self.act_on_window(window, false),
                Effect::Close(window) => self.act_on_window(window, true),
                Effect::Level(stream, level) => {
                    if let Some(sound) = &self.sound {
                        sound.set(stream, level);
                    }
                }
                Effect::Look(app) => self.look(app, false),
                Effect::Kill(app) => self.look(app, true),
                Effect::TextInput(wanted) => {
                    self.composing.wanted = wanted;
                    // Asking again shows a keyboard that was closed.
                    if self.composing.enabled {
                        self.end_text_input();
                    }
                }
            }
        }
    }

    /// Finds the processes of an application, and ends them. It reads a lot of small files, so it does not hold up the
    /// drawing.
    fn look(&self, app: Arc<crate::apps::App>, kill: bool) {
        let apps = self.ui.state.all_apps().to_vec();
        let events = self.events.clone();
        std::thread::spawn(move || {
            if kill {
                crate::who::kill(&app, &apps);
            } else {
                let running = crate::who::running(&app, &apps);
                _ = events.send(services::Event::Running(app.id.clone(), running));
            }
        });
    }

    /// The new window may only take the focus with a token from the compositor.
    fn request_token(&self, app_id: String, request: Request) {
        let (Some(activation), Some(surfaces)) = (&self.activation, &self.surfaces) else {
            _ = self.requests.send(request);
            return;
        };
        let surface = if self.ui.state.sheet_is_open() {
            &surfaces.sheet
        } else {
            &surfaces.home
        };
        activation.request_token_with_data(
            &self.qh,
            Start {
                app_id,
                seat_and_serial: self.seat.clone().map(|seat| (seat, self.serial)),
                surface: surface.wl_surface().clone(),
                request: Mutex::new(Some(request)),
            },
        );
    }

    fn service_event(&mut self, event: services::Event) {
        use services::Event;
        self.touch_time();
        let state = &mut self.ui.state;
        match event {
            Event::Command(command) => state.command(command),
            Event::Card(id, answer) => _ = answer.send(state.open_card_of(&id)),
            Event::Running(id, running) => state.looked(&id, running),
            Event::Media(media) => state.set_media(media),
            Event::Notices(notices) => state.set_notices(notices),
            Event::Battery(battery) => state.battery = battery,
            Event::Mounted(path) => state.add_card(CardKind::Storage(path)),
            Event::Unmounted(path) => state.unmounted(&path),
        }
    }

    fn file_changed(&mut self, change: Change) {
        self.touch_time();
        match change {
            // Several files change at once, and icons often come after the desktop file.
            Change::Applications => {
                self.reload_at = Some(Instant::now() + Duration::from_millis(500))
            }
            Change::Settings => {
                self.ui.reload_settings();
                self.prepare_sheet = true;
            }
            Change::Downloaded(path) => self.ui.state.add_card(CardKind::Download(path)),
        }
    }

    /// Every event changes the state at once. Drawing waits for the next frame.
    fn touch_time(&mut self) {
        self.ui.state.now = Instant::now();
        self.ui.state.touched = self.ui.state.now;
        self.dirty = true;
    }

    /// The same for an event that carries its own time, in milliseconds since an unknown moment.
    fn touch_time_at(&mut self, time: u32, down: bool) {
        self.touch_time();
        let now = self.ui.state.now;
        match self.touch_clock {
            Some((start, at)) if !down => {
                let touched = at + Duration::from_millis(time.wrapping_sub(start).into());
                self.ui.state.touched = touched.min(now);
            }
            _ => self.touch_clock = Some((time, now)),
        }
    }

    fn host(&self, surface: &wl_surface::WlSurface) -> Option<Host> {
        if let Some(card) = &self.card
            && surface == card.veil.wl_surface()
        {
            return Some(Host::Card);
        }
        self.surfaces.as_ref()?.host(surface)
    }

    /// Ends every touch. For all cases in which something else gets the finger, or nobody sees this surface any more.
    fn drop_touch(&mut self) {
        self.finger_host.clear();
        self.ui.state.cancel();
        self.dirty = true;
    }

    fn sync_keyboard(&mut self) {
        let wanted = [Host::Home, Host::Sheet].map(|host| self.ui.state.wants_keys(host));
        let Some(surfaces) = &mut self.surfaces else {
            return;
        };
        for (host, wanted) in [Host::Home, Host::Sheet].into_iter().zip(wanted) {
            let surface = surfaces.get(host);
            if surface.is_configured() && surface.exclusive != wanted {
                surface.exclusive = wanted;
                surface.layer.set_keyboard_interactivity(if wanted {
                    KeyboardInteractivity::Exclusive
                } else {
                    KeyboardInteractivity::OnDemand
                });
                surface.layer.commit();
            }
        }
    }

    // Input method

    fn sync_text_input(&mut self) {
        let Some(input) = &self.text_input else {
            return;
        };
        let composing = &mut self.composing;
        let on = composing.wanted && composing.entered;
        if !on {
            if composing.enabled {
                self.end_text_input();
            }
            return;
        }
        let text = self.ui.state.typed_text();
        if composing.enabled && composing.sent == text {
            return;
        }
        if !composing.enabled {
            input.enable();
            input.set_content_type(ContentHint::None, ContentPurpose::Normal);
        }
        // The protocol allows 4000 bytes. Nobody types that much here.
        if text.len() < 2000 {
            let end = text.len() as i32;
            input.set_surrounding_text(text.to_owned(), end, end);
        }
        // The name of an application is edited after a tap on something else. The compositor opens the keyboard for a field
        // that answers a tap, unless it is told that the cursor is in another place.
        if !self.ui.state.renaming() {
            input.set_cursor_rectangle(100, 40, 1, 32);
        }
        input.commit();
        composing.enabled = true;
        text.clone_into(&mut composing.sent);
    }

    fn end_text_input(&mut self) {
        if let Some(input) = &self.text_input {
            input.disable();
            input.commit();
        }
        self.composing.enabled = false;
    }

    fn press_key(&mut self, event: &KeyEvent) {
        self.touch_time();
        let state = &mut self.ui.state;
        let key = match event.keysym {
            Keysym::Escape | Keysym::XF86_Back => Key::Escape,
            Keysym::Return | Keysym::KP_Enter => Key::Enter,
            Keysym::BackSpace => Key::Backspace,
            Keysym::Up => Key::Up,
            Keysym::Down => Key::Down,
            Keysym::Left => Key::Left,
            Keysym::Right => Key::Right,
            _ => {
                let shortcut = self.modifiers.ctrl || self.modifiers.alt || self.modifiers.logo;
                match event.utf8.as_deref() {
                    Some(text)
                        if !shortcut && !text.is_empty() && !text.chars().any(char::is_control) =>
                    {
                        Key::Text(text)
                    }
                    _ => return,
                }
            }
        };
        state.key(key);
    }
}

fn find_window(state: &ToplevelInfoState, window: u32) -> Option<ExtForeignToplevelHandleV1> {
    let mut all = state.toplevels().map(|info| &info.foreign_toplevel);
    all.find(|handle| handle.id().protocol_id() == window)
        .cloned()
}

/// Something to start once the compositor has issued a token for it.
struct Start {
    app_id: String,
    seat_and_serial: Option<(wl_seat::WlSeat, u32)>,
    surface: wl_surface::WlSurface,
    request: Mutex<Option<Request>>,
}

impl RequestDataExt for Start {
    fn app_id(&self) -> Option<&str> {
        Some(&self.app_id)
    }

    fn seat_and_serial(&self) -> Option<(&wl_seat::WlSeat, u32)> {
        self.seat_and_serial
            .as_ref()
            .map(|(seat, serial)| (seat, *serial))
    }

    fn surface(&self) -> Option<&wl_surface::WlSurface> {
        Some(&self.surface)
    }
}

impl ActivationHandler for App {
    type RequestData = Start;

    fn new_token(&mut self, new: String, data: &Start) {
        let Some(mut request) = data.request.lock().unwrap().take() else {
            return;
        };
        if let Request::Launch { token, .. } | Request::Run { token, .. } = &mut request {
            *token = Some(new);
        }
        _ = self.requests.send(request);
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        factor: i32,
    ) {
        if self.fractional.is_none() || self.viewporter.is_none() {
            self.set_scale(factor as f32);
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.waiting = None;
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
        if self.host(surface).is_some() {
            self.drop_touch();
        }
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        // The screen went away. Start over on another one, or when it is back.
        self.surfaces = None;
        self.card = None;
        self.drop_touch();
        self.ui.state.go_home(true);
        if self.outputs.outputs().next().is_some() {
            self.create_surfaces();
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        if self.card_configured(layer, configure.new_size) {
            self.dirty = true;
        } else if let Some(host) = self.host(layer.wl_surface()) {
            self.touch_time();
            self.configured(host, configure.new_size);
        }
    }
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.create_surfaces();
    }

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if self.seat.is_none() {
            self.text_input = self
                .text_inputs
                .as_ref()
                .map(|manager| manager.get_text_input(&seat, qh, ()));
            self.seat = Some(seat.clone());
        }
        match capability {
            Capability::Keyboard if self.keyboard.is_none() => {
                let repeat = Box::new(
                    |app: &mut Self, _: &wl_keyboard::WlKeyboard, event: KeyEvent| {
                        app.press_key(&event);
                    },
                );
                self.keyboard = self
                    .seats
                    .get_keyboard_with_repeat(qh, &seat, None, self.handle.clone(), repeat)
                    .inspect_err(|err| tracing::warn!("no keyboard: {err}"))
                    .ok();
            }
            Capability::Pointer if self.pointer.is_none() => {
                let cursor = self.compositor.create_surface(qh);
                self.pointer = self
                    .seats
                    .get_pointer_with_theme(
                        qh,
                        &seat,
                        self.shm.wl_shm(),
                        cursor,
                        ThemeSpec::default(),
                    )
                    .inspect_err(|err| tracing::warn!("no mouse: {err}"))
                    .ok();
            }
            Capability::Touch if self.touch.is_none() => {
                self.touch = self
                    .seats
                    .get_touch(qh, &seat)
                    .inspect_err(|err| tracing::warn!("no touchscreen: {err}"))
                    .ok();
            }
            _ => {}
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        match capability {
            Capability::Keyboard => {
                if let Some(keyboard) = self.keyboard.take() {
                    keyboard.release();
                }
            }
            Capability::Pointer => self.pointer = None,
            Capability::Touch => {
                if let Some(touch) = self.touch.take() {
                    touch.release();
                }
                self.drop_touch();
            }
            _ => {}
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl TouchHandler for App {
    fn down(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_touch::WlTouch,
        serial: u32,
        time: u32,
        surface: wl_surface::WlSurface,
        id: i32,
        (x, y): (f64, f64),
    ) {
        self.serial = serial;
        if let Some(host) = self.host(&surface) {
            self.touch_time_at(time, true);
            // Only the last finger counts. Those before it may be gone without a word.
            self.finger_host.clear();
            self.finger_host.push((id, host));
            self.ui.state.mouse_left();
            self.ui.state.down(host, Some(id), x as f32, y as f32);
        }
    }

    fn up(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_touch::WlTouch,
        serial: u32,
        time: u32,
        id: i32,
    ) {
        self.serial = serial;
        self.touch_time_at(time, false);
        self.finger_host.retain(|(finger, _)| *finger != id);
        self.ui.state.up(Some(id));
    }

    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_touch::WlTouch,
        time: u32,
        id: i32,
        (x, y): (f64, f64),
    ) {
        if let Some((_, host)) = self.finger_host.iter().find(|(finger, _)| *finger == id) {
            let host = *host;
            self.touch_time_at(time, false);
            self.ui.state.moved(host, Some(id), x as f32, y as f32);
        }
    }

    fn shape(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_touch::WlTouch,
        _: i32,
        _: f64,
        _: f64,
    ) {
    }

    fn orientation(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_touch::WlTouch,
        _: i32,
        _: f64,
    ) {
    }

    fn cancel(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_touch::WlTouch) {
        self.touch_time();
        self.finger_host.clear();
        self.ui.state.cancel();
    }
}

impl PointerHandler for App {
    fn pointer_frame(
        &mut self,
        connection: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            let Some(host) = self.host(&event.surface) else {
                continue;
            };
            let (x, y) = (event.position.0 as f32, event.position.1 as f32);
            let hover = self.ui.state.hover.clone();
            let idle = self.ui.state.press.is_none();
            self.ui.state.now = Instant::now();
            self.ui.state.touched = self.ui.state.now;
            match event.kind {
                PointerEventKind::Enter { .. } => {
                    if let Some(pointer) = &self.pointer {
                        _ = pointer.set_cursor(connection, CursorIcon::Default);
                    }
                }
                PointerEventKind::Leave { .. } => self.ui.state.mouse_left(),
                PointerEventKind::Motion { .. } => self.ui.state.moved(host, None, x, y),
                PointerEventKind::Press { button, serial, .. } => {
                    self.serial = serial;
                    match button {
                        BUTTON_LEFT => self.ui.state.down(host, None, x, y),
                        BUTTON_RIGHT => self.ui.state.right_click(host, x, y),
                        _ => {}
                    }
                }
                PointerEventKind::Release { button, serial, .. } => {
                    self.serial = serial;
                    if button == BUTTON_LEFT {
                        self.ui.state.up(None);
                    }
                }
                PointerEventKind::Axis { vertical, .. } => {
                    let notches = vertical.value120 as f32 / 120.0;
                    let delta = if notches == 0.0 {
                        vertical.absolute as f32
                    } else {
                        notches * 96.0
                    };
                    if delta != 0.0 {
                        self.ui.state.wheel(host, x, y, delta);
                    }
                }
            }
            // Moving the mouse over empty space changes nothing.
            let only_moved = matches!(event.kind, PointerEventKind::Motion { .. }) && idle;
            self.dirty |= !only_moved || hover != self.ui.state.hover;
        }
    }
}

impl KeyboardHandler for App {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        self.serial = serial;
        self.press_key(&event);
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.press_key(&event);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
        self.modifiers = modifiers;
    }
}

impl ToplevelInfoHandler for App {
    fn toplevel_info_state(&mut self) -> &mut ToplevelInfoState {
        self.toplevels
            .as_mut()
            .expect("events without the protocol")
    }

    fn new_toplevel(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        handle: &ExtForeignToplevelHandleV1,
    ) {
        self.touch_time();
        // It covers this surface.
        self.drop_touch();
        self.ui.state.window_opened();
        self.window_changed(handle);
    }

    fn update_toplevel(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        handle: &ExtForeignToplevelHandleV1,
    ) {
        self.window_changed(handle);
    }

    fn toplevel_closed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        handle: &ExtForeignToplevelHandleV1,
    ) {
        let id = handle.id().protocol_id();
        self.touch_time();
        self.shots.forget(id);
        self.ui.state.tasks.closed(id, self.ui.state.now);
    }
}

impl ToplevelManagerHandler for App {
    fn toplevel_manager_state(&mut self) -> &mut ToplevelManagerState {
        self.manager.as_mut().expect("events without the protocol")
    }

    fn capabilities(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: Vec<WEnum<ZcosmicToplelevelManagementCapabilitiesV1>>,
    ) {
    }
}

impl ScreencopyHandler for App {
    fn screencopy_state(&mut self) -> &mut ScreencopyState {
        self.shots.state()
    }

    fn init_done(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        session: &CaptureSession,
        formats: &Formats,
    ) {
        self.shots.sized(session, formats, &self.shm, qh);
    }

    fn stopped(&mut self, _: &Connection, _: &QueueHandle<Self>, session: &CaptureSession) {
        self.shots.stopped(session);
    }

    fn ready(&mut self, _: &Connection, _: &QueueHandle<Self>, frame: &CaptureFrame, _: Frame) {
        let scale = self.ui.res.scale;
        let Some(area) = self.ui.state.task_area() else {
            return;
        };
        let size = |aspect: f32| {
            let px = |length: f32| (length * scale).round() as u32;
            (px(Tasks::width(aspect, area.height)), px(area.height))
        };
        if let Some((window, picture)) = self.shots.ready(frame, size, tasks::RADIUS * scale) {
            self.touch_time();
            self.ui.state.tasks.set_picture(window, picture);
        }
    }

    fn failed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        frame: &CaptureFrame,
        reason: WEnum<FailureReason>,
    ) {
        tracing::debug!("no picture of a window: {reason:?}");
        self.shots.failed(frame, Instant::now());
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }

    registry_handlers![OutputState, SeatState];
}

impl Dispatch<WpFractionalScaleV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &WpFractionalScaleV1,
        event: FractionalScaleEvent,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let FractionalScaleEvent::PreferredScale { scale } = event {
            app.set_scale(scale as f32 / 120.0);
        }
    }
}

impl Dispatch<ZwpTextInputV3, ()> for App {
    fn event(
        app: &mut Self,
        _: &ZwpTextInputV3,
        event: TextInputEvent,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let composing = &mut app.composing;
        match event {
            TextInputEvent::Enter { surface } => {
                composing.entered = app
                    .surfaces
                    .as_ref()
                    .is_some_and(|surfaces| surfaces.host(&surface).is_some());
                composing.enabled = false;
            }
            TextInputEvent::Leave { .. } => {
                // The compositor has disabled it already, but wants to hear it.
                app.end_text_input();
                app.composing.entered = false;
            }
            TextInputEvent::PreeditString { text, .. } => {
                composing.preedit = text.unwrap_or_default()
            }
            TextInputEvent::CommitString { text } => composing.commit = text.unwrap_or_default(),
            TextInputEvent::DeleteSurroundingText { before_length, .. } => {
                composing.delete_before = before_length as usize;
            }
            TextInputEvent::Done { .. } => {
                let commit = std::mem::take(&mut composing.commit);
                let preedit = std::mem::take(&mut composing.preedit);
                let delete = std::mem::take(&mut composing.delete_before);
                if composing.wanted {
                    app.touch_time();
                    app.ui.state.compose(delete, &commit, preedit);
                }
            }
            _ => {}
        }
    }
}

delegate_noop!(App: ignore WpViewport);
delegate_noop!(App: ignore WpViewporter);
delegate_noop!(App: ignore WpFractionalScaleManagerV1);
delegate_noop!(App: ignore ZwpTextInputManagerV3);
delegate_activation!(App, Start);
delegate_compositor!(App);
delegate_keyboard!(App);
delegate_layer!(App);
delegate_output!(App);
delegate_pointer!(App);
delegate_registry!(App);
delegate_seat!(App);
delegate_shm!(App);
delegate_touch!(App);
cosmic_client_toolkit::delegate_toplevel_info!(App);
cosmic_client_toolkit::delegate_toplevel_manager!(App);
cosmic_client_toolkit::delegate_screencopy!(App);

#[cfg(test)]
mod bars {
    use super::{TOP_BAR, top_bar};

    #[test]
    fn the_dock_does_not_count_as_top_bar() {
        assert_eq!(top_bar(34, TOP_BAR), 34);
        assert_eq!(top_bar(108, 34), 34);
        assert_eq!(top_bar(108, TOP_BAR), TOP_BAR);
        assert_eq!(top_bar(0, 34), 34);
    }
}
