use std::path::PathBuf;
use std::time::{Duration, Instant};

use calloop::generic::Generic;
use calloop::signals::{Signal, Signals};
use calloop::timer::{TimeoutAction, Timer};
use calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction};
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{
    wl_output, wl_shm, wl_subsurface, wl_surface,
};
use smithay_client_toolkit::reexports::client::{Connection, QueueHandle};
use smithay_client_toolkit::reexports::protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure,
};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shm::slot::{Buffer, SlotPool};
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::subcompositor::SubcompositorState;
use smithay_client_toolkit::{
    delegate_compositor, delegate_layer, delegate_output, delegate_registry, delegate_shm,
    delegate_subcompositor, registry_handlers,
};

use crate::control::{self, Listener, Request};
use crate::cycle::{pack_xrgb, PaletteStepper};
use crate::error::{Error, Result};
use crate::render::{compute_viewport_transform, DirtyRenderer};
use crate::scene::{Overrides, ScaleMode, Scene};
use crate::state::Wallpaper;

/// Options controlling the standalone Wayland runner.
#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    /// Where the scene came from, so `SIGUSR1` can load it again. `None` for the demo.
    pub wallpaper: Option<Wallpaper>,
    /// Remember it as the last wallpaper, once it runs.
    pub remember: bool,
    /// Restrict wallpaper to a specific Wayland output name (e.g. `DP-1`, `eDP-1`).
    pub output_filter: Option<String>,
    /// Settings from the command line, put on top of the config at startup and after every reload.
    pub overrides: Overrides,
    /// Let a second `cyclorama run` change the picture through this socket.
    pub control_socket: Option<PathBuf>,
}

