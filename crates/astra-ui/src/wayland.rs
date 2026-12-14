use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fd::{AsFd, OwnedFd},
    fs::{OFlags, fcntl_getfl, fcntl_setfl, inotify},
    io::Errno,
};
use std::{
    io::{Read, Write},
    mem::MaybeUninit,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    data_device_manager::{
        DataDeviceManagerState, WritePipe,
        data_device::{DataDevice, DataDeviceHandler},
        data_offer::{DataOfferHandler, DragOffer},
        data_source::{CopyPasteSource, DataSourceHandler},
    },
    delegate_compositor, delegate_data_device, delegate_keyboard, delegate_layer, delegate_output,
    delegate_pointer, delegate_registry, delegate_seat, delegate_session_lock, delegate_shm,
    delegate_xdg_shell, delegate_xdg_window,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            EventLoop, Interest, LoopHandle, Mode, PostAction,
            channel::{self, Channel, Sender},
            generic::Generic,
            timer::{TimeoutAction, Timer},
        },
        calloop_wayland_source::WaylandSource,
        protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::{
            Shape as WpCursorShape, WpCursorShapeDeviceV1,
        },
        protocols::xdg::shell::client::xdg_toplevel::ResizeEdge,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::KeyboardHandler,
        pointer::{
            PointerEvent, PointerEventKind, PointerHandler, cursor_shape::CursorShapeManager,
        },
    },
    session_lock::{
        SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface,
        SessionLockSurfaceConfigure,
    },
    shell::{
        WaylandSurface,
        wlr_layer::{LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
        xdg::{
            XdgShell,
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{
        Shm, ShmHandler,
        slot::{Buffer, SlotPool},
    },
};
use wayland_client::{
    Connection, QueueHandle,
    globals::registry_queue_init,
    protocol::{
        wl_data_device::WlDataDevice, wl_data_device_manager::DndAction,
        wl_data_source::WlDataSource, wl_keyboard::WlKeyboard, wl_output::WlOutput,
        wl_pointer::WlPointer, wl_seat::WlSeat, wl_shm::Format, wl_surface::WlSurface,
    },
};

pub use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::{
    Action, App, Appearance, Canvas, CursorShape, Error, Event, KeyEvent, Modifiers, Pointer, Rect,
    canvas::{Fonts, RenderScratch},
};

const MIME: [&str; 2] = ["text/plain;charset=utf-8", "text/plain"];
const CLIPBOARD_LIMIT: usize = 1024 * 1024;
const TRANSFER_TIMEOUT: Timespec = Timespec {
    tv_sec: 2,
    tv_nsec: 0,
};
const APPEARANCE_POLL_MS: u64 = 350;

pub struct WindowOptions<'a> {
    pub title: &'a str,
    pub app_id: &'a str,
    pub size: (i32, i32),
    pub minimum: (u32, u32),
    pub fullscreen: bool,
}

pub struct LayerOptions<'a> {
    pub namespace: &'a str,
    pub layer: Layer,
    pub anchor: Anchor,
    pub size: (u32, u32),
    pub exclusive_zone: i32,
    pub margin: (i32, i32, i32, i32), // top, right, bottom, left
    pub keyboard: KeyboardInteractivity,
    pub transparent: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerPlacement {
    pub anchor: Anchor,
    pub size: (u32, u32),
    pub exclusive_zone: i32,
    pub margin: (i32, i32, i32, i32), // top, right, bottom, left
}

enum HostSurface {
    Window {
        window: Window,
        transparent: bool,
        maximized: bool,
        fullscreen: bool,
        restored_size: (i32, i32),
    },
    Layer {
        surface: LayerSurface,
        transparent: bool,
        placement: LayerPlacement,
    },
    Lock {
        lock: SessionLock,
        surfaces: Vec<(WlOutput, SessionLockSurface)>,
        primary: Option<SessionLockSurface>,
        secondary_buffers: Vec<(WlSurface, Buffer)>,
    },
}

impl HostSurface {
    fn primary_wl_surface(&self) -> Option<&WlSurface> {
        match self {
            Self::Window { window, .. } => Some(window.wl_surface()),
            Self::Layer { surface, .. } => Some(surface.wl_surface()),
            Self::Lock { primary, .. } => primary.as_ref().map(|s| s.wl_surface()),
        }
    }

    fn matches_surface(&self, target: &WlSurface) -> bool {
        match self {
            Self::Window { window, .. } => window.wl_surface() == target,
            Self::Layer { surface, .. } => surface.wl_surface() == target,
            Self::Lock { surfaces, .. } => surfaces.iter().any(|(_, s)| s.wl_surface() == target),
        }
    }

    fn is_transparent(&self) -> bool {
        matches!(
            self,
            Self::Window {
                transparent: true,
                ..
            } | Self::Layer {
                transparent: true,
                ..
            }
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
}

struct AppearanceWatcher {
    user_path: Option<PathBuf>,
    user_stamp: Option<FileStamp>,
    sys_stamp: Option<FileStamp>,
    last: Appearance,
}

impl AppearanceWatcher {
    fn new() -> Self {
        let user_path = Appearance::user_path();
        Self {
            user_stamp: user_path.as_deref().and_then(file_stamp),
            sys_stamp: file_stamp(Path::new("/etc/astraos/appearance.toml")),
            user_path,
            last: Appearance::current(),
        }
    }

    fn poll(&mut self) -> Option<Appearance> {
        let user_stamp = self.user_path.as_deref().and_then(file_stamp);
        let sys_stamp = file_stamp(Path::new("/etc/astraos/appearance.toml"));
        if user_stamp == self.user_stamp && sys_stamp == self.sys_stamp {
            return None;
        }
        self.user_stamp = user_stamp;
        self.sys_stamp = sys_stamp;
        let current = Appearance::current();
        if current != self.last {
            self.last = current;
            Some(current)
        } else {
            None
        }
    }
}

fn arm_appearance_watches(fd: impl AsFd, user_path: Option<&Path>) -> bool {
    let flags = inotify::WatchFlags::ONLYDIR
        | inotify::WatchFlags::CLOSE_WRITE
        | inotify::WatchFlags::CREATE
        | inotify::WatchFlags::DELETE
        | inotify::WatchFlags::MOVED_TO
        | inotify::WatchFlags::MOVED_FROM
        | inotify::WatchFlags::DELETE_SELF
        | inotify::WatchFlags::MOVE_SELF;
    let mut armed = false;
    for path in [user_path, Some(Path::new("/etc/astraos/appearance.toml"))]
        .into_iter()
        .flatten()
    {
        if let Some(parent) = path.parent() {
            for ancestor in parent.ancestors() {
                if inotify::add_watch(&fd, ancestor, flags).is_ok() {
                    armed = true;
                    break;
                }
            }
        }
    }
    armed
}

fn init_appearance_inotify(user_path: Option<&Path>) -> Option<OwnedFd> {
    let fd = inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK).ok()?;
    if arm_appearance_watches(&fd, user_path) {
        Some(fd)
    } else {
        None
    }
}

fn drain_inotify_fd(fd: impl AsFd) {
    let mut buf = [MaybeUninit::<u8>::uninit(); 4096];
    loop {
        match rustix::io::read(&fd, &mut buf) {
            Ok((read, _)) if !read.is_empty() => continue,
            Ok(_) => break,
            Err(Errno::INTR) => continue,
            Err(_) => break,
        }
    }
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(FileStamp {
        modified: meta.modified().ok(),
        len: meta.len(),
    })
}

pub fn run<A: App + 'static>(
    options: WindowOptions<'_>,
    app: A,
    messages: Channel<A::Message>,
) -> Result<(), Error> {
    let conn = Connection::connect_to_env()?;
    let (globals, queue) = registry_queue_init::<Host<A>>(&conn)?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh)?;
    let shell = XdgShell::bind(&globals, &qh)?;
    let shm = Shm::bind(&globals, &qh)?;
    let window = shell.create_window(
        compositor.create_surface(&qh),
        WindowDecorations::ClientOnly,
        &qh,
    );
    window.set_title(options.title);
    window.set_app_id(options.app_id);
    window.set_min_size(Some(options.minimum));
    if options.fullscreen {
        window.set_fullscreen(None);
    }
    window.commit();

    run_host(
        conn,
        globals,
        queue,
        compositor,
        shm,
        HostSurface::Window {
            window,
            transparent: !options.fullscreen,
            maximized: false,
            fullscreen: options.fullscreen,
            restored_size: options.size,
        },
        options.size,
        app,
        messages,
    )
}

