mod cursor;
mod decoration;
mod dock;
mod dock_glass;
mod drm;
mod grabs;
mod handlers;
mod input;
mod nested;
mod panel_contrast;
mod rounded_window;
mod screenshot;
mod state;
mod switcher;
mod wallpaper;
mod xwayland;

use std::{
    error::Error,
    process::Child,
    time::{Duration, Instant},
};

use smithay::reexports::{
    calloop::{
        EventLoop, channel,
        timer::{TimeoutAction, Timer},
    },
    wayland_server::Display,
};
use state::Astra;

type AppResult<T = ()> = Result<T, Box<dyn Error>>;

#[derive(Default)]
struct PanelRestart {
    consecutive_exits: u32,
}

impl PanelRestart {
    fn after_exit(&mut self, uptime: Duration) -> Option<Duration> {
        if uptime >= Duration::from_secs(30) {
            self.consecutive_exits = 0;
        }
        if self.consecutive_exits == 5 {
            return None;
        }
        let delay = Duration::from_millis(250 << self.consecutive_exits);
        self.consecutive_exits += 1;
        Some(delay)
    }
}

struct CalloopData {
    wallpaper: wallpaper::DesktopWallpaper,
    state: Astra,
    children: Vec<Child>,
    autostart_cmds: Vec<String>,
    exec_cmd: Option<Vec<String>>,
    exec_launched: bool,
    exec_child: Option<Child>,
    panel_events: Option<channel::Sender<Duration>>,
    panel_restart: PanelRestart,
    dock_child: Option<Child>,
    launcher_child: Option<Child>,
    lock_child: Option<Child>,
    lock_respawn_attempts: u8,
    system_menu_child: Option<Child>,
    app_menu_child: Option<(String, Child)>,
    tray_menu_child: Option<(String, Child)>,
    dock_menu_child: Option<Child>,
    quick_settings_child: Option<Child>,
    notification_center_child: Option<Child>,
    notification_banner_child: Option<Child>,
    screenshot_child: Option<Child>,
    pending_banner: Option<std::time::Instant>,
    status_popup_child: Option<(String, Child)>,
    reaping_children: Vec<Child>,
    exit_with_client: bool,
}

impl CalloopData {
    fn kill_async(&mut self, mut child: Child) {
        let _ = child.kill();
        if matches!(child.try_wait(), Ok(None)) {
            self.reaping_children.push(child);
        }
    }

    fn reap_panel_overlays(&mut self) {
        self.reaping_children
            .retain_mut(|child| matches!(child.try_wait(), Ok(None)));
        for slot in [
            &mut self.dock_child,
            &mut self.launcher_child,
            &mut self.system_menu_child,
            &mut self.dock_menu_child,
            &mut self.quick_settings_child,
            &mut self.notification_center_child,
            &mut self.notification_banner_child,
            &mut self.screenshot_child,
        ] {
            if slot
                .as_mut()
                .is_some_and(|child| !matches!(child.try_wait(), Ok(None)))
            {
                *slot = None;
            }
        }
        if self.dock_menu_child.is_none() {
            self.state.set_dock_menu_app(None);
        }
        if self
            .app_menu_child
            .as_mut()
            .is_some_and(|(_, child)| !matches!(child.try_wait(), Ok(None)))
        {
            self.app_menu_child = None;
        }
        if self
            .tray_menu_child
            .as_mut()
            .is_some_and(|(_, child)| !matches!(child.try_wait(), Ok(None)))
        {
            self.tray_menu_child = None;
        }
        if self
            .status_popup_child
            .as_mut()
            .is_some_and(|(_, child)| !matches!(child.try_wait(), Ok(None)))
        {
            self.status_popup_child = None;
        }
    }

    fn close_panel_overlays(&mut self) {
        let mut to_kill = Vec::new();
        for slot in [
            &mut self.launcher_child,
            &mut self.system_menu_child,
            &mut self.dock_menu_child,
            &mut self.quick_settings_child,
            &mut self.notification_center_child,
            &mut self.notification_banner_child,
            &mut self.screenshot_child,
        ] {
            if let Some(child) = slot.take() {
                to_kill.push(child);
            }
        }
        self.state.set_dock_menu_app(None);
        if let Some((_, child)) = self.app_menu_child.take() {
            to_kill.push(child);
        }
        if let Some((_, child)) = self.tray_menu_child.take() {
            to_kill.push(child);
        }
        if let Some((_, child)) = self.status_popup_child.take() {
            to_kill.push(child);
        }
        for child in to_kill {
            self.kill_async(child);
        }
        if self.state.overlay_glass.take().is_some() {
            self.state.needs_redraw = true;
        }
    }