/// Runs `scene` as a background layer-shell wallpaper on all matching Wayland outputs.
pub fn run_wayland(mut scene: Scene, opts: RunOptions) -> Result<()> {
    opts.overrides.apply(&mut scene.config);

    let conn = Connection::connect_to_env()
        .map_err(|e| Error::Wayland(format!("failed to connect to Wayland display: {e}")))?;
    let (globals, mut event_queue) = registry_queue_init(&conn)
        .map_err(|e| Error::Wayland(format!("registry init failed: {e}")))?;
    let qh = event_queue.handle();

    let compositor = CompositorState::bind(&globals, &qh)
        .map_err(|e| Error::Wayland(format!("wl_compositor unavailable: {e}")))?;
    let subcompositor =
        SubcompositorState::bind(compositor.wl_compositor().clone(), &globals, &qh)
            .map_err(|e| Error::Wayland(format!("wl_subcompositor unavailable: {e}")))?;
    let layer_shell = LayerShell::bind(&globals, &qh).map_err(|e| {
        Error::Wayland(format!(
            "wlr-layer-shell-unstable-v1 unavailable (compositor must support wlr-layer-shell): {e}"
        ))
    })?;
    let shm = Shm::bind(&globals, &qh)
        .map_err(|e| Error::Wayland(format!("wl_shm unavailable: {e}")))?;
    let viewporter = globals.bind::<WpViewporter, _, _>(&qh, 1..=1, ()).ok();
    let registry_state = RegistryState::new(&globals);
    let output_state = OutputState::new(&globals, &qh);

    let mut event_loop: EventLoop<AppState> = EventLoop::try_new()
        .map_err(|e| Error::Wayland(format!("failed to create calloop event loop: {e}")))?;
    let loop_handle = event_loop.handle();

    // Register SIGINT / SIGTERM for graceful exit and SIGUSR1 to load the wallpaper again.
    let signals = Signals::new(&[Signal::SIGINT, Signal::SIGTERM, Signal::SIGUSR1])
        .map_err(|e| Error::Wayland(format!("failed to register signal handler: {e}")))?;
    loop_handle
        .insert_source(signals, |event, _, state: &mut AppState| match event.signal() {
            Signal::SIGINT | Signal::SIGTERM => {
                state.exit = true;
            }
            Signal::SIGUSR1 => {
                match state.reload() {
                    Ok(()) => eprintln!("cyclorama: loaded the wallpaper again"),
                    Err(e) => eprintln!("cyclorama: failed to reload: {e}"),
                }
            }
            _ => {}
        })
        .map_err(|e| Error::Wayland(format!("failed to attach signal source: {e}")))?;

    // Dropped when the wallpaper stops, which removes the socket.
    let _listener = match &opts.control_socket {
        Some(path) => {
            let (guard, listener) = Listener::bind(path)?;
            loop_handle
                .insert_source(
                    Generic::new(listener, Interest::READ, Mode::Level),
                    |_, listener, state: &mut AppState| {
                        while let Ok((stream, _)) = listener.accept() {
                            if let Err(e) = control::answer(stream, |r| state.handle_request(r)) {
                                eprintln!("cyclorama: control socket: {e}");
                            }
                        }
                        Ok(PostAction::Continue)
                    },
                )
                .map_err(|e| Error::Wayland(format!("failed to attach control socket: {e}")))?;
            Some(guard)
        }
        None => None,
    };

    let mut stepper = PaletteStepper::from_scene(&scene);
    stepper.step(0.0);

    let mut state = AppState {
        registry_state,
        output_state,
        compositor,
        subcompositor,
        layer_shell,
        shm,
        viewporter,
        qh: qh.clone(),
        loop_handle: loop_handle.clone(),
        scene,
        opts,
        stepper,
        start_time: Instant::now(),
        surfaces: Vec::new(),
        timer_armed: false,
        exit: false,
    };

    if let Some(name) = state.opts.output_filter.clone() {
        // The first one tells which screens there are, the second one what they're called.
        for _ in 0..2 {
            event_queue
                .roundtrip(&mut state)
                .map_err(|e| Error::Wayland(format!("failed to look for the screens: {e}")))?;
        }
        if state.surfaces.is_empty() {
            eprintln!("cyclorama: {}", state.missing_screen(&name));
        }
    }

    WaylandSource::new(conn.clone(), event_queue)
        .insert(loop_handle)
        .map_err(|e| Error::Wayland(format!("failed to register Wayland source: {e}")))?;

    // Not before, or one that can't start here would replace one that can.
    if let (true, Some(wallpaper)) = (state.opts.remember, &state.opts.wallpaper) {
        wallpaper.remember_or_warn();
    }

    // The first events tell about the outputs, which creates the background surfaces.
    while !state.exit {
        event_loop
            .dispatch(None, &mut state)
            .map_err(|e| Error::Wayland(format!("event loop error: {e}")))?;
        // The event loop doesn't tell about these. Without the check, it would go on without a pause
        // on a connection that is already closed.
        if let Some(e) = conn.protocol_error() {
            return Err(Error::Wayland(format!("the compositor closed the connection: {e}")));
        }
    }

    Ok(())
}

/// The picture's own surface in `contain` and `integer` mode, centered on the layer surface, which
/// then only shows the background color.
struct Letterbox {
    subsurface: wl_subsurface::WlSubsurface,
    surface: wl_surface::WlSurface,
    viewport: Option<WpViewport>,
}

impl Drop for Letterbox {
    fn drop(&mut self) {
        if let Some(viewport) = &self.viewport {
            viewport.destroy();
        }
        self.subsurface.destroy();
        self.surface.destroy();
    }
}

struct OutputSurface {
    wl_output: wl_output::WlOutput,
    layer: LayerSurface,
    viewport: Option<WpViewport>,
    letterbox: Option<Letterbox>,
    configured_width: u32,
    configured_height: u32,
    output_scale: u32,
    configured: bool,
    /// True once compositor sends `wl_surface.frame` (gates rendering for occlusion pause).
    frame_ready: bool,
    /// Double-buffered `wl_shm` pool sized strictly for this output's renderer.
    renderer: Option<DirtyRenderer>,
    pool: Option<SlotPool>,
    buffers: [Option<Buffer>; 2],
    buffer_initialized: [bool; 2],
}

impl Drop for OutputSurface {
    fn drop(&mut self) {
        // The process outlives its outputs, so nothing may be left behind on the compositor's side.
        if let Some(viewport) = &self.viewport {
            viewport.destroy();
        }
    }
}

impl OutputSurface {
    /// The surface the picture is drawn on.
    fn picture_surface(&self) -> &wl_surface::WlSurface {
        match &self.letterbox {
            Some(letterbox) => &letterbox.surface,
            None => self.layer.wl_surface(),
        }
    }

