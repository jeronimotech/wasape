//! Emails to customers and to the operator, through [Resend](https://resend.com).
//! They wait in the database until they go out, so a restart or an outage of
//! Resend loses none. Without `RESEND_API_KEY`, nothing is written or sent.

use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde_json::json;

use crate::db::{now, query, query_as, Pool};
use crate::vault;

/// Seconds a node has to send what it took: longer than a request may last.
const CLAIM: i64 = 60;
/// Resend remembers an idempotency key for 24 hours: retries end before.
const RETRY_DELAYS: [i64; 7] = [30, 120, 600, 1800, 3600, 3 * 3600, 6 * 3600];

#[derive(Debug, Clone)]
pub struct Mail {
    api: String,
    key: String,
    /// `wasape <avisos@example.com>`.
    from: String,
    reply_to: Option<String>,
    /// Who hears about people that write from the website.
    operator: Option<String>,
    /// Where customers reach the panel.
    public_url: String,
    http: reqwest::Client,
}

static MAIL: OnceLock<Mail> = OnceLock::new();

/// What an email says: its subject, its paragraphs, and a button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Letter {
    pub subject: String,
    pub text: Vec<String>,
    /// Label and address.
    pub button: Option<(String, String)>,
}

impl Mail {
    /// From `RESEND_API_KEY`, `WASAPE_MAIL_FROM`, `WASAPE_MAIL_REPLY_TO`,
    /// `WASAPE_OPERATOR_EMAIL` and `WASAPE_PUBLIC_URL`.
    pub fn from_env() -> Result<Option<Self>> {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        let Some(key) = var("RESEND_API_KEY") else {
            return Ok(None);
        };
        let need = |k: &str| var(k).with_context(|| format!("RESEND_API_KEY also needs {k}"));
        Self::new(
            &var("RESEND_API_URL").unwrap_or_else(|| "https://api.resend.com".into()),
            &key,
            &need("WASAPE_MAIL_FROM")?,
            var("WASAPE_MAIL_REPLY_TO"),
            var("WASAPE_OPERATOR_EMAIL"),
            &need("WASAPE_PUBLIC_URL")?,
        )
        .map(Some)
    }

    pub fn new(
        api: &str,
        key: &str,
        from: &str,
        reply_to: Option<String>,
        operator: Option<String>,
        public_url: &str,
    ) -> Result<Self> {
        Ok(Self {
            api: api.trim_end_matches('/').to_owned(),
            key: key.trim().to_owned(),
            from: from.to_owned(),
            reply_to,
            operator,
            public_url: public_url.trim_end_matches('/').to_owned(),
            http: reqwest::Client::builder()
                // So that Resend can tell where requests come from.
                .user_agent(concat!("wasape/", env!("CARGO_PKG_VERSION")))
                .timeout(Duration::from_secs(20))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
        })
    }

    /// Starts using it, for the rest of the process.
    pub fn install(self) {
        let _ = MAIL.set(self);
    }

