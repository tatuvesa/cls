//! Idle timer notifications via Wayland's `ext-idle-notify-v1`.
//! Connects only when at least one idle timer is non-zero and not inhibited.

use std::cell::RefCell;
use std::os::fd::AsRawFd;
use std::rc::Rc;

use gtk4::glib;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleStage {
    Dim,
    Blackout,
    Lock,
    Dpms,
    Suspend,
}

#[derive(Debug, Clone, Copy)]
pub enum IdleEvent {
    Idled(IdleStage),
    Resumed(IdleStage),
}

#[derive(Default)]
struct State {
    events: Vec<IdleEvent>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(_: &mut Self, _: &WlSeat, _: wayland_client::protocol::wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ExtIdleNotifierV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ExtIdleNotifierV1,
        _: wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotificationV1, IdleStage> for State {
    fn event(
        state: &mut Self,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        stage: &IdleStage,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_idle_notification_v1::Event::Idled => state.events.push(IdleEvent::Idled(*stage)),
            ext_idle_notification_v1::Event::Resumed => state.events.push(IdleEvent::Resumed(*stage)),
            _ => {}
        }
    }
}

struct Conn {
    conn: Connection,
    queue: RefCell<EventQueue<State>>,
    state: RefCell<State>,
    qh: QueueHandle<State>,
    notifier: ExtIdleNotifierV1,
    seat: WlSeat,
    notifications: RefCell<Vec<ExtIdleNotificationV1>>,
    watch: RefCell<Option<glib::SourceId>>,
}

impl Conn {
    fn connect() -> Result<Rc<Self>, String> {
        let conn = Connection::connect_to_env().map_err(|e| format!("no Wayland connection: {e}"))?;
        let (globals, queue) = registry_queue_init::<State>(&conn).map_err(|e| e.to_string())?;
        let qh = queue.handle();
        let seat: WlSeat = globals.bind(&qh, 1..=1, ()).map_err(|e| format!("no seat: {e}"))?;
        let notifier: ExtIdleNotifierV1 = globals
            .bind(&qh, 1..=1, ())
            .map_err(|_| "compositor does not offer ext-idle-notify-v1".to_owned())?;
        conn.flush().map_err(|e| e.to_string())?;
        Ok(Rc::new(Self {
            conn,
            queue: RefCell::new(queue),
            state: RefCell::default(),
            qh,
            notifier,
            seat,
            notifications: RefCell::default(),
            watch: RefCell::default(),
        }))
    }

    fn set_timers(&self, timers: &[(u32, IdleStage)]) {
        for n in self.notifications.borrow_mut().drain(..) {
            n.destroy();
        }
        for &(mins, stage) in timers {
            if mins > 0 {
                let ms = mins.saturating_mul(60_000);
                let n = self.notifier.get_idle_notification(ms, &self.seat, &self.qh, stage);
                self.notifications.borrow_mut().push(n);
            }
        }
        let _ = self.conn.flush();
    }

    fn dispatch(&self) -> Result<Vec<IdleEvent>, String> {
        let mut queue = self.queue.borrow_mut();
        let mut state = self.state.borrow_mut();
        if let Some(guard) = queue.prepare_read() {
            match guard.read() {
                Ok(_) => {}
                Err(wayland_client::backend::WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        queue.dispatch_pending(&mut state).map_err(|e| e.to_string())?;
        let _ = self.conn.flush();
        Ok(std::mem::take(&mut state.events))
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        if let Some(id) = self.watch.borrow_mut().take() {
            id.remove();
        }
        for n in self.notifications.borrow_mut().drain(..) {
            n.destroy();
        }
    }
}

#[derive(Default)]
pub struct IdleWatcher {
    conn: RefCell<Option<Rc<Conn>>>,
}

impl IdleWatcher {
    pub fn configure(&self, timers: &[(u32, IdleStage)], on_event: impl Fn(IdleEvent) + 'static) {
        let any_active = timers.iter().any(|(m, _)| *m > 0);
        if !any_active {
            self.conn.borrow_mut().take();
            return;
        }
        if self.conn.borrow().is_none() {
            match Conn::connect() {
                Ok(c) => {
                    let fd = c.conn.backend().poll_fd().as_raw_fd();
                    let weak = Rc::downgrade(&c);
                    let id = glib_unix::unix_fd_add_local(fd, glib::IOCondition::IN, move |_, _| {
                        let Some(c) = weak.upgrade() else {
                            return glib::ControlFlow::Break;
                        };
                        match c.dispatch() {
                            Ok(events) => {
                                for ev in events {
                                    on_event(ev);
                                }
                                glib::ControlFlow::Continue
                            }
                            Err(e) => {
                                eprintln!("cls: idle watcher stopped: {e}");
                                glib::ControlFlow::Break
                            }
                        }
                    });
                    *c.watch.borrow_mut() = Some(id);
                    *self.conn.borrow_mut() = Some(c);
                }
                Err(e) => {
                    eprintln!("cls: idle watcher unavailable: {e}");
                    return;
                }
            }
        }
        if let Some(c) = self.conn.borrow().as_ref() {
            c.set_timers(timers);
        }
    }
}
