//! Configurable success rule for the connection watchdog.
//!
//! Three modes:
//! - `strict` (default): internet ≥ 1 of enabled base targets, YouTube and
//!   Discord (built-in ids `yt`, `dc`) must both answer; remaining service
//!   targets are optional and only produce a warning when their majority fails.
//! - `soft`: the previous rule — internet ≥ 1 and a strict majority of all
//!   enabled service targets, binding for success.
//! - `custom`: user-defined internet threshold (`any`/`all`), required service
//!   targets (all must answer), optional threshold (`majority`/`any`/`ignore`,
//!   warning only) and what to do when the internet is unavailable
//!   (`pause` = outside the bypass, `failure` = count as a bypass failure).
//!
//! The rule is stored in the local settings file and shared with the watchdog
//! worker; evaluation is pure and covered by unit tests.

use super::*;

pub const RULE_STRICT: &str = "strict";
pub const RULE_SOFT: &str = "soft";
pub const RULE_CUSTOM: &str = "custom";

pub const INTERNET_ANY: &str = "any";
pub const INTERNET_ALL: &str = "all";

pub const OPTIONAL_MAJORITY: &str = "majority";
pub const OPTIONAL_ANY: &str = "any";
pub const OPTIONAL_IGNORE: &str = "ignore";

pub const OFFLINE_PAUSE: &str = "pause";
pub const OFFLINE_FAILURE: &str = "failure";

/// Built-in bypass services that are mandatory in the "strict" preset.
pub const STRICT_REQUIRED_IDS: [&str; 2] = ["yt", "dc"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuccessRule {
    pub mode: String,
    /// `any` (at least one enabled base target) or `all` (every enabled one).
    pub internet: String,
    /// Service target ids that must all answer (strict/custom).
    pub required: Vec<String>,
    /// Threshold for the remaining service targets: majority / any / ignore.
    pub optional: String,
    /// `pause` (outside the bypass, no restart) or `failure`.
    pub internet_down: String,
    /// "soft" preset: the optional majority is binding for success (the old
    /// rule). In "strict"/"custom" it only produces a warning.
    pub soft_binding: bool,
}

impl Default for SuccessRule {
    fn default() -> Self {
        Self::strict()
    }
}

impl SuccessRule {
    pub fn strict() -> Self {
        Self {
            mode: RULE_STRICT.into(),
            internet: INTERNET_ANY.into(),
            required: STRICT_REQUIRED_IDS.iter().map(|s| s.to_string()).collect(),
            optional: OPTIONAL_MAJORITY.into(),
            internet_down: OFFLINE_PAUSE.into(),
            soft_binding: false,
        }
    }

    pub fn soft() -> Self {
        Self {
            mode: RULE_SOFT.into(),
            internet: INTERNET_ANY.into(),
            required: Vec::new(),
            optional: OPTIONAL_MAJORITY.into(),
            internet_down: OFFLINE_PAUSE.into(),
            soft_binding: true,
        }
    }

    pub fn custom(
        internet: &str,
        required: Vec<String>,
        optional: &str,
        internet_down: &str,
    ) -> Self {
        let mut req: Vec<String> = Vec::new();
        for id in required {
            let id = id.trim().to_string();
            if !id.is_empty() && !req.contains(&id) {
                req.push(id);
            }
        }
        Self {
            mode: RULE_CUSTOM.into(),
            internet: if internet == INTERNET_ALL {
                INTERNET_ALL.into()
            } else {
                INTERNET_ANY.into()
            },
            required: req,
            optional: match optional {
                OPTIONAL_ANY => OPTIONAL_ANY.into(),
                OPTIONAL_IGNORE => OPTIONAL_IGNORE.into(),
                _ => OPTIONAL_MAJORITY.into(),
            },
            internet_down: if internet_down == OFFLINE_FAILURE {
                OFFLINE_FAILURE.into()
            } else {
                OFFLINE_PAUSE.into()
            },
            soft_binding: false,
        }
    }

    /// Resolves a rule from the settings fields (mode + custom fields).
    pub fn from_settings(
        mode: &str,
        internet: &str,
        required: &str,
        optional: &str,
        internet_down: &str,
    ) -> Self {
        match mode {
            RULE_SOFT => Self::soft(),
            RULE_CUSTOM => Self::custom(
                internet,
                parse_required_list(required),
                optional,
                internet_down,
            ),
            _ => Self::strict(),
        }
    }

    pub fn is_required(&self, id: &str) -> bool {
        self.required.iter().any(|r| r == id)
    }

    pub fn is_soft(&self) -> bool {
        self.soft_binding
    }

    /// `pause`: gateway/internet unavailability is handled like "outside the
    /// bypass" (no restart/reselect, pause after 3 checks).
    pub fn pauses_when_offline(&self) -> bool {
        self.internet_down != OFFLINE_FAILURE
    }
}

/// Parses a comma/space/semicolon separated list of target ids.
pub fn parse_required_list(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        let id = part.trim();
        if !id.is_empty() && !out.iter().any(|x| x == id) {
            out.push(id.to_string());
        }
    }
    out
}

