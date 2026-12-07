//! Outbound HTTP/1.1 & HTTP/2 (`RFC 9113`) `fetch()`, WinterTC `connect()` TCP/TLS & `node:net`/`node:dgram` Sockets,
//! and RFC 6455 WebSocket Frame Codec & Outbox.

pub mod http2;
pub mod outbound_http;
pub mod sockets;
pub mod websocket;
