use std::{
    io,
    path::{Path, PathBuf},
};

use astra_ui::wallpaper::{self, ConfiguredWallpaper, WallpaperImage};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            ImportMem,
            element::{
                Kind,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
            },
        },
    },
    reexports::calloop::{Interest, LoopHandle, Mode, PostAction, channel, generic::Generic},
    utils::{Logical, Rectangle, Size, Transform},
};

use crate::CalloopData;

pub struct WallpaperBuffer {
    buffer: MemoryRenderBuffer,
    size: Size<i32, Logical>,
}

impl WallpaperBuffer {
    fn from_image(image: WallpaperImage) -> Self {
        let (w, h) = image.size();
        let buffer = MemoryRenderBuffer::from_slice(
            image.rgba(),
            Fourcc::Abgr8888,
            (w as i32, h as i32),
            1,
            Transform::Normal,
            Some(vec![Rectangle::from_size((w as i32, h as i32).into())]),
        );
        Self {
            buffer,
            size: (w as i32, h as i32).into(),
        }
    }

    pub fn builtin(size: Size<i32, Logical>) -> Self {
        Self::from_image(WallpaperImage::builtin(
            size.w.max(1) as u32,
            size.h.max(1) as u32,
        ))
    }
}

type LoadedWallpaper = io::Result<Option<WallpaperBuffer>>;

#[derive(Default)]
pub struct DesktopWallpaper {
    current: Option<WallpaperBuffer>,
    loading: bool,
    reload_pending: bool,
}

impl DesktopWallpaper {
    pub fn start(handle: LoopHandle<'_, CalloopData>, data: &mut CalloopData) {
        if data.state.greeter_mode {
            return;
        }
        let Some(path) = wallpaper::configured_path() else {
            return;
        };
        let (sender, receiver) = channel::channel();
        let load_path = path.clone();
        let load_sender = sender.clone();
        let installed = handle.insert_source(receiver, move |event, _, data| {
            let channel::Event::Msg(result) = event else {
                return;
            };
            data.wallpaper.loading = false;
            if std::mem::take(&mut data.wallpaper.reload_pending) {
                data.wallpaper.reload(&load_path, &load_sender);
                return;
            }
            match result {
                Ok(image) => {
                    data.wallpaper.current = image;
                    data.state.needs_redraw = true;
                }
                Err(error) => eprintln!("Could not load desktop wallpaper: {error}"),
            }
        });
        if let Err(error) = installed {
            eprintln!(
                "Could not register desktop wallpaper loader: {}",
                error.error
            );
            return;
        }

        match wallpaper::watch(&path) {
            Ok(fd) => {
                let watch_path = path.clone();
                let watch_sender = sender.clone();
                let watched = handle.insert_source(
                    Generic::new(fd, Interest::READ, Mode::Level),
                    move |_, fd, data| {
                        if wallpaper::wallpaper_changed(&**fd) {
                            data.wallpaper.reload(&watch_path, &watch_sender);
                        }
                        Ok(PostAction::Continue)
                    },
                );
                if let Err(error) = watched {
                    eprintln!(
                        "Could not register desktop wallpaper watch: {}",
                        error.error
                    );
                }
            }
            Err(error) => eprintln!("Could not watch desktop wallpaper: {error}"),
        }
        data.wallpaper.reload(&path, &sender);
    }

    fn reload(&mut self, path: &Path, sender: &channel::Sender<LoadedWallpaper>) {
        if self.loading {
            self.reload_pending = true;
            return;
        }
        let path = PathBuf::from(path);
        let sender = sender.clone();
        self.loading = true;
        std::thread::spawn(move || {
            let result = wallpaper::configured_wallpaper(&path).map(|configured| match configured {
                ConfiguredWallpaper::Default => None,
                ConfiguredWallpaper::Preset(preset) => {
                    Some(WallpaperBuffer::from_image(preset.render(1280, 800)))
                }
                ConfiguredWallpaper::Custom(image) => Some(WallpaperBuffer::from_image(image)),
            });
            let _ = sender.send(result);
        });
    }

    pub fn render<R: ImportMem>(
        &self,
        renderer: &mut R,
        builtin: &WallpaperBuffer,
        size: Size<i32, Logical>,
    ) -> Result<MemoryRenderBufferRenderElement<R>, R::Error>
    where
        R::TextureId: Send + Clone + 'static,
    {
        let (buffer, source) = if let Some(image) = &self.current {
            let (x, y, w, h) = wallpaper::cover_crop(
                (f64::from(image.size.w), f64::from(image.size.h)),
                (f64::from(size.w), f64::from(size.h)),
            );
            (image, Rectangle::new((x, y).into(), (w, h).into()))
        } else {
            (builtin, Rectangle::from_size(builtin.size.to_f64()))
        };
        MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            (0.0, 0.0),
            &buffer.buffer,
            None,
            Some(source),
            Some(size),
            Kind::Unspecified,
        )
    }
}
