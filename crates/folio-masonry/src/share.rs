//! Two demos on one document: one listens, the other connects, and each
//! sends the other what its document gains.
//!
//! This is the smallest thing that shows sync at work: one peer, one
//! socket, every update a frame of its length and its bytes. A real host
//! has a server, more peers and a way back after a lost connection.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, Sender, channel};

use masonry::core::WidgetId;
use masonry_winit::app::{EventLoopProxy, MasonryUserEvent, WindowId};

/// What the network tells the window.
#[derive(Debug)]
pub enum Net {
    /// The other side is there and wants the whole document.
    Connected,
    /// An update from the other side.
    Update(Vec<u8>),
}

/// How the demo was asked to share.
pub enum Role {
    /// Wait for the other demo at this address.
    Listen(String),
    /// Go to the demo that waits at this address.
    Connect(String),
}

/// The largest update a frame may carry.
const MAX_FRAME: usize = 256 * 1024 * 1024;

fn read_frame(stream: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_be_bytes(length) as usize;
    if length > MAX_FRAME {
        return Err(std::io::Error::other("the frame is too long"));
    }
    let mut frame = vec![0; length];
    stream.read_exact(&mut frame)?;
    Ok(frame)
}

fn write_frame(stream: &mut TcpStream, frame: &[u8]) -> std::io::Result<()> {
    stream.write_all(&(frame.len() as u32).to_be_bytes())?;
    stream.write_all(frame)?;
    stream.flush()
}

/// Start the threads that talk to the other demo. Updates of this
/// document go into the sender that is returned. What arrives is handed
/// to the window as a [`Net`] action for the editor widget.
pub fn start(role: Role, proxy: EventLoopProxy, window: WindowId, editor: WidgetId) -> Sender<Vec<u8>> {
    let (outgoing, updates): (Sender<Vec<u8>>, Receiver<Vec<u8>>) = channel();
    std::thread::spawn(move || {
        let tell =
            move |net: Net| proxy.send_event(MasonryUserEvent::Action(window, Box::new(net), editor)).is_ok();
        let stream = match &role {
            Role::Listen(address) => TcpListener::bind(address).and_then(|listener| {
                eprintln!("waiting for the other demo at {address}");
                listener.accept().map(|(stream, _)| stream)
            }),
            Role::Connect(address) => TcpStream::connect(address),
        };
        let mut stream = match stream {
            Ok(stream) => stream,
            Err(error) => return eprintln!("no connection: {error}"),
        };
        let _ = stream.set_nodelay(true);
        let Ok(mut reader) = stream.try_clone() else { return };
        // What was typed before the other side came is in the whole
        // document, which the window sends when it hears of the connection.
        while updates.try_recv().is_ok() {}
        if !tell(Net::Connected) {
            return;
        }
        std::thread::spawn(move || {
            while let Ok(update) = read_frame(&mut reader) {
                if !tell(Net::Update(update)) {
                    return;
                }
            }
            eprintln!("the other demo is gone");
        });
        for update in updates {
            if write_frame(&mut stream, &update).is_err() {
                return;
            }
        }
    });
    outgoing
}