pub fn run_layer<A: App + 'static>(
    options: LayerOptions<'_>,
    app: A,
    messages: Channel<A::Message>,
) -> Result<(), Error> {
    let conn = Connection::connect_to_env()?;
    let (globals, queue) = registry_queue_init::<Host<A>>(&conn)?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh)?;
    let layer_shell = LayerShell::bind(&globals, &qh)?;
    let shm = Shm::bind(&globals, &qh)?;
    let surface = layer_shell.create_layer_surface(
        &qh,
        compositor.create_surface(&qh),
        options.layer,
        Some(options.namespace),
        None,
    );
    surface.set_anchor(options.anchor);
    surface.set_size(options.size.0, options.size.1);
    surface.set_exclusive_zone(options.exclusive_zone);
    surface.set_margin(
        options.margin.0,
        options.margin.1,
        options.margin.2,
        options.margin.3,
    );
    surface.set_keyboard_interactivity(options.keyboard);
    surface.commit();

    run_host(
        conn,
        globals,
        queue,
        compositor,
        shm,
        HostSurface::Layer {
            surface,
            transparent: options.transparent,
            placement: LayerPlacement {
                anchor: options.anchor,
                size: options.size,
                exclusive_zone: options.exclusive_zone,
                margin: options.margin,
            },
        },
        (
            options.size.0.clamp(1, 4096) as i32,
            options.size.1.clamp(1, 4096) as i32,
        ),
        app,
        messages,
    )
}

