use anyhow::{Context, Result};
use tokio_postgres::Client;

pub async fn connect(url: &str) -> Result<Client> {
    let (client, connection) = tokio_postgres::connect(url, tokio_postgres::NoTls)
        .await
        .with_context(|| format!("连接数据库失败: {url}"))?;

    tokio::spawn(async move {
        if let Err(e) = connection.await {
            eprintln!("数据库连接后台任务异常: {e}");
        }
    });

    Ok(client)
}