pub fn required_to_string(ids: &[String]) -> String {
    ids.join(",")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GroupTally {
    pub ok: u32,
    pub total: u32,
    pub need: u32,
    pub met: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RuleTally {
    pub internet: GroupTally,
    pub required: GroupTally,
    pub optional: GroupTally,
    /// Gateway+internet condition: the internet group did not reach its need.
    pub internet_down: bool,
    pub required_met: bool,
    pub optional_met: bool,
    /// Main success (without the optional warning).
    pub ok: bool,
    /// Main success, but optional services did not reach their threshold
    /// (strict/custom only; in soft mode the majority is binding).
    pub degraded: bool,
}

fn optional_need(mode: &str, total: u32) -> u32 {
    if total == 0 {
        return 0;
    }
    match mode {
        OPTIONAL_IGNORE => 0,
        OPTIONAL_ANY => 1,
        _ => total / 2 + 1,
    }
}

/// Computes group tallies for the rule. `results` are the probe results of
/// the enabled targets in order; `None` fills only totals/needs for summaries
/// in the UI (the `ok`/`degraded` fields are then not meaningful).
pub fn evaluate_rule(
    targets: &[TargetDef],
    rule: &SuccessRule,
    results: Option<&[bool]>,
) -> RuleTally {
    let mut internet = GroupTally::default();
    let mut required = GroupTally::default();
    let mut optional = GroupTally::default();
    let judged = results.is_some();
    let mut idx = 0usize;
    for t in targets {
        match t.group {
            TargetGroup::Base => {
                if t.enabled {
                    internet.total += 1;
                    if judged && results.and_then(|r| r.get(idx)).copied().unwrap_or(false) {
                        internet.ok += 1;
                    }
                    idx += 1;
                }
            }
            TargetGroup::Service => {
                if rule.is_required(&t.id) {
                    // A required target counts even when it is disabled in an
                    // inconsistent state: it must answer, so it fails.
                    required.total += 1;
                    if t.enabled {
                        if judged && results.and_then(|r| r.get(idx)).copied().unwrap_or(false) {
                            required.ok += 1;
                        }
                        idx += 1;
                    }
                } else if t.enabled {
                    optional.total += 1;
                    if judged && results.and_then(|r| r.get(idx)).copied().unwrap_or(false) {
                        optional.ok += 1;
                    }
                    idx += 1;
                }
            }
        }
    }
    internet.need = if internet.total == 0 {
        0
    } else if rule.internet == INTERNET_ALL {
        internet.total
    } else {
        1
    };
    required.need = required.total;
    optional.need = optional_need(&rule.optional, optional.total);
    internet.met = internet.ok >= internet.need;
    required.met = required.ok >= required.need;
    optional.met = optional.ok >= optional.need;
    if !judged {
        return RuleTally {
            internet,
            required,
            optional,
            internet_down: !internet.met,
            required_met: required.met,
            optional_met: optional.met,
            ok: false,
            degraded: false,
        };
    }
    let core_ok = internet.met && required.met;
    let ok = if rule.soft_binding {
        core_ok && optional.met
    } else {
        core_ok
    };
    let degraded = ok && !rule.soft_binding && optional.total > 0 && !optional.met;
    RuleTally {
        internet,
        required,
        optional,
        internet_down: !internet.met,
        required_met: required.met,
        optional_met: optional.met,
        ok,
        degraded,
    }
}

/// Totals/needs for the UI summaries.
pub fn rule_totals(targets: &[TargetDef], rule: &SuccessRule) -> RuleTally {
    evaluate_rule(targets, rule, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(mut t: Vec<TargetDef>, id: &str, enabled: bool) -> Vec<TargetDef> {
        if let Some(x) = t.iter_mut().find(|x| x.id == id) {
            x.enabled = enabled;
        }
        t
    }

    #[test]
    fn presets_and_settings_resolution() {
        let strict = SuccessRule::strict();
        assert_eq!(strict.mode, RULE_STRICT);
        assert!(strict.is_required("yt") && strict.is_required("dc"));
        assert!(!strict.is_required("tg"));
        assert!(strict.pauses_when_offline());
        assert!(!strict.is_soft());
        let soft = SuccessRule::soft();
        assert!(soft.is_soft() && soft.required.is_empty());
        assert_eq!(Settings::default().watchdog_success_rule(), strict);
        assert_eq!(
            SuccessRule::from_settings("soft", "all", "yt", "ignore", "failure"),
            SuccessRule::soft()
        );
        assert_eq!(
            SuccessRule::from_settings("custom", "all", "yt, tg,yt", "any", "failure"),
            SuccessRule::custom("all", vec!["yt".into(), "tg".into()], "any", "failure")
        );
        assert_eq!(
            SuccessRule::from_settings("custom", "weird", "", "weird", "weird"),
            SuccessRule::custom("any", vec![], "majority", "pause")
        );
        assert_eq!(parse_required_list(" a, b;c \n a "), vec!["a", "b", "c"]);
        assert_eq!(required_to_string(&["yt".into(), "dc".into()]), "yt,dc");
    }

    #[test]
    fn strict_requires_youtube_and_discord_optional_only_warns() {
        let d = builtin_targets(); // cf, go, yt, dc, tg (enabled)
        let r = SuccessRule::strict();
        // Base 1/2, YouTube+Discord ok, Telegram fails -> success with a warning.
        let t = evaluate_rule(&d, &r, Some(&[true, false, true, true, false]));
        assert_eq!((t.internet.ok, t.internet.need, t.internet.met), (1, 1, true));
        assert_eq!((t.required.ok, t.required.total, t.required.need), (2, 2, 2));
        assert!(t.required_met);
        assert_eq!((t.optional.ok, t.optional.total, t.optional.need), (0, 1, 1));
        assert!(!t.optional_met);
        assert!(t.ok && t.degraded);
        // YouTube fails -> failure even though Discord and Telegram answer.
        let t = evaluate_rule(&d, &r, Some(&[true, true, false, true, true]));
        assert_eq!((t.required.ok, t.required.need), (1, 2));
        assert!(!t.ok && !t.degraded && !t.required_met);
        // Both mandatory fail, optional passes -> still a failure.
        let t = evaluate_rule(&d, &r, Some(&[true, true, false, false, true]));
        assert!(!t.ok);
        // Base fails -> internet down, failure.
        let t = evaluate_rule(&d, &r, Some(&[false, false, true, true, true]));
        assert!(t.internet_down && !t.ok);
        // All good, Telegram ok -> success without warning.
        let t = evaluate_rule(&d, &r, Some(&[true, true, true, true, true]));
        assert!(t.ok && !t.degraded && t.optional_met);
        // A required target that is disabled is not silently skipped.
        let d2 = set(d.clone(), "dc", false);
        let t = evaluate_rule(&d2, &r, Some(&[true, true, true, true]));
        assert_eq!((t.required.ok, t.required.total, t.required.need), (1, 2, 2));
        assert!(!t.ok);
        assert_eq!(t.optional.total, 1);
    }

    #[test]
    fn soft_is_the_old_majority_rule() {
        let d = builtin_targets();
        let r = SuccessRule::soft();
        // Base 1/2, services 2/3 -> success.
        let t = evaluate_rule(&d, &r, Some(&[true, false, true, true, false]));
        assert!(t.ok && !t.degraded);
        assert_eq!((t.optional.ok, t.optional.total, t.optional.need), (2, 3, 2));
        assert!(t.required.total == 0);
        // Services 1/3 -> failure (binding in soft mode, not a warning).
        let t = evaluate_rule(&d, &r, Some(&[true, true, true, false, false]));
        assert!(!t.ok && !t.degraded && !t.optional_met);
        // Base 0/2 -> failure.
        let t = evaluate_rule(&d, &r, Some(&[false, false, true, true, true]));
        assert!(!t.ok && t.internet_down);
        // 6 services -> majority 4: 3 of 6 fails, 4 of 6 succeeds.
        let mut m = d.clone();
        for i in 0..3 {
            add_custom_target(&mut m, &format!("S{i}"), &format!("s{i}.example.com"), TargetGroup::Service).unwrap();
        }
        assert_eq!(rule_totals(&m, &r).optional.need, 4);
        assert!(!evaluate_rule(&m, &r, Some(&[true, true, true, true, true, false, false, false])).ok);
        let t = evaluate_rule(&m, &r, Some(&[true, true, true, true, false, false, true, true]));
        assert_eq!((t.optional.ok, t.optional.need), (4, 4));
        assert!(t.ok);
    }

    #[test]
    fn custom_internet_required_optional_and_offline() {
        let d = builtin_targets();
        // Internet "all": both Cloudflare and Google must answer.
        let r = SuccessRule::custom("all", vec!["yt".into()], "any", "failure");
        let t = evaluate_rule(&d, &r, Some(&[true, false, true, true, false]));
        assert!(t.internet_down && !t.ok);
        assert_eq!((t.internet.ok, t.internet.need), (1, 2));
        assert!(t.internet_down);
        assert!(!r.pauses_when_offline());
        // Only YouTube is required; Discord + Telegram are optional (need 1).
        let t = evaluate_rule(&d, &r, Some(&[true, true, true, false, false]));
        assert_eq!((t.required.total, t.required.need), (1, 1));
        assert!(t.required_met);
        assert_eq!((t.optional.ok, t.optional.total, t.optional.need), (0, 2, 1));
        assert!(t.ok && t.degraded);
        // Optional "any": one of Discord/Telegram is enough for no warning.
        let r_any = SuccessRule::custom("any", vec!["yt".into()], "any", "pause");
        let t = evaluate_rule(&d, &r_any, Some(&[true, true, true, false, true]));
        assert!(t.optional_met && t.ok && !t.degraded);
        // Optional "ignore": never a warning, never binding.
        let r_ign = SuccessRule::custom("any", vec!["yt".into()], "ignore", "pause");
        let t = evaluate_rule(&d, &r_ign, Some(&[true, true, true, false, false]));
        assert_eq!(t.optional.need, 0);
        assert!(t.optional_met && t.ok && !t.degraded);
        // Optional "majority" with 3 optional targets -> need 2.
        let r_maj = SuccessRule::custom("any", vec!["yt".into()], "majority", "pause");
        let t = evaluate_rule(&d, &r_maj, Some(&[true, true, true, true, false]));
        assert_eq!((t.optional.ok, t.optional.total, t.optional.need), (1, 2, 2));
        assert!(t.degraded && !t.optional_met);
        // Required list may name any service or built-in id; unknown ids are
        // ignored, Telegram can be made required.
        let r_tg = SuccessRule::custom("any", vec!["tg".into(), "no-such".into()], "majority", "pause");
        let t = evaluate_rule(&d, &r_tg, Some(&[true, true, true, true, false]));
        assert_eq!((t.required.ok, t.required.total), (0, 1));
        assert!(!t.ok);
        let t = evaluate_rule(&d, &r_tg, Some(&[true, true, true, false, true]));
        assert!(t.ok && t.degraded);
        // Totals-only mode for UI summaries.
        let tot = rule_totals(&d, &SuccessRule::strict());
        assert_eq!((tot.internet.total, tot.internet.need), (2, 1));
        assert_eq!((tot.required.total, tot.required.need), (2, 2));
        assert_eq!((tot.optional.total, tot.optional.need), (1, 1));
        // Custom target as required and as internet.
        let mut m = d.clone();
        let c = add_custom_target(&mut m, "Site", "site.example.com", TargetGroup::Base).unwrap();
        let r_site = SuccessRule::custom("all", vec![], "ignore", "pause");
        let tot = rule_totals(&m, &r_site);
        assert_eq!((tot.internet.total, tot.internet.need), (3, 3));
        let pos = m.iter().position(|x| x.id == c.id).unwrap();
        let mut res = vec![true; m.len()];
        res[pos] = false; // enabled order: cf, go, yt, dc, tg, site
        let t = evaluate_rule(&m, &r_site, Some(&res));
        assert!(t.internet_down && !t.ok);
    }
}