pub fn run_lock<A: App + 'static>(app: A, messages: Channel<A::Message>) -> Result<(), Error> {
    let conn = Connection::connect_to_env()?;
    let (globals, queue) = registry_queue_init::<Host<A>>(&conn)?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh)?;
    let shm = Shm::bind(&globals, &qh)?;
    let lock_state = SessionLockState::new(&globals, &qh);
    let lock = lock_state.lock(&qh)?;

    run_host(
        conn,
        globals,
        queue,
        compositor,
        shm,
        HostSurface::Lock {
            lock,
            surfaces: Vec::new(),
            primary: None,
            secondary_buffers: Vec::new(),
        },
        (1280, 800),
        app,
        messages,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_host<A: App + 'static>(
    conn: Connection,
    globals: wayland_client::globals::GlobalList,
    queue: wayland_client::EventQueue<Host<A>>,
    compositor: CompositorState,
    shm: Shm,
    surface: HostSurface,
    initial_size: (i32, i32),
    app: A,
    messages: Channel<A::Message>,
) -> Result<(), Error> {
    let qh = queue.handle();
    let mut events = EventLoop::try_new()?;
    let handle = events.handle();
    let conn_flush = conn.clone();
    WaylandSource::new(conn, queue)
        .insert(handle.clone())
        .map_err(|error| error.error)?;
    handle
        .insert_source(messages, |event, _, host: &mut Host<A>| {
            if let channel::Event::Msg(message) = event {
                let action = host.app.event(Event::Message(message));
                host.action(action, None, 0);
            }
        })
        .map_err(|error| error.error)?;
    let (paste, clipboard) = channel::channel::<String>();
    handle
        .insert_source(clipboard, |event, _, host: &mut Host<A>| {
            if let channel::Event::Msg(text) = event {
                host.request_in_flight = false;
                if !text.is_empty() {
                    let action = host.app.event(Event::Paste(text));
                    host.action(action, None, 0);
                }
            }
        })
        .map_err(|error| error.error)?;
    let appearance_watcher = AppearanceWatcher::new();
    if let Some(inotify_fd) = init_appearance_inotify(appearance_watcher.user_path.as_deref()) {
        handle
            .insert_source(
                Generic::new(inotify_fd, Interest::READ, Mode::Level),
                |_, fd, host: &mut Host<A>| {
                    drain_inotify_fd(&**fd);
                    let _ =
                        arm_appearance_watches(&**fd, host.appearance_watcher.user_path.as_deref());
                    if let Some(next) = host.appearance_watcher.poll() {
                        let action = host.app.event(Event::AppearanceChanged(next));
                        host.action(action, None, 0);
                    }
                    Ok(PostAction::Continue)
                },
            )
            .map_err(|error| error.error)?;
    } else {
        handle
            .insert_source(
                Timer::from_duration(Duration::from_millis(APPEARANCE_POLL_MS)),
                |_, _, host: &mut Host<A>| {
                    if let Some(next) = host.appearance_watcher.poll() {
                        let action = host.app.event(Event::AppearanceChanged(next));
                        host.action(action, None, 0);
                    }
                    TimeoutAction::ToDuration(Duration::from_millis(APPEARANCE_POLL_MS))
                },
            )
            .map_err(|error| error.error)?;
    }

    let mut host = Host {
        app,
        qh: qh.clone(),
        compositor,
        surface,
        pool: SlotPool::new(4, &shm)?,
        shm,
        outputs: OutputState::new(&globals, &qh),
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        keyboard: None,
        pointer: None,
        cursor_shape_manager: CursorShapeManager::bind(&globals, &qh).ok(),
        cursor_shape_device: None,
        pointer_enter_serial: None,
        pointer_pos: None,
        last_cursor: None,
        modifiers: Modifiers::default(),
        loop_handle: handle,
        fonts: Fonts::load()?,
        scratch: RenderScratch::default(),
        buffers: Vec::new(),
        size: initial_size,
        scale: 1,
        configured: false,
        pending: false,
        animating: false,
        last_frame: None,
        dirty: true,
        closed: false,
        paste,
        clipboard_manager: DataDeviceManagerState::bind(&globals, &qh).ok(),
        data_device: None,
        selection: None,
        request_in_flight: false,
        appearance_watcher,
        input_region: None,
    };
    while !host.closed {
        host.draw()?;
        events.dispatch(None, &mut host)?;
    }
    if let HostSurface::Lock { lock, .. } = &host.surface {
        lock.unlock();
        let _ = conn_flush.flush();
    }
    Ok(())
}

struct Host<A: App + 'static> {
    app: A,
    qh: QueueHandle<Self>,
    compositor: CompositorState,
    surface: HostSurface,
    pool: SlotPool,
    shm: Shm,
    outputs: OutputState,
    registry: RegistryState,
    seats: SeatState,
    keyboard: Option<WlKeyboard>,
    pointer: Option<WlPointer>,
    cursor_shape_manager: Option<CursorShapeManager>,
    cursor_shape_device: Option<WpCursorShapeDeviceV1>,
    pointer_enter_serial: Option<u32>,
    pointer_pos: Option<(f64, f64)>,
    last_cursor: Option<CursorShape>,
    modifiers: Modifiers,
    loop_handle: LoopHandle<'static, Self>,
    fonts: Fonts,
    scratch: RenderScratch,
    buffers: Vec<Buffer>,
    size: (i32, i32),
    scale: i32,
    configured: bool,
    pending: bool,
    animating: bool,
    last_frame: Option<std::time::Instant>,
    dirty: bool,
    closed: bool,
    clipboard_manager: Option<DataDeviceManagerState>,
    data_device: Option<DataDevice>,
    selection: Option<(CopyPasteSource, String)>,
    paste: Sender<String>,
    request_in_flight: bool,
    appearance_watcher: AppearanceWatcher,
    input_region: Option<Rect>,
}

