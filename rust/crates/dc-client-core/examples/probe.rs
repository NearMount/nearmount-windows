//! Headless smoke test for the DCSP client and the phone-side server.
//!
//! Usage: cargo run -p dc-client-core --example probe -- 127.0.0.1:4242

use dc_vfs::Vfs;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,quinn=warn".into()),
        )
        .init();

    let addr = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:4242".to_string())
        .parse()?;

    println!("connecting to {addr}...");
    let client = dc_client_core::Client::connect(addr, "nearmount").await?;
    println!("connected");

    let root = client.stat("/").await?;
    println!("stat /: name={} is_dir={}", root.name, root.is_dir);

    let entries = client.list_dir("/").await?;
    println!("list /: {} entries", entries.len());
    for entry in entries.iter().take(10) {
        println!("  {} (dir={}, size={})", entry.name, entry.is_dir, entry.size);
    }

    let probe_path = "/probe.txt";
    let payload = b"hello from the windows client";
    client.write_file(probe_path, 0, payload.to_vec()).await?;
    println!("wrote {probe_path} ({} bytes)", payload.len());

    let meta = client.stat(probe_path).await?;
    println!("stat {probe_path}: size={} is_dir={}", meta.size, meta.is_dir);

    let read_back = client.read_file(probe_path, 0, 64).await?;
    println!("read back: {:?}", String::from_utf8_lossy(&read_back));
    assert_eq!(read_back, payload, "read data does not match written data");

    client.create_dir("/probe-dir").await?;
    client
        .rename("/probe.txt", "/probe-dir/probe-renamed.txt")
        .await?;
    let moved = client.stat("/probe-dir/probe-renamed.txt").await?;
    println!("rename ok: {}", moved.name);

    client.delete("/probe-dir").await?;
    println!("cleanup ok");

    println!("PROBE OK");
    Ok(())
}