    fn active_panel_overlay_name(&self) -> Option<String> {
        if self.system_menu_child.is_some() {
            Some("system-menu".to_owned())
        } else if self.app_menu_child.is_some() {
            Some("app-menu".to_owned())
        } else if let Some((service, _)) = &self.tray_menu_child {
            Some(format!("tray:{service}"))
        } else if self.quick_settings_child.is_some() {
            Some("control-center".to_owned())
        } else if self.notification_center_child.is_some() {
            Some("notification-center".to_owned())
        } else {
            self.status_popup_child
                .as_ref()
                .map(|(kind, _)| kind.clone())
        }
    }
    fn launch_panel(&self) {
        let Some(events) = self.panel_events.clone() else {
            return;
        };
        let mut child = match self.state.spawn_shell_mode("--panel") {
            Ok(child) => child,
            Err(error) => {
                eprintln!("Could not launch AstraOS panel: {error}");
                let _ = events.send(Duration::ZERO);
                return;
            }
        };
        let started = Instant::now();
        // Wait off the compositor thread. The channel wakes the event loop
        // only when the panel exits, even if there is no window activity.
        std::thread::spawn(move || {
            match child.wait() {
                Ok(status) => eprintln!("AstraOS panel exited: {status}"),
                Err(error) => eprintln!("Could not wait for AstraOS panel: {error}"),
            }
            let _ = events.send(started.elapsed());
        });
    }

    fn launch_initial_client(&mut self) {
        if self.exec_launched {
            return;
        }
        self.exec_launched = true;
        self.launch_panel();
        for program in &self.autostart_cmds {
            match self.state.spawn_client_command(program, &[]) {
                Ok(child) => self.children.push(child),
                Err(error) => eprintln!("Could not autostart {program}: {error}"),
            }
        }
        if let Some(cmd) = &self.exec_cmd
            && let Some((program, args)) = cmd.split_first()
        {
            match self.state.spawn_client_command(program, args) {
                Ok(child) => self.exec_child = Some(child),
                Err(error) => {
                    eprintln!("Could not launch initial client {program}: {error}");
                    if self.exit_with_client {
                        self.state.running = false;
                    }
                }
            }
        }
    }

