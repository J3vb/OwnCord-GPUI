//! iOS: the system runs an app once and brings it forward itself, so every
//! launch is the instance and no other launch ever asks for it. A socket in
//! the app's own folder would not do either: its path there is longer than a
//! socket's may be.

use std::io;

use tokio::io::DuplexStream;

use super::{InstanceError, InstanceOptions};

#[derive(Debug)]
pub(super) struct Paths;

impl Paths {
    pub(super) fn new(_: &InstanceOptions) -> Result<Self, InstanceError> {
        Ok(Self)
    }
}

#[derive(Debug)]
pub(super) struct Lock;

impl Lock {
    pub(super) fn try_acquire(_: &Paths) -> Result<Option<Self>, InstanceError> {
        Ok(Some(Self))
    }
}

#[derive(Debug)]
pub(super) struct Listener;

impl Listener {
    pub(super) fn bind(_: &Paths, _: &Lock) -> Result<Self, InstanceError> {
        Ok(Self)
    }

    /// Waits for ever: nobody connects.
    pub(super) async fn accept(&mut self) -> io::Result<DuplexStream> {
        std::future::pending().await
    }
}

pub(super) async fn connect(_: &Paths) -> Result<DuplexStream, InstanceError> {
    Err(io::Error::from(io::ErrorKind::Unsupported).into())
}