    fn reset_buffers(&mut self) {
        self.buffers = [None, None];
        self.buffer_initialized = [false, false];
        self.pool = None;
        self.renderer = None;
    }

    /// True while the compositor still reads the first frame and no other was needed yet.
    fn first_frame_is_pending(&mut self) -> bool {
        match (&mut self.buffers, &mut self.pool) {
            ([Some(first), None], Some(pool)) => first.canvas(pool).is_none(),
            _ => false,
        }
    }

    fn ensure_renderer_and_pool(&mut self, scene: &Scene, shm: &Shm) -> Result<()> {
        let target_w = self.configured_width.saturating_mul(self.output_scale.max(1));
        let target_h = self.configured_height.saturating_mul(self.output_scale.max(1));
        let scale_factor = DirtyRenderer::choose_scale_factor(
            scene.width,
            scene.height,
            target_w,
            target_h,
            scene.config.crisp,
            scene.config.scale,
        );

        let needs_rebuild = self
            .renderer
            .as_ref()
            .map(|r| r.scale_factor() != scale_factor)
            .unwrap_or(true);

        if needs_rebuild {
            let renderer = DirtyRenderer::new(scene, scale_factor);
            let frame_bytes = (renderer.buf_width() as usize)
                * (renderer.buf_height() as usize)
                * 4;
            // Two frames, plus a few 64-byte slots for the single pixel behind a letterboxed picture.
            let pool = SlotPool::new(frame_bytes.next_multiple_of(64) * 2 + 256, shm)
                .map_err(|e| Error::Wayland(format!("failed to create wl_shm pool: {e}")))?;
            self.renderer = Some(renderer);
            self.pool = Some(pool);
            self.buffers = [None, None];
            self.buffer_initialized = [false, false];
        }

        Ok(())
    }

    /// Crops, scales and centers the picture for the current output size.
    fn place_picture(
        &mut self,
        scene: &Scene,
        subcompositor: &SubcompositorState,
        viewporter: Option<&WpViewporter>,
        qh: &QueueHandle<AppState>,
    ) {
        if !matches!(scene.config.scale, ScaleMode::Contain | ScaleMode::Integer) {
            self.letterbox = None;
        } else if self.letterbox.is_none() {
            let (subsurface, surface) =
                subcompositor.create_subsurface(self.layer.wl_surface().clone(), qh);
            // Frames of the picture show without a commit of the background.
            subsurface.set_desync();
            let viewport = viewporter.map(|vp| vp.get_viewport(&surface, qh, ()));
            self.letterbox = Some(Letterbox {
                subsurface,
                surface,
                viewport,
            });
        }

        let Some(renderer) = &self.renderer else {
            return;
        };
        if self.configured_width == 0 || self.configured_height == 0 {
            return;
        }
        let vt = compute_viewport_transform(
            renderer.buf_width(),
            renderer.buf_height(),
            renderer.scale_factor(),
            self.configured_width,
            self.configured_height,
            self.output_scale,
            scene.config.scale,
        );
        let viewport = match &self.letterbox {
            Some(letterbox) => {
                letterbox.subsurface.set_position(vt.dst_x, vt.dst_y);
                &letterbox.viewport
            }
            None => &self.viewport,
        };
        if let Some(vp) = viewport {
            vp.set_source(vt.src_x, vt.src_y, vt.src_w, vt.src_h);
            vp.set_destination(vt.dst_w, vt.dst_h);
        }
    }

    /// Fills the layer surface behind a letterboxed picture: one pixel, stretched by the compositor.
    fn draw_background(&mut self, color: [u8; 3]) -> Result<()> {
        let (Some(_), Some(pool)) = (&self.letterbox, &mut self.pool) else {
            return Ok(());
        };
        let (buffer, canvas) = pool
            .create_buffer(1, 1, 4, wl_shm::Format::Xrgb8888)
            .map_err(|e| Error::Wayland(format!("wl_shm buffer allocation failed: {e}")))?;
        canvas[..4].copy_from_slice(&pack_xrgb(color).to_ne_bytes());

        if let Some(vp) = &self.viewport {
            // The whole buffer, also after a mode that cropped the picture on this surface.
            vp.set_source(-1.0, -1.0, -1.0, -1.0);
            vp.set_destination(self.configured_width as i32, self.configured_height as i32);
        }
        let wl_surface = self.layer.wl_surface();
        buffer
            .attach_to(wl_surface)
            .map_err(|e| Error::Wayland(format!("buffer attach failed: {e}")))?;
        wl_surface.damage_buffer(0, 0, 1, 1);
        wl_surface.commit();
        Ok(())
    }

