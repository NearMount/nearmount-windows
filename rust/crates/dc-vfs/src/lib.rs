use async_trait::async_trait;
use dc_protocol::FileMetadata;

#[async_trait]
pub trait Vfs: Send + Sync {
    async fn list_dir(&self, path: &str) -> anyhow::Result<Vec<FileMetadata>>;
    async fn read_file(&self, path: &str, offset: u64, length: u32) -> anyhow::Result<Vec<u8>>;
    async fn write_file(&self, path: &str, offset: u64, data: Vec<u8>) -> anyhow::Result<()>;
    async fn set_file_size(&self, path: &str, size: u64) -> anyhow::Result<()>;
    async fn stat(&self, path: &str) -> anyhow::Result<FileMetadata>;
    async fn create_dir(&self, path: &str) -> anyhow::Result<()>;
    async fn delete(&self, path: &str) -> anyhow::Result<()>;
    async fn rename(&self, old_path: &str, new_path: &str) -> anyhow::Result<()>;
}
