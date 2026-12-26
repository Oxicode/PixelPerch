//! The Ping tab: how long the router and a DNS server on the internet take
//! to answer, once a second, as lines like `gping` draws them.

pub mod panel;
pub mod probe;
pub mod server;

/// Who is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Router,
    Dns,
}

/// One question and its answer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub target: Target,
    /// The address asked; None: no router to ask (offline).
    pub addr: Option<std::net::Ipv4Addr>,
    /// None: no answer in time.
    pub ms: Option<f32>,
}