impl<A: App + 'static> Host<A> {
    fn active_resize_edge(&self) -> Option<ResizeEdge> {
        let HostSurface::Window {
            maximized: false,
            fullscreen: false,
            ..
        } = &self.surface
        else {
            return None;
        };
        let (x, y) = self.pointer_pos?;
        window_resize_edge(self.size, x, y)
    }

    fn sync_cursor_shape(&mut self) {
        let Some(enter_serial) = self.pointer_enter_serial else {
            return;
        };
        let Some(device) = &self.cursor_shape_device else {
            return;
        };
        let desired = self
            .active_resize_edge()
            .map_or_else(|| self.app.cursor(), resize_edge_cursor);
        if self.last_cursor != Some(desired) {
            device.set_shape(enter_serial, to_wp_cursor_shape(desired));
            self.last_cursor = Some(desired);
        }
    }

    fn action(&mut self, action: Action, seat: Option<&WlSeat>, serial: u32) {
        match action {
            Action::Redraw => self.dirty = true,
            Action::Animate => {
                self.animating = true;
                self.dirty = true;
                if self.last_frame.is_none() {
                    self.last_frame = Some(std::time::Instant::now());
                }
            }
            Action::Ignore => {}
            Action::Close => self.closed = true,
            Action::Minimize => {
                if let HostSurface::Window { window, .. } = &self.surface {
                    window.set_minimized();
                }
            }
            Action::ToggleMaximize => {
                if let HostSurface::Window {
                    window, maximized, ..
                } = &mut self.surface
                {
                    if *maximized {
                        window.unset_maximized();
                        *maximized = false;
                    } else {
                        window.set_maximized();
                        *maximized = true;
                    }
                    self.dirty = true;
                }
            }
            Action::Move => {
                if let (HostSurface::Window { window, .. }, Some(seat)) = (&self.surface, seat) {
                    window.move_(seat, serial);
                }
            }
            Action::Copy(text) if serial != 0 && text.len() <= CLIPBOARD_LIMIT => {
                self.dirty = true;
                if let (Some(manager), Some(device)) = (&self.clipboard_manager, &self.data_device)
                {
                    let source = manager.create_copy_paste_source(&self.qh, MIME);
                    source.set_selection(device, serial);
                    self.selection = Some((source, text));
                }
            }
            Action::Paste if !self.request_in_flight => {
                self.dirty = true;
                let pipe = self
                    .data_device
                    .as_ref()
                    .and_then(|device| device.data().selection_offer())
                    .and_then(|offer| {
                        let mime = offer.with_mime_types(|types| {
                            MIME.iter()
                                .find(|mime| types.iter().any(|kind| kind == **mime))
                                .copied()
                        })?;
                        offer.receive(mime.to_owned()).ok()
                    });
                if let Some(pipe) = pipe {
                    let sender = self.paste.clone();
                    self.request_in_flight = true;
                    std::thread::spawn(move || {
                        let pipe = std::fs::File::from(std::os::fd::OwnedFd::from(pipe));
                        let _ = sender.send(read_clipboard(pipe).unwrap_or_default());
                    });
                }
            }
            Action::Copy(_) | Action::Paste => self.dirty = true,
        }
    }

    fn key(&mut self, event: KeyEvent, serial: u32) {
        let action = self.app.event(Event::Key(event, self.modifiers));
        self.action(action, None, serial);
    }

    fn ensure_lock_surfaces(&mut self, qh: &QueueHandle<Self>) {
        if let HostSurface::Lock {
            lock,
            surfaces,
            primary,
            ..
        } = &mut self.surface
        {
            for output in self.outputs.outputs() {
                if surfaces.iter().any(|(existing, _)| existing == &output) {
                    continue;
                }
                let wl_surface = self.compositor.create_surface(qh);
                let lock_surface = lock.create_lock_surface(wl_surface, &output, qh);
                if primary.is_none() {
                    *primary = Some(lock_surface.clone());
                }
                surfaces.push((output, lock_surface));
            }
        }
    }

    fn draw(&mut self) -> Result<(), Error> {
        if !self.configured || self.pending || !self.dirty || self.closed {
            return Ok(());
        }
        let Some(wl_surface) = self.surface.primary_wl_surface().cloned() else {
            return Ok(());
        };
        if let HostSurface::Layer {
            surface, placement, ..
        } = &mut self.surface
            && let Some(next) = self.app.layer_placement()
            && next != *placement
        {
            let size_changed = next.size != placement.size;
            if next.anchor != placement.anchor {
                surface.set_anchor(next.anchor);
            }
            if next.margin != placement.margin {
                surface.set_margin(next.margin.0, next.margin.1, next.margin.2, next.margin.3);
            }
            if next.exclusive_zone != placement.exclusive_zone {
                surface.set_exclusive_zone(next.exclusive_zone);
            }
            if size_changed {
                surface.set_size(next.size.0, next.size.1);
                *placement = next;
                wl_surface.commit();
                self.dirty = false;
                return Ok(());
            }
            *placement = next;
        }
        let (width, height) = (
            (self.size.0 * self.scale).max(1),
            (self.size.1 * self.scale).max(1),
        );
        let format = if self.surface.is_transparent() {
            Format::Argb8888
        } else {
            Format::Xrgb8888
        };
        let index = self
            .buffers
            .iter()
            .position(|buffer| self.pool.canvas(buffer).is_some());
        let buffer = if let Some(index) = index {
            &self.buffers[index]
        } else {
            let (buffer, _) = self.pool.create_buffer(width, height, width * 4, format)?;
            self.buffers.push(buffer);
            self.buffers.last().expect("new buffer")
        };
        let pixels = self.pool.canvas(buffer).ok_or("Wayland buffer is busy")?;
        let mut canvas = Canvas::new(
            pixels,
            &mut self.fonts,
            &mut self.scratch,
            width,
            height,
            self.scale,
        );
        if self.surface.is_transparent() {
            canvas.clear_transparent();
        }
        self.app.draw(&mut canvas);
        if !self.animating && self.app.wants_animation() {
            self.animating = true;
        }

        let region = self.app.input_region();
        if self.input_region != region {
            if let Some(Rect(x, y, w, h)) = region {
                let input = Region::new(&self.compositor)?;
                if w > 0 && h > 0 {
                    input.add(x, y, w, h);
                }
                wl_surface.set_input_region(Some(input.wl_region()));
            } else {
                wl_surface.set_input_region(None);
            }
            self.input_region = region;
        }
        if let HostSurface::Layer {
            surface, placement, ..
        } = &mut self.surface
            && self.app.layer_placement().is_none()
            && let Some(zone) = self.app.layer_exclusive_zone()
            && zone != placement.exclusive_zone
        {
            surface.set_exclusive_zone(zone);
            placement.exclusive_zone = zone;
        }
        wl_surface.set_buffer_scale(self.scale);
        wl_surface.damage_buffer(0, 0, width, height);
        wl_surface.frame(&self.qh, wl_surface.clone());
        buffer.attach_to(&wl_surface)?;
        wl_surface.commit();
        self.pending = true;
        self.dirty = false;
        Ok(())
    }
}

