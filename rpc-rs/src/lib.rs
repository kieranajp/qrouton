pub mod v1 {
    tonic::include_proto!("qrouton.v1");
}

pub const PROTOCOL: u32 = 2;
pub const MAX_MESSAGE: usize = 32 << 20;

mod transport;
pub use transport::{transient, Caller, Connection, Identity};
