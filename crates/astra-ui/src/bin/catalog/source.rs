use std::{
    error::Error,
    fs::{self, File},
    io::BufReader,
    path::Path,
    process::Command,
};

use astra_ui::{OffscreenSurface, Rect, ThemeMode, render_offscreen};

use super::{Request, entries::Preview, specimens};

pub fn render(request: Request) -> Result<OffscreenSurface, Box<dyn Error>> {
    use super::super::{
        CatalogApp, render_centers_catalog, render_dock_catalog, render_launcher_catalog,
        render_panel_catalog, render_password_catalog, render_session_screen_catalog,
        render_stage4_catalog, render_status_icons_catalog,
    };
    let Request {
        selection,
        theme,
        locale,
    } = request;
    let mode = theme;
    let scale = 1;
    match selection.entry().preview {
        Preview::Controls(dialog) => {
            let size = (1024, 768);
            let app = CatalogApp::new(size, mode, locale.to_owned(), dialog, true);
            render_offscreen(size.0, size.1, scale, |canvas| {
                app.render(canvas);
            })
        }
        Preview::Windows => render_stage4_catalog((1120, 880), scale, mode, locale),
        Preview::Menus => specimens::menus(mode, locale),
        Preview::Panel => render_panel_catalog(scale, mode, locale),
        Preview::Dock => render_dock_catalog(scale, mode, locale),
        Preview::Launcher => render_launcher_catalog(scale, mode, locale),
        Preview::Centers => render_centers_catalog((1024, 816), scale, mode, locale),
        Preview::StatusIcons => render_status_icons_catalog(scale, mode),
        Preview::Symbols => specimens::symbols(mode),
        Preview::AppIcons => specimens::app_icons(mode),
        Preview::Cursors => specimens::cursors(mode),
        Preview::Password(state) => {
            render_password_catalog((720, 440), scale, mode, locale, state, None)
        }
        Preview::Session { locked, state } => {
            render_session_screen_catalog((1280, 800), scale, mode, locale, locked, state)
        }
        Preview::Installer(step) => app_snapshot(
            "astra-installer",
            &["--mock-disks", "--step", step],
            None,
            request,
        ),
        Preview::App { binary, args, crop } => app_snapshot(binary, args, crop, request),
    }
}

fn app_snapshot(
    binary: &str,
    args: &[&str],
    crop: Option<Rect>,
    request: Request,
) -> Result<OffscreenSurface, Box<dyn Error>> {
    let temp = tempfile::Builder::new()
        .prefix("astra-catalog-")
        .tempdir()?;
    let snapshot = temp.path().join("preview.png");
    let config = temp.path().join("config");
    let data = temp.path().join("data");
    let exe = std::env::current_exe()?.with_file_name(binary);
    let mode = match request.theme {
        ThemeMode::Light => "light",
        ThemeMode::Dark => "dark",
    };
    let mut command = Command::new(&exe);
    command.args(args);
    if binary == "astra-shell" && args.contains(&"--screenshot-preview") {
        let sample = temp.path().join("sample-screenshot.png");
        let theme = astra_ui::Theme::for_mode(request.theme);
        let sample_surface = render_offscreen(480, 300, 1, |canvas| {
            canvas.showcase_wallpaper(Rect(0, 0, 480, 300), 0);
            canvas.card(Rect(56, 44, 368, 212), 14, theme, true, false);
            canvas.rounded(Rect(76, 66, 12, 12), 6, astra_ui::Color(255, 95, 86));
            canvas.rounded(Rect(96, 66, 12, 12), 6, astra_ui::Color(255, 189, 46));
            canvas.rounded(Rect(116, 66, 12, 12), 6, astra_ui::Color(39, 201, 63));
            canvas.rounded(Rect(76, 102, 220, 14), 7, theme.accent);
            canvas.rounded(Rect(76, 130, 316, 10), 5, theme.border);
            canvas.rounded(Rect(76, 152, 276, 10), 5, theme.border);
            canvas.rounded(Rect(76, 174, 294, 10), 5, theme.border);
        })?;
        sample_surface.save_png(&sample)?;
        command.arg(&sample);
    }
    command
        .args(["--theme", mode, "--locale", request.locale, "--snapshot"])
        .arg(&snapshot)
        .env("XDG_CONFIG_HOME", config)
        .env("XDG_DATA_HOME", &data)
        .env("USER", "danylo")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .env_remove("ASTRA_COMPOSITOR_CTL")
        .env_remove("GREETD_SOCK");
    if binary == "astra-files" {
        let directory = temp.path().join("Astra Lab");
        fs::create_dir(&directory)?;
        for name in ["Documents", "Проєкти", "Pictures"] {
            fs::create_dir(directory.join(name))?;
        }
        fs::write(directory.join("README.md"), "# Astra Lab\n")?;
        fs::write(directory.join("Нотатки.txt"), "AstraOS\n")?;
        fs::write(directory.join("report.pdf"), [])?;
        if args.contains(&"--trash") {
            fs::create_dir_all(data.join("Trash/files"))?;
            fs::write(data.join("Trash/files/old-notes.txt"), "Catalog sample\n")?;
        }
        command.arg(directory);
    }
    let output = command
        .output()
        .map_err(|err| format!("{}: {err}", exe.display()))?;
    if !output.status.success() {
        return Err(format!(
            "{binary}: {} {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .into());
    }
    let surface = read_png(&snapshot)?;
    Ok(match crop {
        Some(rect) => crop_surface(&surface, rect),
        None => surface,
    })
}

fn read_png(path: &Path) -> Result<OffscreenSurface, Box<dyn Error>> {
    let mut decoder = png::Decoder::new(BufReader::new(File::open(path)?));
    decoder.set_limits(png::Limits {
        bytes: 32 * 1024 * 1024,
    });
    let mut reader = decoder.read_info()?;
    if reader.info().width > 4096 || reader.info().height > 4096 {
        return Err("AstraOS snapshot exceeds 4096 pixels".into());
    }
    let mut raw = vec![0; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut raw)?;
    if frame.color_type != png::ColorType::Rgb || frame.bit_depth != png::BitDepth::Eight {
        return Err("expected an RGB snapshot from AstraOS".into());
    }
    let mut pixels = Vec::with_capacity((frame.width * frame.height * 4) as usize);
    for rgb in raw[..frame.buffer_size()].as_chunks::<3>().0 {
        pixels.extend_from_slice(&[rgb[2], rgb[1], rgb[0], 255]);
    }
    Ok(OffscreenSurface {
        width: frame.width as i32,
        height: frame.height as i32,
        scale: 1,
        pixels,
    })
}

fn crop_surface(surface: &OffscreenSurface, rect: Rect) -> OffscreenSurface {
    let rect = rect.intersection(Rect(0, 0, surface.width, surface.height));
    let count = (rect.2 * 4) as usize;
    let mut pixels = Vec::with_capacity(count * rect.3 as usize);
    for y in rect.1..rect.1 + rect.3 {
        let start = ((y * surface.width + rect.0) * 4) as usize;
        pixels.extend_from_slice(&surface.pixels[start..start + count]);
    }
    OffscreenSurface {
        width: rect.2,
        height: rect.3,
        scale: surface.scale,
        pixels,
    }
}