impl<A: App + 'static> CompositorHandler for Host<A> {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        scale: i32,
    ) {
        if self.surface.primary_wl_surface() != Some(surface) {
            return;
        }
        let scale = scale.clamp(1, 4);
        if self.scale != scale {
            self.scale = scale;
            self.buffers.clear();
            self.dirty = true;
        }
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: wayland_client::protocol::wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: u32) {
        self.pending = false;
        if self.animating {
            let now = std::time::Instant::now();
            let dt = self
                .last_frame
                .map(|prev| now.saturating_duration_since(prev).as_secs_f32())
                .unwrap_or(1.0 / 60.0)
                .clamp(0.001, 0.05);
            self.last_frame = Some(now);
            let action = self.app.event(Event::Tick(dt));
            match action {
                Action::Animate => {
                    self.animating = true;
                    self.dirty = true;
                }
                other => {
                    self.animating = false;
                    self.last_frame = None;
                    self.action(other, None, 0);
                }
            }
        } else {
            self.last_frame = None;
        }
    }
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
}

impl<A: App + 'static> OutputHandler for Host<A> {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: WlOutput) {
        self.ensure_lock_surfaces(qh);
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) {
        if let HostSurface::Lock { surfaces, .. } = &mut self.surface {
            surfaces.retain(|(existing, _)| existing != &output);
        }
    }
}

impl<A: App + 'static> WindowHandler for Host<A> {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.closed = true;
    }
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &Window,
        size: WindowConfigure,
        _: u32,
    ) {
        let now_maximized = size.is_maximized();
        let now_fullscreen = size.is_fullscreen();
        let (was_maximized, restored) = match &self.surface {
            HostSurface::Window {
                maximized,
                restored_size,
                ..
            } => (*maximized, *restored_size),
            _ => (false, self.size),
        };
        let (width, height) = size.new_size;
        let fallback = if width.is_none()
            && height.is_none()
            && was_maximized
            && !now_maximized
            && !now_fullscreen
        {
            restored
        } else {
            self.size
        };
        let new_size = (
            width.map_or(fallback.0, |value| value.get().min(4096) as i32),
            height.map_or(fallback.1, |value| value.get().min(4096) as i32),
        );
        if let HostSurface::Window {
            maximized,
            fullscreen,
            restored_size,
            ..
        } = &mut self.surface
        {
            *maximized = now_maximized;
            *fullscreen = now_fullscreen;
            if !now_maximized && !now_fullscreen {
                *restored_size = new_size;
            }
        }
        if !self.configured || new_size != self.size {
            self.size = new_size;
            self.buffers.clear();
            self.configured = true;
            let action = self.app.event(Event::Resize(new_size.0, new_size.1));
            self.action(action, None, 0);
        }
    }
}

