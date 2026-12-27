// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whether it is azmusic itself that connected.
//!
//! Any program on the computer can connect to a port of 127.0.0.1, one of
//! another user and a web page in a browser included. Linux says whose the
//! other end of a connection is: `/proc/self/net/tcp` gives the number of
//! its socket, and a socket of that number is among this process's open
//! files or it is not.

use std::fs;
use std::net::{SocketAddr, SocketAddrV4};
use std::path::Path;

const CONNECTIONS: &str = "/proc/self/net/tcp";
const OPEN_FILES: &str = "/proc/self/fd";

/// Whether the system says at all.
pub(super) fn can_tell() -> bool {
    fs::File::open(CONNECTIONS).is_ok() && fs::read_dir(OPEN_FILES).is_ok()
}

/// Whether the other end of a connection to `door` is this process's own.
/// `false` if the system does not say.
///
/// It reads what the kernel makes up on the spot, no disk, so it is done
/// where it is needed and not on a thread for what blocks.
pub(super) fn is_ours(peer: SocketAddr, door: SocketAddr) -> bool {
    let (SocketAddr::V4(peer), SocketAddr::V4(door)) = (peer, door) else {
        return false;
    };
    fs::read_to_string(CONNECTIONS)
        .ok()
        .and_then(|table| socket_of(&table, peer, door))
        .is_some_and(|socket| is_open_here(&socket))
}

/// The number of the socket that is at `from` and connected to `to`.
///
/// The table has every connection of the system, thousands on a busy one,
/// so it is searched for the two and not taken apart line by line. Only
/// the two columns of addresses are written like this, side by side.
fn socket_of(table: &str, from: SocketAddrV4, to: SocketAddrV4) -> Option<String> {
    // The address as the kernel holds it, printed as a number.
    let written = |at: SocketAddrV4| {
        let ip = u32::from_ne_bytes(at.ip().octets());
        format!("{ip:08X}:{:04X}", at.port())
    };
    let both = format!(" {} {} ", written(from), written(to));
    let (_, rest) = table.split_once(&both)?;
    let socket = rest.lines().next()?.split_whitespace().nth(6)?;
    // A connection nobody holds any more has the number 0.
    (socket != "0").then(|| socket.to_owned())
}

fn is_open_here(socket: &str) -> bool {
    let wanted = format!("socket:[{socket}]");
    fs::read_dir(OPEN_FILES).is_ok_and(|files| {
        files
            .filter_map(Result::ok)
            .filter_map(|file| fs::read_link(file.path()).ok())
            .any(|to| to == Path::new(&wanted))
    })
}

#[cfg(test)]
mod tests {
    use std::net::{TcpListener, TcpStream};

    use super::*;

    #[test]
    fn a_connection_of_this_process_is_known() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let door = listener.local_addr().unwrap();
        let ours = TcpStream::connect(door).unwrap();
        let (_kept, peer) = listener.accept().unwrap();
        assert!(can_tell());
        assert!(is_ours(peer, door));
        // The connection is looked at from the other end.
        assert!(!is_ours(door, door));
        // One that is closed is nobody's.
        drop(ours);
        assert!(!is_ours(peer, door));
    }

    #[test]
    fn the_table_is_read_by_both_ends() {
        let table = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
            0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 11 1 0\n\
            1: 0100007F:C350 0100007F:1F90 01 00000000:00000000 00:00000000 00000000  1000        0 22 1 0\n\
            2: 0100007F:1F90 0100007F:C350 01 00000000:00000000 00:00000000 00000000  1000        0 33 1 0\n\
            3: 0100007F:C351 0100007F:1F90 06 00000000:00000000 00:00000000 00000000     0        0 0 3 0\n";
        let at = |port| SocketAddrV4::new([127, 0, 0, 1].into(), port);
        assert_eq!(socket_of(table, at(50000), at(8080)).as_deref(), Some("22"));
        assert_eq!(socket_of(table, at(50001), at(8080)), None);
        assert_eq!(socket_of(table, at(50000), at(8081)), None);
        assert_eq!(socket_of("", at(50000), at(8080)), None);
    }
}
