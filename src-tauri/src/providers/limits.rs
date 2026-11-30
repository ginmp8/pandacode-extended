//! Account usage limits seen during a run. A `limited` event carries the reset
//! time in milliseconds when the harness reports one, and `null` otherwise:
//! a reset schedule is never guessed.

use super::*;

const CODEX_WINDOWS: [&str; 2] = ["primary", "secondary"];

#[derive(Default)]
pub(super) struct CodexLimits(HashMap<String, Value>);

impl CodexLimits {
    fn update(&mut self, snapshot: &Value) {
        if !snapshot.is_object() {
            return;
        }
        // Older app-servers omit the ID for the default Codex bucket.
        let id = limit_id(&snapshot["limitId"]).unwrap_or("codex");
        let bucket = self.0.entry(id.to_owned()).or_insert_with(|| json!({}));
        for name in CODEX_WINDOWS {
            let window = &snapshot[name];
            // A new window duration invalidates data about the previous window.
            if window["windowDurationMins"].is_number()
                && bucket[name]["windowDurationMins"].is_number()
                && window["windowDurationMins"] != bucket[name]["windowDurationMins"]
            {
                bucket[name] = Value::Null;
            }
            for key in ["usedPercent", "windowDurationMins", "resetsAt"] {
                if !window[key].is_null() {
                    bucket[name][key] = window[key].clone();
                }
            }
        }
    }

    fn reset(&self, bucket: Option<&str>, now: i64) -> Option<i64> {
        let snapshot = self.0.get(bucket.unwrap_or("codex"))?;
        codex_exhausted_reset(snapshot, now)
    }
}

fn limit_id(value: &Value) -> Option<&str> {
    value.as_str().filter(|id| !id.is_empty())
}

pub(super) fn codex_error_bucket(params: &Value) -> Option<&str> {
    let error = &params["error"];
    limit_id(&error["codexErrorInfo"]["usageLimitExceeded"]["limitId"])
        .or_else(|| limit_id(&error["limitId"]))
        .or_else(|| limit_id(&params["limitId"]))
}

pub(super) fn codex_now_ms() -> i64 {
    std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() as i64
}

fn reset_millis(value: &Value) -> Option<i64> {
    let seconds = value.as_i64()?;
    (0..=253_402_300_799).contains(&seconds).then(|| seconds * 1000)
}

fn exhausted_window_reset(window: &Value, now: i64) -> Option<i64> {
    if window["usedPercent"].as_f64()? < 100.0 {
        return None;
    }
    reset_millis(&window["resetsAt"]).filter(|reset| *reset > now)
}

fn codex_exhausted_reset(snapshot: &Value, now: i64) -> Option<i64> {
    CODEX_WINDOWS.iter().filter_map(|name| exhausted_window_reset(&snapshot[*name], now)).max()
}

fn codex_usage_limit(error: &Value) -> bool {
    let info = &error["codexErrorInfo"];
    info == "usageLimitExceeded" || info.get("usageLimitExceeded").is_some()
}

impl Protocol {
    pub(super) fn limited_event(&self, resets_at: Option<i64>, window: Option<&str>) -> AgentEvent {
        let label = match window {
            Some("five_hour") => "5-hour usage limit reached",
            Some("seven_day" | "seven_day_opus" | "seven_day_sonnet") => "Weekly usage limit reached",
            _ => "Usage limit reached",
        };
        // Structured data bypasses the generic metadata allowlist on purpose.
        let mut event = self.event("limited", label, None);
        event.data = Some(json!({"resetsAt":resets_at,"window":window}));
        event
    }

    /// Claude Code reports each limit check; `rejected` means the account is out until `resetsAt`.
    pub(super) fn claude_rate_limit(&self, value: &Value, step: &mut Step) {
        let info = &value["rate_limit_info"];
        // An account pool leaves an account near its limit for the next turn.
        if self.config.provider == "claude" {
            let window = info["rateLimitType"].as_str().unwrap_or("unknown");
            let resets = info["resetsAt"].as_i64().map(|seconds| seconds * 1000);
            match info["status"].as_str() {
                Some("allowed_warning") => crate::account_pool::note_usage(&self.config.session_id, "claude", window, crate::account_pool::NEAR_PERCENT, resets),
                Some("allowed") => crate::account_pool::note_usage(&self.config.session_id, "claude", window, 0.0, None),
                _ => {}
            }
        }
        if info["status"] == "rejected" {
            let resets = info["resetsAt"].as_i64().filter(|seconds| *seconds > 0).map(|seconds| seconds * 1000);
            step.events.push(self.limited_event(resets, info["rateLimitType"].as_str()));
        }
    }

