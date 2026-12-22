//! Several servers on one database. An instance runs on one node at a time:
//! the one holding its lease. Leases last [`TTL`] seconds and are renewed
//! while the node is alive, so another node takes over when one dies.

use anyhow::Result;

use crate::db::{now, query, query_as, Pool};

pub const TTL: i64 = 30;
/// Seconds between renewals.
pub const BEAT: u64 = 8;

/// This server, among those sharing the database.
#[derive(Debug, Clone)]
pub struct Node {
    pub id: String,
    /// Where other nodes reach this one, as `http://host:port`.
    pub addr: Option<String>,
}

impl Node {
    pub fn new(addr: Option<String>) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            addr,
        }
    }
}

/// Takes the lease of an instance, unless another node has it.
pub async fn acquire(pool: &Pool, node: &Node, instance: &str) -> Result<bool> {
    let t = now();
    let r = query(
        "INSERT INTO leases (instance_id, node, expires_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (instance_id) DO UPDATE SET node = excluded.node, expires_at = excluded.expires_at, state = NULL
         WHERE leases.node = excluded.node OR leases.expires_at < ?4",
    )
    .bind(instance)
    .bind(&node.id)
    .bind(t + TTL)
    .bind(t)
    .execute(pool)
    .await?;
    Ok(r.rows_affected() == 1)
}

