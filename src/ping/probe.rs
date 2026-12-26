//! Asks with Windows' own ICMP functions, which need no administrator. Each
//! target has a thread, so one that doesn't answer never delays the other.

use std::ffi::c_void;
use std::net::Ipv4Addr;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::IpHelper::{GetBestRoute, ICMP_ECHO_REPLY, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, MIB_IPFORWARDROW};

use super::server::USUAL;
use super::{Reading, Target};
use crate::events::{AppEvent, EventSender};

const EVERY: Duration = Duration::from_secs(1);
/// Below `EVERY`, so a lost answer doesn't slow the graph down.
const TIMEOUT_MS: u32 = 900;
/// The tab stays open this long before anybody is asked, so turning past it
/// sends nothing.
const SETTLE: Duration = Duration::from_millis(150);
/// Another network may have another router.
const ROUTER_FRESH: Duration = Duration::from_secs(5);

/// Runs until it is dropped.
pub struct Probe {
    _stop: [Sender<()>; 2],
}

impl Probe {
    pub fn start(tx: &EventSender, dns: Ipv4Addr) -> Probe {
        Probe { _stop: [Target::Router, Target::Dns].map(|t| spawn(t, dns, tx.clone())) }
    }
}

fn spawn(target: Target, dns: Ipv4Addr, tx: EventSender) -> Sender<()> {
    let (stop, rx) = channel();
    let spawned = std::thread::Builder::new().name("ping".into()).spawn(move || run(target, dns, &tx, &rx));
    if let Err(e) = spawned {
        crate::log::debug(&format!("ping failed to start: {e}"));
    }
    stop
}

fn run(target: Target, dns: Ipv4Addr, tx: &EventSender, stop: &Receiver<()>) {
    if stop.recv_timeout(SETTLE) != Err(RecvTimeoutError::Timeout) {
        return;
    }
    let Ok(icmp) = (unsafe { IcmpCreateFile() }) else { return };
    let mut found: Option<(Option<Ipv4Addr>, Instant)> = None;
    loop {
        let began = Instant::now();
        let addr = match (target, found) {
            (Target::Dns, _) => Some(dns),
            (Target::Router, Some((a, at))) if at.elapsed() < ROUTER_FRESH => a,
            (Target::Router, _) => {
                let a = router(USUAL);
                found = Some((a, began));
                a
            }
        };
        let ms = addr.and_then(|a| ask(icmp, a));
        tx.send(AppEvent::Ping(Reading { target, addr, ms }));
        match stop.recv_timeout(EVERY.saturating_sub(began.elapsed())) {
            Err(RecvTimeoutError::Timeout) => {}
            _ => break,
        }
    }
    unsafe {
        let _ = IcmpCloseHandle(icmp);
    }
}

/// The first stop on the way to `server`. One at home has none, so ask for one
/// on the internet.
fn router(server: Ipv4Addr) -> Option<Ipv4Addr> {
    let mut row = MIB_IPFORWARDROW::default();
    let e = unsafe { GetBestRoute(net_order(server), None, &mut row) };
    let hop = Ipv4Addr::from(row.dwForwardNextHop.to_ne_bytes());
    (e == 0 && !hop.is_unspecified()).then_some(hop)
}

fn net_order(a: Ipv4Addr) -> u32 {
    u32::from_ne_bytes(a.octets())
}

/// How long the answer took, in ms. Windows itself counts whole ones only, too
/// coarse for a router next door, so the call is timed.
fn ask(icmp: HANDLE, addr: Ipv4Addr) -> Option<f32> {
    const DATA: [u8; 32] = [0x61; 32];
    // u64: the reply holds pointers and must be aligned for them.
    let mut reply = [0u64; (size_of::<ICMP_ECHO_REPLY>() + DATA.len() + 32).div_ceil(8)];
    let began = Instant::now();
    let n = unsafe {
        IcmpSendEcho(icmp, net_order(addr), DATA.as_ptr().cast::<c_void>(), DATA.len() as u16, None, reply.as_mut_ptr().cast::<c_void>(), size_of_val(&reply) as u32, TIMEOUT_MS)
    };
    let took = began.elapsed().as_secs_f32() * 1000.0;
    if n == 0 {
        return None;
    }
    let r = unsafe { &*reply.as_ptr().cast::<ICMP_ECHO_REPLY>() };
    // An answer may also say "can't get there".
    (r.Status == 0).then_some(took)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_pc_answers_itself_and_nobody_answers_for_an_address_of_no_one() {
        let icmp = unsafe { IcmpCreateFile() }.unwrap();
        assert!(ask(icmp, Ipv4Addr::LOCALHOST).is_some_and(|ms| ms < 500.0));
        // 192.0.2.0/24 is for documentation only.
        assert_eq!(ask(icmp, Ipv4Addr::new(192, 0, 2, 1)), None);
        unsafe { IcmpCloseHandle(icmp) }.unwrap();
    }

    #[test]
    #[ignore = "asks the real router and 1.1.1.1"]
    fn live_ping() {
        let icmp = unsafe { IcmpCreateFile() }.unwrap();
        for a in [router(USUAL), Some(USUAL)] {
            println!("{a:?}: {:?}", a.and_then(|a| ask(icmp, a)));
        }
        unsafe { IcmpCloseHandle(icmp) }.unwrap();
    }
}