    /// Paints and commits a frame if a `wl_shm` slot is available. Returns `false` if there was none.
    fn draw(
        &mut self,
        scene: &Scene,
        stepper: &PaletteStepper,
        qh: &QueueHandle<AppState>,
        request_next_frame: bool,
    ) -> Result<bool> {
        let (Some(renderer), Some(pool)) = (&self.renderer, &mut self.pool) else {
            return Ok(false);
        };
        let bw = renderer.buf_width() as i32;
        let bh = renderer.buf_height() as i32;
        let stride = bw * 4;

        // Pick a free slot (0 or 1), lazily allocating its Buffer once.
        let mut chosen_slot: Option<usize> = None;
        for slot_idx in 0..2 {
            if self.buffers[slot_idx].is_none() {
                let (buf, _canvas) = pool
                    .create_buffer(bw, bh, stride, wl_shm::Format::Xrgb8888)
                    .map_err(|e| Error::Wayland(format!("wl_shm buffer allocation failed: {e}")))?;
                self.buffers[slot_idx] = Some(buf);
                self.buffer_initialized[slot_idx] = false;
            }
            if let Some(buf) = self.buffers[slot_idx].as_mut() {
                if buf.canvas(pool).is_some() {
                    chosen_slot = Some(slot_idx);
                    break;
                }
            }
        }

        let Some(slot_idx) = chosen_slot else {
            // Both buffers are still held by the compositor; skip without blocking.
            return Ok(false);
        };

        let is_full = !self.buffer_initialized[slot_idx];
        let buf = self.buffers[slot_idx].as_mut().unwrap();
        let canvas = buf.canvas(pool).unwrap();

        if is_full {
            renderer.render_full_xrgb_bytes(&scene.indices, &stepper.lut_xrgb, canvas);
            self.buffer_initialized[slot_idx] = true;
        } else {
            renderer.render_dirty_xrgb_bytes(&stepper.lut_xrgb, canvas);
        }

        let wl_surface = match &self.letterbox {
            Some(letterbox) => &letterbox.surface,
            None => self.layer.wl_surface(),
        };
        buf.attach_to(wl_surface)
            .map_err(|e| Error::Wayland(format!("buffer attach failed: {e}")))?;

        if is_full {
            wl_surface.damage_buffer(0, 0, bw, bh);
        } else {
            for rect in renderer.damage_rects() {
                wl_surface.damage_buffer(
                    rect.x as i32,
                    rect.y as i32,
                    rect.width as i32,
                    rect.height as i32,
                );
            }
        }

        if request_next_frame && stepper.has_active_cycles() {
            self.frame_ready = false;
            wl_surface.frame(qh, wl_surface.clone());
        }

        wl_surface.commit();
        Ok(true)
    }
}

struct AppState {
    registry_state: RegistryState,
    output_state: OutputState,
    compositor: CompositorState,
    subcompositor: SubcompositorState,
    layer_shell: LayerShell,
    shm: Shm,
    viewporter: Option<WpViewporter>,
    qh: QueueHandle<AppState>,
    loop_handle: LoopHandle<'static, AppState>,
    scene: Scene,
    opts: RunOptions,
    stepper: PaletteStepper,
    start_time: Instant,
    surfaces: Vec<OutputSurface>,
    timer_armed: bool,
    exit: bool,
}

