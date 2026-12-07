//! A minimal ONC RPC / NFSv3 client over TCP, enough for tests and `tpv1-bench`.
//! It speaks to a server on 127.0.0.1 without any mount.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

pub fn put_u32(b: &mut Vec<u8>, v: u32) {
    b.extend_from_slice(&v.to_be_bytes());
}

pub fn put_u64(b: &mut Vec<u8>, v: u64) {
    b.extend_from_slice(&v.to_be_bytes());
}

pub fn put_opaque(b: &mut Vec<u8>, d: &[u8]) {
    put_u32(b, d.len() as u32);
    b.extend_from_slice(d);
    b.resize(b.len() + (4 - d.len() % 4) % 4, 0);
}

pub struct Rpc {
    pub s: TcpStream,
    pub xid: u32,
}

impl Rpc {
    pub fn connect(port: u16) -> Rpc {
        let s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_nodelay(true).unwrap();
        Rpc { s, xid: 1 }
    }

    pub fn set_timeout(&self, d: Duration) {
        self.s.set_read_timeout(Some(d)).unwrap();
    }

    /// Sends one NFS v3 call (program 100003) with the next xid.
    pub fn call(&mut self, procn: u32, args: &[u8]) -> Vec<u8> {
        self.xid += 1;
        let xid = self.xid;
        self.call_with_xid(xid, procn, args)
            .expect("rpc call failed")
    }

    /// Sends one call with a chosen xid. `None` if no reply arrives before the read timeout.
    pub fn call_with_xid(&mut self, xid: u32, procn: u32, args: &[u8]) -> Option<Vec<u8>> {
        let mut m = Vec::with_capacity(64 + args.len());
        for v in [xid, 0, 2, 100003, 3, procn, 0, 0, 0, 0] {
            put_u32(&mut m, v);
        }
        m.extend_from_slice(args);
        let hdr = (m.len() as u32) | 0x8000_0000;
        let mut out = hdr.to_be_bytes().to_vec();
        out.extend_from_slice(&m);
        self.s.write_all(&out).unwrap();
        let mut reply = Vec::new();
        loop {
            let mut h = [0u8; 4];
            if self.s.read_exact(&mut h).is_err() {
                return None;
            }
            let h = u32::from_be_bytes(h);
            let n = (h & 0x7fff_ffff) as usize;
            let at = reply.len();
            reply.resize(at + n, 0);
            if self.s.read_exact(&mut reply[at..]).is_err() {
                return None;
            }
            if h & 0x8000_0000 != 0 {
                break;
            }
        }
        let u = |o: usize| u32::from_be_bytes(reply[o..o + 4].try_into().unwrap());
        assert_eq!(u(0), xid, "xid");
        assert_eq!((u(4), u(8)), (1, 0), "reply accepted");
        let vlen = u(16) as usize;
        let acc = 20 + vlen + (4 - vlen % 4) % 4;
        assert_eq!(u(acc), 0, "accept status");
        Some(reply.split_off(acc + 4))
    }

    /// NFS status word at the start of a result.
    pub fn status(res: &[u8]) -> u32 {
        u32::from_be_bytes(res[0..4].try_into().unwrap())
    }
}
