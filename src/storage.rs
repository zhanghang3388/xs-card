use crate::{Problem, Web, db, invalid, security};
use axum::{body::Body, extract::multipart::Field, http::StatusCode};
use object_store::{
    ObjectStore, WriteMultipart, aws::AmazonS3Builder, local::LocalFileSystem, path::Path,
};
use sha2::{Digest, Sha256};
use std::{env, sync::Arc};

pub const LIMIT: usize = 4 * 1024 * 1024 * 1024;
const UNAVAILABLE: Problem = Problem(
    StatusCode::SERVICE_UNAVAILABLE,
    "文件存储暂时不可用，请稍后重试",
);
#[derive(Clone)]
pub struct Storage {
    local: Arc<dyn ObjectStore>,
    remote: Option<(String, Arc<dyn ObjectStore>)>,
}
pub struct Upload {
    pub store: String,
    pub path: String,
    pub size: i64,
    pub sha: String,
}
impl Storage {
    pub fn load() -> Result<Self, db::Error> {
        std::fs::create_dir_all(".local/objects")?;
        let local = Arc::new(LocalFileSystem::new_with_prefix(".local/objects")?);
        let mut storage = Self {
            local,
            remote: None,
        };
        if let Ok(bucket) = env::var("XS_S3_BUCKET") {
            let endpoint = env::var("XS_S3_ENDPOINT")?;
            let endpoint =
                crate::seo::validate_origin(&endpoint).ok_or("XS_S3_ENDPOINT must use HTTPS")?;
            let region = env::var("XS_S3_REGION")?;
            let id = format!("s3:{endpoint}/{bucket}/{region}");
            let s3 = AmazonS3Builder::new()
                .with_region(region)
                .with_bucket_name(bucket)
                .with_endpoint(endpoint)
                .with_virtual_hosted_style_request(
                    env::var("XS_S3_VIRTUAL_HOSTED").as_deref() == Ok("1"),
                )
                .with_access_key_id(env::var("XS_S3_ACCESS_KEY")?)
                .with_secret_access_key(env::var("XS_S3_SECRET_KEY")?)
                .build()?;
            storage.remote = Some((id, Arc::new(s3)));
        }
        Ok(storage)
    }
    #[cfg(test)]
    pub fn test() -> Self {
        Self {
            local: Arc::new(object_store::memory::InMemory::new()),
            remote: None,
        }
    }
    pub fn label(&self) -> &'static str {
        if self.remote.is_some() {
            "S3 兼容私有存储"
        } else {
            "本地私有文件目录"
        }
    }
    fn store(&self, id: &str) -> Web<&dyn ObjectStore> {
        if id == "local" {
            return Ok(self.local.as_ref());
        }
        self.remote
            .as_ref()
            .filter(|(k, _)| k == id)
            .map(|(_, s)| s.as_ref())
            .ok_or(UNAVAILABLE)
    }
    pub async fn read(&self, id: &str, path: &str, size: i64) -> Web<Body> {
        let result = self
            .store(id)?
            .get(&Path::from(path))
            .await
            .map_err(|_| UNAVAILABLE)?;
        if result.meta.size != size as u64 {
            return Err(UNAVAILABLE);
        }
        Ok(Body::from_stream(result.into_stream()))
    }
    pub async fn upload(&self, field: Field<'_>) -> Web<Upload> {
        let store = self
            .remote
            .as_ref()
            .map(|(id, _)| id.clone())
            .unwrap_or_else(|| "local".into());
        let path = format!("versions/{}.zip", security::token());
        let stream = self
            .store(&store)?
            .put_multipart(&Path::from(path.as_str()))
            .await
            .map_err(|_| UNAVAILABLE)?;
        let mut writer = WriteMultipart::new_with_chunk_size(stream, 8 * 1024 * 1024);
        let (size, sha) = match transfer(field, &mut writer).await {
            Ok(v) => v,
            Err(e) => {
                let _ = writer.abort().await;
                return Err(e);
            }
        };
        writer.finish().await.map_err(|_| UNAVAILABLE)?;
        Ok(Upload {
            store,
            path,
            size,
            sha,
        })
    }
}
async fn transfer(mut field: Field<'_>, writer: &mut WriteMultipart) -> Web<(i64, String)> {
    let mut sha = Sha256::new();
    let mut size = 0;
    let mut head = Vec::new();
    let mut tail = Vec::new();
    const END: usize = 65557;
    while let Some(chunk) = field
        .chunk()
        .await
        .map_err(|_| invalid("文件过大或传输不完整"))?
    {
        size += chunk.len();
        if size > LIMIT {
            return Err(invalid("ZIP 文件不能超过 4 GiB"));
        }
        head.extend(chunk.iter().take(4 - head.len()).copied());
        if head.len() == 4 && head != b"PK\x03\x04" {
            return Err(invalid("请选择非空 ZIP 文件"));
        }
        tail.extend_from_slice(&chunk[chunk.len().saturating_sub(END)..]);
        if tail.len() > END * 2 {
            tail.drain(..tail.len() - END);
        }
        sha.update(&chunk);
        writer.wait_for_capacity(2).await.map_err(|_| UNAVAILABLE)?;
        writer.put(chunk);
    }
    let end_ok = tail
        .windows(22)
        .rev()
        .take(65536)
        .enumerate()
        .any(|(i, b)| {
            b.starts_with(b"PK\x05\x06")
                && u16::from_le_bytes([b[20], b[21]]) as usize == i
                && b[10..12] != [0, 0]
        });
    if head != b"PK\x03\x04" || !end_ok {
        return Err(invalid("ZIP 文件为空或不完整"));
    }
    Ok((size as i64, hex::encode(sha.finalize())))
}
