//! Accounts/sync foundations: per-profile documents with revisions,
//! field-level three-way merge (openGym-style: a 409-style conflict
//! returns both sides instead of silently discarding), tombstone
//! deletions that stay deleted, and device pairing codes.
//!
//! This is the merge foundation only - passkey auth and transport are
//! server work that sits on top of this contract (see README roadmap).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// One synced document for one profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncDoc {
    pub id: String,
    pub profile_id: String,
    pub revision: u64,
    /// ISO-ish timestamp string; compared lexicographically.
    pub updated_at: String,
    /// Tombstone: deleted documents are kept so deletions stay deleted
    /// after merging with a stale copy.
    #[serde(default)]
    pub deleted: bool,
    #[serde(default)]
    pub payload: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SyncConflict {
    pub reason: String,
    pub local: SyncDoc,
    pub remote: SyncDoc,
}

/// Three-way field-level merge of JSON payloads.
/// - a key changed only locally takes the local value,
///   changed only remotely takes the remote value,
///   changed identically on both sides is kept,
///   changed differently on both sides is a conflict at that path.
///   Objects merge recursively; deleted keys merge as deletions.
pub fn merge_json(base: &Value, local: &Value, remote: &Value) -> Result<Value, Vec<String>> {
    fn merge_at(
        base: &Value,
        local: &Value,
        remote: &Value,
        path: &str,
        conflicts: &mut Vec<String>,
    ) -> Value {
        if local == remote {
            return local.clone();
        }
        if base == local {
            return remote.clone();
        }
        if base == remote {
            return local.clone();
        }
        let (Value::Object(bm), Value::Object(lm), Value::Object(rm)) = (base, local, remote)
        else {
            conflicts.push(path.to_string());
            return local.clone();
        };
        let mut out = Map::new();
        let mut keys: Vec<&String> = bm.keys().chain(lm.keys()).chain(rm.keys()).collect();
        keys.sort();
        keys.dedup();
        for key in keys {
            let bv = bm.get(key);
            let lv = lm.get(key);
            let rv = rm.get(key);
            let child = format!("{path}.{key}");
            if lv == rv {
                if let Some(v) = lv {
                    out.insert(key.clone(), v.clone());
                }
                continue;
            }
            if bv == lv {
                // Only remote changed (or added/deleted) it.
                if let Some(v) = rv {
                    out.insert(key.clone(), v.clone());
                }
                continue;
            }
            if bv == rv {
                // Only local changed (or added/deleted) it.
                if let Some(v) = lv {
                    out.insert(key.clone(), v.clone());
                }
                continue;
            }
            // Both sides changed it differently.
            match (bv, lv, rv) {
                (Some(b), Some(l), Some(r)) => {
                    out.insert(key.clone(), merge_at(b, l, r, &child, conflicts));
                }
                _ => conflicts.push(child),
            }
        }
        Value::Object(out)
    }
    let mut conflicts = Vec::new();
    let merged = merge_at(base, local, remote, "$", &mut conflicts);
    if conflicts.is_empty() {
        Ok(merged)
    } else {
        Err(conflicts)
    }
}

/// Merge two revisions of one document without a base: the higher
/// revision wins (tombstones included); equal revisions with different
/// content are a conflict (the caller must supply a base via
/// `merge_field_level` or bump a revision).
#[allow(clippy::result_large_err)]
pub fn merge_docs(local: SyncDoc, remote: SyncDoc) -> Result<SyncDoc, SyncConflict> {
    if local.id != remote.id || local.profile_id != remote.profile_id {
        return Err(SyncConflict {
            reason: "documents belong to different ids or profiles".to_string(),
            local,
            remote,
        });
    }
    match local.revision.cmp(&remote.revision) {
        std::cmp::Ordering::Greater => Ok(local),
        std::cmp::Ordering::Less => Ok(remote),
        std::cmp::Ordering::Equal => {
            if local.payload == remote.payload && local.deleted == remote.deleted {
                Ok(local)
            } else {
                Err(SyncConflict {
                    reason: format!("same revision {} with different content; supply a base for field-level merge", local.revision),
                    local,
                    remote,
                })
            }
        }
    }
}

/// Field-level merge of two revisions against their common base.
/// The result carries the higher revision (bump it before storing if you
/// want the merged document to win over both parents on the next sync).
#[allow(clippy::result_large_err)]
pub fn merge_field_level(
    base: &SyncDoc,
    local: SyncDoc,
    remote: SyncDoc,
) -> Result<SyncDoc, SyncConflict> {
    if local.id != remote.id || local.id != base.id || local.profile_id != remote.profile_id {
        return Err(SyncConflict {
            reason: "documents belong to different ids or profiles".to_string(),
            local,
            remote,
        });
    }
    // A side that deleted the doc wins only from a strictly higher revision.
    if local.deleted != remote.deleted {
        let (winner, loser) = if local.deleted {
            (&local, &remote)
        } else {
            (&remote, &local)
        };
        if winner.revision > loser.revision {
            return Ok(winner.clone());
        }
        if winner.revision == loser.revision {
            return Err(SyncConflict {
                reason: "delete vs edit at the same revision".to_string(),
                local,
                remote,
            });
        }
        // deletion is older than the edit: the edit stands
        return Ok(loser.clone());
    }
    let deleted_flag = local.deleted;
    match merge_json(&base.payload, &local.payload, &remote.payload) {
        Ok(payload) => {
            let mut merged = if local.revision >= remote.revision {
                local
            } else {
                remote
            };
            merged.payload = payload;
            merged.deleted = deleted_flag;
            Ok(merged)
        }
        Err(paths) => Err(SyncConflict {
            reason: format!("field conflicts at: {}", paths.join(", ")),
            local,
            remote,
        }),
    }
}

