use std::{
    io,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use alacritty_terminal::{
    Term,
    event::{Event, EventListener, WindowSize},
    event_loop::{EventLoop, EventLoopSender, Msg},
    grid::Dimensions,
    sync::FairMutex,
    term::{Config, TermMode},
    tty,
};
use astra_ui::channel::Sender;

pub const CELL_WIDTH: i32 = 9;
pub const CELL_HEIGHT: i32 = 19;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub cols: usize,
    pub rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

impl Size {
    fn window(self) -> WindowSize {
        WindowSize {
            num_lines: self.rows as u16,
            num_cols: self.cols as u16,
            cell_width: CELL_WIDTH as u16,
            cell_height: CELL_HEIGHT as u16,
        }
    }
}

#[derive(Clone)]
pub struct Listener {
    id: u64,
    sender: Sender<(u64, Event)>,
    wake_pending: Arc<AtomicBool>,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        if matches!(event, Event::Wakeup) && self.wake_pending.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = self.sender.send((self.id, event));
    }
}

pub struct Session {
    pub id: u64,
    pub title: Option<String>,
    pub terminal: Arc<FairMutex<Term<Listener>>>,
    sender: EventLoopSender,
    wake_pending: Arc<AtomicBool>,
}

impl Session {
    pub fn open(
        id: u64,
        size: Size,
        directory: Option<&Path>,
        command: Option<&[String]>,
        sender: Sender<(u64, Event)>,
    ) -> io::Result<Self> {
        let shell = command
            .and_then(|parts| parts.split_first())
            .map(|(prog, args)| tty::Shell::new(prog.clone(), args.to_vec()));
        let options = tty::Options {
            shell,
            working_directory: directory.map(Path::to_owned),
            env: [
                ("TERM".into(), "xterm-256color".into()),
                ("COLORTERM".into(), "truecolor".into()),
            ]
            .into(),
            ..tty::Options::default()
        };
        let pty = tty::new(&options, size.window(), id)?;
        let wake_pending = Arc::new(AtomicBool::new(false));
        let listener = Listener {
            id,
            sender,
            wake_pending: wake_pending.clone(),
        };
        let terminal = Arc::new(FairMutex::new(Term::new(
            Config::default(),
            &size,
            listener.clone(),
        )));
        let event_loop = EventLoop::new(terminal.clone(), listener, pty, false, false)?;
        let sender = event_loop.channel();
        event_loop.spawn();
        Ok(Self {
            id,
            title: None,
            terminal,
            sender,
            wake_pending,
        })
    }

    pub fn acknowledge_wake(&self) {
        self.wake_pending.store(false, Ordering::Release);
    }

    pub fn resize(&self, size: Size) {
        self.terminal.lock().resize(size);
        let _ = self.sender.send(Msg::Resize(size.window()));
    }

    pub fn input(&self, bytes: Vec<u8>) {
        let _ = self.sender.send(Msg::Input(bytes.into()));
    }

    pub fn paste(&self, text: String) {
        if self
            .terminal
            .lock()
            .mode()
            .contains(TermMode::BRACKETED_PASTE)
        {
            self.input(format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")).into_bytes());
        } else {
            self.input(text.replace("\r\n", "\r").replace('\n', "\r").into_bytes());
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.sender.send(Msg::Shutdown);
    }
}
