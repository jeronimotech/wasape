//! Charging accounts for their plan through [Bold](https://bold.co), month
//! by month: the customer asks for a payment link, pays on Bold's page, and
//! the account is extended when Bold says so. Nothing renews on its own.
//!
//! A payment counts only when Bold tells us, by its signed webhook or when
//! we ask for the link's status; never because of what a browser says.

use std::time::Duration;

use anyhow::{bail, Context, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::Sha256;
use subtle::ConstantTimeEq;

use crate::db::{now, query, query_as, Pool};
use crate::mail::{self, Moment};

const DAY: i64 = 86_400;
/// What one payment buys.
const PERIOD_DAYS: i64 = 30;
/// How long an account goes on after its time runs out.
pub const GRACE: i64 = 5 * DAY;
/// When we say that the time is running out.
const NOTICE: i64 = 5 * DAY;
/// How long after its time runs out an unpaid account keeps its numbers and
/// their messages.
pub const KEEP: i64 = 90 * DAY;
/// How long before erasing them we say so for the last time.
const LAST_CALL: i64 = 7 * DAY;
/// How long a payment link works.
const LINK_LIFE: i64 = DAY;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Plan {
    pub id: String,
    pub name: String,
    /// Per month, in whole units of the currency.
    pub price: i64,
    pub currency: String,
    pub max_instances: i64,
    pub monthly_messages: i64,
}

#[derive(Debug, Clone)]
pub struct Billing {
    pub plans: Vec<Plan>,
    api: String,
    key: String,
    /// Bold signs with the secret of the product the sale came from.
    secrets: Vec<String>,
    /// Where customers reach this server.
    public_url: String,
    http: reqwest::Client,
}

/// How a payment stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Approved,
    Rejected,
    Voided,
    Expired,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Payment {
    pub reference: String,
    pub plan: String,
    pub amount: i64,
    pub currency: String,
    pub status: String,
    pub created_at: i64,
    pub paid_at: Option<i64>,
}

impl Billing {
    /// From `WASAPE_PLANS`, `BOLD_API_KEY`, `BOLD_WEBHOOK_SECRET` and
    /// `WASAPE_PUBLIC_URL`. `None` if there are no plans.
    pub fn from_env() -> Result<Option<Self>> {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        let Some(plans) = var("WASAPE_PLANS") else {
            return Ok(None);
        };
        let need = |k: &str| var(k).with_context(|| format!("WASAPE_PLANS also needs {k}"));
        let api = var("BOLD_API_URL").unwrap_or_else(|| "https://integrations.api.bold.co".into());
        Self::new(
            serde_json::from_str(&plans).context("WASAPE_PLANS")?,
            &api,
            &need("BOLD_API_KEY")?,
            &need("BOLD_WEBHOOK_SECRET")?,
            &need("WASAPE_PUBLIC_URL")?,
        )
        .map(Some)
    }

    pub fn new(
        plans: Vec<Plan>,
        api: &str,
        key: &str,
        secrets: &str,
        public_url: &str,
    ) -> Result<Self> {
        let secrets: Vec<String> = secrets
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        if secrets.is_empty() {
            bail!("BOLD_WEBHOOK_SECRET is empty: anyone could sign a payment");
        }
        if plans.iter().any(|p| p.price <= 0) {
            bail!("WASAPE_PLANS: every price must be above zero");
        }
        Ok(Self {
            plans,
            api: api.trim_end_matches('/').to_owned(),
            key: key.trim().to_owned(),
            secrets,
            public_url: public_url.trim_end_matches('/').to_owned(),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
        })
    }

    pub fn plan(&self, id: &str) -> Option<&Plan> {
        self.plans.iter().find(|p| p.id == id)
    }

    /// Where to pay for `plan`. A link made in the last hours is given again.
    pub async fn checkout(&self, pool: &Pool, account: &str, plan: &Plan) -> Result<String> {
        let t = now();
        let open: Option<(String,)> = query_as(
            "SELECT url FROM payments WHERE account_id = ? AND plan = ? AND amount = ? AND currency = ?
             AND status = 'pending' AND url IS NOT NULL AND created_at > ? ORDER BY created_at DESC LIMIT 1",
        )
        .bind(account)
        .bind(&plan.id)
        .bind(plan.price)
        .bind(&plan.currency)
        .bind(t - LINK_LIFE / 2)
        .fetch_optional(pool)
        .await?;
        if let Some((url,)) = open {
            return Ok(url);
        }
        let reference = format!("WSP-{}", uuid::Uuid::new_v4().simple());
        // Recorded before Bold knows it: no payment can come from nowhere.
        query(
            "INSERT INTO payments (reference, account_id, plan, amount, currency, max_instances, monthly_messages, days, status, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'pending', ?)",
        )
        .bind(&reference)
        .bind(account)
        .bind(&plan.id)
        .bind(plan.price)
        .bind(&plan.currency)
        .bind(plan.max_instances)
        .bind(plan.monthly_messages)
        .bind(PERIOD_DAYS)
        .bind(t)
        .execute(pool)
        .await?;
        let reply = self
            .http
            .post(format!("{}/online/link/v1", self.api))
            .header("authorization", format!("x-api-key {}", self.key))
            .json(&json!({
                "amount_type": "CLOSE",
                "amount": {"currency": plan.currency, "total_amount": plan.price, "tip_amount": 0, "taxes": []},
                "reference": reference,
                "description": format!("Acceso a wasape cloud (SaaS), plan {}, {PERIOD_DAYS} dias", plan.name),
                // Nanoseconds, unlike everything else.
                "expiration_date": (t + LINK_LIFE) * 1_000_000_000,
                "callback_url": format!("{}/panel?paid=1", self.public_url),
            }))
            .send()
            .await?;
        let status = reply.status();
        let v: Value = reply.json().await.unwrap_or_default();
        let (Some(link), Some(url)) = (
            v["payload"]["payment_link"].as_str(),
            v["payload"]["url"].as_str(),
        ) else {
            query("UPDATE payments SET status = 'failed' WHERE reference = ?")
                .bind(&reference)
                .execute(pool)
                .await?;
            bail!(
                "Bold did not make a payment link: HTTP {status} {}",
                v["errors"]
            );
        };
        query("UPDATE payments SET link = ?, url = ? WHERE reference = ?")
            .bind(link)
            .bind(url)
            .bind(&reference)
            .execute(pool)
            .await?;
        Ok(url.to_owned())
    }

    /// Whether Bold signed this body: HMAC-SHA256 of its base64.
    pub fn signed(&self, body: &[u8], signature: &str) -> bool {
        self.secrets.iter().any(|s| {
            <Hmac<Sha256> as KeyInit>::new_from_slice(s.as_bytes()).is_ok_and(|mut mac| {
                mac.update(B64.encode(body).as_bytes());
                let want: String = mac
                    .finalize()
                    .into_bytes()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                bool::from(
                    want.as_bytes()
                        .ct_eq(signature.trim().to_ascii_lowercase().as_bytes()),
                )
            })
        })
    }

    /// Acts on a webhook whose signature was checked. Events that are not
    /// about our payments are ignored: a merchant has one webhook for all.
    pub async fn on_event(&self, pool: &Pool, event: &Value) -> Result<()> {
        let outcome = match event["type"].as_str() {
            Some("SALE_APPROVED") => Outcome::Approved,
            Some("SALE_REJECTED") => Outcome::Rejected,
            Some("VOID_APPROVED") => Outcome::Voided,
            _ => return Ok(()),
        };
        let data = &event["data"];
        let Some(reference) = data["metadata"]["reference"].as_str() else {
            return Ok(());
        };
        let known: Option<(i64, String)> =
            query_as("SELECT amount, currency FROM payments WHERE reference = ?")
                .bind(reference)
                .fetch_optional(pool)
                .await?;
        let Some((amount, currency)) = known else {
            return Ok(());
        };
        // The link fixes the amount; Bold may report it converted to pesos.
        let paid = &data["amount"];
        tracing::info!(%reference, ?outcome, asked = amount, %currency, reported = %paid["total"], in_currency = %paid["currency"], "news from Bold");
        if outcome == Outcome::Approved
            && paid["currency"].as_str() == Some(currency.as_str())
            && paid["total"].as_f64().is_some_and(|t| t < amount as f64)
        {
            tracing::error!(%reference, "paid less than the plan costs: not applied");
            return Ok(());
        }
        settle(pool, reference, outcome, data["payment_id"].as_str()).await
    }

    /// Asks Bold about payments whose webhook has not come.
    async fn reconcile(&self, pool: &Pool) -> Result<()> {
        let t = now();
        let open: Vec<(String, String, i64)> = query_as(
            "SELECT reference, link, created_at FROM payments WHERE status IN ('pending', 'rejected')
             AND link IS NOT NULL AND created_at < ? AND created_at > ? ORDER BY created_at LIMIT 100",
        )
        .bind(t - 180)
        .bind(t - LINK_LIFE - DAY)
        .fetch_all(pool)
        .await?;
        for (reference, link, created) in open {
            let v: Value = self
                .http
                .get(format!("{}/online/link/v1/{link}", self.api))
                .header("authorization", format!("x-api-key {}", self.key))
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            let status = v["status"].as_str().or(v["payload"]["status"].as_str());
            let outcome = match status {
                Some("PAID") => Outcome::Approved,
                Some("EXPIRED" | "CANCELLED") => Outcome::Expired,
                // Not paid, and it cannot be any more.
                Some("ACTIVE" | "REJECTED") if t - created > LINK_LIFE + 3600 => Outcome::Expired,
                _ => continue,
            };
            settle(pool, &reference, outcome, None).await?;
        }
        Ok(())
    }

    /// Follows payments and due dates until the process ends. Several nodes
    /// may do it at once: every step takes effect once.
    pub async fn supervise(self: std::sync::Arc<Self>, pool: Pool) {
        loop {
            if let Err(e) = self.reconcile(&pool).await {
                tracing::warn!("asking Bold about payments: {e:#}");
            }
            if let Err(e) = due(&pool).await {
                tracing::error!("due dates: {e:#}");
            }
            tokio::time::sleep(Duration::from_secs(120)).await;
        }
    }
}

/// The new end of an account's time after paying. What was left of another
/// plan is worth the days it buys of the new one.
fn extend(t: i64, until: Option<i64>, old: Option<i64>, new: i64, days: i64) -> i64 {
    let left = until.map_or(0, |u| (u - t).max(0));
    let left = match old {
        Some(old) if new > 0 => {
            i64::try_from(i128::from(left) * i128::from(old) / i128::from(new)).unwrap_or(left)
        }
        _ => left,
    };
    t + left + days * DAY
}

/// What people call a plan. Ours are known; others go by their id.
fn plan_name(id: &str, es: bool) -> &str {
    match (id, es) {
        ("starter", true) => "Inicial",
        ("starter", false) => "Starter",
        ("team", true) => "Equipo",
        ("team", false) => "Team",
        _ => id,
    }
}

/// Records how a payment ended. The same news may come several times, from
/// the webhook, its retries and our own questions: only the first counts.
pub async fn settle(
    pool: &Pool,
    reference: &str,
    outcome: Outcome,
    provider_id: Option<&str>,
) -> Result<()> {
    let t = now();
    let mut tx = pool.begin().await?;
    let (to, from) = match outcome {
        // A rejected card may be followed by one that works.
        Outcome::Approved => ("approved", "'pending', 'rejected', 'expired', 'failed'"),
        Outcome::Rejected => ("rejected", "'pending'"),
        Outcome::Expired => ("expired", "'pending', 'rejected'"),
        Outcome::Voided => ("voided", "'approved'"),
    };
    type Row = (String, String, i64, i64, i64, i64, String);
    let changed: Option<Row> = query_as(&format!(
        "UPDATE payments SET status = ?1, provider_id = COALESCE(?2, provider_id),
             paid_at = CASE WHEN ?1 = 'approved' THEN ?3 ELSE paid_at END
         WHERE reference = ?4 AND status IN ({from})
         RETURNING account_id, plan, amount, max_instances, monthly_messages, days, currency"
    ))
    .bind(to)
    .bind(provider_id)
    .bind(t)
    .bind(reference)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((account, plan, amount, instances, messages, days, currency)) = changed else {
        return Ok(());
    };
    let mut paid_until = None;
    match outcome {
        Outcome::Approved => {
            crate::accounts::lock(&mut tx, &account).await?;
            let (until, old): (Option<i64>, Option<i64>) =
                query_as("SELECT paid_until, plan_amount FROM accounts WHERE id = ?")
                    .bind(&account)
                    .fetch_one(&mut *tx)
                    .await?;
            let until = extend(t, until, old, amount, days);
            paid_until = Some(until);
            // One suspended by hand stays so: paying does not undo it.
            query(
                "UPDATE accounts SET plan = ?, plan_amount = ?, max_instances = ?, monthly_messages = ?, paid_until = ?,
                     status = CASE WHEN status = 'unpaid' THEN 'active' ELSE status END WHERE id = ?",
            )
            .bind(&plan)
            .bind(amount)
            .bind(instances)
            .bind(messages)
            .bind(until)
            .bind(&account)
            .execute(&mut *tx)
            .await?;
            tracing::info!(%account, %plan, "payment approved");
        }
        Outcome::Voided => {
            query("UPDATE accounts SET paid_until = ? WHERE id = ? AND paid_until > ?")
                .bind(t)
                .bind(&account)
                .bind(t)
                .execute(&mut *tx)
                .await?;
            tracing::warn!(%account, "payment voided");
        }
        Outcome::Rejected | Outcome::Expired => {}
    }
    tx.commit().await?;
    if let Some(until) = paid_until {
        // The payment is settled whatever happens to the email.
        let r = mail::to_account(pool, &account, |es, panel| {
            mail::paid(es, panel, plan_name(&plan, es), amount, &currency, until)
        });
        if let Err(e) = r.await {
            tracing::error!("telling about a payment: {e:#}");
        }
    }
    Ok(())
}

/// Notes that the accounts in `which` were told about their due date, and
/// returns those that had not been. Of several nodes, one gets each.
async fn to_tell(
    pool: &Pool,
    moment: Moment,
    status: &str,
    from: i64,
    to: i64,
) -> Result<Vec<(String, i64)>> {
    Ok(query_as(
        "INSERT INTO notices (account_id, kind, paid_until, created_at)
         SELECT id, ?1, paid_until, ?2 FROM accounts WHERE status = ?3 AND paid_until >= ?4 AND paid_until < ?5
         ON CONFLICT DO NOTHING RETURNING account_id, paid_until",
    )
    .bind(moment.name())
    .bind(now())
    .bind(status)
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await?)
}

/// Tells accounts that their time is running out, stops the ones that did,
/// and erases the numbers of those that never paid again. Numbers that stop
/// disconnect but stay linked: see [`crate::nodes::beat`].
pub async fn due(pool: &Pool) -> Result<()> {
    let t = now();
    let tell = |account: String, moment, until| async move {
        mail::to_account(pool, &account, |es, panel| {
            mail::due(es, panel, moment, until)
        })
        .await
    };
    for (account, until) in to_tell(pool, Moment::Soon, "active", t, t + NOTICE).await? {
        let numbers: Vec<(String,)> = query_as("SELECT id FROM instances WHERE account_id = ?")
            .bind(&account)
            .fetch_all(pool)
            .await?;
        for (id,) in numbers {
            let data = json!({"paidUntil": until, "stopsAt": until + GRACE});
            crate::webhooks::enqueue(pool, &id, "account.payment_due", data).await?;
        }
        tell(account, Moment::Soon, until).await?;
    }
    for (account, until) in to_tell(pool, Moment::Ended, "active", t - GRACE, t).await? {
        tell(account, Moment::Ended, until).await?;
    }
    let stopped =
        query("UPDATE accounts SET status = 'unpaid' WHERE status = 'active' AND paid_until < ?")
            .bind(t - GRACE)
            .execute(pool)
            .await?
            .rows_affected();
    if stopped > 0 {
        tracing::info!(accounts = stopped, "stopped for lack of payment");
    }
    let last_call = t - KEEP + LAST_CALL;
    for (account, until) in to_tell(pool, Moment::Stopped, "unpaid", last_call, t).await? {
        tell(account, Moment::Stopped, until).await?;
    }
    for (account, until) in to_tell(pool, Moment::Erasing, "unpaid", t - KEEP, last_call).await? {
        tell(account, Moment::Erasing, until).await?;
    }
    // One statement, so that a payment coming in right now is not ignored.
    let erased = query(
        "DELETE FROM instances WHERE account_id IN (SELECT id FROM accounts WHERE status = 'unpaid' AND paid_until < ?)",
    )
    .bind(t - KEEP)
    .execute(pool)
    .await?
    .rows_affected();
    if erased > 0 {
        tracing::warn!(numbers = erased, "erased: unpaid for 90 days");
    }
    Ok(())
}

pub async fn payments(pool: &Pool, account: &str) -> Result<Vec<Payment>> {
    Ok(query_as(
        "SELECT reference, plan, amount, currency, status, created_at, paid_at FROM payments
         WHERE account_id = ? AND status IN ('approved', 'voided') ORDER BY created_at DESC LIMIT 100",
    )
    .bind(account)
    .fetch_all(pool)
    .await?)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn time_paid_for_is_kept() {
        let t = 1_000_000_000;
        let month = 30 * DAY;
        assert_eq!(extend(t, None, None, 19, 30), t + month);
        // Late or expired: it starts today.
        assert_eq!(extend(t, Some(t - DAY), Some(19), 19, 30), t + month);
        // Early, or during a trial: added to what is left.
        assert_eq!(extend(t, Some(t + 3 * DAY), Some(19), 19, 30), t + 33 * DAY);
        assert_eq!(extend(t, Some(t + 3 * DAY), None, 19, 30), t + 33 * DAY);
        // A month of 20 is worth ten days of 60.
        assert_eq!(extend(t, Some(t + month), Some(20), 60, 30), t + 40 * DAY);
    }

    #[test]
    fn signatures() {
        let b = Billing::new(vec![], "http://x", "k", "one, two", "http://y").unwrap();
        // echo -n '{"a":1}' | base64 | tr -d '\n' | openssl dgst -sha256 -hmac two
        let good = "4a1c9ca971bda0f6276e91bb84200fcb7069eb27d62cd6dc31aa5eec9b2bed94";
        assert!(b.signed(br#"{"a":1}"#, good));
        assert!(!b.signed(br#"{"a":2}"#, good));
        assert!(!b.signed(br#"{"a":1}"#, ""));
        assert!(Billing::new(vec![], "http://x", "k", " ,", "http://y").is_err());
    }
}
