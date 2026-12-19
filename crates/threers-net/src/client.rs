//! One connection over a transport: the connecting side.

use crate::config::ConnectionConfig;
use crate::connection::{Connection, ConnectionState};
use crate::error::{ConfigError, SendError};
use crate::transport::{Addr, Transport};
use crate::Micros;
use std::sync::Arc;

/// A [`Connection`] to one server, and the transport it runs over.
///
/// A tick is [`receive`](Self::receive), then the game's own work with
/// [`recv`](Self::recv) and [`send`](Self::send), then
/// [`flush`](Self::flush).
pub struct Client<T: Transport> {
    transport: T,
    server: Addr,
    connection: Connection,
    /// Datagrams from elsewhere, or that the connection refused.
    rejected: u64,
    send_errors: u64,
}

impl<T: Transport> Client<T> {
    /// Starts connecting to `server`. See [`Connection::connect`] for `salt`.
    pub fn connect(
        transport: T,
        server: Addr,
        config: ConnectionConfig,
        now: Micros,
        salt: u64,
    ) -> Result<Self, ConfigError> {
        Ok(Self {
            transport,
            server,
            connection: Connection::connect(Arc::new(config), now, salt)?,
            rejected: 0,
            send_errors: 0,
        })
    }

    /// Reads everything the transport has. Datagrams not from the server are
    /// dropped.
    pub fn receive(&mut self, now: Micros) {
        while let Some((from, data)) = self.transport.recv() {
            if from != self.server || self.connection.handle_datagram(now, &data).is_err() {
                self.rejected += 1;
            }
        }
    }

    /// Sends what is due; see [`Connection::flush`].
    pub fn flush(&mut self, now: Micros) {
        let transport = &mut self.transport;
        let server = self.server;
        let errors = &mut self.send_errors;
        self.connection.flush(now, &mut |bytes| {
            if transport.send(server, bytes).is_err() {
                *errors += 1;
            }
        });
    }

    pub fn send(&mut self, channel: u8, data: &[u8]) -> Result<(), SendError> {
        self.connection.send(channel, data)
    }

    /// The next message from the server, with its channel.
    pub fn recv(&mut self) -> Option<(u8, Vec<u8>)> {
        self.connection.recv()
    }

    pub fn state(&self) -> ConnectionState {
        self.connection.state()
    }

    pub fn is_connected(&self) -> bool {
        self.connection.is_connected()
    }

    /// Ends the connection; the next flush tells the server.
    pub fn close(&mut self) {
        self.connection.close();
    }

    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    /// Datagrams dropped: not from the server, or not valid.
    pub fn rejected(&self) -> u64 {
        self.rejected
    }

    /// Datagrams the transport refused to send.
    pub fn send_errors(&self) -> u64 {
        self.send_errors
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }
}