impl<A: App + 'static> LayerShellHandler for Host<A> {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.closed = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let (w, h) = configure.new_size;
        let new_size = (
            if w > 0 {
                w.min(4096) as i32
            } else {
                self.size.0
            },
            if h > 0 {
                h.min(4096) as i32
            } else {
                self.size.1
            },
        );
        if !self.configured || new_size != self.size {
            self.size = new_size;
            self.buffers.clear();
            self.configured = true;
            let action = self.app.event(Event::Resize(new_size.0, new_size.1));
            self.action(action, None, 0);
        }
        self.dirty = true;
    }
}

impl<A: App + 'static> SessionLockHandler for Host<A> {
    fn locked(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: SessionLock) {
        self.ensure_lock_surfaces(qh);
    }

    fn finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        self.closed = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: SessionLockSurface,
        configure: SessionLockSurfaceConfigure,
        _: u32,
    ) {
        let (w, h) = configure.new_size;
        let new_size = (w.clamp(1, 4096) as i32, h.clamp(1, 4096) as i32);
        let is_primary = if let HostSurface::Lock { primary, .. } = &mut self.surface {
            if primary.is_none() {
                *primary = Some(surface.clone());
                true
            } else {
                primary
                    .as_ref()
                    .is_some_and(|p| p.wl_surface() == surface.wl_surface())
            }
        } else {
            false
        };
        if !is_primary {
            let wl = surface.wl_surface().clone();
            if let Ok((buffer, pixels)) =
                self.pool
                    .create_buffer(new_size.0, new_size.1, new_size.0 * 4, Format::Xrgb8888)
            {
                // Solid neutral dark backdrop for secondary locked outputs so they satisfy
                // ext-session-lock-v1 buffer-size protocol rules without clobbering primary.
                for px in pixels.as_chunks_mut::<4>().0 {
                    *px = [0x1c, 0x16, 0x14, 0xff];
                }
                wl.set_buffer_scale(1);
                wl.damage_buffer(0, 0, new_size.0, new_size.1);
                if buffer.attach_to(&wl).is_ok() {
                    wl.commit();
                    if let HostSurface::Lock {
                        secondary_buffers, ..
                    } = &mut self.surface
                    {
                        secondary_buffers.retain(|(s, _)| s != &wl);
                        secondary_buffers.push((wl, buffer));
                    }
                }
            }
            return;
        }
        if !self.configured || new_size != self.size {
            self.size = new_size;
            self.buffers.clear();
            self.configured = true;
            let action = self.app.event(Event::Resize(new_size.0, new_size.1));
            self.action(action, None, 0);
        }
        self.dirty = true;
    }
}

impl<A: App + 'static> SeatHandler for Host<A> {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: WlSeat,
        cap: Capability,
    ) {
        if cap == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self
                .seats
                .get_keyboard_with_repeat(
                    qh,
                    &seat,
                    None,
                    self.loop_handle.clone(),
                    Box::new(|host, _, event| host.key(event, 0)),
                )
                .ok();
            if let Some(manager) = &self.clipboard_manager {
                self.data_device = Some(manager.get_data_device(qh, &seat));
            }
        }
        if cap == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seats.get_pointer(qh, &seat).ok();
            if let (Some(pointer), Some(manager)) = (&self.pointer, &self.cursor_shape_manager) {
                self.cursor_shape_device = Some(manager.get_shape_device(pointer, qh));
            }
        }
    }
    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: WlSeat,
        cap: Capability,
    ) {
        if cap == Capability::Keyboard
            && let Some(keyboard) = self.keyboard.take()
        {
            keyboard.release();
            self.data_device = None;
        }
        if cap == Capability::Pointer
            && let Some(pointer) = self.pointer.take()
        {
            if let Some(device) = self.cursor_shape_device.take() {
                device.destroy();
            }
            self.pointer_enter_serial = None;
            self.pointer_pos = None;
            self.last_cursor = None;
            pointer.release();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
}

impl<A: App + 'static> KeyboardHandler for Host<A> {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
        _: &[u32],
        _: &[crate::Keysym],
    ) {
        let action = self.app.event(Event::Focus(true));
        self.action(action, None, 0);
    }
    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
    ) {
        let action = self.app.event(Event::Focus(false));
        self.action(action, None, 0);
    }
    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        self.key(event, serial);
    }
    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }
    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: u32,
    ) {
        self.modifiers = modifiers;
    }
}