    fn update_clients(&mut self) -> AppResult {
        let before_windows = self.state.space.elements().count();
        self.state.space.refresh();
        if self.state.lock_active {
            self.state.cancel_window_switcher();
        } else if self.state.switcher.prune_dead() {
            self.state.needs_redraw = true;
        }
        if self.state.space.elements().count() != before_windows {
            self.state.dock_changed();
        }
        self.state.publish_dock();
        self.state.popups.cleanup();
        if let Err(err) = self.state.display_handle.flush_clients()
            && !matches!(
                err.kind(),
                std::io::ErrorKind::Interrupted | std::io::ErrorKind::WouldBlock
            )
        {
            return Err(err.into());
        }
        self.children
            .retain_mut(|process| match process.try_wait() {
                Ok(None) => true,
                Ok(Some(_)) => false,
                Err(error) => {
                    eprintln!("Could not reap client: {error}");
                    false
                }
            });
        if let Some(child) = self.exec_child.as_mut() {
            match child.try_wait() {
                Ok(None) => {}
                Ok(Some(_)) | Err(_) => {
                    self.exec_child = None;
                    if self.exit_with_client {
                        self.state.running = false;
                    }
                }
            }
        }
        if std::mem::take(&mut self.state.open_dock)
            && !self.state.greeter_mode
            && !self.state.lock_active
        {
            let dock_running = self
                .dock_child
                .as_mut()
                .is_some_and(|child| matches!(child.try_wait(), Ok(None)));
            if !dock_running {
                match self.state.spawn_shell_mode("--dock") {
                    Ok(child) => self.dock_child = Some(child),
                    Err(error) => eprintln!("Could not spawn AstraOS Dock: {error}"),
                }
            }
        }
        if self.state.open_terminal {
            self.state.open_terminal = false;
            if !self.state.greeter_mode && !self.state.lock_active {
                match self.state.spawn_terminal() {
                    Ok(process) => self.children.push(process),
                    Err(error) => eprintln!("Could not launch AstraOS Terminal: {error}"),
                }
            }
        }
        if self.state.open_files {
            self.state.open_files = false;
            if !self.state.greeter_mode && !self.state.lock_active {
                match self.state.spawn_files() {
                    Ok(process) => self.children.push(process),
                    Err(error) => eprintln!("Could not launch AstraOS Files: {error}"),
                }
            }
        }
        if self.state.open_installer {
            self.state.open_installer = false;
            if !self.state.greeter_mode && !self.state.lock_active {
                match self.state.spawn_installer() {
                    Ok(process) => self.children.push(process),
                    Err(error) => eprintln!("Could not launch AstraOS Installer: {error}"),
                }
            }
        }
        if self.state.open_launcher {
            self.state.open_launcher = false;
            if !self.state.greeter_mode && !self.state.lock_active {
                if let Some(mut child) = self.launcher_child.take() {
                    if matches!(child.try_wait(), Ok(None)) {
                        self.kill_async(child);
                    }
                } else {
                    match self.state.spawn_shell_mode("--launcher") {
                        Ok(process) => self.launcher_child = Some(process),
                        Err(error) => eprintln!("Could not launch AstraOS Launcher: {error}"),
                    }
                }
            }
        }
        self.reap_panel_overlays();
        if std::mem::take(&mut self.state.dismiss_overlays) {
            self.close_panel_overlays();
        } else if std::mem::take(&mut self.state.dismiss_dock_menu)
            && let Some(child) = self.dock_menu_child.take()
        {
            self.kill_async(child);
            self.state.set_dock_menu_app(None);
            if self
                .state
                .overlay_glass
                .as_ref()
                .is_some_and(|spec| spec.namespace == state::DOCK_MENU_NAMESPACE)
            {
                self.state.overlay_glass = None;
                self.state.needs_redraw = true;
            }
        }
        let can_open_overlay =
            !self.state.greeter_mode && !self.state.lock_active && !self.state.open_lock;

        if let Some(dock_args) = self.state.open_dock_menu.take()
            && can_open_overlay
        {
            self.close_panel_overlays();
            let menu_app = dock_args.first().cloned();
            let mut args = Vec::with_capacity(dock_args.len() + 1);
            args.push("--dock-menu".to_owned());
            args.extend(dock_args);
            match self.state.spawn_shell_args(&args) {
                Ok(child) => {
                    self.dock_menu_child = Some(child);
                    self.state.set_dock_menu_app(menu_app);
                }
                Err(error) => eprintln!("Could not launch AstraOS Dock Menu: {error}"),
            }
        }

        if std::mem::take(&mut self.state.open_system_menu) && can_open_overlay {
            if self.system_menu_child.is_some() {
                self.close_panel_overlays();
            } else {
                self.close_panel_overlays();
                match self.state.spawn_shell_mode("--system-menu") {
                    Ok(process) => self.system_menu_child = Some(process),
                    Err(error) => eprintln!("Could not launch AstraOS System Menu: {error}"),
                }
            }
        }
        if let Some((key, anchor_x)) = self.state.open_app_menu.take()
            && can_open_overlay
        {
            let same_open = self
                .app_menu_child
                .as_ref()
                .is_some_and(|(active, _)| *active == key);
            self.close_panel_overlays();
            if !same_open {
                let args = vec![
                    "--app-menu".to_owned(),
                    key.clone(),
                    anchor_x.to_string(),
                ];
                match self.state.spawn_shell_args(&args) {
                    Ok(child) => self.app_menu_child = Some((key, child)),
                    Err(err) => eprintln!("Could not launch AstraOS App Menu: {err}"),
                }
            }
        }
        if let Some((service, menu_path, anchor_x)) = self.state.open_tray_menu.take()
            && can_open_overlay
        {
            let same_open = self
                .tray_menu_child
                .as_ref()
                .is_some_and(|(active, _)| *active == service);
            self.close_panel_overlays();
            if !same_open {
                let args = vec![
                    "--tray-menu".to_owned(),
                    service.clone(),
                    menu_path,
                    anchor_x.to_string(),
                ];
                match self.state.spawn_shell_args(&args) {
                    Ok(child) => self.tray_menu_child = Some((service, child)),
                    Err(err) => eprintln!("Could not launch AstraOS Tray Menu: {err}"),
                }
            }
        }
        if self.state.open_about {
            self.state.open_about = false;
            if !self.state.greeter_mode && !self.state.lock_active {
                match self.state.spawn_shell_mode("--about") {
                    Ok(process) => self.children.push(process),
                    Err(error) => eprintln!("Could not launch About AstraOS: {error}"),
                }
            }
        }
        if let Some((kind, anchor_x)) = self.state.open_status_popup.take()
            && can_open_overlay
        {
            let same_open = self
                .status_popup_child
                .as_ref()
                .is_some_and(|(active, _)| *active == kind);
            self.close_panel_overlays();
            if !same_open {
                let args = vec![
                    "--status-popup".to_owned(),
                    kind.clone(),
                    anchor_x.to_string(),
                ];
                match self.state.spawn_shell_args(&args) {
                    Ok(child) => self.status_popup_child = Some((kind, child)),
                    Err(err) => eprintln!("Could not launch AstraOS status popup: {err}"),
                }
            }
        }
        if let Some(mode) = self.state.open_screenshot.take()
            && can_open_overlay
        {
            if self.screenshot_child.is_some() && mode == "toggle" {
                if let Some(child) = self.screenshot_child.take() {
                    self.kill_async(child);
                }
            } else {
                self.close_panel_overlays();
                if let Some(child) = self.screenshot_child.take() {
                    self.kill_async(child);
                }
                let args = if mode == "toggle" {
                    vec!["--screenshot".to_owned()]
                } else {
                    vec!["--screenshot".to_owned(), mode]
                };
                match self.state.spawn_shell_args(&args) {
                    Ok(child) => self.screenshot_child = Some(child),
                    Err(err) => eprintln!("Could not launch AstraOS Screenshot: {err}"),
                }
            }
        }
        let control = std::mem::take(&mut self.state.open_quick_settings);
        let center = std::mem::take(&mut self.state.open_notification_center);
        if std::mem::take(&mut self.state.open_notification_banner) {
            self.pending_banner = Some(std::time::Instant::now());
        }
        if !can_open_overlay || center || self.notification_center_child.is_some() {
            self.pending_banner = None;
        }
        if (control || center || self.pending_banner.is_some()) && can_open_overlay {
            if control {
                let already = self.quick_settings_child.is_some();
                self.close_panel_overlays();
                if !already {
                    match self.state.spawn_shell_mode("--control-center") {
                        Ok(child) => self.quick_settings_child = Some(child),
                        Err(err) => eprintln!("Could not launch AstraOS control center: {err}"),
                    }
                }
            } else if center {
                let already = self.notification_center_child.is_some();
                self.close_panel_overlays();
                if !already {
                    match self.state.spawn_shell_mode("--notification-center") {
                        Ok(child) => self.notification_center_child = Some(child),
                        Err(err) => {
                            eprintln!("Could not launch AstraOS notification center: {err}")
                        }
                    }
                }
            } else if self.active_panel_overlay_name().is_none()
                && self
                    .pending_banner
                    .take()
                    .is_some_and(|at| at.elapsed().as_secs() < 5)
                && self.notification_banner_child.is_none()
            {
                match self.state.spawn_shell_mode("--notification-banner") {
                    Ok(child) => self.notification_banner_child = Some(child),
                    Err(err) => {
                        eprintln!("Could not launch AstraOS notification banner: {err}")
                    }
                }
            }
        }
        let active_overlay = self.active_panel_overlay_name();
        self.state.set_active_panel_overlay(active_overlay);
        self.state.publish_panel();
        if self
            .lock_child
            .as_mut()
            .is_some_and(|child| !matches!(child.try_wait(), Ok(None)))
        {
            self.lock_child = None;
            if self.state.lock_active && self.lock_respawn_attempts < 5 {
                self.lock_respawn_attempts += 1;
                eprintln!(
                    "AstraOS Lock exited while session remained locked; respawning ({}/5)",
                    self.lock_respawn_attempts
                );
                match self.state.spawn_shell_mode("--lock") {
                    Ok(process) => self.lock_child = Some(process),
                    Err(error) => eprintln!("Could not respawn AstraOS Lock: {error}"),
                }
            }
        }
        if !self.state.lock_active {
            self.lock_respawn_attempts = 0;
        }
        if self.state.open_lock {
            self.state.open_lock = false;
            if !self.state.greeter_mode && !self.state.lock_active && self.lock_child.is_none() {
                self.lock_respawn_attempts = 0;
                match self.state.spawn_shell_mode("--lock") {
                    Ok(process) => self.lock_child = Some(process),
                    Err(error) => eprintln!("Could not launch AstraOS Lock: {error}"),
                }
            }
        }
        if std::mem::take(&mut self.state.pending_suspend) && !self.state.greeter_mode {
            let wait_for_lock = self.lock_child.is_some() && !self.state.lock_active;
            std::thread::spawn(move || {
                if wait_for_lock {
                    std::thread::sleep(Duration::from_millis(150));
                }
                let _ = std::process::Command::new("systemctl")
                    .arg("suspend")
                    .status();
            });
        }
        let pending = std::mem::take(&mut self.state.pending_spawns);
        for (program, args) in pending {
            if !self.state.greeter_mode && !self.state.lock_active {
                match self.state.spawn_client_command(&program, &args) {
                    Ok(process) => self.children.push(process),
                    Err(error) => eprintln!("Could not spawn {program}: {error}"),
                }
            }
        }
        Ok(())
    }
}