// ---------- Pairing codes (foundation) ----------

fn fnv1a(bytes: &[u8], mut h: u64) -> u64 {
    const PRIME: u64 = 0x0100_0000_01b3;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(PRIME);
    }
    h
}

/// Deterministic 6-digit pairing code from shared material + a counter.
/// Foundation only: it proves two devices derived the same code from the
/// same inputs; real pairing still needs an authenticated channel.
pub fn generate_pairing_code(material: &str, counter: u64) -> String {
    let mut h = fnv1a(material.as_bytes(), 0xcbf2_9ce4_8422_2325);
    for round in 0..=(counter as usize) {
        h = fnv1a(&round.to_le_bytes(), h);
        h = fnv1a(material.as_bytes(), h);
        h ^= h >> 29;
        h = h.wrapping_mul(0x8803_55f2_1e6d_1965);
    }
    format!("{:06}", h % 1_000_000)
}

pub fn pairing_code_matches(material: &str, counter: u64, code: &str) -> bool {
    generate_pairing_code(material, counter) == code.trim()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc(rev: u64, deleted: bool, payload: Value) -> SyncDoc {
        SyncDoc {
            id: "profile-data".to_string(),
            profile_id: "p1".to_string(),
            revision: rev,
            updated_at: "2026-12-30T00:00:00Z".to_string(),
            deleted,
            payload,
        }
    }

    #[test]
    fn field_level_merge_and_conflicts() {
        let base = doc(
            1,
            false,
            json!({"a": 1, "b": 2, "c": 3, "nested": {"x": 1, "y": 2}}),
        );
        let local = doc(
            2,
            false,
            json!({"a": 10, "b": 2, "c": 3, "nested": {"x": 9, "y": 2}}),
        );
        let remote = doc(
            2,
            false,
            json!({"a": 1, "b": 20, "nested": {"x": 1, "y": 8}}),
        );
        let merged = merge_field_level(&base, local, remote).expect("merge");
        assert_eq!(merged.payload["a"], 10); // local change
        assert_eq!(merged.payload["b"], 20); // remote change
        assert!(merged.payload.get("c").is_none()); // remote deleted, local untouched
        assert_eq!(merged.payload["nested"]["x"], 9);
        assert_eq!(merged.payload["nested"]["y"], 8);

        // Both sides change the same field differently -> conflict naming the path.
        let base = doc(1, false, json!({"a": 1}));
        let local = doc(2, false, json!({"a": 2}));
        let remote = doc(2, false, json!({"a": 3}));
        let err = merge_field_level(&base, local.clone(), remote).expect_err("conflict");
        assert!(err.reason.contains("$.a"), "{}", err.reason);
        // Same change on both sides is fine.
        let remote = doc(2, false, json!({"a": 2}));
        let merged = merge_field_level(&base, local, remote).expect("same change");
        assert_eq!(merged.payload["a"], 2);
    }

    #[test]
    fn revision_and_tombstone_merge() {
        // Higher revision wins, including a tombstone over a stale live copy.
        let live = doc(1, false, json!({"a": 1}));
        let tomb = doc(2, true, json!({}));
        let merged = merge_docs(live.clone(), tomb.clone()).expect("tombstone wins");
        assert!(merged.deleted);
        assert_eq!(merged.revision, 2);
        // Equal revision, different content -> conflict (nothing discarded).
        let a = doc(2, false, json!({"a": 1}));
        let b = doc(2, false, json!({"a": 2}));
        assert!(merge_docs(a, b).is_err());
        // Identical equal-revision docs merge cleanly.
        let a = doc(2, false, json!({"a": 1}));
        let b = a.clone();
        assert_eq!(merge_docs(a, b).expect("identical").revision, 2);
        // Different profile never merges.
        let mut other = live.clone();
        other.profile_id = "p2".to_string();
        assert!(merge_docs(live, other).is_err());
        // Delete vs edit at same revision conflicts; newer delete wins.
        let base = doc(1, false, json!({"a": 1}));
        let del = doc(2, true, json!({}));
        let edit = doc(2, false, json!({"a": 5}));
        assert!(merge_field_level(&base, del.clone(), edit.clone()).is_err());
        let del3 = doc(3, true, json!({}));
        assert!(
            merge_field_level(&base, del3, edit)
                .expect("newer delete")
                .deleted
        );
    }

    #[test]
    fn pairing_codes_are_deterministic() {
        let code = generate_pairing_code("device-seed-42", 0);
        assert_eq!(code.len(), 6);
        assert!(code.chars().all(|c| c.is_ascii_digit()));
        assert_eq!(code, generate_pairing_code("device-seed-42", 0));
        assert!(pairing_code_matches("device-seed-42", 0, &code));
        assert!(!pairing_code_matches("device-seed-42", 0, "000000"));
        assert!(!pairing_code_matches("other-seed", 0, &code));
    }
}