impl<A: App + 'static> PointerHandler for Host<A> {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            if !self.surface.matches_surface(&event.surface) {
                continue;
            }
            let (pointer, serial, entered, left) = match event.kind {
                PointerEventKind::Enter { serial } => (Pointer::Move, 0, Some(serial), false),
                PointerEventKind::Motion { .. } => (Pointer::Move, 0, None, false),
                PointerEventKind::Press {
                    button: 0x110,
                    serial,
                    ..
                } => (Pointer::Press, serial, None, false),
                PointerEventKind::Release {
                    button: 0x110,
                    serial,
                    ..
                } => (Pointer::Release, serial, None, false),
                PointerEventKind::Press {
                    button: 0x111,
                    serial,
                    ..
                } => (Pointer::SecondaryPress, serial, None, false),
                PointerEventKind::Release {
                    button: 0x111,
                    serial,
                    ..
                } => (Pointer::SecondaryRelease, serial, None, false),
                PointerEventKind::Leave { .. } => (Pointer::Leave, 0, None, true),
                PointerEventKind::Axis { vertical, .. } => {
                    (Pointer::Scroll(vertical.absolute), 0, None, false)
                }
                _ => continue,
            };
            if let Some(enter_serial) = entered {
                self.pointer_enter_serial = Some(enter_serial);
                self.last_cursor = None;
            }
            self.pointer_pos = if left { None } else { Some(event.position) };
            let seat = self.seats.seats().next();
            if matches!(pointer, Pointer::Press)
                && let Some(edge) = self.active_resize_edge()
                && let (HostSurface::Window { window, .. }, Some(seat)) = (&self.surface, &seat)
            {
                window.xdg_toplevel().resize(seat, serial, edge);
                self.sync_cursor_shape();
                continue;
            }
            let action = self.app.event(Event::Pointer(
                pointer,
                event.position.0 as i32,
                event.position.1 as i32,
            ));
            self.action(action, seat.as_ref(), serial);
            if left {
                self.pointer_enter_serial = None;
                self.pointer_pos = None;
                self.last_cursor = None;
            } else {
                self.sync_cursor_shape();
            }
        }
    }
}

impl<A: App + 'static> ShmHandler for Host<A> {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl<A: App + 'static> DataDeviceHandler for Host<A> {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataDevice,
        _: f64,
        _: f64,
        _: &WlSurface,
    ) {
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, _: f64, _: f64) {}
    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        if let Some(offer) = self
            .data_device
            .as_ref()
            .and_then(|device| device.data().drag_offer())
        {
            offer.destroy();
        }
    }
}

impl<A: App + 'static> DataOfferHandler for Host<A> {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}

impl<A: App + 'static> DataSourceHandler for Host<A> {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: Option<String>,
    ) {
    }
    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        mime: String,
        pipe: WritePipe,
    ) {
        if let Some((selection, text)) = &self.selection
            && selection.inner() == source
            && MIME.contains(&mime.as_str())
        {
            let text = text.clone();
            std::thread::spawn(move || {
                let pipe = std::fs::File::from(std::os::fd::OwnedFd::from(pipe));
                let _ = write_clipboard(pipe, text.as_bytes());
            });
        }
    }
    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if self
            .selection
            .as_ref()
            .is_some_and(|(selection, _)| selection.inner() == source)
        {
            self.selection = None;
        }
    }
    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}

