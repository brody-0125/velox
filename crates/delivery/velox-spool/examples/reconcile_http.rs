//! Read-only inventory for the operator. Never print events or retry deliveries.
use serde_json::json;
use std::{
    env,
    io::{self, Write},
    path::PathBuf,
};
use velox_spool::{PersistentTelemetryQueue, SpoolClass};

fn main() -> io::Result<()> {
    let args: Vec<PathBuf> = env::args_os().skip(1).map(PathBuf::from).collect();
    let [primary, fallback] = args.as_slice() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected PRIMARY FALLBACK",
        ));
    };
    if !primary.symlink_metadata()?.is_dir() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let queue = PersistentTelemetryQueue::new(primary, fallback);
    let mut result = Vec::new();
    for class in SpoolClass::ALL {
        let (files, bytes) = queue.interrupted_writes(class)?;
        let deliveries: Vec<_> = queue
            .delivery_ledger(class)?
            .into_iter()
            .map(|r| {
                json!({
                    "delivery_id":r.id,"count":r.count,"state":r.state,"wire_sha256":r.wire_sha256,
                    "endpoint_sha256":r.endpoint_sha256,"response_sha256":r.response_sha256,
                    "primary_file":r.path.file_name().and_then(|name|name.to_str())
                })
            })
            .collect();
        result.push(json!({"class":class.file_name(),"uncommitted_files":files,"uncommitted_bytes":bytes,"attempts":deliveries}));
    }
    writeln!(
        io::stdout().lock(),
        "{}",
        json!({"classes":result,"automatic_replay":false})
    )
}