struct CompositorOptions {
    use_drm: bool,
    panel: bool,
    autostart_cmds: Vec<String>,
    exec_cmd: Option<Vec<String>>,
    exit_with_client: bool,
}

fn parse_args_from<I: IntoIterator<Item = String>>(
    args: I,
) -> Result<CompositorOptions, Box<dyn Error>> {
    let args: Vec<String> = args.into_iter().collect();
    let mut use_drm = false;
    let mut panel = false;
    let mut backend_set = false;
    let mut exit_with_client = false;
    let mut autostart_cmds = Vec::new();
    let mut exec_cmd: Option<Vec<String>> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--nested" => {
                if backend_set {
                    return Err("Only one backend (--nested or --drm) may be specified".into());
                }
                use_drm = false;
                backend_set = true;
                i += 1;
            }
            "--drm" => {
                if backend_set {
                    return Err("Only one backend (--nested or --drm) may be specified".into());
                }
                use_drm = true;
                backend_set = true;
                i += 1;
            }
            "--panel" => {
                panel = true;
                i += 1;
            }
            "--exit-with-client" => {
                exit_with_client = true;
                i += 1;
            }
            "--autostart" => {
                let Some(prog) = args.get(i + 1) else {
                    return Err("--autostart requires a program".into());
                };
                autostart_cmds.push(prog.clone());
                i += 2;
            }
            "--exec" => {
                if i + 1 >= args.len() {
                    return Err("--exec requires a command".into());
                }
                exec_cmd = Some(args[i + 1..].to_vec());
                break;
            }
            other => {
                return Err(format!(
                    "Unknown argument {other}. Usage: astra-compositor [--nested|--drm] [--panel] [--exit-with-client] [--autostart PROGRAM] [--exec PROGRAM [ARGS...]]"
                ).into());
            }
        }
    }
    Ok(CompositorOptions {
        use_drm,
        panel,
        autostart_cmds,
        exec_cmd,
        exit_with_client,
    })
}