impl AppState {
    /// Lays out and paints one output again, after a new size, scale or config.
    fn refresh(&mut self, index: usize, request_next_frame: bool) -> Result<()> {
        let surf = &mut self.surfaces[index];
        surf.ensure_renderer_and_pool(&self.scene, &self.shm)?;
        surf.place_picture(
            &self.scene,
            &self.subcompositor,
            self.viewporter.as_ref(),
            &self.qh,
        );
        if !surf.draw(&self.scene, &self.stepper, &self.qh, request_next_frame)? {
            // The new size and place still have to apply, to the picture that already shows. Without
            // active cycles, there is no later frame that would do it.
            surf.picture_surface().commit();
        }
        // Last, as its commit also moves the picture.
        surf.draw_background(self.scene.config.background)
    }

    fn schedule_next_tick(&mut self) {
        if self.timer_armed || !self.stepper.has_active_cycles() {
            return;
        }
        // Only arm the timer if at least one output is visible and ready for a frame.
        if !self.surfaces.iter().any(|s| s.configured && s.frame_ready) {
            return;
        }

        let delay = Duration::from_millis(self.stepper.frame_interval_ms(self.scene.config.fps));
        let timer = Timer::from_duration(delay);
        self.timer_armed = true;

        // Reuse the same timer source continuously while outputs are visible,
        // and Drop it only when all outputs become occluded (0 wakeups/sec when hidden).
        let _ = self.loop_handle.insert_source(timer, |_, _, state: &mut AppState| {
            state.on_tick()
        });
    }

    fn on_tick(&mut self) -> TimeoutAction {
        if !self.stepper.has_active_cycles() {
            self.timer_armed = false;
            return TimeoutAction::Drop;
        }

        let any_ready = self.surfaces.iter().any(|s| s.configured && s.frame_ready);
        if !any_ready {
            // Compositor stopped sending wl_surface.frame (wallpaper occluded) -> sleep indefinitely.
            self.timer_armed = false;
            return TimeoutAction::Drop;
        }

        let elapsed = self.start_time.elapsed().as_secs_f64();
        let changed = self.stepper.step(elapsed);

        if changed {
            for surf in &mut self.surfaces {
                if surf.configured && surf.frame_ready {
                    if let Err(e) = surf.draw(&self.scene, &self.stepper, &self.qh, true) {
                        eprintln!("cyclorama: draw error: {e}");
                    }
                }
            }
        }

        let delay = Duration::from_millis(self.stepper.frame_interval_ms(self.scene.config.fps));
        TimeoutAction::ToDuration(delay)
    }

    /// Loads the picture and its config again. The command line overrides stay.
    fn reload(&mut self) -> Result<()> {
        match self.opts.wallpaper.clone() {
            Some(wallpaper) => self.show(wallpaper, self.opts.overrides.clone()),
            None => Ok(()),
        }
    }

    /// Does what the request asks and returns the wallpaper that shows afterwards.
    fn handle_request(&mut self, request: Request) -> Result<Option<Wallpaper>> {
        match request {
            Request::Show(wallpaper, overrides) => {
                eprintln!("cyclorama: switching to {}", wallpaper.image.display());
                self.show(wallpaper, overrides)?;
            }
            Request::Reload => self.reload()?,
            Request::Status => {}
            Request::Stop => {
                self.exit = true;
                return Ok(None);
            }
        }
        Ok(self.opts.wallpaper.clone())
    }

    fn show(&mut self, wallpaper: Wallpaper, overrides: Overrides) -> Result<()> {
        // Loaded first, so the old picture stays if the new one doesn't work.
        let mut scene = wallpaper.load()?;
        overrides.apply(&mut scene.config);
        self.stepper = PaletteStepper::from_scene(&scene);
        self.scene = scene;
        self.opts.overrides = overrides;
        self.redraw_everything();
        self.opts.wallpaper = Some(wallpaper);
        Ok(())
    }

    /// Starts over with new buffers on every output, after a new picture or config.
    fn redraw_everything(&mut self) {
        let elapsed = self.start_time.elapsed().as_secs_f64();
        self.stepper.step(elapsed);
        for index in 0..self.surfaces.len() {
            self.surfaces[index].reset_buffers();
            if self.surfaces[index].configured {
                if let Err(e) = self.refresh(index, true) {
                    eprintln!("cyclorama: draw error: {e}");
                }
            }
        }
        self.schedule_next_tick();
    }