pub async fn release(pool: &Pool, node: &Node, instance: &str) -> Result<()> {
    query("DELETE FROM leases WHERE instance_id = ? AND node = ?")
        .bind(instance)
        .bind(&node.id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Says this node is alive, renews its leases, and returns the instances it
/// may go on running: still its own, not paused, account in good standing.
pub async fn beat(pool: &Pool, node: &Node) -> Result<Vec<String>> {
    let t = now();
    query(
        "INSERT INTO nodes (id, addr, seen_at) VALUES (?, ?, ?)
         ON CONFLICT (id) DO UPDATE SET addr = excluded.addr, seen_at = excluded.seen_at",
    )
    .bind(&node.id)
    .bind(&node.addr)
    .bind(t)
    .execute(pool)
    .await?;
    query("DELETE FROM nodes WHERE seen_at < ?")
        .bind(t - 10 * TTL)
        .execute(pool)
        .await?;
    // An expired lease is not renewed: someone may be taking it right now.
    query("UPDATE leases SET expires_at = ? WHERE node = ? AND expires_at >= ?")
        .bind(t + TTL)
        .bind(&node.id)
        .bind(t)
        .execute(pool)
        .await?;
    let rows: Vec<(String,)> = query_as(
        "SELECT l.instance_id FROM leases l JOIN instances i ON i.id = l.instance_id
         LEFT JOIN accounts a ON a.id = i.account_id
         WHERE l.node = ? AND l.expires_at >= ? AND i.paused = 0 AND COALESCE(a.status, 'active') = 'active'",
    )
    .bind(&node.id)
    .bind(t)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

/// Instances with a session that should be running and nobody runs.
pub async fn orphans(pool: &Pool, limit: i64) -> Result<Vec<String>> {
    let rows: Vec<(String,)> = query_as(
        "SELECT i.id FROM instances i JOIN sessions s ON s.instance_id = i.id
         LEFT JOIN accounts a ON a.id = i.account_id
         LEFT JOIN leases l ON l.instance_id = i.id AND l.expires_at >= ?
         WHERE l.instance_id IS NULL AND i.paused = 0 AND COALESCE(a.status, 'active') = 'active'
         ORDER BY i.id LIMIT ?",
    )
    .bind(now())
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

/// How many instances this node should run at most, so that nodes share
/// them about evenly.
pub async fn fair_share(pool: &Pool) -> Result<usize> {
    let (nodes,): (i64,) = query_as("SELECT COUNT(*) FROM nodes WHERE seen_at >= ?")
        .bind(now() - TTL)
        .fetch_one(pool)
        .await?;
    let (all,): (i64,) = query_as(
        "SELECT COUNT(*) FROM instances i JOIN sessions s ON s.instance_id = i.id WHERE i.paused = 0",
    )
    .fetch_one(pool)
    .await?;
    Ok(usize::try_from(all / nodes.max(1) + 1).unwrap_or(usize::MAX))
}

/// A live lease held by another node.
#[derive(Debug, Clone)]
pub struct Elsewhere {
    pub addr: Option<String>,
    pub state: Option<serde_json::Value>,
}

pub async fn elsewhere(pool: &Pool, node: &Node, instance: &str) -> Result<Option<Elsewhere>> {
    let row: Option<(Option<String>, Option<String>)> = query_as(
        "SELECT n.addr, l.state FROM leases l LEFT JOIN nodes n ON n.id = l.node
         WHERE l.instance_id = ? AND l.node <> ? AND l.expires_at >= ?",
    )
    .bind(instance)
    .bind(&node.id)
    .bind(now())
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|(addr, state)| Elsewhere {
        addr,
        state: state.and_then(|s| serde_json::from_str(&s).ok()),
    }))
}

/// Publishes a client's state for the other nodes, without linking codes.
pub async fn set_state(
    pool: &Pool,
    node: &Node,
    instance: &str,
    mut state: serde_json::Value,
) -> Result<()> {
    if let Some(o) = state.as_object_mut() {
        o.remove("qr");
        o.remove("code");
    }
    query("UPDATE leases SET state = ? WHERE instance_id = ? AND node = ?")
        .bind(state.to_string())
        .bind(instance)
        .bind(&node.id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Asks the other nodes to let go of everything at once. For platforms that
/// start the new version and keep the old one around, unreachable.
pub async fn take_over(pool: &Pool, node: &Node) -> Result<u64> {
    let r = query("UPDATE nodes SET retired = 1 WHERE id <> ?")
        .bind(&node.id)
        .execute(pool)
        .await?;
    Ok(r.rows_affected())
}

/// Whether a newer node asked this one to let go.
pub async fn retired(pool: &Pool, node: &Node) -> Result<bool> {
    let r: Option<(i64,)> = query_as("SELECT retired FROM nodes WHERE id = ?")
        .bind(&node.id)
        .fetch_optional(pool)
        .await?;
    Ok(r.is_some_and(|r| r.0 != 0))
}

pub async fn leave(pool: &Pool, node: &Node) -> Result<()> {
    for q in [
        "DELETE FROM leases WHERE node = ?",
        "DELETE FROM nodes WHERE id = ?",
    ] {
        query(q).bind(&node.id).execute(pool).await?;
    }
    Ok(())
}

/// Our address on the private network we share with the database: the local
/// end of a route to it. No packet is sent. `None` if the database is behind
/// a local socket, which says nothing about the network.
pub async fn detect_addr(database_url: &str, port: u16) -> Option<String> {
    let url = reqwest::Url::parse(database_url).ok()?;
    if url
        .query_pairs()
        .any(|(k, v)| k == "host" && v.starts_with('/'))
    {
        return None;
    }
    let target = tokio::net::lookup_host((url.host_str()?, url.port().unwrap_or(5432)))
        .await
        .ok()?
        .next()?;
    let any = if target.is_ipv6() {
        "[::]:0"
    } else {
        "0.0.0.0:0"
    };
    let socket = tokio::net::UdpSocket::bind(any).await.ok()?;
    socket.connect(target).await.ok()?;
    let ip = socket.local_addr().ok()?.ip();
    Some(format!("http://{}", std::net::SocketAddr::new(ip, port)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn addresses() {
        let socket = "postgres://u:p@localhost/db?host=/cloudsql/p:r:i";
        assert_eq!(detect_addr(socket, 80).await, None);
        let tcp = detect_addr("postgres://u:p@127.0.0.1:5432/db", 80).await;
        assert_eq!(tcp.as_deref(), Some("http://127.0.0.1:80"));
    }

    #[tokio::test]
    async fn one_node_at_a_time() {
        let pool = crate::db::test_pool().await;
        for id in ["i", "j"] {
            query("INSERT INTO instances (id, name, created_at) VALUES (?, 'x', 0)")
                .bind(id)
                .execute(&pool)
                .await
                .unwrap();
            query("INSERT INTO sessions (instance_id, data, updated_at) VALUES (?, '{}', 0)")
                .bind(id)
                .execute(&pool)
                .await
                .unwrap();
        }
        let (a, b) = (Node::new(Some("http://a".into())), Node::new(None));
        beat(&pool, &a).await.unwrap();
        assert_eq!(orphans(&pool, 9).await.unwrap(), ["i", "j"]);
        assert!(acquire(&pool, &a, "i").await.unwrap());
        assert!(!acquire(&pool, &b, "i").await.unwrap());
        assert!(acquire(&pool, &a, "i").await.unwrap(), "its own, again");
        assert_eq!(orphans(&pool, 9).await.unwrap(), ["j"]);
        assert_eq!(beat(&pool, &a).await.unwrap(), ["i"]);

        let state = serde_json::json!({"status": "qr_required", "qr": "secret"});
        set_state(&pool, &a, "i", state).await.unwrap();
        let e = elsewhere(&pool, &b, "i").await.unwrap().unwrap();
        assert_eq!(e.addr.as_deref(), Some("http://a"));
        assert_eq!(e.state, Some(serde_json::json!({"status": "qr_required"})));
        assert!(elsewhere(&pool, &a, "i").await.unwrap().is_none());

        // a stops renewing: b takes over, and a must let go.
        query("UPDATE leases SET expires_at = 1")
            .execute(&pool)
            .await
            .unwrap();
        assert!(beat(&pool, &a).await.unwrap().is_empty());
        assert!(acquire(&pool, &b, "i").await.unwrap());
        assert!(!acquire(&pool, &a, "i").await.unwrap());
        assert!(beat(&pool, &a).await.unwrap().is_empty());

        // A newer node tells the others to go, and stays itself.
        beat(&pool, &b).await.unwrap();
        assert_eq!(take_over(&pool, &a).await.unwrap(), 1);
        assert!(retired(&pool, &b).await.unwrap());
        assert!(!retired(&pool, &a).await.unwrap());

        // Paused instances are not run, nor picked up by others.
        query("UPDATE instances SET paused = 1")
            .execute(&pool)
            .await
            .unwrap();
        assert!(beat(&pool, &b).await.unwrap().is_empty());
        leave(&pool, &b).await.unwrap();
        assert!(orphans(&pool, 9).await.unwrap().is_empty());
    }
}