    async fn send(&self, m: &Due) -> Result<()> {
        let Due(id, to, reply_to, subject, vault::Text(body), lang, _) = m;
        let letter: Vec<String> = serde_json::from_str(body)?;
        let (button, text) = match letter.split_last_chunk::<2>() {
            Some((text, [label, url])) if !label.is_empty() => (Some((label, url)), text),
            Some((text, _)) => (None, text),
            None => bail!("malformed email"),
        };
        let mut req = json!({
            "from": self.from,
            "to": [to],
            "subject": subject,
            "text": plain(text, button),
            "html": html(subject, text, button, lang),
        });
        if let Some(r) = reply_to.as_ref().or(self.reply_to.as_ref()) {
            req["reply_to"] = json!(r);
        }
        let resp = self
            .http
            .post(format!("{}/emails", self.api))
            .bearer_auth(&self.key)
            .header("idempotency-key", id)
            .json(&req)
            .send()
            .await?;
        if resp.status().is_success() {
            return Ok(());
        }
        let status = resp.status();
        let why: String = resp.text().await?.chars().take(300).collect();
        Err(anyhow!("HTTP {status}: {why}"))
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn plain(text: &[String], button: Option<(&String, &String)>) -> String {
    let mut out = text.join("\n\n");
    if let Some((label, url)) = button {
        out.push_str(&format!("\n\n{label}: {url}"));
    }
    out + "\n\nwasape\n"
}

/// Mail programs know little CSS: everything goes in the elements.
fn html(subject: &str, text: &[String], button: Option<(&String, &String)>, lang: &str) -> String {
    let ps: String = text
        .iter()
        .map(|p| {
            format!(
                "<p style=\"margin:0 0 16px\">{}</p>",
                escape(p).replace('\n', "<br>")
            )
        })
        .collect();
    let button = button.map_or_else(String::new, |(label, url)| {
        format!(
            "<p style=\"margin:28px 0 8px\"><a href=\"{}\" style=\"background:#5B3DF5;color:#ffffff;text-decoration:none;font-weight:600;padding:14px 22px;border-radius:12px;display:inline-block\">{}</a></p>",
            escape(url),
            escape(label)
        )
    });
    format!(
        "<!DOCTYPE html><html lang=\"{}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>{subject}</title></head>\
         <body style=\"margin:0;padding:24px 12px;background:#F2F1F8;color:#17123D;font:400 17px/1.55 system-ui,-apple-system,'Segoe UI',Roboto,sans-serif\">\
         <table role=\"presentation\" width=\"100%\" cellpadding=\"0\" cellspacing=\"0\"><tr><td align=\"center\">\
         <table role=\"presentation\" width=\"100%\" cellpadding=\"0\" cellspacing=\"0\" style=\"max-width:560px;text-align:left\">\
         <tr><td style=\"background:#2A1F7A;color:#ffffff;font-size:22px;font-weight:700;padding:20px 28px;border-radius:20px 20px 0 0\">wasape</td></tr>\
         <tr><td style=\"background:#ffffff;padding:28px;border-radius:0 0 20px 20px\"><h1 style=\"font-size:24px;line-height:1.2;margin:0 0 18px\">{subject}</h1>{ps}{button}</td></tr>\
         </table></td></tr></table></body></html>",
        escape(lang),
        subject = escape(subject),
    )
}

/// Queues an email. Does nothing if mail is off.
pub async fn enqueue(
    db: impl sqlx::Executor<'_, Database = sqlx::Any>,
    to: &str,
    reply_to: Option<&str>,
    lang: &str,
    letter: Letter,
) -> Result<()> {
    if MAIL.get().is_none() {
        return Ok(());
    }
    let (label, url) = letter.button.unwrap_or_default();
    let mut body = letter.text;
    body.extend([label, url]);
    let t = now();
    query(
        "INSERT INTO emails (id, recipient, reply_to, subject, body, lang, next_attempt_at, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(to)
    .bind(reply_to)
    // A line break here could pass for another header.
    .bind(letter.subject.replace(['\r', '\n'], " "))
    .bind(vault::seal(&serde_json::to_string(&body)?))
    .bind(lang)
    .bind(t)
    .bind(t)
    .execute(db)
    .await?;
    Ok(())
}

/// Writes to an account in its language. `letter` gets whether that is
/// Spanish, and the address of the panel.
pub async fn to_account(
    pool: &Pool,
    account: &str,
    letter: impl FnOnce(bool, &str) -> Letter,
) -> Result<()> {
    let Some(mail) = MAIL.get() else {
        return Ok(());
    };
    let who: Option<(Option<String>, Option<String>)> =
        query_as("SELECT email, lang FROM accounts WHERE id = ?")
            .bind(account)
            .fetch_optional(pool)
            .await?;
    let Some((Some(email), lang)) = who else {
        return Ok(());
    };
    let lang = if lang.as_deref() == Some("en") {
        "en"
    } else {
        "es"
    };
    let letter = letter(lang == "es", &format!("{}/panel", mail.public_url));
    enqueue(pool, &email, None, lang, letter).await
}

/// Whether emails go out at all.
pub fn is_on() -> bool {
    MAIL.get().is_some()
}

/// Writes to someone who has no account yet.
pub async fn to_person(
    pool: &Pool,
    email: &str,
    lang: &str,
    letter: impl FnOnce(bool, &str) -> Letter,
) -> Result<()> {
    let Some(mail) = MAIL.get() else {
        return Ok(());
    };
    let letter = letter(lang != "en", &format!("{}/panel", mail.public_url));
    enqueue(pool, email, None, lang, letter).await
}

/// Tells the operator about the server itself.
pub async fn alert(pool: &Pool, letter: Letter) -> Result<()> {
    match MAIL.get().and_then(|m| m.operator.as_deref()) {
        Some(op) => enqueue(pool, op, None, "es", letter).await,
        None => Ok(()),
    }
}

/// Writes to the operator, with answers going to `reply_to`.
pub async fn to_operator(pool: &Pool, reply_to: &str, letter: Letter) -> Result<()> {
    match MAIL.get().and_then(|m| m.operator.as_deref()) {
        Some(op) => enqueue(pool, op, Some(reply_to), "es", letter).await,
        None => Ok(()),
    }
}

/// A day as people write it, in Colombia's time (UTC-5).
pub fn day(unix: i64, es: bool) -> String {
    const ES: [&str; 12] = [
        "enero",
        "febrero",
        "marzo",
        "abril",
        "mayo",
        "junio",
        "julio",
        "agosto",
        "septiembre",
        "octubre",
        "noviembre",
        "diciembre",
    ];
    const EN: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let local = unix - 5 * 3600;
    let ym = crate::db::month(local);
    let (y, m) = ym.split_once('-').unwrap_or_default();
    let month: usize = m.parse().unwrap_or(1);
    // Days since the first of this month: step back until the month changes.
    let today = local.div_euclid(86_400);
    let d = (0..31)
        .take_while(|n| crate::db::month((today - n) * 86_400) == ym)
        .count();
    let name = if es { ES } else { EN }
        .get(month.saturating_sub(1))
        .copied()
        .unwrap_or_default();
    if es {
        format!("{d} de {name} de {y}")
    } else {
        format!("{name} {d}, {y}")
    }
}

#[derive(sqlx::FromRow)]
struct Due(
    String,
    String,
    Option<String>,
    String,
    vault::Text,
    String,
    i64,
);

/// Sends what is due; returns how many it took.
pub async fn deliver_due(pool: &Pool) -> Result<usize> {
    let Some(mail) = MAIL.get() else {
        return Ok(0);
    };
    let due: Vec<Due> = query_as(
        "UPDATE emails SET next_attempt_at = ?2 WHERE next_attempt_at <= ?1 AND id IN (
             SELECT id FROM emails WHERE sent_at IS NULL AND failed_at IS NULL AND next_attempt_at <= ?1
             ORDER BY created_at LIMIT 2)
         RETURNING id, recipient, reply_to, subject, body, lang, attempts",
    )
    .bind(now())
    .bind(now() + CLAIM)
    .fetch_all(pool)
    .await?;
    for m in &due {
        match mail.send(m).await {
            Ok(()) => {
                // What it said is not needed any more.
                query("UPDATE emails SET sent_at = ?, attempts = attempts + 1, body = '' WHERE id = ?")
                    .bind(now())
                    .bind(&m.0)
                    .execute(pool)
                    .await?;
            }
            Err(e) => {
                let delay = usize::try_from(m.6)
                    .ok()
                    .and_then(|n| RETRY_DELAYS.get(n))
                    .copied();
                tracing::warn!(id = %m.0, attempt = m.6 + 1, "email: {e:#}");
                query("UPDATE emails SET attempts = attempts + 1, last_error = ?, next_attempt_at = ?, failed_at = ? WHERE id = ?")
                    .bind(format!("{e:#}"))
                    .bind(now() + delay.unwrap_or(0))
                    .bind(delay.is_none().then(now))
                    .bind(&m.0)
                    .execute(pool)
                    .await?;
            }
        }
    }
    Ok(due.len())
}

/// Sends emails until the process ends. Two a second at most, well under
/// Resend's limit even with several servers.
pub async fn dispatcher(pool: Pool) {
    loop {
        let wait = match deliver_due(&pool).await {
            Ok(0) => 3,
            Ok(_) => 1,
            Err(e) => {
                tracing::error!("mail: {e:#}");
                10
            }
        };
        tokio::time::sleep(Duration::from_secs(wait)).await;
    }
}

// ---- what we write ------------------------------------------------------

fn letter<const N: usize>(subject: &str, text: [String; N], label: &str, url: String) -> Letter {
    Letter {
        subject: subject.to_owned(),
        text: text.into(),
        button: Some((label.to_owned(), url)),
    }
}

pub fn welcome(es: bool, panel: &str) -> Letter {
    if es {
        letter("Tu cuenta de wasape está lista", [
            "Ya puedes conectar tu WhatsApp. Entra al panel con la llave que te mostramos al abrir la cuenta, agrega un número y vincúlalo desde el teléfono.".into(),
            "Por seguridad no enviamos la llave por correo. Si la perdiste, responde este mensaje.".into(),
            "wasape no es de WhatsApp ni de Meta, y WhatsApp puede bloquear números que usan servicios no oficiales. Empieza con uno que puedas perder y escribe solo a quien espera tu mensaje.".into(),
        ], "Abrir el panel", panel.to_owned())
    } else {
        letter("Your wasape account is ready", [
            "You can connect your WhatsApp now. Sign in to the panel with the key we showed you when you opened the account, add a number and link it from the phone.".into(),
            "To keep it safe, we do not send the key by email. If you lost it, answer this message.".into(),
            "wasape is not part of WhatsApp or Meta, and WhatsApp may ban numbers that use unofficial services. Start with one you can afford to lose, and write only to people who expect it.".into(),
        ], "Open the panel", panel.to_owned())
    }
}

/// The link that opens a free account, or gets back into one.
pub fn dev_link(es: bool, panel: &str, token: &str) -> Letter {
    let url = format!("{panel}#dev={token}");
    if es {
        letter("Entra a wasape", [
            "Con este botón abres tu cuenta del plan Dev de wasape y recibes tu llave. Si ya tenías cuenta, te da una llave nueva y la anterior deja de servir.".into(),
            "Funciona una vez, durante una hora. Si no lo pediste, no hagas nada.".into(),
        ], "Abrir mi cuenta", url)
    } else {
        letter("Sign in to wasape", [
            "This button opens your wasape account, on the Dev plan, and gives you your key. If you already had an account, it gives you a new key and the old one stops working.".into(),
            "It works once, for an hour. If you did not ask for it, do nothing.".into(),
        ], "Open my account", url)
    }
}

pub fn dev_idle(es: bool, panel: &str, gone: i64) -> Letter {
    let d = day(gone, es);
    if es {
        letter("Desconectamos tu número de wasape", [
            "Llevas un mes sin usar wasape con tu agente. El plan Dev es gratis y tiene cupos limitados, así que desconectamos los números que no se usan.".into(),
            format!("Para seguir, entra al panel, conecta tu número y abre una sesión con tu agente. Si no lo haces antes del {d}, cerramos la cuenta para darle el cupo a otra persona."),
        ], "Volver a conectarlo", panel.to_owned())
    } else {
        letter("We disconnected your wasape number", [
            "You have not used wasape with your agent for a month. The Dev plan is free and has limited seats, so we disconnect numbers that are not used.".into(),
            format!("To go on, sign in to the panel, connect your number and open a session with your agent. If you do not do it before {d}, we close the account to give the seat to someone else."),
        ], "Connect it again", panel.to_owned())
    }
}

pub fn paid(es: bool, panel: &str, plan: &str, amount: i64, currency: &str, until: i64) -> Letter {
    let (d, url) = (day(until, es), format!("{panel}#/plan"));
    if es {
        letter("Recibimos tu pago", [
            format!("Gracias. Recibimos {currency} {amount} por el plan {plan}."),
            format!("Tu cuenta queda activa hasta el {d}. No hay cobros automáticos: te avisamos antes de que venza."),
        ], "Ver mi plan", url)
    } else {
        letter("We got your payment", [
            format!("Thank you. We received {currency} {amount} for the {plan} plan."),
            format!("Your account is active until {d}. Nothing is charged automatically: we will tell you before it ends."),
        ], "See my plan", url)
    }
}

/// The four moments of a plan running out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    /// It ends in a few days.
    Soon,
    /// It ended; the numbers go on for some days.
    Ended,
    /// The numbers were disconnected.
    Stopped,
    /// The numbers will be erased in a few days.
    Erasing,
}

impl Moment {
    pub fn name(self) -> &'static str {
        match self {
            Self::Soon => "soon",
            Self::Ended => "ended",
            Self::Stopped => "stopped",
            Self::Erasing => "erasing",
        }
    }
}

