//! The game's window.

use crate::{input, settings};
use fod_render::{Shots, Size};
use fod_runtime::{game, gcm, pointer, report, screen};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

pub struct Play<F: FnOnce()> {
    pub user: PathBuf,
    pub shots: Option<Shots>,
    /// Starts the game, once there is something to draw on.
    pub begin: Option<F>,
    window: Option<Arc<Window>>,
    size: Size,
    /// The game has the keyboard and the mouse, until F10 or another window takes them.
    playing: bool,
    /// The mouse is hidden and turns the soldier. In a menu it is an ordinary one.
    held: bool,
    /// Where it is in the window.
    mouse: (f64, f64),
    alt: bool,
}

pub fn run<F: FnOnce()>(user: PathBuf, shots: Option<Shots>, begin: F) -> Result<(), Box<dyn std::error::Error>> {
    let mut play = Play {
        user,
        shots,
        begin: Some(begin),
        window: None,
        size: Arc::new(AtomicU64::new(0)),
        playing: true,
        held: false,
        mouse: (0.0, 0.0),
        alt: false,
    };
    EventLoop::new()?.run_app(&mut play)?;
    Ok(())
}

fn pack(width: u32, height: u32) -> u64 {
    u64::from(width) << 32 | u64::from(height)
}

impl<F: FnOnce()> Play<F> {
    /// Gives the mouse to the soldier or to the menus.
    fn hold(&mut self, yes: bool) {
        let Some(w) = &self.window else { return };
        if yes == self.held {
            return;
        }
        if yes {
            let _ = w.set_cursor_grab(CursorGrabMode::Locked).or_else(|_| w.set_cursor_grab(CursorGrabMode::Confined));
        } else {
            let _ = w.set_cursor_grab(CursorGrabMode::None);
        }
        w.set_cursor_visible(!yes);
        self.held = yes;
    }

    /// The window may be on another screen than before.
    fn screen(&self) {
        screen::set(self.window.as_ref().and_then(|w| w.current_monitor()).and_then(|m| m.name()));
    }

    /// The game has the keyboard and the mouse, or not.
    fn play(&mut self, yes: bool) {
        self.playing = yes;
        self.hold(yes && !game::menu() && !settings::open());
        if !yes {
            input::let_go();
        }
    }

    /// Tells the menus where in the picture the mouse is.
    fn point(&self) {
        let Some(size) = self.window.as_ref().map(|w| w.inner_size()) else { return };
        let (w, h) = (f64::from(size.width.max(1)), f64::from(size.height.max(1)));
        // As fod-render puts it in the window: 16 to 9, in the middle, unless the player wants it wide.
        let (pw, ph) = if settings::wide() { (w, h) } else { (w.min(h * 16.0 / 9.0), h.min(w * 9.0 / 16.0)) };
        pointer::point((self.mouse.0 - (w - pw) / 2.0) / pw, (self.mouse.1 - (h - ph) / 2.0) / ph);
    }

    fn open(&mut self, events: &ActiveEventLoop) -> Result<(), Box<dyn std::error::Error>> {
        let options = settings::shared();
        let full = options.lock().unwrap_or_else(PoisonError::into_inner).settings.full_screen;
        let look = fod_icon::with_icon(Window::default_attributes())
            .with_title("Friends of Duty")
            .with_inner_size(LogicalSize::new(1280, 720))
            .with_min_inner_size(LogicalSize::new(320, 180))
            .with_fullscreen(full.then_some(Fullscreen::Borderless(None)));
        let window = Arc::new(events.create_window(look)?);
        let size = window.inner_size();
        self.size.store(pack(size.width, size.height), Relaxed);
        let screen =
            fod_render::Screen::new(window.clone(), self.size.clone(), options, self.user.clone(), self.shots.take())?;
        gcm::set_renderer(Box::new(screen));
        settings::window(window.clone());
        self.window = Some(window);
        self.screen();
        if let Some(begin) = self.begin.take() {
            begin();
        }
        Ok(())
    }
}

impl<F: FnOnce()> ApplicationHandler for Play<F> {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.window.is_none()
            && let Err(e) = self.open(events)
        {
            report::log(&format!("STOPPED: {e}"));
            std::process::exit(1);
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let WindowEvent::Focused(yes) = event {
            settings::front(yes);
        }
        match event {
            WindowEvent::CloseRequested => settings::quit(),
            WindowEvent::Resized(s) => {
                self.size.store(pack(s.width, s.height), Relaxed);
                self.screen();
            }
            WindowEvent::Moved(_) => self.screen(),
            WindowEvent::Focused(false) => self.play(false),
            WindowEvent::Focused(true) if game::menu() => self.play(true),
            WindowEvent::CursorMoved { position, .. } if !self.held => {
                self.mouse = (position.x, position.y);
                if !settings::point(position.x, position.y) {
                    self.point();
                }
            }
            WindowEvent::ModifiersChanged(m) => self.alt = m.state().alt_key(),
            WindowEvent::MouseInput { state, button, .. } => {
                if self.playing {
                    input::press(input::Key::Mouse(button), state == ElementState::Pressed);
                } else if state == ElementState::Pressed {
                    self.play(true);
                }
            }
            WindowEvent::MouseWheel { delta, .. } if self.playing => {
                let y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(y),
                    MouseScrollDelta::PixelDelta(d) => d.y,
                };
                if y != 0.0 {
                    input::wheel(y > 0.0);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else { return };
                let down = event.state == ElementState::Pressed;
                match code {
                    KeyCode::F11 | KeyCode::Enter if down && !event.repeat && (code == KeyCode::F11 || self.alt) => {
                        settings::full_screen();
                    }
                    KeyCode::F12 => {
                        if down && !event.repeat {
                            fod_render::take_picture();
                            game::command("viewpos");
                        }
                    }
                    // Gives the mouse back.
                    KeyCode::F10 if down => self.play(!self.playing),
                    _ => input::press(input::Key::Board(code), down),
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        // The game opens and closes its menus by itself.
        self.hold(self.playing && !game::menu() && !settings::open());
        events.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(10)));
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = event
            && self.held
        {
            game::mouse(delta.0, delta.1);
        }
    }
}
