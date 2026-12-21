//! Send governor: paces each instance's outgoing messages so a number does
//! not send like a bot. Every send waits a random gap after the previous
//! one, and counts over the last minute, hour and day are capped, as is the
//! number of new chats (chats this instance never wrote to) per day.

use serde::{Deserialize, Serialize};

/// Per-instance limits. The defaults are conservative on purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Limits {
    /// Random gap between two sends, in milliseconds.
    pub min_gap_ms: u64,
    pub max_gap_ms: u64,
    pub per_minute: u32,
    pub per_hour: u32,
    pub per_day: u32,
    /// First messages to chats this instance never wrote to, per day.
    pub new_chats_per_day: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            min_gap_ms: 2_000,
            max_gap_ms: 5_000,
            per_minute: 12,
            per_hour: 200,
            per_day: 1_000,
            new_chats_per_day: 50,
        }
    }
}

impl Limits {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.min_gap_ms > self.max_gap_ms {
            return Err("minGapMs must not exceed maxGapMs");
        }
        if self.max_gap_ms > 3_600_000 {
            return Err("maxGapMs must be at most one hour");
        }
        if self.per_minute == 0 || self.per_hour == 0 || self.per_day == 0 {
            return Err("perMinute, perHour and perDay must be at least 1");
        }
        Ok(())
    }

    /// A random gap in `min_gap_ms..=max_gap_ms`.
    pub fn gap_ms(&self) -> u64 {
        if self.max_gap_ms <= self.min_gap_ms {
            return self.min_gap_ms;
        }
        self.min_gap_ms + rand::random::<u64>() % (self.max_gap_ms - self.min_gap_ms + 1)
    }
}

/// What the instance has sent recently. Times are unix seconds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub last_minute: u32,
    pub last_hour: u32,
    pub last_day: u32,
    pub new_chats_last_day: u32,
    /// Oldest send in each window, to know when a slot frees up.
    #[serde(skip)]
    pub oldest_in_minute: Option<i64>,
    #[serde(skip)]
    pub oldest_in_hour: Option<i64>,
    #[serde(skip)]
    pub oldest_in_day: Option<i64>,
    #[serde(skip)]
    pub oldest_new_chat_in_day: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Send,
    /// Try again in this many seconds; `reason` names the limit.
    Wait {
        secs: i64,
        reason: &'static str,
    },
}

/// Whether a message may go now. `new_chat`: the first message to its chat.
pub fn decide(limits: &Limits, usage: &Usage, new_chat: bool, now: i64) -> Decision {
    let checks = [
        (
            usage.last_minute,
            limits.per_minute,
            usage.oldest_in_minute,
            60,
            "perMinute",
        ),
        (
            usage.last_hour,
            limits.per_hour,
            usage.oldest_in_hour,
            3_600,
            "perHour",
        ),
        (
            usage.last_day,
            limits.per_day,
            usage.oldest_in_day,
            86_400,
            "perDay",
        ),
    ];
    for (used, cap, oldest, window, reason) in checks {
        if used >= cap {
            return wait(oldest, window, now, reason);
        }
    }
    if new_chat && usage.new_chats_last_day >= limits.new_chats_per_day {
        return wait(usage.oldest_new_chat_in_day, 86_400, now, "newChatsPerDay");
    }
    Decision::Send
}

fn wait(oldest: Option<i64>, window: i64, now: i64, reason: &'static str) -> Decision {
    let secs = oldest.map_or(window, |o| (o + window - now).max(1));
    Decision::Wait { secs, reason }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        assert!(Limits::default().validate().is_ok());
        let bad = Limits {
            min_gap_ms: 10,
            max_gap_ms: 5,
            ..Limits::default()
        };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn gap_within_bounds() {
        let l = Limits::default();
        for _ in 0..100 {
            let g = l.gap_ms();
            assert!((l.min_gap_ms..=l.max_gap_ms).contains(&g));
        }
    }

    #[test]
    fn caps_and_waits() {
        let l = Limits::default();
        assert_eq!(decide(&l, &Usage::default(), true, 1000), Decision::Send);
        let full_minute = Usage {
            last_minute: 12,
            oldest_in_minute: Some(970),
            ..Usage::default()
        };
        assert_eq!(
            decide(&l, &full_minute, false, 1000),
            Decision::Wait {
                secs: 30,
                reason: "perMinute"
            }
        );
        let new_chats = Usage {
            new_chats_last_day: 50,
            oldest_new_chat_in_day: Some(0),
            ..Usage::default()
        };
        assert_eq!(decide(&l, &new_chats, false, 1000), Decision::Send);
        assert_eq!(
            decide(&l, &new_chats, true, 1000),
            Decision::Wait {
                secs: 85_400,
                reason: "newChatsPerDay"
            }
        );
    }
}