fn parse_args() -> Result<CompositorOptions, Box<dyn Error>> {
    parse_args_from(std::env::args().skip(1))
}

fn main() -> AppResult {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let opts = parse_args()?;
    let mut event_loop = EventLoop::try_new()?;
    let socket = opts.use_drm.then_some("wayland-astraos");
    let panel_events = if opts.panel {
        let (tx, rx) = channel::channel();
        let handle = event_loop.handle();
        event_loop
            .handle()
            .insert_source(rx, move |event, _, data: &mut CalloopData| {
                if let channel::Event::Msg(uptime) = event
                    && data.state.running
                {
                    if let Some(delay) = data.panel_restart.after_exit(uptime) {
                        if let Err(error) =
                            handle.insert_source(Timer::from_duration(delay), |_, _, data| {
                                if data.state.running {
                                    data.launch_panel();
                                }
                                TimeoutAction::Drop
                            })
                        {
                            eprintln!("Could not schedule AstraOS panel restart: {error}");
                        }
                    } else {
                        eprintln!("AstraOS panel stopped after repeated failures");
                    }
                }
            })
            .map_err(|error| error.error)?;
        Some(tx)
    } else {
        None
    };
    let mut data = CalloopData {
        wallpaper: wallpaper::DesktopWallpaper::default(),
        state: Astra::new(
            &mut event_loop,
            Display::new()?,
            socket,
            opts.exit_with_client,
        )?,
        children: Vec::new(),
        autostart_cmds: opts.autostart_cmds,
        exec_cmd: opts.exec_cmd,
        exec_launched: false,
        exec_child: None,
        panel_events,
        panel_restart: PanelRestart::default(),
        dock_child: None,
        launcher_child: None,
        lock_child: None,
        lock_respawn_attempts: 0,
        system_menu_child: None,
        app_menu_child: None,
        tray_menu_child: None,
        dock_menu_child: None,
        quick_settings_child: None,
        notification_center_child: None,
        notification_banner_child: None,
        screenshot_child: None,
        pending_banner: None,
        status_popup_child: None,
        reaping_children: Vec::new(),
        exit_with_client: opts.exit_with_client,
    };
    wallpaper::DesktopWallpaper::start(event_loop.handle(), &mut data);
    data.state.init_xwayland(event_loop.handle());
    data.state.publish_activation_environment();
    if opts.use_drm {
        drm::run(&mut event_loop, &mut data)
    } else {
        nested::run(&mut event_loop, &mut data)
    }
}

