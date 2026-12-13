//! The HTML on the system clipboard, read when the person pastes. Exact's Linux host hands a paste its plain text
//! only (a `ClipboardEvent` has no HTML), so on Linux the canvas asks the compositor itself for the `text/html` the
//! copying app offers, over the wlr data-control protocol, which hands the selection to a client with no surface of
//! its own. Elsewhere, and on a compositor without the protocol, a paste is its plain text.

/// The clipboard's HTML, or none when it has none or it cannot be read.
pub(crate) fn html() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        wayland::html()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(target_os = "linux")]
mod wayland {
    use std::io::Read as _;
    use std::os::fd::AsFd as _;
    use std::sync::mpsc;
    use std::time::Duration;

    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::{wl_registry, wl_seat};
    use wayland_client::{Connection, Dispatch, QueueHandle, event_created_child};
    use wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_device_v1::{self, ZwlrDataControlDeviceV1};
    use wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1;
    use wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_offer_v1::{self, ZwlrDataControlOfferV1};

    /// How long the copying app has to send its HTML. An app that holds the paste up longer is pasted as plain text;
    /// the read goes on in the background and its answer is dropped.
    const PATIENCE: Duration = Duration::from_millis(400);

    /// The MIME types of HTML, in the order they are asked for.
    const HTML: [&str; 2] = ["text/html", "text/html;charset=utf-8"];

    #[derive(Default)]
    struct Selection {
        /// Each offer the device announced, with its MIME types.
        offers: Vec<(ZwlrDataControlOfferV1, Vec<String>)>,
        /// The offer that holds the clipboard, once the device names it.
        current: Option<ZwlrDataControlOfferV1>,
    }

    pub(super) fn html() -> Option<String> {
        let connection = Connection::connect_to_env().ok()?;
        let (globals, mut queue) = registry_queue_init::<Selection>(&connection).ok()?;
        let handle = queue.handle();
        let seat: wl_seat::WlSeat = globals.bind(&handle, 1..=1, ()).ok()?;
        let manager: ZwlrDataControlManagerV1 = globals.bind(&handle, 1..=2, ()).ok()?;
        let device = manager.get_data_device(&seat, &handle, ());
        let mut selection = Selection::default();
        // The device names the current selection as it is made, before the roundtrip's reply.
        queue.roundtrip(&mut selection).ok()?;
        let offer = selection.current.take();
        let kind = offer.as_ref().and_then(|offer| {
            let (_, kinds) = selection.offers.iter().find(|(o, _)| o == offer)?;
            HTML.iter()
                .copied()
                .find(|html| kinds.iter().any(|k| k.eq_ignore_ascii_case(html)))
        });
        let html = offer
            .as_ref()
            .zip(kind)
            .and_then(|(offer, kind)| receive(&connection, offer, kind));
        for (offer, _) in selection.offers {
            offer.destroy();
        }
        device.destroy();
        manager.destroy();
        let _ = connection.flush();
        html
    }

    /// What the copying app sends for `kind`, read on a thread so that a slow app holds the paste up only so long.
    fn receive(connection: &Connection, offer: &ZwlrDataControlOfferV1, kind: &str) -> Option<String> {
        let (mut reader, writer) = std::io::pipe().ok()?;
        offer.receive(kind.to_owned(), writer.as_fd());
        connection.flush().ok()?;
        drop(writer);
        let (sender, answer) = mpsc::channel();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let read = reader.read_to_end(&mut bytes).map(|_| bytes);
            let _ = sender.send(read);
        });
        let bytes = answer.recv_timeout(PATIENCE).ok()?.ok()?;
        Some(text(&bytes))
    }

    /// The HTML's text: UTF-16 when it starts with a byte order mark, as some apps send it, else UTF-8.
    fn text(bytes: &[u8]) -> String {
        let utf16 = |little: bool| {
            let units: Vec<u16> = bytes[2..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&pair| {
                    if little {
                        u16::from_le_bytes(pair)
                    } else {
                        u16::from_be_bytes(pair)
                    }
                })
                .collect();
            String::from_utf16_lossy(&units)
        };
        match bytes {
            [0xff, 0xfe, ..] => utf16(true),
            [0xfe, 0xff, ..] => utf16(false),
            _ => String::from_utf8_lossy(bytes).into_owned(),
        }
    }

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Selection {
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

    impl Dispatch<wl_seat::WlSeat, ()> for Selection {
        fn event(_: &mut Self, _: &wl_seat::WlSeat, _: wl_seat::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        }
    }

    impl Dispatch<ZwlrDataControlManagerV1, ()> for Selection {
        fn event(
            _: &mut Self,
            _: &ZwlrDataControlManagerV1,
            _: <ZwlrDataControlManagerV1 as wayland_client::Proxy>::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<ZwlrDataControlDeviceV1, ()> for Selection {
        fn event(
            selection: &mut Self,
            _: &ZwlrDataControlDeviceV1,
            event: zwlr_data_control_device_v1::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                zwlr_data_control_device_v1::Event::DataOffer { id } => selection.offers.push((id, Vec::new())),
                zwlr_data_control_device_v1::Event::Selection { id } => selection.current = id,
                _ => {}
            }
        }

        event_created_child!(Selection, ZwlrDataControlDeviceV1, [
            zwlr_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ZwlrDataControlOfferV1, ()),
        ]);
    }

    impl Dispatch<ZwlrDataControlOfferV1, ()> for Selection {
        fn event(
            selection: &mut Self,
            offer: &ZwlrDataControlOfferV1,
            event: zwlr_data_control_offer_v1::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let zwlr_data_control_offer_v1::Event::Offer { mime_type } = event
                && let Some((_, kinds)) = selection.offers.iter_mut().find(|(o, _)| o == offer)
            {
                kinds.push(mime_type);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::text;

        #[test]
        fn utf8_html_reads_as_is() {
            assert_eq!(text("<b>é</b>".as_bytes()), "<b>é</b>");
        }

        #[test]
        fn utf16_html_with_a_byte_order_mark_is_decoded() {
            let bytes: Vec<u8> = [0xff, 0xfe]
                .into_iter()
                .chain("<b>é</b>".encode_utf16().flat_map(u16::to_le_bytes))
                .collect();
            assert_eq!(text(&bytes), "<b>é</b>");
        }
    }
}
