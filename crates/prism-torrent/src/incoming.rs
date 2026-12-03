//! Counts the peers that connected *to* this process: established TCP connections whose local
//! port is the torrent listening port. Prism's own outgoing connections use random local ports,
//! so every connection on the listening port is a peer that reached us from outside — what
//! qBittorrent's green globe means. uTP (UDP) peers aren't counted; TCP is enough to tell.

/// Established TCP connections of this process on local port `port`.
#[cfg(windows)]
pub fn count(port: u16) -> u32 {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP_STATE_ESTAB, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID,
        TCP_TABLE_OWNER_PID_CONNECTIONS,
    };
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};

    /// The raw table for one address family (header `u32` count, then the rows).
    fn table(af: u16) -> Option<Vec<u8>> {
        let mut size: u32 = 0;
        // SAFETY: a null buffer with size 0 only asks for the size needed.
        unsafe {
            GetExtendedTcpTable(std::ptr::null_mut(), &mut size, 0, u32::from(af), TCP_TABLE_OWNER_PID_CONNECTIONS, 0);
        }
        for _ in 0..3 {
            // Rows can appear between the two calls: leave some room.
            size += 4096;
            let mut buf = vec![0u8; size as usize];
            // SAFETY: `buf` is writable for `size` bytes.
            let r = unsafe {
                GetExtendedTcpTable(buf.as_mut_ptr().cast(), &mut size, 0, u32::from(af), TCP_TABLE_OWNER_PID_CONNECTIONS, 0)
            };
            if r == 0 {
                return Some(buf);
            }
        }
        None
    }

    /// The rows of `buf`, read without assuming alignment.
    fn rows<T: Copy>(buf: &[u8]) -> Vec<T> {
        let n = u32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
        // The rows start after the count, padded to the row's alignment (all fields are u32/u8).
        let start = std::mem::align_of::<T>().max(4);
        let size = std::mem::size_of::<T>();
        (0..n)
            .filter_map(|i| {
                let at = start + i * size;
                let bytes = buf.get(at..at + size)?;
                // SAFETY: `bytes` holds exactly one `T`, a plain C struct of integers.
                Some(unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast::<T>()) })
            })
            .collect()
    }

    let pid = std::process::id();
    let est = MIB_TCP_STATE_ESTAB as u32;
    let local = |p: u32| u16::from_be(p as u16);
    let mut n = 0u32;
    if let Some(buf) = table(AF_INET) {
        n += rows::<MIB_TCPROW_OWNER_PID>(&buf)
            .iter()
            .filter(|r| r.dwOwningPid == pid && r.dwState == est && local(r.dwLocalPort) == port)
            .count() as u32;
    }
    if let Some(buf) = table(AF_INET6) {
        n += rows::<MIB_TCP6ROW_OWNER_PID>(&buf)
            .iter()
            .filter(|r| r.dwOwningPid == pid && r.dwState == est && local(r.dwLocalPort) == port)
            .count() as u32;
    }
    n
}

#[cfg(not(windows))]
pub fn count(_port: u16) -> u32 {
    0
}

#[cfg(all(test, windows))]
mod tests {
    use super::count;

    #[test]
    fn counts_a_connection_accepted_on_the_port() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert_eq!(count(port), 0);
        let _client = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let (_server, _) = listener.accept().unwrap();
        // The accepted side is on `port`; the client side (also ours) is on a random port.
        assert_eq!(count(port), 1);
    }
}
