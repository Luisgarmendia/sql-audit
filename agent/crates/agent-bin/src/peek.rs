//! `--peek <n>`: shows the SQL source cursor and the next `n` mapped events without
//! advancing or saving the cursor and without contacting controld.

use crate::config::{Config, SourceKind};
use crate::runner::sql_source_config;
use agent_core::pb::{AuditEvent, Category};
use agent_core::SqlServerSource;
use anyhow::{bail, Context, Result};

fn category_name(event: &AuditEvent) -> &'static str {
    match Category::try_from(event.category) {
        Ok(Category::Login) => "login",
        Ok(Category::Permission) => "permission",
        Ok(Category::Ddl) => "ddl",
        Ok(Category::Dml) => "dml",
        Ok(Category::Admin) => "admin",
        _ => "unspecified",
    }
}

/// Prints the peek report for the configured SQL Server source.
pub async fn run(cfg: &Config, n: usize) -> Result<()> {
    if cfg.source != SourceKind::SqlServer {
        bail!("--peek needs the sqlserver source (SOURCE=sqlserver)");
    }
    let mut source =
        SqlServerSource::new(sql_source_config(cfg)?).context("opening SQL Server source")?;
    let peek = source.peek(n).await.context("peeking the SQL source")?;
    let origin = if peek.initialised {
        "no cursor file yet; START_FROM would initialise it to"
    } else {
        "saved cursor"
    };
    println!("cursor: {origin} {}", peek.start.describe());
    println!(
        "cursor after the rows read (not saved): {}",
        peek.end.describe()
    );
    println!(
        "rows after cursor: read={} filtered={} mapped={}",
        peek.read,
        peek.filtered,
        peek.events.len()
    );
    let times: Vec<String> = peek
        .queries
        .iter()
        .map(|d| format!("{}ms", d.as_millis()))
        .collect();
    println!("queries: {} ({})", times.len(), times.join(", "));
    for e in &peek.events {
        let at = e.occurred_at.as_ref().map_or(0, |t| t.seconds);
        println!(
            "{} category={} action={} success={} principal={} object={} occurred_at_unix={at}",
            e.id,
            category_name(e),
            e.action,
            e.success,
            e.principal,
            e.object_name.as_deref().unwrap_or("-"),
        );
    }
    Ok(())
}
