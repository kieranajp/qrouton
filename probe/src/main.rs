mod client;
mod v1 {
    tonic::include_proto!("qrouton.v1");
}

use client::Client;
use serde_json::json;
use std::{
    env,
    io::{self, BufRead, Write},
    process::ExitCode,
};
use tonic::Status;

fn failure(err: Status) -> serde_json::Value {
    json!({"error": format!("{:?}",err.code()), "message": err.message()})
}

#[tokio::main(worker_threads = 2)]
async fn main() -> io::Result<ExitCode> {
    let mut args = env::args_os().skip(1);
    let Some(socket) = args.next() else {
        eprintln!("usage: qrouton-probe SOCKET [PROTOCOL]");
        return Ok(ExitCode::FAILURE);
    };
    let protocol = match args.next() {
        Some(v) => v
            .to_string_lossy()
            .parse()
            .map_err(|_| io::Error::other("invalid protocol"))?,
        None => 2,
    };
    let mut client = Client::new(socket.into(), protocol);
    if let Err(err) = client.connect().await {
        println!("{}", failure(err));
        return Ok(ExitCode::FAILURE);
    }
    for line in io::stdin().lock().lines() {
        let reply = client.run(&line?).await.unwrap_or_else(failure);
        println!("{reply}");
        io::stdout().flush()?;
    }
    Ok(ExitCode::SUCCESS)
}