    pub(super) fn codex_rate_limits(&mut self, params: &Value) {
        let snapshot = &params["rateLimits"];
        self.codex_limits.update(snapshot);
        let id = limit_id(&snapshot["limitId"]).unwrap_or("codex");
        // Only the account's Codex windows contribute to account pool health.
        if id != "codex" {
            return;
        }
        let Some(bucket) = self.codex_limits.0.get(id) else { return };
        for name in CODEX_WINDOWS {
            let window = &bucket[name];
            if let Some(percent) = window["usedPercent"].as_f64().filter(|_| snapshot[name].is_object()) {
                crate::account_pool::note_usage(
                    &self.config.session_id, "codex", name, percent, reset_millis(&window["resetsAt"]),
                );
            }
        }
    }

    pub(super) fn codex_limited(&self, params: &Value) -> Option<AgentEvent> {
        codex_usage_limit(&params["error"]).then(|| {
            let reset = self.codex_limits.reset(codex_error_bucket(params), codex_now_ms());
            self.limited_event(reset, None)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::config;
    use super::*;

    #[test]
    fn claude_rejection_carries_its_reset_and_allowed_checks_are_quiet() {
        let p = Protocol::new(config("claude"));
        let mut step = Step::default();
        p.claude_rate_limit(&json!({"type":"rate_limit_event","rate_limit_info":{"status":"allowed","resetsAt":1791013800,"rateLimitType":"five_hour"}}), &mut step);
        assert!(step.events.is_empty());
        p.claude_rate_limit(&json!({"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1791013800,"rateLimitType":"five_hour"}}), &mut step);
        assert_eq!(step.events[0].kind, "limited");
        assert_eq!(step.events[0].text, "5-hour usage limit reached");
        assert_eq!(step.events[0].data.as_ref().unwrap()["resetsAt"], 1_791_013_800_000_i64);
        let mut unknown = Step::default();
        p.claude_rate_limit(&json!({"rate_limit_info":{"status":"rejected"}}), &mut unknown);
        assert!(unknown.events[0].data.as_ref().unwrap()["resetsAt"].is_null(), "no reset time is invented");
    }

    #[test]
    fn codex_limit_errors_use_the_exhausted_window_reset_only() {
        let mut p = Protocol::new(config("codex"));
        assert!(p.codex_limited(&json!({"error":{"message":"boom","codexErrorInfo":"badRequest"}})).is_none());
        let event = p.codex_limited(&json!({"error":{"message":"limit","codexErrorInfo":"usageLimitExceeded"}})).unwrap();
        assert!(event.data.unwrap()["resetsAt"].is_null(), "unknown until a snapshot arrives");
        let future = codex_now_ms() / 1000 + 3600;
        p.codex_rate_limits(&json!({"rateLimits":{"primary":{"usedPercent":100,"resetsAt":future},"secondary":{"usedPercent":63,"resetsAt":future + 5000}}}));
        p.codex_rate_limits(&json!({"rateLimits":{"limitId":"codex","primary":{"usedPercent":100},"secondary":null}}));
        p.codex_rate_limits(&json!({"rateLimits":{"limitId":"other","primary":{"usedPercent":100,"resetsAt":future + 200}}}));
        let event = p.codex_limited(&json!({"error":{"codexErrorInfo":{"usageLimitExceeded":{}}}})).unwrap();
        assert_eq!(event.data.unwrap()["resetsAt"], future * 1000);
        let event = p.codex_limited(&json!({"error":{"codexErrorInfo":{"usageLimitExceeded":{"limitId":"other"}}}})).unwrap();
        assert_eq!(event.data.unwrap()["resetsAt"], (future + 200) * 1000);
    }

    #[test]
    fn codex_rejects_expired_invalid_and_overflowing_reset_times() {
        let now = 100_000;
        for reset in [json!(100), json!(i64::MAX), json!("300"), Value::Null] {
            assert_eq!(codex_exhausted_reset(&json!({"primary":{"usedPercent":100,"resetsAt":reset}}), now), None);
        }
        assert_eq!(codex_exhausted_reset(&json!({"primary":{"usedPercent":99,"resetsAt":300}}), now), None);
        assert_eq!(codex_exhausted_reset(&json!({"secondary":{"usedPercent":100.5,"resetsAt":300}}), now), Some(300_000));
    }
}
