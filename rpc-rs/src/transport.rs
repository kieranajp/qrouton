use crate::{
    v1::{
        self, event_service_client::EventServiceClient,
        workbench_service_client::WorkbenchServiceClient,
    },
    MAX_MESSAGE,
};
use hyper_util::rt::TokioIo;
use std::{path::Path, time::Duration};
use tokio::net::UnixStream;
use tonic::{
    metadata::{Ascii, MetadataValue},
    transport::{Channel, Endpoint},
    Code, Request, Status, Streaming,
};
use tower::service_fn;

#[derive(Clone, Debug)]
pub struct Identity {
    client: MetadataValue<Ascii>,
    pub instance: String,
    pub build: String,
    pub protocol: u32,
    pub grace_seconds: u32,
}

impl Identity {
    pub fn id(&self) -> &str {
        self.client.to_str().expect("ASCII client id")
    }

    /// For a window that has no daemon. Every call on it fails.
    pub fn unreachable() -> (Self, Channel) {
        let channel = Endpoint::from_static("http://localhost").connect_with_connector_lazy(
            service_fn(|_| async {
                Err::<TokioIo<UnixStream>, _>(std::io::Error::from(
                    std::io::ErrorKind::ConnectionRefused,
                ))
            }),
        );
        let identity = Self {
            client: MetadataValue::from_static("none"),
            instance: String::new(),
            build: String::new(),
            protocol: crate::PROTOCOL,
            grace_seconds: 0,
        };
        (identity, channel)
    }

    pub fn request<T>(&self, body: T) -> Request<T> {
        let mut req = Request::new(body);
        req.metadata_mut()
            .insert("x-qrouton-client", self.client.clone());
        req
    }
}

pub struct Connection {
    pub channel: Channel,
    pub identity: Identity,
    pub after_seq: u64,
    pub stream: Streaming<v1::SubscribeResponse>,
}

impl Connection {
    pub async fn snapshot(
        &mut self,
        session: Option<String>,
    ) -> Result<v1::EventServiceSnapshotResponse, Status> {
        Ok(EventServiceClient::new(self.channel.clone())
            .max_decoding_message_size(MAX_MESSAGE)
            .snapshot(
                self.identity
                    .request(v1::EventServiceSnapshotRequest { session }),
            )
            .await?
            .into_inner())
    }
}

pub struct Caller {
    pub name: &'static str,
    pub build: &'static str,
    pub protocol: u32,
}

impl Caller {
    async fn hello(&self, channel: Channel, capabilities: &[&str]) -> Result<Identity, Status> {
        let hello = WorkbenchServiceClient::new(channel)
            .hello(v1::HelloRequest {
                protocol: self.protocol,
                client_name: self.name.into(),
                build: self.build.into(),
                capabilities: capabilities.iter().map(|name| name.to_string()).collect(),
            })
            .await?
            .into_inner();
        if hello.protocol != self.protocol {
            return Err(Status::failed_precondition(
                "incompatible workbench protocol",
            ));
        }
        if hello.instance_id.is_empty() || hello.client_id.is_empty() {
            return Err(Status::data_loss("missing workbench identity"));
        }
        Ok(Identity {
            protocol: hello.protocol,
            build: hello.build,
            client: hello
                .client_id
                .parse()
                .map_err(|_| Status::data_loss("invalid client id"))?,
            instance: hello.instance_id,
            grace_seconds: hello.grace_seconds,
        })
    }

    pub async fn connect(
        &self,
        socket: &Path,
        previous: Option<&Identity>,
        after_seq: u64,
        session: &str,
    ) -> Result<Connection, Status> {
        self.subscribe(socket, previous, after_seq, session, &[], false)
            .await
    }

    pub async fn subscribe(
        &self,
        socket: &Path,
        previous: Option<&Identity>,
        after_seq: u64,
        session: &str,
        capabilities: &[&str],
        follow_host: bool,
    ) -> Result<Connection, Status> {
        let path = socket.to_owned();
        let channel = Endpoint::from_static("http://localhost")
            .connect_timeout(Duration::from_secs(5))
            .connect_with_connector(service_fn(move |_| {
                let path = path.clone();
                async move { UnixStream::connect(path).await.map(TokioIo::new) }
            }))
            .await
            .map_err(|err| Status::unavailable(err.to_string()))?;
        let mut cached = previous.cloned();
        loop {
            let identity = match &cached {
                Some(id) => id.clone(),
                None => self.hello(channel.clone(), capabilities).await?,
            };
            let resume = previous.is_some_and(|id| id.instance == identity.instance);
            let after_seq = if resume { after_seq } else { 0 };
            let result = EventServiceClient::new(channel.clone())
                .max_decoding_message_size(MAX_MESSAGE)
                .subscribe(identity.request(v1::SubscribeRequest {
                    after_seq,
                    session: Some(if resume {
                        session.into()
                    } else {
                        String::new()
                    }),
                    follow_host,
                }))
                .await;
            match result {
                Err(err) if cached.is_some() && err.code() == Code::Unauthenticated => {
                    cached = None
                }
                _ => {
                    let response = result?;
                    let after_seq = if after_seq == 0 {
                        response
                            .metadata()
                            .get("x-qrouton-seq")
                            .and_then(|v| v.to_str().ok())
                            .and_then(|v| v.parse().ok())
                            .ok_or_else(|| Status::data_loss("missing stream sequence"))?
                    } else {
                        after_seq
                    };
                    return Ok(Connection {
                        after_seq,
                        channel,
                        identity,
                        stream: response.into_inner(),
                    });
                }
            }
        }
    }
}

pub fn transient(error: &Status) -> bool {
    matches!(
        error.code(),
        Code::Unavailable
            | Code::Cancelled
            | Code::DeadlineExceeded
            | Code::ResourceExhausted
            | Code::Unknown
            | Code::Internal
            | Code::Unauthenticated
    )
}