delegate_compositor!(@<A: App + 'static> Host<A>);
delegate_output!(@<A: App + 'static> Host<A>);
delegate_shm!(@<A: App + 'static> Host<A>);
delegate_seat!(@<A: App + 'static> Host<A>);
delegate_keyboard!(@<A: App + 'static> Host<A>);
delegate_pointer!(@<A: App + 'static> Host<A>);
delegate_xdg_shell!(@<A: App + 'static> Host<A>);
delegate_xdg_window!(@<A: App + 'static> Host<A>);
delegate_layer!(@<A: App + 'static> Host<A>);
delegate_session_lock!(@<A: App + 'static> Host<A>);
delegate_registry!(@<A: App + 'static> Host<A>);
delegate_data_device!(@<A: App + 'static> Host<A>);

impl<A: App + 'static> ProvidesRegistryState for Host<A> {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState,];
}

fn to_wp_cursor_shape(shape: CursorShape) -> WpCursorShape {
    match shape {
        CursorShape::Default => WpCursorShape::Default,
        CursorShape::Pointer => WpCursorShape::Pointer,
        CursorShape::Text => WpCursorShape::Text,
        CursorShape::Grab => WpCursorShape::Grab,
        CursorShape::Grabbing => WpCursorShape::Grabbing,
        CursorShape::Move => WpCursorShape::Move,
        CursorShape::EwResize => WpCursorShape::EwResize,
        CursorShape::NsResize => WpCursorShape::NsResize,
        CursorShape::NwseResize => WpCursorShape::NwseResize,
        CursorShape::NeswResize => WpCursorShape::NeswResize,
        CursorShape::Crosshair => WpCursorShape::Crosshair,
        CursorShape::NotAllowed => WpCursorShape::NotAllowed,
        CursorShape::Progress => WpCursorShape::Progress,
        CursorShape::Wait => WpCursorShape::Wait,
        CursorShape::Copy => WpCursorShape::Copy,
        CursorShape::Help => WpCursorShape::Help,
        CursorShape::ContextMenu => WpCursorShape::ContextMenu,
    }
}

fn window_resize_edge(size: (i32, i32), x: f64, y: f64) -> Option<ResizeEdge> {
    const BORDER: f64 = 6.0;
    const CORNER: f64 = 12.0;

    let (w, h) = (f64::from(size.0), f64::from(size.1));
    if w < CORNER * 3.0 || h < CORNER * 3.0 || x < 0.0 || y < 0.0 || x >= w || y >= h {
        return None;
    }
    let on_left = x < BORDER;
    let on_right = x >= w - BORDER;
    let on_top = y < BORDER;
    let on_bottom = y >= h - BORDER;
    if !(on_left || on_right || on_top || on_bottom) {
        return None;
    }

    let left = on_left || ((on_top || on_bottom) && x < CORNER);
    let right = on_right || ((on_top || on_bottom) && x >= w - CORNER);
    let top = on_top || ((on_left || on_right) && y < CORNER);
    let bottom = on_bottom || ((on_left || on_right) && y >= h - CORNER);

    match (left, right, top, bottom) {
        (true, false, true, false) => Some(ResizeEdge::TopLeft),
        (false, true, true, false) => Some(ResizeEdge::TopRight),
        (true, false, false, true) => Some(ResizeEdge::BottomLeft),
        (false, true, false, true) => Some(ResizeEdge::BottomRight),
        (true, false, false, false) => Some(ResizeEdge::Left),
        (false, true, false, false) => Some(ResizeEdge::Right),
        (false, false, true, false) => Some(ResizeEdge::Top),
        (false, false, false, true) => Some(ResizeEdge::Bottom),
        _ => None,
    }
}

fn resize_edge_cursor(edge: ResizeEdge) -> CursorShape {
    match edge {
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorShape::NwseResize,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorShape::NeswResize,
        ResizeEdge::Left | ResizeEdge::Right => CursorShape::EwResize,
        ResizeEdge::Top | ResizeEdge::Bottom => CursorShape::NsResize,
        _ => CursorShape::Default,
    }
}

fn read_clipboard(mut pipe: std::fs::File) -> std::io::Result<String> {
    fcntl_setfl(&pipe, fcntl_getfl(&pipe)? | OFlags::NONBLOCK)?;
    let mut bytes = Vec::new();
    let mut chunk = [0; 8192];
    loop {
        if poll(
            &mut [PollFd::new(&pipe, PollFlags::IN)],
            Some(&TRANSFER_TIMEOUT),
        )? == 0
        {
            return Ok(String::new());
        }
        match pipe.read(&mut chunk) {
            Ok(0) => return Ok(String::from_utf8_lossy(&bytes).into_owned()),
            Ok(count) if bytes.len() + count <= CLIPBOARD_LIMIT => {
                bytes.extend_from_slice(&chunk[..count])
            }
            Ok(_) => return Ok(String::new()),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => continue,
            Err(error) => return Err(error),
        }
    }
}

fn write_clipboard(mut pipe: std::fs::File, mut remaining: &[u8]) -> std::io::Result<()> {
    fcntl_setfl(&pipe, fcntl_getfl(&pipe)? | OFlags::NONBLOCK)?;
    while !remaining.is_empty() {
        if poll(
            &mut [PollFd::new(&pipe, PollFlags::OUT)],
            Some(&TRANSFER_TIMEOUT),
        )? == 0
        {
            break;
        }
        match pipe.write(remaining) {
            Ok(0) => break,
            Ok(count) => remaining = &remaining[count..],
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_resize_edges_cover_borders_and_corners_without_overlapping_close_button() {
        let size = (900, 640);
        assert_eq!(
            window_resize_edge(size, 2.0, 2.0),
            Some(ResizeEdge::TopLeft)
        );
        assert_eq!(
            window_resize_edge(size, 9.0, 2.0),
            Some(ResizeEdge::TopLeft)
        );
        assert_eq!(
            window_resize_edge(size, 898.0, 2.0),
            Some(ResizeEdge::TopRight)
        );
        assert_eq!(
            window_resize_edge(size, 2.0, 638.0),
            Some(ResizeEdge::BottomLeft)
        );
        assert_eq!(
            window_resize_edge(size, 898.0, 638.0),
            Some(ResizeEdge::BottomRight)
        );
        assert_eq!(window_resize_edge(size, 2.0, 300.0), Some(ResizeEdge::Left));
        assert_eq!(
            window_resize_edge(size, 897.0, 300.0),
            Some(ResizeEdge::Right)
        );
        assert_eq!(window_resize_edge(size, 400.0, 2.0), Some(ResizeEdge::Top));
        assert_eq!(
            window_resize_edge(size, 400.0, 637.0),
            Some(ResizeEdge::Bottom)
        );
        // Close button sits at (10..32, 12..34) and must never be stolen by resize border.
        assert_eq!(window_resize_edge(size, 14.0, 16.0), None);
        assert_eq!(window_resize_edge(size, 450.0, 320.0), None);

        assert_eq!(
            resize_edge_cursor(ResizeEdge::TopLeft),
            CursorShape::NwseResize
        );
        assert_eq!(
            resize_edge_cursor(ResizeEdge::BottomLeft),
            CursorShape::NeswResize
        );
        assert_eq!(resize_edge_cursor(ResizeEdge::Right), CursorShape::EwResize);
        assert_eq!(
            resize_edge_cursor(ResizeEdge::Bottom),
            CursorShape::NsResize
        );
    }
}
