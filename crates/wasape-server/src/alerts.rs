//! What whoever runs the server should hear about without having to look:
//! that many numbers share one way out to the internet, and that WhatsApp is
//! unlinking several, which may be how a wave of bans begins.

use anyhow::Result;

use crate::db::{now, query, query_as, Pool};
use crate::mail::{self, Letter};

const DAY: i64 = 86_400;
/// The first count of numbers online that is worth telling. After it, each
/// time it doubles.
const NUMBERS: i64 = 20;
/// Different numbers unlinked within a day.
const UNLINKS: usize = 3;

pub async fn record_unlink(pool: &Pool, instance: &str, reason: &str) -> Result<()> {
    query("INSERT INTO unlinks (instance_id, reason, created_at) VALUES (?, ?, ?)")
        .bind(instance)
        .bind(reason.chars().take(200).collect::<String>())
        .bind(now())
        .execute(pool)
        .await?;
    Ok(())
}

/// Whether to tell about `name` now: not if it was told after `since`. Of
/// several nodes asking at once, one gets a yes.
async fn claim(pool: &Pool, name: &str, since: i64) -> Result<bool> {
    let r = query(
        "INSERT INTO alerts (name, told_at) VALUES (?1, ?2)
         ON CONFLICT (name) DO UPDATE SET told_at = excluded.told_at WHERE alerts.told_at < ?3",
    )
    .bind(name)
    .bind(now())
    .bind(since)
    .execute(pool)
    .await?;
    Ok(r.rows_affected() == 1)
}

pub async fn online(pool: &Pool) -> Result<i64> {
    let (n,): (i64,) = query_as(
        "SELECT COUNT(*) FROM leases WHERE expires_at >= ? AND state LIKE '%\"connected\"%'",
    )
    .bind(now())
    .fetch_one(pool)
    .await?;
    Ok(n)
}

pub async fn check(pool: &Pool) -> Result<()> {
    if !mail::is_on() {
        return Ok(());
    }
    let n = online(pool).await?;
    if n >= NUMBERS {
        let mut step = NUMBERS;
        while step * 2 <= n {
            step *= 2;
        }
        // Once for each step, for good.
        if claim(pool, &format!("numbers:{step}"), 0).await? {
            mail::alert(pool, Letter {
                subject: format!("wasape tiene {n} números en línea"),
                text: vec![
                    format!("Llegamos a {step} números conectados al tiempo. Todos salen a internet por la misma infraestructura."),
                    "Es buen momento para decidir cómo separar las salidas. Te vuelvo a avisar cuando esta cifra se duplique.".into(),
                ],
                button: None,
            })
            .await?;
        }
    }

    let t = now();
    query("DELETE FROM unlinks WHERE created_at < ?")
        .bind(t - 7 * DAY)
        .execute(pool)
        .await?;
    let gone: Vec<(String, String)> = query_as(
        "SELECT instance_id, MAX(reason) FROM unlinks WHERE created_at > ? GROUP BY instance_id",
    )
    .bind(t - DAY)
    .fetch_all(pool)
    .await?;
    if gone.len() >= UNLINKS && claim(pool, "unlinks", t - DAY).await? {
        let mut reasons = std::collections::BTreeMap::<&str, usize>::new();
        for (_, r) in &gone {
            *reasons.entry(r).or_default() += 1;
        }
        let list: Vec<String> = reasons
            .iter()
            .map(|(r, n)| format!("{n}: {}", explain(r)))
            .collect();
        mail::alert(pool, Letter {
            subject: format!("WhatsApp desvinculó {} números en un día", gone.len()),
            text: vec![
                format!("En las últimas 24 horas se desvincularon {} números, de {} que siguen en línea.", gone.len(), n),
                list.join("\n"),
                "Si son clientes sin relación entre sí, puede ser el comienzo de una ola de bloqueos: conviene cerrar los registros nuevos y revisar qué estaban enviando. Si sigue igual, te aviso otra vez mañana.".into(),
            ],
            button: None,
        })
        .await?;
    }
    Ok(())
}

/// What we know of a reason. WhatsApp does not say "banned" in so many
/// words, so neither do we.
fn explain(reason: &str) -> String {
    match reason {
        "device_removed" => {
            "alguien quitó el dispositivo desde el teléfono, o WhatsApp lo retiró".into()
        }
        r if r.contains("403") => format!("WhatsApp rechazó la cuenta, posible bloqueo ({r})"),
        r => format!("WhatsApp cerró la sesión ({r})"),
    }
}

pub async fn supervise(pool: Pool) {
    loop {
        if let Err(e) = check(&pool).await {
            tracing::error!("alerts: {e:#}");
        }
        tokio::time::sleep(std::time::Duration::from_secs(300)).await;
    }
}