#[cfg(test)]
mod prop_tests {
    //! FND-05 property tests: `merge_json` is idempotent, and commutative
    //! on disjoint fields — with random key sets, nested objects,
    //! arrays and strings on each side (not just {"a":x} vs {"b":y}).
    use super::*;
    use proptest::collection::vec as prop_vec;
    use proptest::prelude::*;
    use serde_json::{json, Map};

    fn leaf() -> impl Strategy<Value = Value> {
        prop_oneof![
            any::<i64>().prop_map(Value::from),
            any::<bool>().prop_map(Value::from),
            ".*".prop_map(Value::from),
        ]
    }

    fn arb_value() -> impl Strategy<Value = Value> {
        leaf().prop_recursive(3, 12, 4, |inner| {
            prop_oneof![
                inner.clone().prop_map(|v| json!([v])),
                inner.clone().prop_map(|v| json!({"n": v})),
                prop_vec(inner.clone(), 0..=3).prop_map(Value::Array),
                prop_vec((".{1,4}", inner.clone()), 0..=3).prop_map(|pairs| {
                    let mut map = Map::new();
                    for (k, v) in pairs {
                        map.insert(k, v);
                    }
                    Value::Object(map)
                }),
            ]
        })
    }

    fn entries(prefix: &str) -> impl Strategy<Value = Vec<(String, Value)>> + use<'_> {
        prop_vec(("[a-z]{1,3}", arb_value()), 0..=4).prop_map(move |pairs| {
            // Namespace every key by side so the two sides are disjoint
            // by construction, whatever the generated suffixes are.
            let mut seen = std::collections::HashSet::new();
            pairs
                .into_iter()
                .rev()
                .map(|(k, v)| (format!("{prefix}_{k}"), v))
                .filter(|(k, _)| seen.insert(k.clone()))
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect()
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1_000))]

        #[test]
        fn merge_is_idempotent(base in leaf(), local in leaf()) {
            let merged = merge_json(&base, &local, &local).expect("idempotent merge");
            prop_assert_eq!(merged, local);
        }

        #[test]
        fn merge_is_commutative_on_disjoint_fields(
            common in entries("c"),
            left in entries("l"),
            right in entries("r"),
            nested_common in arb_value(),
            nested_left in arb_value(),
            nested_right in arb_value(),
        ) {
            // Base carries the common fields only; each side adds its
            // own disjoint keys, including inside a shared nested
            // object. The merge must be the union, either order.
            let mut base_map = Map::new();
            let mut local_map = Map::new();
            let mut remote_map = Map::new();
            for (k, v) in &common {
                base_map.insert(k.clone(), v.clone());
                local_map.insert(k.clone(), v.clone());
                remote_map.insert(k.clone(), v.clone());
            }
            let base_nested = json!({"shared": nested_common});
            base_map.insert("nested".to_string(), base_nested.clone());
            let mut local_nested = match base_nested.clone() {
                Value::Object(m) => m,
                other => {
                    let mut m = Map::new();
                    m.insert("shared".to_string(), other);
                    m
                }
            };
            local_nested.insert("only_local".to_string(), nested_left);
            local_map.insert("nested".to_string(), Value::Object(local_nested));
            let mut remote_nested = match base_nested {
                Value::Object(m) => m,
                other => {
                    let mut m = Map::new();
                    m.insert("shared".to_string(), other);
                    m
                }
            };
            remote_nested.insert("only_remote".to_string(), nested_right);
            remote_map.insert("nested".to_string(), Value::Object(remote_nested));
            for (k, v) in &left {
                local_map.insert(k.clone(), v.clone());
            }
            for (k, v) in &right {
                remote_map.insert(k.clone(), v.clone());
            }
            let base = Value::Object(base_map);
            let local = Value::Object(local_map);
            let remote = Value::Object(remote_map);
            let lr = merge_json(&base, &local, &remote).expect("merge local/remote");
            let rl = merge_json(&base, &remote, &local).expect("merge remote/local");
            prop_assert_eq!(lr.clone(), rl);
            let merged = lr.as_object().expect("merged object");
            for (k, v) in &common {
                prop_assert_eq!(merged.get(k), Some(v));
            }
            for (k, v) in &left {
                prop_assert_eq!(merged.get(k), Some(v));
            }
            for (k, v) in &right {
                prop_assert_eq!(merged.get(k), Some(v));
            }
            let nested = merged.get("nested").and_then(|n| n.as_object());
            prop_assert!(nested.is_some());
            let nested = nested.expect("nested object");
            prop_assert!(nested.contains_key("shared"));
            prop_assert!(nested.contains_key("only_local"));
            prop_assert!(nested.contains_key("only_remote"));
        }
    }
}