pub fn due(es: bool, panel: &str, moment: Moment, until: i64) -> Letter {
    let url = format!("{panel}#/plan");
    let on = |t: i64| day(t, es);
    let (stops, erased) = (
        on(until + crate::billing::GRACE),
        on(until + crate::billing::KEEP),
    );
    let until = on(until);
    match (es, moment) {
        (true, Moment::Soon) => letter(&format!("Tu plan de wasape vence el {until}"), [
            "Para que tus números sigan en línea, paga otro mes desde el panel. Los días que te quedan no se pierden: se suman.".into(),
            format!("Si no pagas, tus números se desconectan el {stops}."),
        ], "Pagar otro mes", url),
        (true, Moment::Ended) => letter("Tu plan de wasape venció", [
            format!("Tus números siguen funcionando hasta el {stops}. Ese día se desconectan si no has pagado."),
        ], "Pagar otro mes", url),
        (true, Moment::Stopped) => letter("Desconectamos tus números de wasape", [
            "Tu plan venció y no recibimos el pago, así que tus números ya no envían ni reciben mensajes por wasape. En el teléfono, WhatsApp sigue como siempre.".into(),
            format!("Al pagar vuelven solos. Si no pagas antes del {erased}, se borran con sus mensajes y contactos."),
        ], "Pagar y reconectar", url),
        (true, Moment::Erasing) => letter(&format!("Borraremos tus números de wasape el {erased}"), [
            "Tu plan venció hace casi tres meses. Ese día borramos tus números, sus mensajes y sus contactos de wasape, y no se podrán recuperar.".into(),
            "Si quieres conservarlos, paga antes. Si ya no los necesitas, no tienes que hacer nada.".into(),
        ], "Conservar mis números", url),
        (false, Moment::Soon) => letter(&format!("Your wasape plan ends on {until}"), [
            "To keep your numbers online, pay for another month in the panel. You do not lose the days you have left: they are added.".into(),
            format!("If you do not pay, your numbers disconnect on {stops}."),
        ], "Pay for another month", url),
        (false, Moment::Ended) => letter("Your wasape plan has ended", [
            format!("Your numbers go on working until {stops}. On that day they disconnect if you have not paid."),
        ], "Pay for another month", url),
        (false, Moment::Stopped) => letter("We disconnected your wasape numbers", [
            "Your plan ended and we did not receive a payment, so your numbers no longer send or receive messages through wasape. On the phone, WhatsApp works as always.".into(),
            format!("They come back when you pay. If you do not pay before {erased}, they are deleted with their messages and contacts."),
        ], "Pay and reconnect", url),
        (false, Moment::Erasing) => letter(&format!("We will delete your wasape numbers on {erased}"), [
            "Your plan ended almost three months ago. On that day we delete your numbers, their messages and their contacts from wasape, and they cannot be recovered.".into(),
            "If you want to keep them, pay before then. If you do not need them any more, you do not have to do anything.".into(),
        ], "Keep my numbers", url),
    }
}

