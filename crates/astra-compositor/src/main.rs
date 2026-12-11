mod cursor;
mod decoration;
mod dock;
mod dock_glass;
mod drm;
mod grabs;
mod handlers;
mod input;
mod nested;
mod state;

use std::{error::Error, process::Child};

use smithay::reexports::{calloop::EventLoop, wayland_server::Display};
use state::Astra;

type AppResult<T = ()> = Result<T, Box<dyn Error>>;

struct CalloopData {
    state: Astra,
    children: Vec<Child>,
    autostart_cmds: Vec<String>,
    exec_cmd: Option<Vec<String>>,
    exec_launched: bool,
    exec_child: Option<Child>,
    dock_child: Option<Child>,
    launcher_child: Option<Child>,
    system_menu_child: Option<Child>,
    quick_settings_child: Option<Child>,
    notification_center_child: Option<Child>,
    notification_banner_child: Option<Child>,
    pending_banner: Option<std::time::Instant>,
    status_popup_child: Option<(String, Child)>,
    exit_with_client: bool,
}

impl CalloopData {
    fn reap_panel_overlays(&mut self) {
        for slot in [
            &mut self.system_menu_child,
            &mut self.quick_settings_child,
            &mut self.notification_center_child,
            &mut self.notification_banner_child,
        ] {
            if slot
                .as_mut()
                .is_some_and(|child| !matches!(child.try_wait(), Ok(None)))
            {
                *slot = None;
            }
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
        for slot in [
            &mut self.system_menu_child,
            &mut self.quick_settings_child,
            &mut self.notification_center_child,
            &mut self.notification_banner_child,
        ] {
            if let Some(mut child) = slot.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        if let Some((_, mut child)) = self.status_popup_child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if self.state.overlay_glass.take().is_some() {
            self.state.needs_redraw = true;
        }
    }

    fn active_panel_overlay_name(&self) -> Option<String> {
        if self.system_menu_child.is_some() {
            Some("system-menu".to_owned())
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
    fn launch_initial_client(&mut self) {
        if self.exec_launched {
            return;
        }
        self.exec_launched = true;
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
        if self.state.space.elements().count() != before_windows {
            self.state.dock_changed();
        }
        self.state.publish_dock();
        self.state.popups.cleanup();
        self.state.display_handle.flush_clients()?;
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
                let running = self
                    .launcher_child
                    .as_mut()
                    .is_some_and(|child| matches!(child.try_wait(), Ok(None)));
                if !running {
                    match self.state.spawn_shell_mode("--launcher") {
                        Ok(process) => self.launcher_child = Some(process),
                        Err(error) => eprintln!("Could not launch AstraOS Launcher: {error}"),
                    }
                }
            }
        }
        self.reap_panel_overlays();
        let can_open_overlay =
            !self.state.greeter_mode && !self.state.lock_active && !self.state.open_lock;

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
        if self.state.open_lock {
            self.state.open_lock = false;
            if !self.state.greeter_mode && !self.state.lock_active {
                match self.state.spawn_shell_mode("--lock") {
                    Ok(process) => self.children.push(process),
                    Err(error) => eprintln!("Could not launch AstraOS Lock: {error}"),
                }
            }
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
    autostart_cmds: Vec<String>,
    exec_cmd: Option<Vec<String>>,
    exit_with_client: bool,
}

fn parse_args_from<I: IntoIterator<Item = String>>(
    args: I,
) -> Result<CompositorOptions, Box<dyn Error>> {
    let args: Vec<String> = args.into_iter().collect();
    let mut use_drm = false;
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
                    "Unknown argument {other}. Usage: astra-compositor [--nested|--drm] [--exit-with-client] [--autostart PROGRAM] [--exec PROGRAM [ARGS...]]"
                ).into());
            }
        }
    }
    Ok(CompositorOptions {
        use_drm,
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
    let mut data = CalloopData {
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
        dock_child: None,
        launcher_child: None,
        system_menu_child: None,
        quick_settings_child: None,
        notification_center_child: None,
        notification_banner_child: None,
        pending_banner: None,
        status_popup_child: None,
        exit_with_client: opts.exit_with_client,
    };
    if opts.use_drm {
        drm::run(&mut event_loop, &mut data)
    } else {
        nested::run(&mut event_loop, &mut data)
    }
}

#[cfg(test)]
mod tests {
    use super::parse_args_from;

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
