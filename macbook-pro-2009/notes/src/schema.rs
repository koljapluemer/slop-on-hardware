//! The subset of JSON Schema a type folder's `schema.json` may use, and the check every record
//! write goes through: `type` (object, string, number, integer, boolean, array), `properties`,
//! `required`, `enum`, `items`, `format: "date"` (YYYY-MM-DD) and `additionalProperties: false`.
//! `title`, `description`, `$schema`, `$comment` and `default` are allowed and ignored. A schema
//! that uses anything else is refused as a whole, so no write is ever checked only in part.

use serde_json::Value;

const KEYWORDS: &[&str] = &[
    "type", "properties", "required", "enum", "items", "format", "additionalProperties",
    "title", "description", "$schema", "$comment", "default",
];
const TYPES: &[&str] = &["object", "string", "number", "integer", "boolean", "array"];

/// Err if the schema uses something outside the subset
pub(super) fn check_schema(s: &Value) -> Result<(), String> {
    let Value::Object(m) = s else { return Err("a schema must be an object".into()) };
    for (k, v) in m {
        if !KEYWORDS.contains(&k.as_str()) {
            return Err(format!("schema keyword {k} is not supported"));
        }
        let ok = match k.as_str() {
            "type" => v.as_str().is_some_and(|t| TYPES.contains(&t)),
            "properties" => match v {
                Value::Object(p) => {
                    for sub in p.values() {
                        check_schema(sub)?;
                    }
                    true
                }
                _ => false,
            },
            "items" => {
                check_schema(v)?;
                true
            }
            "required" => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
            "enum" => v.is_array(),
            "format" => v == "date",
            "additionalProperties" => v.is_boolean(),
            _ => true,
        };
        if !ok {
            return Err(format!("schema keyword {k} has a value that is not supported"));
        }
    }
    Ok(())
}

/// Err with the first reason the value doesn't fit; the schema must have passed check_schema
pub(super) fn validate(s: &Value, v: &Value) -> Result<(), String> {
    validate_at(s, v, "record")
}

fn validate_at(s: &Value, v: &Value, at: &str) -> Result<(), String> {
    if let Some(t) = s.get("type").and_then(Value::as_str) {
        let ok = match t {
            "object" => v.is_object(),
            "string" => v.is_string(),
            "number" => v.is_number(),
            "integer" => v.is_i64() || v.is_u64() || v.as_f64().is_some_and(|f| f.fract() == 0.0),
            "boolean" => v.is_boolean(),
            "array" => v.is_array(),
            _ => false,
        };
        if !ok {
            return Err(format!("{at} must be of type {t}"));
        }
    }
    if let Some(Value::Array(allowed)) = s.get("enum") {
        if !allowed.contains(v) {
            return Err(format!("{at} is not one of the allowed values"));
        }
    }
    if s.get("format").is_some() {
        if let Some(text) = v.as_str() {
            if !is_date(text) {
                return Err(format!("{at} must be a date, YYYY-MM-DD"));
            }
        }
    }
    if let Value::Object(fields) = v {
        if let Some(Value::Array(req)) = s.get("required") {
            for name in req.iter().filter_map(Value::as_str) {
                if !fields.contains_key(name) {
                    return Err(format!("{at}.{name} is required"));
                }
            }
        }
        let props = s.get("properties").and_then(Value::as_object);
        for (name, value) in fields {
            match props.and_then(|p| p.get(name)) {
                Some(sub) => validate_at(sub, value, &format!("{at}.{name}"))?,
                None if s.get("additionalProperties") == Some(&Value::Bool(false)) => {
                    return Err(format!("{at}.{name} is not allowed"));
                }
                None => {}
            }
        }
    }
    if let (Some(items), Value::Array(list)) = (s.get("items"), v) {
        for (i, item) in list.iter().enumerate() {
            validate_at(items, item, &format!("{at}[{i}]"))?;
        }
    }
    Ok(())
}

/// YYYY-MM-DD, a day that exists
fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let num = |r: std::ops::Range<usize>| -> Option<u32> {
        b[r].iter().try_fold(0, |n, &c| c.is_ascii_digit().then(|| n * 10 + (c - b'0') as u32))
    };
    let (Some(y), Some(m), Some(d)) = (num(0..4), num(5..7), num(8..10)) else { return false };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn todos() -> Value {
        json!({
            "type": "object",
            "required": ["title", "done"],
            "additionalProperties": false,
            "properties": {
                "title": {"type": "string"},
                "done": {"type": "boolean"},
                "due": {"type": "string", "format": "date"},
                "priority": {"type": "integer", "enum": [1, 2, 3]},
                "tags": {"type": "array", "items": {"type": "string"}},
                "estimate": {"type": "number"}
            }
        })
    }

    #[test]
    fn accepts_a_fitting_record() {
        let s = todos();
        check_schema(&s).unwrap();
        let r = json!({"title": "milk", "done": false, "due": "2028-02-29", "priority": 2,
                       "tags": ["home"], "estimate": 0.5});
        validate(&s, &r).unwrap();
    }

    #[test]
    fn refuses_each_kind_of_misfit() {
        let s = todos();
        for (bad, why) in [
            (json!([]), "type"),
            (json!({"done": false}), "required"),
            (json!({"title": 1, "done": false}), "type of a property"),
            (json!({"title": "x", "done": false, "x": 1}), "additionalProperties"),
            (json!({"title": "x", "done": false, "priority": 4}), "enum"),
            (json!({"title": "x", "done": false, "priority": 1.5}), "integer"),
            (json!({"title": "x", "done": false, "due": "2027-02-29"}), "date"),
            (json!({"title": "x", "done": false, "due": "2027-2-1"}), "date format"),
            (json!({"title": "x", "done": false, "tags": [1]}), "items"),
        ] {
            assert!(validate(&s, &bad).is_err(), "{why}: {bad}");
        }
    }

    #[test]
    fn schema_outside_the_subset_is_refused() {
        for bad in [
            json!({"type": "object", "minLength": 1}),
            json!({"type": "null"}),
            json!({"type": ["string", "null"]}),
            json!({"properties": {"a": {"pattern": "x"}}}),
            json!({"format": "email"}),
            json!("string"),
        ] {
            assert!(check_schema(&bad).is_err(), "{bad}");
        }
        check_schema(&json!({"title": "T", "description": "d", "$schema": "x", "default": 1})).unwrap();
    }
}