pub fn unlinked(es: bool, panel: &str, name: &str, id: &str) -> Letter {
    let url = format!("{panel}#/n/{id}");
    if es {
        letter(&format!("{name} se desvinculó de wasape"), [
            format!("WhatsApp cerró la sesión de {name}. Mientras tanto, ese número no envía ni recibe mensajes por wasape."),
            "Suele pasar cuando alguien quita el dispositivo desde el teléfono. Para volver a usarlo, vincúlalo otra vez. Si no puedes entrar a WhatsApp en el teléfono, puede que WhatsApp haya bloqueado el número.".into(),
        ], "Vincular otra vez", url)
    } else {
        letter(&format!("{name} was unlinked from wasape"), [
            format!("WhatsApp closed the session of {name}. For now, that number does not send or receive messages through wasape."),
            "It usually happens when someone removes the device from the phone. To use it again, link it once more. If you cannot get into WhatsApp on the phone, WhatsApp may have banned the number.".into(),
        ], "Link it again", url)
    }
}

/// Someone wrote from the website: for the operator.
pub fn lead(name: &str, email: &str, company: &str, numbers: &str, message: &str) -> Letter {
    let or = |s: &str| {
        if s.is_empty() {
            "no dijo".to_owned()
        } else {
            s.to_owned()
        }
    };
    Letter {
        subject: format!("Solicitud de {name} en wasape.com"),
        text: vec![
            format!(
                "Correo: {email}\nEmpresa: {}\nNúmeros: {}",
                or(company),
                or(numbers)
            ),
            or(message),
            "Para contestarle, responde este correo.".into(),
        ],
        button: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days() {
        // 2026-12-22 03:00 UTC is still the 21st in Bogotá.
        assert_eq!(day(1_797_908_400, true), "21 de diciembre de 2026");
        assert_eq!(day(1_797_908_400 + 3 * 3600, false), "December 22, 2026");
        assert_eq!(day(1_798_779_600, true), "1 de enero de 2027");
        assert_eq!(day(951_843_600, false), "February 29, 2000");
    }

    #[test]
    fn names_cannot_carry_html() {
        let l = unlinked(true, "https://x/panel", "<b>\"Ventas\"</b>", "i");
        let b = l.button.as_ref().map(|(a, b)| (a, b));
        let page = html(&l.subject, &l.text, b, "es");
        assert!(!page.contains("<b>") && page.contains("&lt;b&gt;&quot;Ventas&quot;"));
    }
}
