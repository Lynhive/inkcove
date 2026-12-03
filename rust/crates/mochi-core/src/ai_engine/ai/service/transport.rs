//! 对单次网络读取施加超时上界，但不对持续活跃的 SSE 流设置总时长截止时间。

use std::time::Duration;

use ureq::unversioned::resolver::DefaultResolver;
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, DefaultConnector, NextTimeout, Transport,
};

pub(super) fn agent(config: ureq::config::Config, idle_timeout: Duration) -> ureq::Agent {
    // Preserve ureq's proxy and native TLS handling; wrap the resulting transport.
    let connector = DefaultConnector::default().chain(IdleTimeoutConnector(idle_timeout));
    ureq::Agent::with_parts(config, connector, DefaultResolver::default())
}

pub(super) fn is_timeout(error: &ureq::Error) -> bool {
    match error {
        ureq::Error::Timeout(_) => true,
        ureq::Error::Io(error) => error.kind() == std::io::ErrorKind::TimedOut,
        _ => false,
    }
}

pub(super) fn unwrap_json_io_error(error: ureq::Error) -> ureq::Error {
    match error {
        // read_json adds a serde layer around errors from the body reader.
        // Unwrap only I/O failures, preserving real JSON syntax errors.
        ureq::Error::Json(error) if error.is_io() => std::io::Error::from(error).into(),
        error => error,
    }
}

#[derive(Debug)]
struct IdleTimeoutConnector(Duration);

impl<T: Transport> Connector<T> for IdleTimeoutConnector {
    type Out = IdleTimeoutTransport<T>;

    fn connect(
        &self,
        _: &ConnectionDetails,
        chained: Option<T>,
    ) -> Result<Option<Self::Out>, ureq::Error> {
        Ok(chained.map(|inner| IdleTimeoutTransport {
            inner,
            idle_timeout: self.0,
        }))
    }
}

#[derive(Debug)]
struct IdleTimeoutTransport<T> {
    inner: T,
    idle_timeout: Duration,
}

impl<T: Transport> Transport for IdleTimeoutTransport<T> {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.inner.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        self.inner.transmit_output(amount, timeout)
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        // timeout_recv_body is a total phase budget, not an inactivity timeout.
        // Start a fresh read budget here, retaining any earlier explicit deadline.
        let idle = self.idle_timeout.into();
        let timeout = if idle < timeout.after {
            NextTimeout {
                after: idle,
                reason: ureq::Timeout::RecvBody,
            }
        } else {
            timeout
        };
        self.inner.await_input(timeout)
    }

    fn is_open(&mut self) -> bool {
        self.inner.is_open()
    }

    fn is_tls(&self) -> bool {
        self.inner.is_tls()
    }
}