#[cfg(test)]
pub(crate) fn test_calloop_data(state: Astra) -> CalloopData {
    CalloopData {
        wallpaper: wallpaper::DesktopWallpaper::default(),
        state,
        children: Vec::new(),
        autostart_cmds: Vec::new(),
        exec_cmd: None,
        exec_launched: false,
        exec_child: None,
        panel_events: None,
        panel_restart: PanelRestart::default(),
        dock_child: None,
        launcher_child: None,
        lock_child: None,
        lock_respawn_attempts: 0,
        system_menu_child: None,
        app_menu_child: None,
        tray_menu_child: None,
        dock_menu_child: None,
        quick_settings_child: None,
        notification_center_child: None,
        notification_banner_child: None,
        screenshot_child: None,
        pending_banner: None,
        status_popup_child: None,
        reaping_children: Vec::new(),
        exit_with_client: false,
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, PanelRestart, parse_args_from};

    #[test]
    fn panel_restarts_are_bounded_and_reset_after_a_stable_run() {
        let mut restart = PanelRestart::default();
        for milliseconds in [250, 500, 1000, 2000, 4000] {
            assert_eq!(
                restart.after_exit(Duration::ZERO),
                Some(Duration::from_millis(milliseconds))
            );
        }
        assert_eq!(restart.after_exit(Duration::ZERO), None);
        assert_eq!(
            restart.after_exit(Duration::from_secs(30)),
            Some(Duration::from_millis(250))
        );
    }

    #[test]
    fn parses_drm_greeter_exec_arguments() {
        let opts = parse_args_from(
            [
                "--drm",
                "--exit-with-client",
                "--exec",
                "/usr/bin/astra-greeter",
                "--locale",
                "uk",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .unwrap();
        assert!(opts.use_drm);
        assert!(opts.exit_with_client);
        assert_eq!(
            opts.exec_cmd.unwrap(),
            vec!["/usr/bin/astra-greeter", "--locale", "uk"]
        );
    }

    #[test]
    fn rejects_conflicting_backends_or_empty_exec() {
        assert!(parse_args_from(["--nested", "--drm"].into_iter().map(str::to_owned)).is_err());
        assert!(parse_args_from(["--exec"].into_iter().map(str::to_owned)).is_err());
    }
}
