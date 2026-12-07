//! The Wayland side of the clipboard: wlr-data-control, which lets the shell watch and set
//! the clipboard without having a focused window. It runs on its own Wayland connection,
//! read from the GTK main loop whenever the socket has data.

use std::cell::RefCell;
use std::collections::HashMap;
use std::os::fd::{AsFd, AsRawFd, OwnedFd, RawFd};

use wayland_client::backend::ObjectId;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, event_created_child};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self, ZwlrDataControlDeviceV1},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_offer_v1::{self, ZwlrDataControlOfferV1},
    zwlr_data_control_source_v1::{self, ZwlrDataControlSourceV1},
};

pub type Offer = ZwlrDataControlOfferV1;
pub type Source = ZwlrDataControlSourceV1;

pub enum Event {
    /// The clipboard changed: what is offered and in which MIME types; None when cleared.
    Selection(Option<(Offer, Vec<String>)>),
    /// A program wants what we put on the clipboard, as `mime`, written to the fd.
    Send(ObjectId, String, OwnedFd),
    /// Our clipboard content was replaced by someone else's.
    Cancelled(ObjectId),
    /// The compositor stopped the clipboard connection.
    Finished,
}

#[derive(Default)]
pub struct State {
    /// MIME types of offers announced but not yet made the selection.
    mimes: HashMap<ObjectId, Vec<String>>,
    events: Vec<Event>,
}

pub struct Wl {
    conn: Connection,
    queue: RefCell<EventQueue<State>>,
    state: RefCell<State>,
    qh: QueueHandle<State>,
    manager: ZwlrDataControlManagerV1,
    device: ZwlrDataControlDeviceV1,
    _seat: WlSeat,
}

impl Wl {
    pub fn connect() -> Result<Self, String> {
        let conn = Connection::connect_to_env().map_err(|e| format!("no Wayland connection: {e}"))?;
        let (globals, queue) = registry_queue_init::<State>(&conn).map_err(|e| e.to_string())?;
        let qh = queue.handle();
        let seat: WlSeat = globals.bind(&qh, 1..=1, ()).map_err(|e| format!("no seat: {e}"))?;
        let manager: ZwlrDataControlManagerV1 = globals
            .bind(&qh, 1..=2, ())
            .map_err(|_| "the compositor does not offer wlr-data-control".to_owned())?;
        let device = manager.get_data_device(&seat, &qh, ());
        conn.flush().map_err(|e| e.to_string())?;
        Ok(Self { conn, queue: RefCell::new(queue), state: RefCell::default(), qh, manager, device, _seat: seat })
    }

    pub fn fd(&self) -> RawFd {
        self.conn.backend().poll_fd().as_raw_fd()
    }

    /// Read whatever the compositor sent and return the events. Err when the connection broke.
    pub fn dispatch(&self) -> Result<Vec<Event>, String> {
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

    /// Ask for the offer's data as `mime`; read it from the returned pipe.
    pub fn receive(&self, offer: &Offer, mime: &str) -> Option<OwnedFd> {
        let (reader, writer) = std::io::pipe().ok()?;
        offer.receive(mime.to_owned(), writer.as_fd());
        let _ = self.conn.flush();
        drop(writer);
        Some(reader.into())
    }

    /// Put something on the clipboard, offered as `mimes`. Keep the source until it is
    /// cancelled; its `Send` events ask for the data.
    pub fn set_selection(&self, mimes: &[&str]) -> Source {
        let source = self.manager.create_data_source(&self.qh, ());
        for mime in mimes {
            source.offer((*mime).to_owned());
        }
        self.device.set_selection(Some(&source));
        let _ = self.conn.flush();
        source
    }

    pub fn flush(&self) {
        let _ = self.conn.flush();
    }
}

impl Drop for Wl {
    fn drop(&mut self) {
        self.device.destroy();
        self.manager.destroy();
        let _ = self.conn.flush();
    }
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
    fn event(_: &mut Self, _: &WlSeat, _: <WlSeat as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ZwlrDataControlManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ZwlrDataControlManagerV1,
        _: <ZwlrDataControlManagerV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlDeviceV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrDataControlDeviceV1,
        event: zwlr_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_data_control_device_v1::Event as E;
        match event {
            E::DataOffer { id } => {
                state.mimes.insert(id.id(), Vec::new());
            }
            E::Selection { id } => {
                let selection = id.map(|offer| {
                    let mimes = state.mimes.remove(&offer.id()).unwrap_or_default();
                    (offer, mimes)
                });
                state.events.push(Event::Selection(selection));
            }
            // Only the clipboard is remembered, not the middle-click selection.
            E::PrimarySelection { id } => {
                if let Some(offer) = id {
                    state.mimes.remove(&offer.id());
                    offer.destroy();
                }
            }
            E::Finished => state.events.push(Event::Finished),
            _ => {}
        }
    }

    event_created_child!(State, ZwlrDataControlDeviceV1, [
        zwlr_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ZwlrDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ZwlrDataControlOfferV1, ()> for State {
    fn event(
        state: &mut Self,
        offer: &ZwlrDataControlOfferV1,
        event: zwlr_data_control_offer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_data_control_offer_v1::Event::Offer { mime_type } = event {
            state.mimes.entry(offer.id()).or_default().push(mime_type);
        }
    }
}

impl Dispatch<ZwlrDataControlSourceV1, ()> for State {
    fn event(
        state: &mut Self,
        source: &ZwlrDataControlSourceV1,
        event: zwlr_data_control_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_data_control_source_v1::Event as E;
        match event {
            E::Send { mime_type, fd } => state.events.push(Event::Send(source.id(), mime_type, fd)),
            E::Cancelled => state.events.push(Event::Cancelled(source.id())),
            _ => {}
        }
    }
}