    /// What to say if there's no screen called `name`. It may still be connected later.
    fn missing_screen(&self, name: &str) -> String {
        let outputs = self.output_state.outputs();
        let mut names: Vec<_> =
            outputs.filter_map(|output| self.output_state.info(&output)?.name).collect();
        names.sort();
        let others = match names.is_empty() {
            true => "No screen is connected.".into(),
            false => format!("Connected: {}.", names.join(", ")),
        };
        format!("there is no screen called {name}, so the wallpaper waits for it. {others}")
    }

    fn create_surface_for_output(&mut self, output: wl_output::WlOutput) {
        if let Some(filter) = &self.opts.output_filter {
            let name_matches = self
                .output_state
                .info(&output)
                .and_then(|info| info.name)
                .map(|n| n == *filter)
                .unwrap_or(false);
            if !name_matches {
                return;
            }
        }

        if self.surfaces.iter().any(|s| s.wl_output == output) {
            return;
        }

        let wl_surface = self.compositor.create_surface(&self.qh);
        let layer = self.layer_shell.create_layer_surface(
            &self.qh,
            wl_surface,
            Layer::Background,
            Some("cyclorama"),
            Some(&output),
        );

        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_size(0, 0);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.commit();

        let viewport = self
            .viewporter
            .as_ref()
            .map(|vp| vp.get_viewport(layer.wl_surface(), &self.qh, ()));

        let output_scale = self
            .output_state
            .info(&output)
            .map(|i| i.scale_factor.max(1) as u32)
            .unwrap_or(1);

        self.surfaces.push(OutputSurface {
            wl_output: output,
            layer,
            viewport,
            letterbox: None,
            configured_width: 0,
            configured_height: 0,
            output_scale,
            configured: false,
            frame_ready: false,
            renderer: None,
            pool: None,
            buffers: [None, None],
            buffer_initialized: [false, false],
        });
    }
}

impl CompositorHandler for AppState {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        if let Some(index) = self
            .surfaces
            .iter()
            .position(|s| s.layer.wl_surface() == surface)
        {
            self.surfaces[index].output_scale = new_factor.max(1) as u32;
            if self.surfaces[index].configured {
                if let Err(e) = self.refresh(index, false) {
                    eprintln!("cyclorama: draw error: {e}");
                }
            }
        }
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
        if let Some(surf) = self
            .surfaces
            .iter_mut()
            .find(|s| s.picture_surface() == surface)
        {
            surf.frame_ready = true;
        }
        self.schedule_next_tick();
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for AppState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        self.create_surface_for_output(output);
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        self.create_surface_for_output(output);
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        self.surfaces.retain(|s| s.wl_output != output);
    }
}

impl LayerShellHandler for AppState {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, layer: &LayerSurface) {
        // Also closes when the last output goes away, so keep running and wait for one to come back.
        self.surfaces
            .retain(|s| s.layer.wl_surface() != layer.wl_surface());
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        let Some(index) = self
            .surfaces
            .iter()
            .position(|s| s.layer.wl_surface() == layer.wl_surface())
        else {
            return;
        };
        let surf = &mut self.surfaces[index];

        let old_size = (surf.configured_width, surf.configured_height);
        let (w, h) = configure.new_size;
        if w > 0 {
            surf.configured_width = w;
        }
        if h > 0 {
            surf.configured_height = h;
        }
        surf.configured = true;

        // Some compositors send the same size twice at the start. Drawing again right away would
        // need the second buffer, which then keeps its memory without being used again.
        let same_size = old_size == (surf.configured_width, surf.configured_height);
        if same_size && surf.first_frame_is_pending() {
            surf.layer.commit();
            return;
        }

        let elapsed = self.start_time.elapsed().as_secs_f64();
        self.stepper.step(elapsed);
        if let Err(e) = self.refresh(index, true) {
            eprintln!("cyclorama: draw error: {e}");
        }
    }
}

impl ShmHandler for AppState {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for AppState {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState];
}

delegate_compositor!(AppState);
delegate_subcompositor!(AppState);
delegate_output!(AppState);
delegate_shm!(AppState);
delegate_layer!(AppState);
delegate_registry!(AppState);
smithay_client_toolkit::reexports::client::delegate_noop!(AppState: ignore WpViewporter);
smithay_client_toolkit::reexports::client::delegate_noop!(AppState: ignore WpViewport);
